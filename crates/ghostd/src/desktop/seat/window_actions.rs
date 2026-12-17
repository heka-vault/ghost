use super::*;

use crate::desktop::world::{Desktop, Win};
use seat::{WindowAction, WindowTarget};

/// All facts refer to an inspected export of the same output.
pub(super) struct WindowScene {
    pub(super) frame: Arc<Frame>,
    pub(super) stamp: Stamp,
    pub(super) list: Vec<Window>,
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
        let end = Instant::now() + self.frame_wait(node, limit);
        let mut asked = None;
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
            if asked.is_none_or(|at: Instant| at.elapsed() >= self.retry_sample_after(node)) {
                self.sample_on(Some(node));
                asked = Some(Instant::now());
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
            if let (Ok(list), Ok(receipt)) = (client.windows_at(stamp), client.inspect_stamp(stamp))
            {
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
                    visible,
                });
            }
        }
        None
    }

    /// The model now: one WORLD read (about a tenth of a millisecond), so
    /// the target is resolved on the compositor's current state, never on
    /// pixels and never on a Look.
    pub(super) fn model_now(&self) -> Option<Arc<Desktop>> {
        self.live
            .refresh(&self.client)
            .or_else(|| self.live.current())
    }

    /// Resolve the window on the live model, submit the operation on the
    /// newest committed export of its output (a window operation binds by
    /// identity: no repaint elsewhere refuses it, only a changed scene),
    /// and verify the effect in the compositor's own window state.
    pub(super) async fn window_action(&mut self, action: WindowAction, _crops: bool) -> Done {
        let began = now_ns();
        let Some(before) = self.model_now() else {
            return Done::refused(Outcome::Unavailable);
        };
        let (id, op) = match model_request(&action, &before) {
            Ok(target) => target,
            Err(reason) => return Done::because(Outcome::Refused, reason),
        };
        self.window_op(&before, id, op, began).await
    }

    /// One operation on one window of the model, verified in the model.
    pub(super) async fn window_op(
        &mut self,
        before: &Desktop,
        id: u64,
        op: WindowOp,
        began: u64,
    ) -> Done {
        let Some(win) = before.window(id) else {
            return Done::because(Outcome::Refused, Reason::WindowGone);
        };
        // A minimized window has no output: act on the focused one's.
        let source = win
            .output
            .or_else(|| before.outputs.iter().find(|o| o.focused).map(|o| o.id))
            .or_else(|| before.outputs.first().map(|o| o.id));
        let Some(source) = source.and_then(|o| u32::try_from(o).ok()) else {
            return Done::refused(Outcome::Unavailable);
        };
        let destination = match op {
            WindowOp::OtherMonitor => {
                let mut others = before.outputs.iter().filter(|o| o.id != u64::from(source));
                match (others.next(), others.next()) {
                    (Some(one), None) => one.id,
                    _ => return Done::because(Outcome::Refused, Reason::NoOtherMonitor),
                }
            }
            _ => u64::from(source),
        };
        let mut times = Times {
            permit_ns: began,
            ..Times::default()
        };
        // Already so (the window asked for is in front and focused):
        // nothing to send, and nothing would change to wait for.
        if !matches!(op, WindowOp::Close) && model_effect(op, id, destination, before, before) {
            let keep = !matches!(op, WindowOp::Minimize);
            self.window_reference = keep.then_some((before.generation, id));
            self.live.refer(keep.then_some(id));
            times.verified_ns = now_ns();
            return Done {
                times,
                ..Done::refused(Outcome::Verified)
            };
        }
        let generation = before.generation;
        // On the model's own epoch: no export, no frame wait. A scene that
        // changed since the read refuses it (nothing sent); then read the
        // model again and send once more if the window is still the same.
        let mut sent = lock(&self.client).window_on(before.epoch, generation, id, op);
        if sent == Err(Failure::Changed)
            && let Some(now) = self.model_now()
            && now.generation == generation
            && now.window(id).is_some()
        {
            sent = lock(&self.client).window_on(now.epoch, generation, id, op);
        }
        match sent {
            Ok(()) => {
                times.evidence_ns = before.taken_ns;
                times.input_ns = now_ns();
            }
            Err(Failure::Uncertain) => return uncertain(times),
            Err(_) => return Done::refused(Outcome::Changed),
        }
        debug(format_args!(
            "window: {} us from request to input",
            (times.input_ns - began) / 1000
        ));
        let end = Instant::now() + self.patient(EFFECT);
        let mut reached = None;
        loop {
            // Only a read of the compositor after the input proves it.
            if let Some(after) = self.live.current()
                && after.serial > before.serial
                && after.taken_ns > times.input_ns
            {
                times.fresh_ns = after.taken_ns;
                if after.generation != generation {
                    return uncertain(times);
                }
                reached = model_too_wide(op, id, &after);
                if model_effect(op, id, destination, before, &after) {
                    break;
                }
            }
            if Instant::now() >= end {
                if let Some(after) = self.live.current()
                    && let Some(w) = after.window(id)
                {
                    debug(format_args!(
                        "window: {op:?} unverified, bounds {:?} on output {:?}",
                        w.bounds, w.output
                    ));
                }
                return Done {
                    times,
                    reason: reached.map(Reason::TooWide),
                    ..Done::refused(Outcome::Unverified)
                };
            }
            sleep(Duration::from_millis(2)).await;
        }
        let keep = !matches!(op, WindowOp::Close | WindowOp::Minimize);
        self.window_reference = keep.then_some((generation, id));
        self.live.refer(keep.then_some(id));
        times.verified_ns = now_ns();
        debug(format_args!(
            "window: {} us from request to verified",
            (times.verified_ns - began) / 1000
        ));
        Done {
            times,
            ..Done::refused(Outcome::Verified)
        }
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
        WindowTarget::Id(id) => window(list, *id).map(|w| w.id).ok_or(Reason::WindowGone),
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

/// The window an action names, on the live model. "This" is keyboard
/// focus, "that one" the window Ghost last acted on (focus when there is
/// none), an id the model's own, and a name the best of the model's
/// candidates: act on the best reading (16 December), a close as any
/// other request; the application still asks about unsaved work itself.
fn model_target(target: &WindowTarget, d: &Desktop) -> Result<u64, Reason> {
    match target {
        WindowTarget::Focused => d.focused.ok_or(Reason::NoFocusedWindow),
        WindowTarget::Referenced => d.referenced.or(d.focused).ok_or(Reason::NoReferencedWindow),
        WindowTarget::Id(id) => d.window(*id).map(|w| w.id).ok_or(Reason::WindowGone),
        WindowTarget::Named(name) => {
            let choice = d.window_candidates(name);
            // Act on the best reading, a close as any other request (the
            // operator, 16 December: "assume we have done our job").
            let floor = 0.7;
            choice
                .best
                .or_else(|| {
                    choice
                        .candidates
                        .first()
                        .filter(|c| c.score >= floor)
                        .map(|c| c.id)
                })
                .ok_or_else(|| Reason::WindowNotFound(name.clone()))
        }
    }
}

fn model_request(action: &WindowAction, d: &Desktop) -> Result<(u64, WindowOp), Reason> {
    let resolve = |t| model_target(t, d);
    Ok(match action {
        WindowAction::Place(target, placement) => (resolve(target)?, placement.op()),
        WindowAction::Fullscreen(target, on) => (resolve(target)?, WindowOp::Fullscreen(*on)),
        WindowAction::Close(target) => (model_target(target, d)?, WindowOp::Close),
        WindowAction::Pair(left, right) => {
            let (left, right) = (resolve(left)?, resolve(right)?);
            if left == right {
                return Err(Reason::NameTwoWindows);
            }
            (left, WindowOp::Beside(right))
        }
        WindowAction::PairVisible => {
            // The two top windows on the focused output, left one first.
            let output = d
                .focused_window()
                .and_then(|w| w.output)
                .or_else(|| d.outputs.iter().find(|o| o.focused).map(|o| o.id));
            let mut shown: Vec<&Win> = d
                .windows
                .iter()
                .filter(|w| !w.minimized && w.output == output && output.is_some())
                .collect();
            shown.sort_by_key(|w| std::cmp::Reverse(w.stack));
            let [a, b, ..] = shown.as_slice() else {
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

/// The width a window kept when it could not shrink to the tile asked
/// for: said, never hidden behind "done".
fn model_too_wide(op: WindowOp, id: u64, after: &Desktop) -> Option<u32> {
    use WindowOp::*;
    if !matches!(
        op,
        Left | Right | TopLeft | TopRight | BottomLeft | BottomRight
    ) {
        return None;
    }
    let w = after.window(id)?;
    let area = after.output(w.output?)?.work_area;
    let want = tile_bounds(area, op);
    let got = w.bounds;
    (got[..2] == want[..2] && got[2] > want[2])
        .then(|| u32::try_from(got[2]).ok())
        .flatten()
}

/// The compositor's own state shows the operation done.
fn model_effect(
    op: WindowOp,
    id: u64,
    destination: u64,
    before: &Desktop,
    after: &Desktop,
) -> bool {
    use WindowOp::*;
    if matches!(op, Close) {
        return after.window(id).is_none()
            && before
                .windows
                .iter()
                .filter(|w| w.id != id)
                .all(|w| after.window(w.id).is_some());
    }
    let Some(new) = after.window(id) else {
        return false;
    };
    if matches!(op, Minimize) {
        return new.minimized;
    }
    let Some(output) = new.output.and_then(|o| after.output(o)) else {
        return false;
    };
    let tile = |w: &Win, mode| w.bounds == tile_bounds(output.work_area, mode);
    // An application that keeps a size of its own (a calculator, a
    // dialog) is placed at the tile's corner no wider than the tile: it is
    // where it was asked to be, even when its minimum height is more than
    // a small output has. One wider than the tile is not: that is said,
    // with the width it kept (`model_too_wide`).
    let cornered = |w: &Win, mode| {
        let want = tile_bounds(output.work_area, mode);
        w.bounds[..2] == want[..2] && w.bounds[2] <= want[2]
    };
    let top = |w: &Win| {
        after
            .windows
            .iter()
            .filter(|o| o.output == w.output && !o.minimized)
            .all(|o| o.stack <= w.stack)
    };
    match op {
        Left | Right | TopLeft | TopRight | BottomLeft | BottomRight | Full => {
            output.id == destination && (tile(new, op) || cornered(new, op))
        }
        OtherMonitor => output.id == destination && encloses(output.work_area, new.bounds),
        Beside(other) => {
            tile(new, Left)
                && after
                    .window(other)
                    .is_some_and(|w| w.output == new.output && tile(w, Right))
        }
        Front => new.focused && top(new),
        // The full-screen layer is the compositor's own statement; an app
        // with a minimum size larger than the output still holds it.
        Fullscreen(true) => output.fullscreen == Some(id),
        Fullscreen(false) => output.fullscreen != Some(id),
        Restore => new.focused,
        _ => false,
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    use crate::desktop::seat::Placement;
    use crate::desktop::world::{Apps, Output};

    fn model(windows: Vec<Win>) -> Desktop {
        let focused = windows.iter().find(|w| w.focused).map(|w| w.id);
        Desktop {
            serial: 1,
            outputs: vec![
                Output {
                    id: 8,
                    bounds: [0, 0, 800, 600],
                    work_area: [0, 28, 800, 572],
                    focused: true,
                    ..Output::default()
                },
                Output {
                    id: 9,
                    bounds: [800, 0, 800, 600],
                    work_area: [800, 0, 800, 600],
                    ..Output::default()
                },
            ],
            focused,
            windows,
            apps: Arc::new(Apps::default()),
            ..Desktop::default()
        }
    }

    fn win(id: u64, app_id: &str, title: &str, stack: u32) -> Win {
        Win {
            id,
            app_id: app_id.into(),
            title: title.into(),
            output: Some(8),
            bounds: [10 * id as i32, 40, 300, 300],
            focused: id == 1,
            stack,
            ..Win::default()
        }
    }

    #[test]
    fn a_window_request_resolves_on_the_model() {
        use WindowTarget::*;
        let mut d = model(vec![
            win(1, "firefox", "Local calendar", 0),
            win(2, "firefox", "Local mail", 1),
            win(3, "foot", "foot", 2),
        ]);
        d.referenced = Some(3);
        for (case, action, expected) in [
            (
                "this",
                WindowAction::Place(Focused, Placement::Left),
                Ok((1, WindowOp::Left)),
            ),
            (
                "that one",
                WindowAction::Close(Referenced),
                Ok((3, WindowOp::Close)),
            ),
            (
                "by id",
                WindowAction::Fullscreen(Id(2), true),
                Ok((2, WindowOp::Fullscreen(true))),
            ),
            (
                "gone id",
                WindowAction::Close(Id(77)),
                Err(Reason::WindowGone),
            ),
            (
                "the terminal",
                WindowAction::Place(Named("the terminal".into()), Placement::Front),
                Ok((3, WindowOp::Front)),
            ),
            (
                "the mail",
                WindowAction::Close(Named("the mail".into())),
                Ok((2, WindowOp::Close)),
            ),
            // Act on the best reading: two browsers, the focused one.
            (
                "the browser",
                WindowAction::Place(Named("the browser".into()), Placement::Right),
                Ok((1, WindowOp::Right)),
            ),
            (
                "absent",
                WindowAction::Close(Named("the spreadsheet".into())),
                Err(Reason::WindowNotFound("the spreadsheet".into())),
            ),
            (
                "pair",
                WindowAction::Pair(Named("mail".into()), Named("terminal".into())),
                Ok((2, WindowOp::Beside(3))),
            ),
            (
                "pair self",
                WindowAction::Pair(Focused, Named("calendar".into())),
                Err(Reason::NameTwoWindows),
            ),
            (
                "pair visible",
                WindowAction::PairVisible,
                Ok((2, WindowOp::Beside(3))),
            ),
        ] {
            assert_eq!(model_request(&action, &d), expected, "{case}");
        }
    }

    #[test]
    fn effects_are_judged_on_the_compositors_own_state() {
        let before = model(vec![win(1, "foot", "a", 0), win(2, "firefox", "b", 1)]);
        let moved = |f: &dyn Fn(&mut Desktop)| {
            let mut d = before.clone();
            d.serial += 1;
            f(&mut d);
            d
        };
        let left = tile_bounds([0, 28, 800, 572], WindowOp::Left);
        let right = tile_bounds([0, 28, 800, 572], WindowOp::Right);
        for (case, op, after, expected) in [
            (
                "left",
                WindowOp::Left,
                moved(&|d| d.windows[0].bounds = left),
                true,
            ),
            ("left not yet", WindowOp::Left, moved(&|_| {}), false),
            (
                "left, keeping its own smaller size",
                WindowOp::Left,
                moved(&|d| d.windows[0].bounds = [0, 28, 360, 500]),
                true,
            ),
            (
                "left, taller than the output allows",
                WindowOp::Left,
                moved(&|d| d.windows[0].bounds = [0, 28, 400, 616]),
                true,
            ),
            (
                "left, but wider than the half",
                WindowOp::Left,
                moved(&|d| d.windows[0].bounds = [0, 28, 520, 572]),
                false,
            ),
            (
                "right, wrong corner",
                WindowOp::Right,
                moved(&|d| d.windows[0].bounds = [0, 28, 360, 500]),
                false,
            ),
            (
                "other monitor",
                WindowOp::OtherMonitor,
                moved(&|d| {
                    d.windows[0].output = Some(9);
                    d.windows[0].bounds = [900, 40, 300, 300];
                }),
                true,
            ),
            (
                "front",
                WindowOp::Front,
                moved(&|d| {
                    d.windows[0].stack = 2;
                    d.windows[0].focused = true;
                }),
                true,
            ),
            (
                "front unfocused",
                WindowOp::Front,
                moved(&|d| {
                    d.windows[0].stack = 2;
                    d.windows[0].focused = false;
                }),
                false,
            ),
            (
                "fullscreen",
                WindowOp::Fullscreen(true),
                moved(&|d| {
                    d.outputs[0].fullscreen = Some(1);
                    d.windows[0].bounds = [0, 0, 800, 600];
                }),
                true,
            ),
            (
                "close",
                WindowOp::Close,
                moved(&|d| {
                    d.windows.remove(0);
                }),
                true,
            ),
            (
                "close took another",
                WindowOp::Close,
                moved(&|d| {
                    d.windows.clear();
                }),
                false,
            ),
            (
                "minimize",
                WindowOp::Minimize,
                moved(&|d| {
                    d.windows[0].minimized = true;
                    d.windows[0].output = None;
                }),
                true,
            ),
            (
                "pair",
                WindowOp::Beside(2),
                moved(&|d| {
                    d.windows[0].bounds = left;
                    d.windows[1].bounds = right;
                }),
                true,
            ),
        ] {
            let destination = if matches!(op, WindowOp::OtherMonitor) {
                9
            } else {
                8
            };
            assert_eq!(
                model_effect(op, 1, destination, &before, &after),
                expected,
                "{case}"
            );
        }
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
