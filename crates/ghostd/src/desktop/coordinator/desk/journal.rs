//! Reserve a durable, non-replayable decision before crossing the worker
//! boundary. A lost reply, cancellation or crash can prevent the result
//! from being appended, but cannot erase the decision.
use super::*;
use ghost_core::desktop_memory::{Family, NewEntry, Outcome as Status, Route, Target};

pub(super) const UNAVAILABLE: &str = "I can't keep my record of actions right now, so I won't act.";

pub(super) fn blocked(mut trace: Trace) -> Trace {
    trace.outcome = Some(Outcome::Refused);
    trace.said = UNAVAILABLE.into();
    trace
}

/// Only control names can enter the journal. Never copy a field's text,
/// an annotation, a search term or the request's Debug representation.
fn reserve(controls: &mut dyn Controls, request: &Request, button: Option<&str>) -> Option<()> {
    let (family, route, verb) = match request {
        Request::Click { .. } | Request::ClickIf { .. } => {
            let verb = if is_submission(button?) {
                "try send"
            } else {
                "try click"
            };
            (Family::Activate, Route::Pointer, verb)
        }
        Request::Type(..) => (Family::EditInsert, Route::EditableText, "try type"),
        Request::Window(_) | Request::ManageWindow(_) => {
            (Family::Window, Route::Shell, "try place")
        }
        Request::Launch(_) | Request::Open(_) => (Family::OpenApp, Route::Shell, "try open"),
        Request::Keys { .. } => (Family::EditChange, Route::Keys, "try keys"),
        Request::Find(_) => (Family::Read, Route::Pointer, "try find"),
        Request::Drag(_) => (Family::Activate, Route::Pointer, "try drag"),
        Request::Scroll(_) => (Family::Read, Route::Pointer, "try scroll"),
        Request::Annotate(_) => (Family::Note, Route::Shell, "try annotate"),
        // Observations and the non-interactive preview never take a permit.
        Request::Look
        | Request::LookFocused
        | Request::LookWindow(_)
        | Request::ActionView(_)
        | Request::Bubble(_)
        | Request::Desktop => {
            return None;
        }
        // Showing the application list sends no input to any window.
        Request::Apps(_) => (Family::OpenApp, Route::Shell, "show applications"),
    };
    append(controls, family, route, verb, button)
}

/// An oversized request made no attempt. Its contents may be private.
pub(super) fn too_long(controls: &mut dyn Controls) -> Option<()> {
    let memory = controls.memory()?;
    let mut entry = NewEntry::new(
        memory.session(),
        chrono::Utc::now(),
        Family::Skill,
        Status::Blocked,
    );
    entry.verb = "request too long".into();
    memory.store()?.record_desktop_action(&entry).ok()?;
    Some(())
}

fn append(
    controls: &mut dyn Controls,
    family: Family,
    route: Route,
    verb: &str,
    button: Option<&str>,
) -> Option<()> {
    let memory = controls.memory()?;
    let store = memory.store()?;
    let mut entry = NewEntry::new(
        memory.session(),
        chrono::Utc::now(),
        family,
        Status::Uncertain,
    );
    entry.verb = verb.into();
    entry.route = Some(route);
    entry.target = button.and_then(|name| Target::new("button", name));
    store.record_desktop_action(&entry).ok()?;
    Some(())
}

/// Spoken memory replays and “back to it” use the navigation controls
/// directly. They cannot carry the current composer's one-shot receipt.
pub(in crate::desktop::coordinator) fn recall(
    controls: &mut dyn Controls,
    click: Option<(&str, &str)>,
) -> Result<(), &'static str> {
    if !controls.seat_mode() {
        return Ok(());
    }
    match click {
        Some((name, verb)) if is_submission(name) || is_submission(verb) => {
            return Err("I can't send a message from a remembered action.");
        }
        Some((name, _)) => append(
            controls,
            Family::Activate,
            Route::Pointer,
            "try click",
            Some(name),
        ),
        None => append(controls, Family::Window, Route::Shell, "try focus", None),
    }
    .ok_or(UNAVAILABLE)
}

pub(super) async fn dispatch(
    controls: &mut dyn Controls,
    request: Request,
    button: Option<&str>,
) -> Result<Done, &'static str> {
    if let Request::Click { .. } = &request
        && button.is_some_and(is_submission)
    {
        return Err("I don't have a verified draft to send.");
    }
    reserve(controls, &request, button).ok_or(UNAVAILABLE)?;
    Ok(match controls.seat(request).await {
        Some(SeatReply::Done(done)) => done,
        _ => Done::refused(Outcome::Unavailable),
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::Seat;
    use super::*;
    use crate::desktop::memory::Memory;

    #[tokio::test(start_paused = true)]
    async fn the_dispatch_boundary_rejects_an_unguarded_send() {
        let mut seat = Seat::default();
        let result = dispatch(
            &mut seat,
            Request::Click { view: 1, number: 2 },
            Some("Send"),
        )
        .await;
        assert!(result.is_err());
        assert!(seat.presses.lock().unwrap().is_empty());
    }

    #[test]
    fn a_remembered_click_cannot_submit_or_skip_the_journal() {
        let mut seat = Seat::default();
        for button in [("Send", "click"), ("Submit", "press"), ("Reply", "send")] {
            assert!(recall(&mut seat, Some(button)).is_err(), "{button:?}");
        }
        let db = seat.memory().unwrap().store().unwrap();
        assert!(db.desktop_journal(10).unwrap().is_empty());
        for input in [None, Some(("Review", "click"))] {
            assert_eq!(recall(&mut seat, input), Ok(()), "{input:?}");
        }
        assert_eq!(db.desktop_journal(10).unwrap().len(), 2);
        *seat.memory().unwrap() = Memory::new(None);
        for input in [None, Some(("Review", "click"))] {
            assert_eq!(recall(&mut seat, input), Err(UNAVAILABLE), "{input:?}");
        }
    }

    #[test]
    fn every_input_reserves_a_row_without_user_content() {
        let mut seat = Seat::default();
        let viewport = seat::Viewport {
            output: 1,
            surface: 2,
            generation: 3,
            epoch: 4,
            frame_ns: 5,
            rect: [0, 0, 50, 50],
        };
        let text = || seat::TypedText("secret-canary".into());
        for (request, verb) in [
            (Request::Type(text(), None), "try type"),
            (Request::Click { view: 1, number: 2 }, "try click"),
            (Request::Window(Placement::Left), "try place"),
            (
                Request::ManageWindow(seat::WindowAction::PairVisible),
                "try place",
            ),
            (Request::Launch("secret-canary".into()), "try open"),
            (Request::Find("secret-canary".into()), "try find"),
            (
                Request::Drag(seat::DragAction {
                    view: viewport,
                    path: vec![],
                    hold_ms: 10,
                    label: "secret-canary".into(),
                    effect: seat::DragEffect::Inside(viewport.rect),
                }),
                "try drag",
            ),
            (
                Request::Scroll(seat::ScrollPage {
                    view: viewport,
                    region: viewport.rect,
                    pointer: [5, 5],
                    direction: seat::ScrollDirection::Down,
                    detents: 1,
                }),
                "try scroll",
            ),
            (
                Request::Annotate(seat::MarkAction::Add(
                    seat::WindowTarget::Focused,
                    vec![seat::Annotation::Note([[1, 1], [2, 2]], text())],
                )),
                "try annotate",
            ),
        ] {
            let button = matches!(request, Request::Click { .. }).then_some("Review");
            let memory = seat.memory().unwrap();
            let db = memory.store().unwrap();
            let before = db.desktop_journal(32).unwrap().len();
            assert_eq!(reserve(&mut seat, &request, button), Some(()), "{verb}");
            let rows = db.desktop_journal(32).unwrap();
            assert_eq!(rows.len(), before + 1, "{verb}");
            assert_eq!(rows[0].verb, verb);
            assert!(!format!("{rows:?}").contains("canary"), "{verb}");
            let memory = seat.memory().unwrap();
            let prior = std::mem::replace(memory, Memory::new(None));
            assert_eq!(reserve(&mut seat, &request, button), None, "{verb}");
            *seat.memory().unwrap() = prior;
        }
    }
}
