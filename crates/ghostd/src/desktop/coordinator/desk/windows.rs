//! Bind a reviewed window request to a window, never a control or launcher.
use super::queue::Bound;
use super::*;
use WindowAction::*;
use WindowTarget::*;

use super::adapter::{self, Plan, WindowAction, WindowTarget};

fn target(words: &str) -> WindowTarget {
    match normal(words).as_str() {
        "this" | "this window" | "it" => Focused,
        "that" | "that one" | "that window" => Referenced,
        _ => Named(words.to_owned()),
    }
}

/// The request names its window only as "that one".
pub(super) fn refers_back(step: &Bound) -> bool {
    target(&step.target) == Referenced || target(&step.destination) == Referenced
}

fn action(step: &Bound) -> Option<WindowAction> {
    let w = target(&step.target);
    if step.op == super::super::skills::Operation::Pair {
        return Some(Pair(w, target(&step.destination)));
    }
    Some(match normal(&step.destination).as_str() {
        "left" | "left half" => Place(w, Placement::Left),
        "right" | "right half" => Place(w, Placement::Right),
        "front" | "forward" => Place(w, Placement::Front),
        "other monitor" | "other screen" => Place(w, Placement::OtherMonitor),
        "fullscreen" => Fullscreen(w, true),
        "exit fullscreen" => Fullscreen(w, false),
        "close" => Close(w),
        "pair visible" => PairVisible,
        _ => return None,
    })
}

/// The single close that can be confirmed, scoped to the window with
/// visible unsaved work. A new request or a changed surface cancels it.
pub(super) struct Closing {
    target: WindowTarget,
    surface: u64,
    generation: u64,
    until: Instant,
}

impl Closing {
    pub(super) fn accepts(&self, words: &str) -> bool {
        use ghost_core::confirmation::{Verdict, classify_confirmation};
        Instant::now() < self.until && matches!(classify_confirmation(words), Verdict::Affirmative)
    }

    pub(super) async fn confirm(self, controls: &mut dyn Controls, heard: &Utterance) -> Trace {
        let mut trace = Trace {
            kind: "window",
            endpoint_ns: mono(heard.endpoint),
            final_ns: mono(heard.recognized),
            ..Default::default()
        };
        let current = adapter::inspect(controls, self.target.clone()).await;
        if !current.is_some_and(|v| {
            (v.viewport.surface, v.viewport.generation) == (self.surface, self.generation)
        }) {
            trace.outcome = Some(Outcome::Changed);
            trace.said = "The window changed. I didn't close it.".into();
            return trace;
        }
        execute(controls, Close(self.target), trace).await
    }
}

pub(super) async fn manage(
    desk: &mut Desk,
    controls: &mut dyn Controls,
    step: &Bound,
    mut trace: Trace,
) -> Trace {
    trace.kind = "window";
    let Some(action) = action(step) else {
        trace.outcome = Some(Outcome::Refused);
        trace.said = "I didn't change the windows. Where should I put it?".into();
        return trace;
    };
    if let Close(target) = &action
        && let Some(view) = adapter::inspect(controls, target.clone()).await
        && view.labels.iter().any(|l| {
            normal(&l.text.0)
                .split_whitespace()
                .any(|word| word == "unsaved")
        })
    {
        desk.closing = Some(Closing {
            target: target.clone(),
            surface: view.viewport.surface,
            generation: view.viewport.generation,
            until: Instant::now() + HOLD,
        });
        trace.outcome = Some(Outcome::Refused);
        trace.said = "Close with unsaved changes? Say yes.".into();
        return trace;
    }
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
    let Some(request) = adapter::request(Plan::ManageWindow(action)) else {
        trace.outcome = Some(Outcome::Refused);
        trace.said = "I can't make that window change here. I left the windows alone.".into();
        return trace;
    };
    let Ok(done) = act(controls, request).await else {
        return journal::blocked(trace);
    };
    trace.record(&done);
    trace.said = match done.outcome {
        Outcome::Verified if super::proof::ordered(&done.times) => line,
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
