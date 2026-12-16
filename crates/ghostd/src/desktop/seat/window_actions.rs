use super::*;

use seat::{WindowAction, WindowTarget};

/// All facts refer to an inspected export of the same output.
pub(super) struct WindowScene {
    pub(super) frame: Arc<Frame>,
    pub(super) stamp: Stamp,
    pub(super) list: Vec<Window>,
    area: [i32; 4],
    fullscreen: u64,
    pub(super) visible: Vec<u64>,
}

impl Desk {
    /// The capture reuses pixel storage when consecutive frames are equal.
    /// The arrival time identifies the accepted pixels even in that case.
    pub(super) async fn action_frame(
        &self,
        node: u32,
        after: u64,
        limit: Duration,
    ) -> Option<(Stamp, Arc<Frame>)> {
        let end = Instant::now() + self.patient(limit);
        let mut asked = Instant::now() - Duration::from_millis(40);
        loop {
            if let (Some(observed), Some(stamp)) =
                (self.capture.observe(node), self.capture.stamp(node))
                && stamp.commit != 0
                && stamp.sample_ns > after
                && stamp.sample_ns == observed.arrival.pts as u64
                && (observed.frame.plain() || self.pairs.load(Ordering::Relaxed) == NO_PAIRS)
            {
                return Some((stamp, observed.frame));
            }
            if Instant::now() >= end || self.capture.closed() {
                return None;
            }
            if asked.elapsed() >= Duration::from_millis(40) {
                self.sample_on(Some(node));
                asked = Instant::now();
            }
            sleep(Duration::from_millis(3)).await;
        }
    }

    pub(super) async fn window_scene(&self, node: u32, mut after: u64) -> Option<WindowScene> {
        let end = Instant::now() + self.patient(EFFECT);
        while Instant::now() < end {
            let (stamp, frame) = self
                .action_frame(node, after, Duration::from_millis(150))
                .await?;
            after = stamp.sample_ns;
            let mut client = lock(&self.client);
            if let (Ok(list), Ok(area), Ok(receipt)) = (
                client.windows_at(stamp),
                client.work_area(stamp),
                client.inspect_stamp(stamp),
            ) {
                let visible = receipt
                    .stack
                    .iter()
                    .filter(|s| {
                        let [left, top, right, bottom] = s.visible_extents;
                        right > left && bottom > top
                    })
                    .map(|s| s.id)
                    .collect();
                return Some(WindowScene {
                    frame,
                    stamp,
                    list,
                    area: area.bounds,
                    fullscreen: area.fullscreen,
                    visible,
                });
            }
        }
        None
    }

    /// Bind exact surface IDs before acting, then verify layout, stacking,
    /// fullscreen or closure on a fresh committed export of the destination.
    pub(super) async fn window_action(&mut self, action: WindowAction, crops: bool) -> Done {
        let Some(node) = self.capture.nodes().first().copied() else {
            return Done::refused(Outcome::Unavailable);
        };
        let Some(mut before) = self.window_scene(node, 0).await else {
            return Done::refused(Outcome::Changed);
        };
        let reference = self
            .window_reference
            .filter(|(generation, _)| *generation == before.stamp.generation)
            .map(|(_, id)| id);
        let (id, op) = match window_request(&action, &before, reference) {
            Ok(target) => target,
            Err(reason) => return Done::because(Outcome::Refused, reason),
        };
        let Some(source) = window(&before.list, id).and_then(|w| u32::try_from(w.output).ok())
        else {
            return Done::refused(Outcome::Changed);
        };
        if source != node {
            let Some(current) = self.window_scene(source, 0).await else {
                return Done::refused(Outcome::Changed);
            };
            if current.stamp.generation != before.stamp.generation
                || current.stamp.epoch != before.stamp.epoch
                || !window_request(&action, &current, reference)
                    .is_ok_and(|(current_id, current_op)| id == current_id && op == current_op)
            {
                return Done::refused(Outcome::Changed);
            }
            before = current;
        }
        let destination = match op {
            WindowOp::OtherMonitor => {
                let mut others = before
                    .list
                    .iter()
                    .filter(|w| w.id == 0 && w.output != u64::from(source));
                match (others.next(), others.next()) {
                    (Some(one), None) => match u32::try_from(one.output) {
                        Ok(out) => out,
                        Err(_) => return Done::refused(Outcome::Unavailable),
                    },
                    _ => return Done::because(Outcome::Refused, Reason::NoOtherMonitor),
                }
            }
            _ => source,
        };

        let mut times = Times {
            evidence_ns: before.stamp.sample_ns,
            permit_ns: now_ns(),
            ..Times::default()
        };
        let sent = self
            .submit(
                source,
                before.stamp.sample_ns.saturating_sub(1),
                |stamp| {
                    stamp.generation == before.stamp.generation && stamp.epoch == before.stamp.epoch
                },
                |client| client.window(Some(id), op),
            )
            .await;
        match sent {
            Ok(_) => times.input_ns = now_ns(),
            Err(Failure::Uncertain) => return uncertain(times),
            Err(_) => return Done::refused(Outcome::Changed),
        }

        let end = Instant::now() + self.patient(EFFECT);
        let mut after_ns = times.input_ns;
        let mut verified = None;
        let mut reached = None;
        while Instant::now() < end {
            let Some(after) = self.window_scene(destination, after_ns).await else {
                break;
            };
            after_ns = after.stamp.sample_ns;
            times.fresh_ns = after_ns;
            if after.stamp.generation != before.stamp.generation {
                return uncertain(times);
            }
            if window_effect(op, id, &before, &after) {
                verified = Some(after);
                break;
            }
            reached = too_wide(op, id, &after);
        }
        let Some(after) = verified else {
            // A window with a minimum width wider than the half it was asked
            // to fill: say the width it reached, never that it was tiled.
            let reason = reached.map(Reason::TooWide);
            return Done {
                times,
                reason,
                ..Done::refused(Outcome::Unverified)
            };
        };
        self.window_reference = (!matches!(op, WindowOp::Close | WindowOp::Minimize))
            .then_some((after.stamp.generation, id));
        times.verified_ns = now_ns();
        let mut done = Done {
            times,
            ..Done::refused(Outcome::Verified)
        };
        if crops
            && let (Some(old), Some(new)) = (window(&before.list, id), window(&after.list, id))
            && let (Some(a), Some(b)) = (
                buffer_rect(&before.stamp, old.bounds),
                buffer_rect(&after.stamp, new.bounds),
            )
        {
            done.crops = self.crops(&before.frame, a, &after.frame, b).await;
        }
        done
    }
}

pub(super) fn window(list: &[Window], id: u64) -> Option<&Window> {
    list.iter().find(|w| w.id == id && w.id != 0)
}

pub(super) fn resolve_window(
    target: &WindowTarget,
    list: &[Window],
    reference: Option<u64>,
) -> Result<u64, Reason> {
    match target {
        WindowTarget::Focused => list
            .iter()
            .find(|w| w.id != 0 && w.focused)
            .map(|w| w.id)
            .ok_or(Reason::NoFocusedWindow),
        WindowTarget::Referenced => reference
            .and_then(|id| window(list, id))
            .map(|w| w.id)
            .ok_or(Reason::NoReferencedWindow),
        WindowTarget::Named(name) => {
            let open: Vec<_> = list
                .iter()
                .filter(|w| w.id != 0 && !w.minimized)
                .map(|w| seat::Candidate {
                    id: w.id,
                    app_id: &w.app_id,
                    title: &w.title,
                    bounds: w.bounds,
                })
                .collect();
            match seat::resolve(name, &open) {
                Resolved::Window(id) => Ok(id),
                Resolved::Several(n) => Err(Reason::SeveralWindows(name.clone(), n)),
                Resolved::Missing { .. } => Err(Reason::WindowNotFound(name.clone())),
            }
        }
    }
}

fn resolve_close(
    target: &WindowTarget,
    list: &[Window],
    reference: Option<u64>,
) -> Result<u64, Reason> {
    let WindowTarget::Named(name) = target else {
        return resolve_window(target, list, reference);
    };
    let matches: Vec<_> = list
        .iter()
        .filter(|w| {
            w.id != 0
                && !w.minimized
                && seat::exact_window_name(
                    name,
                    &seat::Candidate {
                        id: w.id,
                        app_id: &w.app_id,
                        title: &w.title,
                        bounds: w.bounds,
                    },
                )
        })
        .collect();
    match matches.as_slice() {
        [one] => Ok(one.id),
        [] => Err(Reason::WindowNotFound(name.clone())),
        many => Err(Reason::SeveralWindows(name.clone(), many.len() as u32)),
    }
}

fn window_request(
    action: &WindowAction,
    scene: &WindowScene,
    reference: Option<u64>,
) -> Result<(u64, WindowOp), Reason> {
    let list = &scene.list;
    let resolve = |target| resolve_window(target, list, reference);
    Ok(match action {
        WindowAction::Place(target, placement) => (resolve(target)?, placement.op()),
        WindowAction::Fullscreen(target, active) => {
            (resolve(target)?, WindowOp::Fullscreen(*active))
        }
        WindowAction::Close(target) => (resolve_close(target, list, reference)?, WindowOp::Close),
        WindowAction::Pair(left, right) => {
            let (left, right) = (resolve(left)?, resolve(right)?);
            if left == right {
                return Err(Reason::NameTwoWindows);
            }
            (left, WindowOp::Beside(right))
        }
        WindowAction::PairVisible => {
            let focused = resolve(&WindowTarget::Focused)?;
            let output = window(list, focused).unwrap().output;
            let windows: Vec<_> = list
                .iter()
                .filter(|w| w.id != 0 && w.output == output && scene.visible.contains(&w.id))
                .collect();
            let [a, b] = windows.as_slice() else {
                return Err(Reason::NameTwoWindows);
            };
            if a.bounds[0] <= b.bounds[0] {
                (a.id, WindowOp::Beside(b.id))
            } else {
                (b.id, WindowOp::Beside(a.id))
            }
        }
    })
}

/// The width a window kept when it could not shrink to the half asked for.
fn too_wide(op: WindowOp, id: u64, after: &WindowScene) -> Option<u32> {
    if !matches!(op, WindowOp::Left | WindowOp::Right) {
        return None;
    }
    let want = tile_bounds(after.area, op);
    let got = window(&after.list, id)?.bounds;
    (got[1] == want[1] && got[3] == want[3] && got[2] > want[2])
        .then(|| u32::try_from(got[2]).ok())
        .flatten()
}

fn tile_bounds([x, y, w, h]: [i32; 4], op: WindowOp) -> [i32; 4] {
    use WindowOp::*;
    let right = matches!(op, Right | TopRight | BottomRight);
    let top = matches!(op, TopLeft | TopRight);
    let bottom = matches!(op, BottomLeft | BottomRight);
    let left_width = w / 2;
    let top_height = h / 2;
    [
        if right { x + left_width } else { x },
        if bottom { y + top_height } else { y },
        if matches!(op, Full) {
            w
        } else if right {
            w - left_width
        } else {
            left_width
        },
        if top {
            top_height
        } else if bottom {
            h - top_height
        } else {
            h
        },
    ]
}

fn encloses([x, y, w, h]: [i32; 4], [a, b, c, d]: [i32; 4]) -> bool {
    c > 0 && d > 0 && a >= x && b >= y && a + c <= x + w && b + d <= y + h
}

fn window_effect(op: WindowOp, id: u64, before: &WindowScene, after: &WindowScene) -> bool {
    use WindowOp::*;
    if matches!(op, Close) {
        return window(&after.list, id).is_none()
            && !after.visible.contains(&id)
            && before
                .list
                .iter()
                .filter(|w| w.id != 0 && w.id != id)
                .all(|w| window(&after.list, w.id).is_some());
    }
    let Some(new) = window(&after.list, id) else {
        return false;
    };
    if matches!(op, Minimize) {
        return new.minimized && !after.visible.contains(&id);
    }
    let on_output = |w: &Window| w.output == after.stamp.output && after.visible.contains(&w.id);
    if !on_output(new) {
        return false;
    }
    let tile = |w: &Window, mode| w.bounds == tile_bounds(after.area, mode);
    match op {
        Left | Right | TopLeft | TopRight | BottomLeft | BottomRight | Full => tile(new, op),
        OtherMonitor => {
            after.stamp.output != before.stamp.output && encloses(after.area, new.bounds)
        }
        Beside(other) => {
            tile(new, Left)
                && window(&after.list, other).is_some_and(|w| on_output(w) && tile(w, Right))
        }
        Front => {
            new.focused
                && after
                    .list
                    .iter()
                    .rev()
                    .find(|w| w.id != 0 && w.output == new.output)
                    .is_some_and(|w| w.id == id)
        }
        Fullscreen(true) => {
            after.fullscreen == id
                && after
                    .list
                    .iter()
                    .any(|w| w.id == 0 && w.output == new.output && w.bounds == new.bounds)
        }
        Fullscreen(false) => after.fullscreen != id,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_requires_all_name_words_and_refuses_duplicates() {
        let fixture = |id: u64, title: &str| Window {
            id,
            output: 8,
            focused: id == 1,
            minimized: false,
            bounds: [0, 0, 400, 400],
            output_name: String::new(),
            app_id: "org.mozilla.firefox".into(),
            title: title.into(),
        };
        let list = [fixture(1, "Local calendar"), fixture(2, "Local mail")];
        for (name, expected) in [
            (
                "the browser",
                Err(Reason::SeveralWindows("the browser".into(), 2)),
            ),
            ("browser mail", Ok(2)),
            (
                "local maps",
                Err(Reason::WindowNotFound("local maps".into())),
            ),
        ] {
            assert_eq!(
                resolve_close(&WindowTarget::Named(name.into()), &list, None),
                expected,
                "{name}"
            );
        }
        assert_eq!(resolve_close(&WindowTarget::Focused, &list, Some(2)), Ok(1));
        assert_eq!(
            resolve_close(&WindowTarget::Referenced, &list, Some(2)),
            Ok(2)
        );
    }

    #[test]
    fn odd_pixels_go_to_the_right_and_bottom() {
        let area = [-811, 28, 811, 573];
        for (op, expected) in [
            (WindowOp::Left, [-811, 28, 405, 573]),
            (WindowOp::Right, [-406, 28, 406, 573]),
            (WindowOp::BottomRight, [-406, 314, 406, 287]),
            (WindowOp::TopLeft, [-811, 28, 405, 286]),
            (WindowOp::Full, area),
        ] {
            assert_eq!(tile_bounds(area, op), expected, "{expected:?}");
        }
    }
}
