//! Bind a reviewed window request to a window, never a control or launcher.
use super::queue::Bound;
use super::*;
use WindowAction::*;
use WindowTarget::*;

use super::adapter::{self, Plan, WindowAction, WindowTarget};

fn target(words: &str) -> WindowTarget {
    match normal(words).as_str() {
        "this" | "this window" | "it" | "window" | "current window" | "focused window" => Focused,
        "that" | "that one" | "that window" => Referenced,
        _ => Named(words.to_owned()),
    }
}

/// The request names its window only as "that one".
pub(super) fn refers_back(step: &Bound) -> bool {
    target(&step.target) == Referenced || target(&step.destination) == Referenced
}

fn action(step: &Bound) -> Option<WindowAction> {
    let w = match step.binding {
        Some(snapshot::Binding::Window(id)) => Id(id),
        Some(snapshot::Binding::Pair(left, right)) => return Some(Pair(Id(left), Id(right))),
        _ => target(&step.target),
    };
    if step.op == super::super::skills::Operation::Pair {
        return Some(Pair(w, target(&step.destination)));
    }
    Some(match normal(&step.destination).as_str() {
        "left" | "left half" => Place(w, Placement::Left),
        "right" | "right half" => Place(w, Placement::Right),
        "top left quarter" => Place(w, Placement::TopLeft),
        "top right quarter" => Place(w, Placement::TopRight),
        "bottom left quarter" => Place(w, Placement::BottomLeft),
        "bottom right quarter" => Place(w, Placement::BottomRight),
        "whole screen" => Place(w, Placement::Full),
        "background" => Place(w, Placement::Minimize),
        "front" | "forward" => Place(w, Placement::Front),
        "other monitor" | "other screen" => Place(w, Placement::OtherMonitor),
        "fullscreen" => Fullscreen(w, true),
        "exit fullscreen" => Fullscreen(w, false),
        "close" => Close(w),
        "pair visible" => PairVisible,
        _ => return None,
    })
}

pub(super) async fn manage(controls: &mut dyn Controls, step: &Bound, mut trace: Trace) -> Trace {
    trace.kind = "window";
    let Some(action) = action(step) else {
        trace.outcome = Some(Outcome::Refused);

        return trace;
    };
    execute(controls, action, trace).await
}

async fn execute(controls: &mut dyn Controls, action: WindowAction, mut trace: Trace) -> Trace {
    let line = match &action {
        Place(_, p) => format!("Moved it to {}.", p.spoken()),
        Pair(..) | PairVisible => "Placed the windows side by side.".into(),
        Fullscreen(_, true) => "Made it full screen.".into(),
        Fullscreen(_, false) => "Left full screen.".into(),
        Close(_) => "Closed the window.".into(),
    };
    let can_already_hold = !matches!(action, Close(_));
    let Some(request) = adapter::request(Plan::ManageWindow(action)) else {
        trace.outcome = Some(Outcome::Refused);
        trace.said = "I can't make that window change here. I left the windows alone.".into();
        return trace;
    };
    let Ok(done) = act(controls, request).await else {
        return journal::blocked(trace);
    };
    trace.record(&done);
    // A model check can verify an existing placement without sending
    // anything. It has a permit and verification, but no input receipt.
    // A close and any actual input still require the full ordered proof.
    let times = done.times;
    let already = can_already_hold
        && times.permit_ns != 0
        && times.verified_ns >= times.permit_ns
        && times.evidence_ns == 0
        && times.input_ns == 0
        && times.fresh_ns == 0;
    trace.said = match done.outcome {
        Outcome::Verified if already || super::proof::ordered(&times) => line,
        Outcome::Unverified if matches!(done.reason, Some(seat::Reason::TooWide(_))) => {
            done.reason.as_ref().map(|r| r.spoken()).unwrap_or_default()
        }
        Outcome::Unverified | Outcome::Verified | Outcome::Uncertain => {
            trace.outcome = Some(Outcome::Unverified);
            "I couldn't confirm the window change. I didn't repeat it.".into()
        }
        _ => done
            .reason
            .map(|r| r.spoken())
            .unwrap_or_else(|| "I couldn't make that window change. I left it alone.".into()),
    };
    trace
}

#[cfg(test)]
mod tests {
    use super::super::super::skills;
    use super::*;
    #[tokio::test(start_paused = true)]
    async fn already_in_place_needs_no_fictitious_input_stamp() {
        use super::super::tests::Seat;
        for (action, input, want) in [
            (Place(Id(42), Placement::Front), 0, Outcome::Verified),
            (Place(Id(42), Placement::Front), 2, Outcome::Unverified),
            (Close(Id(42)), 0, Outcome::Unverified),
        ] {
            let mut seat = Seat::default();
            let mut done = Done::refused(Outcome::Verified);
            done.times.permit_ns = 1;
            done.times.input_ns = input;
            done.times.verified_ns = 3;
            seat.script.push_back(Some(SeatReply::Done(done)));
            let trace = execute(&mut seat, action.clone(), Trace::default()).await;
            assert_eq!(trace.outcome, Some(want), "{action:?} input={input}");
        }
    }

    #[test]
    fn window_scope_survives_speech_binding() {
        for (words, want) in [
            (
                "Tile this to the left half",
                Place(Focused, Placement::Left),
            ),
            (
                "Snap the browser to the left half",
                Place(Named("browser".into()), Placement::Left),
            ),
            (
                "Put the browser on the right",
                Place(Named("browser".into()), Placement::Right),
            ),
            (
                "Move this over to my other monitor",
                Place(Focused, Placement::OtherMonitor),
            ),
            (
                "Send the browser over to the other screen",
                Place(Named("browser".into()), Placement::OtherMonitor),
            ),
            (
                "Bring the terminal forward",
                Place(Named("terminal".into()), Placement::Front),
            ),
            (
                "Pull up the browser",
                Place(Named("browser".into()), Placement::Front),
            ),
            ("Put these two side by side", PairVisible),
            (
                "Put the browser and the terminal side by side",
                Pair(Named("browser".into()), Named("terminal".into())),
            ),
            ("Make this full screen", Fullscreen(Focused, true)),
            ("Close that one", Close(Referenced)),
            ("Close the terminal window", Close(Named("terminal".into()))),
        ] {
            let candidates = skills::offers(words);
            assert_eq!(candidates.len(), 1, "{words}");
            let c = &candidates[0];
            let step = Bound::bind(c, &c.skill.steps[0]);
            assert_eq!(action(&step), Some(want), "{words}");
            assert!(
                !matches!(fast(words), Some(Task::Launch(_) | Task::Click(_))),
                "{words}"
            );
        }
    }
}
