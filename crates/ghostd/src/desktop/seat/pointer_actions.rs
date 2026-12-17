use super::window_actions::{resolve_window, window};
use super::*;
use compositor::{Drag, Stop};
use seat::{
    ActionLabel, ActionView, DragAction, DragEffect, ScrollDirection, ScrollPage, TypedText,
    Viewport, WindowTarget,
};

pub(super) struct CachedActionView {
    pub(super) key: Viewport,
    pub(super) frame: Arc<Frame>,
    pub(super) surface_origin: [i32; 2],
    labels: Vec<ActionLabel>,
}

struct DragHold<'a>(Option<&'a Stop>);

impl Drop for DragHold<'_> {
    fn drop(&mut self) {
        if let Some(stop) = self.0 {
            let _ = stop.signal();
        }
    }
}

impl Desk {
    pub(super) async fn action_view(&mut self, target: WindowTarget) -> Option<ActionView> {
        self.action_view = None;
        let node = *self.capture.nodes().first()?;
        let mut scene = self.window_scene(node, 0).await?;
        let reference = self
            .window_reference
            .filter(|(generation, _)| *generation == scene.stamp.generation)
            .map(|(_, id)| id);
        let id = resolve_window(&target, &scene.list, reference).ok()?;
        let output = u32::try_from(window(&scene.list, id)?.output).ok()?;
        if output != node {
            let other = self.window_scene(output, 0).await?;
            if other.stamp.epoch != scene.stamp.epoch
                || other.stamp.generation != scene.stamp.generation
            {
                return None;
            }
            scene = other;
        }
        let receipt = lock(&self.client).inspect_stamp(scene.stamp).ok()?;
        let content = receipt.stack.iter().rev().find(|s| s.id == id)?;
        let [x, y, right, bottom] = content.visible_extents;
        let rect = buffer_rect(&scene.stamp, [x, y, right - x, bottom - y])?.map(|v| v as u16);
        let [x, y, _, _] = content.bounds;
        let scale = f64::from(scene.stamp.scale_milli) / 1000.;
        let surface_origin = std::array::from_fn(|i| {
            (f64::from([x, y][i] - scene.stamp.origin[i]) * scale).round() as i32
        });
        if scene.stamp.transform != 0 || scene.stamp.scale_milli == 0 {
            return None;
        }
        let viewport = Viewport {
            output,
            surface: id,
            generation: scene.stamp.generation,
            epoch: scene.stamp.epoch,
            frame_ns: scene.stamp.sample_ns,
            rect,
        };
        let labels = action_labels(scene.frame.clone(), rect).await?;
        let note_space = crate::desktop::vision::annotation::space(&scene.frame, viewport, &labels);
        self.action_view = Some(CachedActionView {
            key: viewport,
            frame: scene.frame,
            surface_origin,
            labels: labels.clone(),
        });
        Some(ActionView {
            viewport,
            surface_origin,
            scale_milli: scene.stamp.scale_milli,
            labels,
            note_space,
        })
    }

    /// Establish bound hover on a newer committed frame. OCR is already
    /// tied to the cached clean frame, so a changed region retires the target.
    async fn action_hover(
        &self,
        seen: &CachedActionView,
        pixel: [u16; 2],
        check: [u16; 4],
        times: &mut Times,
    ) -> Result<Stamp, Failure> {
        let view = seen.key;
        let original = seen.frame.stamp().ok_or(Failure::Changed)?;
        let (stamp, current) = self
            .action_frame(view.output, view.frame_ns, HOVER)
            .await
            .ok_or(Failure::Changed)?;
        let changed = differs(&seen.frame, &current, check.map(u32::from), None);
        if stamp.epoch != view.epoch || !same_mapping(stamp, original) || changed != 0 {
            debug(format_args!(
                "action hover: epoch {} -> {}, mapping {}, {changed} changed pixels",
                view.epoch,
                stamp.epoch,
                same_mapping(stamp, original)
            ));
            return Err(Failure::Changed);
        }
        times.evidence_ns = view.frame_ns;
        times.permit_ns = now_ns();
        self.submit(
            view.output,
            stamp.sample_ns.saturating_sub(1),
            |fresh| fresh.epoch == view.epoch && same_mapping(*fresh, original),
            |c| c.move_to(pixel.map(u32::from), view.surface),
        )
        .await?;
        times.motion_ns = now_ns();
        let place = logical(&stamp, pixel.map(u32::from));
        let hovered = self
            .export(view.output, times.motion_ns, HOVER, |s| {
                s.commit != 0
                    && same_mapping(*s, original)
                    && (s.pointer[0] - place[0]).abs() < 0.01
                    && (s.pointer[1] - place[1]).abs() < 0.01
            })
            .await
            .ok_or(Failure::Changed)?;
        let receipt = lock(&self.client).inspect_stamp(hovered)?;
        if receipt.hit != view.surface || receipt.pointer_focus != view.surface {
            return Err(Failure::Changed);
        }
        Ok(hovered)
    }

    pub(super) async fn scroll_page(&mut self, action: ScrollPage) -> Done {
        let Some(seen) = self
            .action_view
            .take()
            .filter(|seen| seen.key == action.view)
        else {
            return Done::refused(Outcome::Changed);
        };
        if !rect_in(action.view.rect, action.region)
            || !point_in(action.region, action.pointer)
            || !(1..=100).contains(&action.detents)
        {
            return Done::refused(Outcome::Refused);
        }
        let mut times = Times::default();
        let hovered = match self
            .action_hover(&seen, action.pointer, action.region, &mut times)
            .await
        {
            Ok(stamp) => stamp,
            Err(e) => return pointer_failure(e, times),
        };
        let steps = i32::from(action.detents)
            * match action.direction {
                ScrollDirection::Up => -1,
                ScrollDirection::Down => 1,
            };
        let bind = Bind {
            surface: action.view.surface,
            rect: action.region,
        };
        let node = action.view.output;
        let Some((baseline, before)) = self
            .action_frame(node, hovered.sample_ns.saturating_sub(1), HOVER)
            .await
        else {
            return Done::refused(Outcome::Changed);
        };
        if baseline.epoch != hovered.epoch || !same_mapping(baseline, hovered) {
            return Done::refused(Outcome::Changed);
        }
        match self
            .submit(
                node,
                baseline.sample_ns.saturating_sub(1),
                |s| s.epoch == hovered.epoch && same_mapping(*s, hovered),
                |c| c.scan_in(bind, steps),
            )
            .await
        {
            Ok(_) => times.input_ns = now_ns(),
            Err(e) => return pointer_failure(e, times),
        }

        // Wait through smooth wheel animation. Two stable, sufficiently
        // separated clean frames settle whether the viewport moved.
        let rect = action.region.map(u32::from);
        let end = Instant::now() + self.patient(Duration::from_millis(850));
        let mut after = times.input_ns;
        let mut previous: Option<Arc<Frame>> = None;
        while Instant::now() < end {
            sleep(Duration::from_millis(100)).await;
            let Some((stamp, frame)) = self
                .action_frame(node, after, Duration::from_millis(100))
                .await
            else {
                continue;
            };
            if !same_mapping(stamp, hovered) || stamp.epoch != hovered.epoch {
                return uncertain(times);
            }
            after = stamp.sample_ns;
            times.fresh_ns = after;
            let moved = region_changed(&before, &frame, rect);
            let stable = previous
                .as_ref()
                .is_some_and(|last| !region_changed(last, &frame, rect));
            if stable && (moved || after.saturating_sub(times.input_ns) >= 400_000_000) {
                times.verified_ns = now_ns();
                return Done {
                    times,
                    count: u32::from(moved),
                    ..Done::refused(Outcome::Verified)
                };
            }
            previous = Some(frame);
        }
        Done {
            times,
            ..Done::refused(Outcome::Unverified)
        }
    }

    pub(super) async fn drag_path(&mut self, action: DragAction) -> Done {
        let Some(seen) = self
            .action_view
            .take()
            .filter(|seen| seen.key == action.view)
        else {
            return Done::refused(Outcome::Changed);
        };
        let DragAction {
            view,
            path,
            hold_ms,
            label,
            effect,
        } = action;
        let Some(source) = label_rect(&seen.labels, &label) else {
            return Done::refused(Outcome::Refused);
        };
        // A line of status text mentioning the item is never a drag
        // handle. Require its own ordinal or a control enclosing it.
        if ordinal_title(&label).is_none() && !in_box(&boxes(&seen.frame, view.rect), source) {
            return Done::refused(Outcome::Refused);
        }
        let Some((&start, tail)) = path.split_first() else {
            return Done::refused(Outcome::Refused);
        };
        if !(1..=24).contains(&tail.len())
            || hold_ms > 1500
            || !point_in(source, start)
            || tail.last() == Some(&start)
            || path.iter().any(|&p| !point_in(view.rect, p))
            || effect_holds(&effect, view.rect, source, &seen.labels) != Some(false)
        {
            return Done::refused(Outcome::Refused);
        }
        let mut times = Times::default();
        let hovered = match self.action_hover(&seen, start, view.rect, &mut times).await {
            Ok(stamp) => stamp,
            Err(e) => return pointer_failure(e, times),
        };
        let mut drag = DragHold(Some(&self.stop));
        let submitted = self
            .submit(
                view.output,
                hovered.sample_ns.saturating_sub(1),
                |s| same_mapping(*s, hovered) && s.epoch == hovered.epoch,
                |c| c.drag(view.surface, Drag::PressAt(start)),
            )
            .await;
        match submitted {
            Ok(_) => times.input_ns = now_ns(),
            Err(e) => {
                debug(format_args!("drag press: {e:?}"));
                if e != Failure::Uncertain {
                    drag.0 = None;
                }
                return pointer_failure(e, times);
            }
        }
        if hold_ms > 0 {
            sleep(Duration::from_millis(u64::from(hold_ms))).await;
        }
        let mut after = times.input_ns;
        let mut previous = start;
        for &point in tail {
            if point == previous {
                continue;
            }
            if self
                .submit(
                    view.output,
                    after,
                    |s| same_mapping(*s, hovered),
                    |c| c.drag(view.surface, Drag::Move(point)),
                )
                .await
                .is_err()
            {
                return uncertain(times);
            }
            after = now_ns();
            previous = point;
        }
        if self
            .submit(
                view.output,
                after,
                |s| same_mapping(*s, hovered),
                |c| c.drag(view.surface, Drag::ReleaseAt(previous)),
            )
            .await
            .is_err()
        {
            return uncertain(times);
        }
        drag.0 = None;
        let released = now_ns();
        sleep(Duration::from_millis(90)).await;
        let Some((stamp, frame)) = self.action_frame(view.output, released, EFFECT).await else {
            return Done {
                times,
                ..Done::refused(Outcome::Unverified)
            };
        };
        if !same_mapping(stamp, hovered) {
            return uncertain(times);
        }
        times.fresh_ns = stamp.sample_ns;
        let labels = action_labels(frame.clone(), view.rect).await;
        let verified = labels.as_ref().is_some_and(|labels| {
            label_rect(labels, &label).is_some_and(|rect| {
                rect != source && effect_holds(&effect, view.rect, rect, labels) == Some(true)
            })
        });
        if !self
            .capture
            .stamp(view.output)
            .is_some_and(|fresh| same_mapping(fresh, hovered))
        {
            return uncertain(times);
        }
        if self
            .frame(view.output)
            .is_none_or(|current| region_changed(&frame, &current, view.rect.map(u32::from)))
        {
            return Done {
                times,
                ..Done::refused(Outcome::Unverified)
            };
        }
        times.verified_ns = now_ns();
        Done {
            times,
            ..Done::refused(if verified {
                Outcome::Verified
            } else {
                Outcome::Unverified
            })
        }
    }
}

/// What a refused gesture needs to be carried onto a newer view of the
/// same window: the old view, where its subject was, and where the
/// window's content started.
pub(super) struct Seen {
    view: Viewport,
    origin: [i32; 2],
    subject: Option<[u16; 4]>,
}

impl Desk {
    /// The cached view a gesture is about to consume, for a second try.
    pub(super) fn seen_for(&self, view: Viewport, label: Option<&str>) -> Option<Seen> {
        let seen = self.action_view.as_ref().filter(|s| s.key == view)?;
        Some(Seen {
            view,
            origin: seen.surface_origin,
            subject: label.and_then(|l| label_rect(&seen.labels, l)),
        })
    }

    /// Look again at the same window (by its surface, never by name) and
    /// move a refused drag onto the new view: the press follows its
    /// subject's label, everything else follows the window. None when the
    /// window or its subject is gone, or the gesture no longer fits.
    pub(super) async fn drag_again(
        &mut self,
        seen: &Seen,
        action: &DragAction,
    ) -> Option<DragAction> {
        let fresh = self
            .action_view(WindowTarget::Id(seen.view.surface))
            .await?;
        let moved = shift_of(seen.origin, fresh.surface_origin);
        let subject = label_rect(&fresh.labels, &action.label)?;
        let lifted = seen.subject.map(|old| {
            [
                i32::from(subject[0]) - i32::from(old[0]),
                i32::from(subject[1]) - i32::from(old[1]),
            ]
        })?;
        let mut path = Vec::with_capacity(action.path.len());
        for (i, p) in action.path.iter().enumerate() {
            path.push(shifted(
                *p,
                if i == 0 { lifted } else { moved },
                fresh.viewport.rect,
            )?);
        }
        let effect = match &action.effect {
            DragEffect::Inside([x, y, w, h]) => {
                let [x, y] = shifted([*x, *y], moved, fresh.viewport.rect)?;
                DragEffect::Inside([x, y, *w, *h])
            }
            other => other.clone(),
        };
        Some(DragAction {
            view: fresh.viewport,
            path,
            effect,
            ..action.clone()
        })
    }

    /// The same for a page of scrolling: the region and the wheel's place
    /// follow the window.
    pub(super) async fn scroll_again(
        &mut self,
        seen: &Seen,
        action: &ScrollPage,
    ) -> Option<ScrollPage> {
        let fresh = self
            .action_view(WindowTarget::Id(seen.view.surface))
            .await?;
        let moved = shift_of(seen.origin, fresh.surface_origin);
        let [x, y, w, h] = action.region;
        let [x, y] = shifted([x, y], moved, fresh.viewport.rect)?;
        Some(ScrollPage {
            view: fresh.viewport,
            region: [x, y, w, h],
            pointer: shifted(action.pointer, moved, fresh.viewport.rect)?,
            ..action.clone()
        })
    }
}

fn shift_of(old: [i32; 2], new: [i32; 2]) -> [i32; 2] {
    [new[0] - old[0], new[1] - old[1]]
}

/// A buffer pixel moved by `by`, still inside `within`.
fn shifted([x, y]: [u16; 2], by: [i32; 2], within: [u16; 4]) -> Option<[u16; 2]> {
    let p = [
        u16::try_from(i32::from(x) + by[0]).ok()?,
        u16::try_from(i32::from(y) + by[1]).ok()?,
    ];
    point_in(within, p).then_some(p)
}

fn pointer_failure(e: Failure, times: Times) -> Done {
    match e {
        Failure::Uncertain => uncertain(times),
        _ => Done {
            times,
            ..Done::refused(Outcome::Changed)
        },
    }
}

fn ordinal_title(text: &str) -> Option<&str> {
    let (order, title) = text.trim().split_once(". ")?;
    order.parse::<u16>().ok()?;
    (!title.trim().is_empty()).then_some(title.trim())
}

fn boxes(frame: &Frame, rect: [u16; 4]) -> Vec<[u32; 4]> {
    crate::desktop::vision::field::outlined(frame.pixels(), frame.size()[0], rect.map(u32::from))
        .into_iter()
        // A window or panel around a status footer is not a control.
        .filter(|[_, _, w, h]| *w < u32::from(rect[2]) && *h * 2 < u32::from(rect[3]))
        .collect()
}

fn in_box(boxes: &[[u32; 4]], rect: [u16; 4]) -> bool {
    boxes
        .iter()
        .any(|b| crate::desktop::evidence::tiles::contains(*b, rect.map(u32::from)))
}

fn as_label(line: crate::desktop::perception::Line) -> Option<ActionLabel> {
    let text = line
        .words
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    (!text.is_empty() && text.len() <= 256).then_some(ActionLabel {
        text: TypedText(text),
        rect: line.rect.map(|v| v as u16),
    })
}

/// Read a numbered list from both the page and its boxed rows. A repeated
/// crop of the same line is one item. A second card with that title at a
/// different position remains a second item, even if its number differs.
fn merge_items(
    labels: &mut Vec<ActionLabel>,
    extra: impl Iterator<Item = ActionLabel>,
    boxes: &[[u32; 4]],
) {
    for label in extra {
        if !labels.iter().any(|old| {
            old.text.0.eq_ignore_ascii_case(&label.text.0)
                && old.rect[0].abs_diff(label.rect[0]) <= 4
                && old.rect[1].abs_diff(label.rect[1]) <= 4
        }) {
            labels.push(label);
        }
    }
    // Compare all labels before removing bare mentions. A status line
    // often comes first in reading order.
    let item = |l: &ActionLabel| ordinal_title(&l.text.0).is_some() || in_box(boxes, l.rect);
    let keep: Vec<bool> = labels
        .iter()
        .map(|l| {
            item(l)
                || !labels.iter().any(|other| {
                    item(other)
                        && ordinal_title(&other.text.0)
                            .unwrap_or(&other.text.0)
                            .eq_ignore_ascii_case(&l.text.0)
                })
        })
        .collect();
    let mut flags = keep.into_iter();
    labels.retain(|_| flags.next().unwrap_or(false));
}

async fn action_labels(frame: Arc<Frame>, rect: [u16; 4]) -> Option<Vec<ActionLabel>> {
    use crate::desktop::perception;
    let lines = perception::strip(frame.clone(), rect.map(u32::from)).await?;
    if lines.len() > 128 {
        return None;
    }
    let mut labels: Vec<_> = lines.into_iter().filter_map(as_label).collect();
    let areas = boxes(&frame, rect);
    // Borders hide small item titles from page OCR. Batch their protected
    // interiors on one additional page, on lists and grids only.
    let numbered = labels.iter().any(|l| ordinal_title(&l.text.0).is_some());
    let grid = areas.iter().enumerate().any(|(i, a)| {
        areas[..i].iter().any(|b| {
            a[0].abs_diff(b[0]) <= 4
                && a[2].abs_diff(b[2]) <= 4
                && a[1].abs_diff(b[1]) >= a[3].min(b[3])
        })
    });
    let crops = if numbered || grid {
        areas
            .iter()
            .take(perception::MAX_CONTROLS)
            .filter(|[_, _, w, h]| *w > 10 && *h > 10 && *h <= 160)
            .map(|[x, y, w, h]| [x + 3, y + 3, w - 6, h - 6])
            .collect()
    } else {
        vec![]
    };
    let rows = perception::controls(frame, crops, vec![]).await?;
    let extra = rows
        .into_iter()
        .flat_map(|(_, lines)| lines)
        .filter_map(as_label);
    merge_items(&mut labels, extra, &areas);
    (labels.len() <= 128).then_some(labels)
}

/// A list's ordinal changes on a successful drop. Its title must be
/// unique both before pressing and in the independently read result.
fn label_rect(labels: &[ActionLabel], what: &str) -> Option<[u16; 4]> {
    let title = ordinal_title(what).unwrap_or(what);
    let mut matches = labels.iter().filter(|a| {
        ordinal_title(&a.text.0)
            .unwrap_or(&a.text.0)
            .eq_ignore_ascii_case(title)
    });
    let one = matches.next()?;
    // A bare status mention remaining after a numbered item disappears
    // cannot prove that item moved.
    (matches.next().is_none()
        && ordinal_title(what).is_some() == ordinal_title(&one.text.0).is_some())
    .then_some(one.rect)
}

#[cfg(test)]
mod item_tests {
    use super::*;

    fn label(text: &str, y: u16) -> ActionLabel {
        ActionLabel {
            text: TypedText(text.into()),
            rect: [30, y, 60, 10],
        }
    }

    #[test]
    fn a_control_outranks_a_status_mention_in_either_reading_order() {
        let boxes = [[20, 45, 80, 30]];
        for (line, y) in [("Build", 10), ("Build", 160)] {
            for item in ["Build", "1. Build"] {
                let mut labels = vec![label(line, y)];
                merge_items(
                    &mut labels,
                    [label(item, 50), label(item, 51)].into_iter(),
                    &boxes,
                );
                assert_eq!(
                    label_rect(&labels, item),
                    Some([30, 50, 60, 10]),
                    "{line} {y} {item}"
                );
                assert!(!in_box(&boxes, label(line, y).rect));
            }
        }
    }

    #[test]
    fn a_changed_ordinal_proves_a_reorder_only_for_a_unique_title() {
        let mut after = vec![label("1. Build", 30), label("2. Test", 90)];
        let goal = DragEffect::Above("1. Test".into());
        let scope = [0, 0, 200, 200];
        let moved = label_rect(&after, "3. Build").unwrap();
        assert_eq!(effect_holds(&goal, scope, moved, &after), Some(true));
        assert_eq!(label_rect(&[label("Build", 30)], "3. Build"), None);
        after.push(label("3. Build", 150));
        assert_eq!(label_rect(&after, "3. Build"), None);
        after.push(label("4. Test", 180));
        assert_eq!(effect_holds(&goal, scope, moved, &after), None);
    }
}

fn same_mapping(a: Stamp, b: Stamp) -> bool {
    a.generation == b.generation
        && a.output == b.output
        && a.origin == b.origin
        && a.scale_milli == b.scale_milli
        && a.size == b.size
        && a.transform == b.transform
}

fn region_changed(before: &Frame, after: &Frame, rect: [u32; 4]) -> bool {
    // Ignore tiny animated details such as a caret. Any moved row changes
    // appreciably more than 1/500 of the pixels in a normal viewport.
    let threshold = (rect[2] * rect[3] / 500).max(16) as usize;
    differs(before, after, rect, None) > threshold
}

fn point_in([x, y, w, h]: [u16; 4], [px, py]: [u16; 2]) -> bool {
    px >= x && py >= y && px - x < w && py - y < h
}

fn rect_in(outer: [u16; 4], [x, y, w, h]: [u16; 4]) -> bool {
    if w == 0 || h == 0 {
        return false;
    }
    let end = x.checked_add(w - 1).zip(y.checked_add(h - 1));
    point_in(outer, [x, y]) && end.is_some_and(|(r, b)| point_in(outer, [r, b]))
}

fn effect_holds(
    effect: &DragEffect,
    scope: [u16; 4],
    [x, y, w, h]: [u16; 4],
    labels: &[ActionLabel],
) -> Option<bool> {
    let centre = [x + w / 2, y + h / 2];
    match effect {
        DragEffect::Inside(rect) if rect_in(scope, *rect) => Some(point_in(*rect, centre)),
        DragEffect::Inside(_) => None,
        DragEffect::Above(anchor) | DragEffect::Below(anchor) => {
            let [ax, ay, aw, ah] = label_rect(labels, anchor)?;
            let same_column = x < ax + aw && ax < x + w;
            let above = matches!(effect, DragEffect::Above(_));
            Some(same_column && if above { y + h <= ay } else { ay + ah <= y })
        }
    }
}

#[cfg(test)]
mod moved_tests {
    use super::*;

    #[test]
    fn a_gesture_follows_its_window_and_stays_inside_it() {
        let rect = [100, 100, 400, 300];
        for (case, p, by, expected) in [
            ("unmoved", [150, 150], [0, 0], Some([150, 150])),
            (
                "window moved right",
                [150, 150],
                [40, -10],
                Some([190, 140]),
            ),
            ("pushed outside", [490, 150], [40, 0], None),
            ("negative", [5, 5], [-10, 0], None),
        ] {
            assert_eq!(shifted(p, by, rect), expected, "{case}");
        }
        assert_eq!(shift_of([10, 20], [50, 10]), [40, -10]);
    }
}
