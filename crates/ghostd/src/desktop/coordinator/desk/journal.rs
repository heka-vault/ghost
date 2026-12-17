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
        Request::Compose(_) => (Family::EditInsert, Route::EditableText, "try compose"),
        Request::Window(_) | Request::ManageWindow(_) => {
            (Family::Window, Route::Shell, "try place")
        }
        Request::Launch(_) | Request::Open(_) => (Family::OpenApp, Route::Shell, "try open"),
        Request::Keys { .. } => (Family::EditChange, Route::Keys, "try keys"),
        Request::FocusField { .. } => (Family::Activate, Route::Pointer, "try focus field"),
        Request::Find(_) | Request::FindNext(_) => (Family::Read, Route::Pointer, "try find"),
        Request::Drag(_) => (Family::Activate, Route::Pointer, "try drag"),
        Request::Scroll(_) => (Family::Read, Route::Pointer, "try scroll"),
        Request::Annotate(_) => (Family::Note, Route::Shell, "try annotate"),
        // Observations and the non-interactive preview never take a permit.
        Request::Look
        | Request::LookFocused
        | Request::LookWindow(_)
        | Request::ActionView(_)
        | Request::Bubble(_)
        | Request::FieldHolds(_)
        | Request::Answer(_)
        | Request::TraceMoment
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

pub(super) async fn transfer(
    controls: &mut dyn Controls,
    ticket: review::Transfer,
) -> Result<Done, &'static str> {
    append(
        controls,
        Family::Activate,
        Route::Pointer,
        "try transfer",
        None,
    )
    .ok_or(UNAVAILABLE)?;
    match controls.seat(ticket.request()).await {
        Some(SeatReply::Done(done)) => Ok(done),
        _ => Err("The transfer wasn't confirmed. I didn't repeat it."),
    }
}

// A field press precedes the requested action. Publishing its trace
// immediately would make a slow insert look like a finished request.
// The scope belongs to one coordinator future, including on cancellation.
struct FocusTraces {
    tx: mpsc::UnboundedSender<Trace>,
    endpoint_ns: u64,
    final_ns: u64,
    pending: std::cell::RefCell<Vec<Trace>>,
}

tokio::task_local! {
    static FOCUS: FocusTraces;
}

impl Drop for FocusTraces {
    fn drop(&mut self) {
        for mut trace in self.pending.get_mut().drain(..) {
            trace.feedback_ns = now_ns();
            let _ = self.tx.send(trace);
        }
    }
}

pub(super) async fn with_focus_traces<T>(
    tx: Option<mpsc::UnboundedSender<Trace>>,
    heard: &Utterance,
    work: impl Future<Output = T>,
) -> T {
    let Some(tx) = tx else { return work.await };
    let traces = FocusTraces {
        tx,
        endpoint_ns: mono(heard.endpoint),
        final_ns: mono(heard.recognized),
        pending: Default::default(),
    };
    FOCUS.scope(traces, work).await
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
    let focus = matches!(request, Request::FocusField { .. });
    if focus {
        // If Stop drops the in-flight request, the reserved attempt still
        // appears, with no fabricated evidence of delivery.
        let _ = FOCUS.try_with(|f| {
            f.pending.borrow_mut().push(Trace {
                kind: "focus field",
                endpoint_ns: f.endpoint_ns,
                final_ns: f.final_ns,
                outcome: Some(Outcome::Uncertain),
                ..Default::default()
            })
        });
    }
    let done = match controls.seat(request).await {
        Some(SeatReply::Done(done)) => done,
        _ => Done::refused(Outcome::Unavailable),
    };
    if let Some(first) = done.first_run {
        // The launch reservation remains durable if the receipt cannot
        // be appended. Never replay the open or the dialog key.
        if let Some(memory) = controls.memory()
            && let Some(store) = memory.store()
        {
            let mut entry = NewEntry::new(
                memory.session(),
                chrono::Utc::now(),
                Family::OpenApp,
                if first.page {
                    Status::Done
                } else {
                    Status::Blocked
                },
            );
            entry.verb = format!("first run enter {} page {}", first.enter, first.page);
            entry.target = Target::new(&format!("window {}", first.window), "");
            if first.enter {
                entry.route = Some(Route::Keys);
            }
            if first.page {
                entry.verified = ghost_core::desktop_memory::Verified::Effect;
            }
            let _ = store.record_desktop_action(&entry);
        }
    }
    if focus {
        let _ = FOCUS.try_with(|f| {
            if let Some(t) = f.pending.borrow_mut().last_mut() {
                t.record(&done);
            }
        });
    }
    Ok(done)
}

pub(super) async fn compose(
    controls: &mut dyn Controls,
    step: seat::Compose,
) -> Result<seat::Composed, &'static str> {
    let cancelled = matches!(step, seat::Compose::Cancel);
    let request = Request::Compose(step);
    reserve(controls, &request, None).ok_or(UNAVAILABLE)?;
    match controls.seat(request).await {
        Some(SeatReply::Composed(report)) => {
            if report.ended || report.moved || report.unconfirmed {
                let outcome = if report.unconfirmed {
                    Status::Uncertain
                } else if report.moved {
                    Status::Moved
                } else if cancelled {
                    Status::Cancelled
                } else if report.typed.is_some() {
                    Status::Done
                } else if report.token == 0 {
                    Status::Blocked
                } else {
                    Status::Unchanged
                };
                // The reservation survives even if the result cannot be
                // stored. A lost result must never cause a second insert.
                if let Some(memory) = controls.memory()
                    && let Some(store) = memory.store()
                {
                    let mut entry = NewEntry::new(
                        memory.session(),
                        chrono::Utc::now(),
                        Family::EditInsert,
                        outcome,
                    );
                    entry.verb =
                        format!("compose {} held {}", report.committed, report.provisional);
                    entry.route = Some(Route::EditableText);
                    if report.typed.is_some() {
                        entry.verified = ghost_core::desktop_memory::Verified::Receipt;
                    }
                    let _ = store.record_desktop_action(&entry);
                }
            }
            if report.unconfirmed {
                return Err(passage::UNCONFIRMED);
            }
            Ok(report)
        }
        _ => Err("I lost contact with the text box. I stopped writing."),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Seat;
    use super::*;
    use crate::desktop::memory::Memory;

    #[tokio::test(start_paused = true)]
    async fn first_run_is_recorded_separately_and_a_blocking_window_gets_a_note() {
        for (enter, page) in [(true, true), (true, false), (false, false)] {
            let mut seat = Seat::default();
            let mut done = if page {
                Done::refused(Outcome::Verified)
            } else {
                Done::because(Outcome::Unverified, seat::Reason::NoPage)
            };
            done.first_run = Some(seat::FirstRun {
                window: 72,
                enter,
                page,
            });
            seat.script.push_back(Some(SeatReply::Done(done)));
            let trace = snapshot::Launch::Open(world::Open {
                target: world::OpenTarget::Search("secret-canary".into()),
                new_window: false,
            })
            .dispatch(&mut seat, Trace::default())
            .await;
            assert_eq!(trace.completed(), page);
            let reply = Reply::result(&trace.said, std::slice::from_ref(&trace));
            if !page {
                assert!(matches!(reply.kind, Kind::Note));
                assert_eq!(reply.line, seat::Reason::NoPage.spoken());
            }
            assert_eq!(seat.inputs, 1);
            let rows = seat
                .memory()
                .unwrap()
                .store()
                .unwrap()
                .desktop_journal(3)
                .unwrap();
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[1].verb, "try open");
            assert_eq!(rows[0].target.as_ref().unwrap().role, "window 72");
            assert_eq!(rows[0].verb, format!("first run enter {enter} page {page}"));
            assert_eq!(rows[0].outcome == Status::Done, page);
            assert!(!format!("{rows:?}").contains("secret-canary"));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn focus_is_buffered_until_work_finishes_or_stop_drops_it() {
        for cancelled in [false, true] {
            let (tx, mut rx) = mpsc::unbounded_channel();
            let mut seat = Seat::default();
            seat.script.push_back(Some(SeatReply::Done(Done {
                field_source: Some(crate::desktop::vision::field::FieldSource::Both),
                proof: Some(crate::desktop::evidence::model::ModelProof::FieldFocused),
                ..Done::refused(Outcome::Verified)
            })));
            let heard = super::super::tests::heard("Type a line.");
            let work = with_focus_traces(Some(tx), &heard, async {
                dispatch(
                    &mut seat,
                    Request::FocusField {
                        window: seat::WindowTarget::Focused,
                        near: None,
                        exclude: Vec::new(),
                    },
                    None,
                )
                .await
                .unwrap();
                assert!(rx.try_recv().is_err());
                if cancelled {
                    std::future::pending::<()>().await;
                }
            });
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(1), work)
                    .await
                    .is_err(),
                cancelled
            );
            let receipt = rx.try_recv().unwrap();
            assert!(receipt.proof.is_some() && receipt.field_source.is_some());
            assert_eq!(receipt.outcome, Some(Outcome::Verified));
            assert!(rx.try_recv().is_err());
        }
    }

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
            (Request::FindNext("secret-canary".into()), "try find"),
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
