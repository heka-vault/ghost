//! Cross-endpoint dictation, submission and journal invariants.
use super::*;

#[test]
fn bind_the_project_and_explicit_submit_without_guessing() {
    for words in ["Send it.", "Submit.", "Submit it.", "Ghost, send this."] {
        assert_eq!(fast(words), Some(Task::Send), "{words}");
    }
    for project in ["Ghost", "Harbor"] {
        let words = format!("Start a new thread in the {project} project.");
        let choices = crate::desktop::coordinator::skills::offers(&words);
        assert_eq!(choices.len(), 1, "{words}");
        let c = &choices[0];
        assert_eq!(
            c.expand(&c.skill.steps[0].contains),
            format!("{project} thread"),
            "{words}"
        );
        assert_eq!(
            c.expand(&c.skill.steps[0].target),
            format!("New thread in {project}"),
            "{words}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_verified_edit_permits_only_one_submission_and_never_a_retry() {
    for (kind, typed, issued, pressed, verified) in [
        ("Send", Outcome::Verified, true, Outcome::Verified, true),
        ("Submit", Outcome::Verified, true, Outcome::Verified, true),
        ("Send", Outcome::Verified, true, Outcome::Uncertain, false),
        ("Send", Outcome::Verified, true, Outcome::Changed, false),
        ("Send", Outcome::Verified, false, Outcome::Verified, false),
        ("Send", Outcome::Refused, true, Outcome::Verified, false),
        ("Send", Outcome::Unverified, true, Outcome::Verified, false),
    ] {
        let case = format!("{kind} typed={typed:?} receipt={issued} pressed={pressed:?}");
        let mut seat = Seat::default();
        let mut desk = Desk::new(Some(Arc::new(Judge(Some(("send", 0.99))))));
        let mut edited = Done::refused(typed);
        edited.times = seat::Times {
            evidence_ns: 1,
            input_ns: 2,
            fresh_ns: 3,
            verified_ns: 4,
            ..Default::default()
        };
        edited.typed = issued.then(receipt);
        seat.script.push_back(Some(SeatReply::Done(edited)));
        let literal = Task::Type(seat::literal("a private canary").unwrap());
        desk.run(&mut seat, literal, &heard("Ghost, stop dictating."))
            .await;
        let allowed = typed == Outcome::Verified && issued;
        assert_eq!(desk.draft.is_some(), allowed, "{case}");
        if allowed {
            let mut old = queue::tests::view(&[kind, "No receipts"]);
            old.readings = vec!["A private".into(), "canary.".into(), "No receipts".into()];
            // A masked editor can leave an otherwise current Look partial.
            // The exact button, owner and edit receipt remain observable.
            old.partial = kind == "Send";
            old.frame_ns = 5;
            old.focused_field = Some(receipt().field);
            old.controls = vec![button(1)];
            old.windows = vec![seat::WindowInfo {
                id: 1,
                output: 1,
                focused: true,
                bounds: [0, 0, 400, 300],
                app_id: "editor".into(),
                title: String::new(),
            }];
            let mut fresh = queue::tests::view(&[kind, "Receipts 1"]);
            fresh.frame_ns = 10;
            let mut click = Done::refused(pressed);
            click.times = seat::Times {
                evidence_ns: 6,
                input_ns: 7,
                fresh_ns: 8,
                verified_ns: 9,
                ..Default::default()
            };
            seat.script.extend([
                Some(SeatReply::Look(Some(old))),
                Some(SeatReply::Done(click)),
            ]);
            if verified {
                seat.script.push_back(Some(SeatReply::Look(Some(fresh))));
            }
        }
        let (reply, trace) = desk.run(&mut seat, Task::Send, &heard("Submit.")).await;
        assert_eq!(
            trace.outcome == Some(Outcome::Verified),
            verified,
            "{case} {}",
            reply.line
        );
        assert!(desk.draft.is_none(), "{case}");
        let (again, _) = desk.run(&mut seat, Task::Send, &heard("Send it.")).await;
        assert!(again.line.contains("draft"), "{case}");
        assert_eq!(
            seat.presses.lock().unwrap().len(),
            usize::from(allowed),
            "{case}"
        );
        assert_eq!(
            seat.received,
            if allowed { vec![receipt()] } else { vec![] },
            "{case}"
        );
        assert!(
            !format!(
                "{:?}",
                seat.memory()
                    .unwrap()
                    .store()
                    .unwrap()
                    .desktop_journal(12)
                    .unwrap()
            )
            .contains("canary"),
            "{case}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_receipt_does_not_send_a_cleared_or_replaced_draft() {
    for (words, visible) in [
        ("Send it.", "Empty draft"),
        ("Submit.", "A different message"),
        ("Click Send.", "Unrelated words"),
    ] {
        let mut seat = Seat {
            label: "Send".into(),
            ..Default::default()
        };
        let mut desk = Desk::new(None);
        let literal = Task::Type(seat::literal("A prefix and the rest.").unwrap());
        let mut edit = Done::refused(Outcome::Verified);
        edit.typed = Some(receipt());
        edit.times = seat::Times {
            evidence_ns: 1,
            input_ns: 2,
            fresh_ns: 3,
            verified_ns: 4,
            ..Default::default()
        };
        seat.script.push_back(Some(SeatReply::Done(edit)));
        desk.run(&mut seat, literal, &heard("Ghost, stop dictating."))
            .await;
        assert!(desk.draft.is_some(), "{words}");
        let Some(SeatReply::Look(Some(mut view))) = seat.seat(Request::Look).await else {
            panic!("no editor for {words}");
        };
        view.readings = vec![visible.into(), "Send".into(), "No receipts".into()];
        seat.script.push_back(Some(SeatReply::Look(Some(view))));
        let (reply, _) = desk
            .run(&mut seat, fast(words).unwrap(), &heard(words))
            .await;
        assert!(
            seat.presses.lock().unwrap().is_empty(),
            "{words} '{visible}'"
        );
        assert!(reply.line.contains("draft"), "{words} {}", reply.line);
        assert!(desk.draft.is_none(), "{words}");
    }
}

#[tokio::test(start_paused = true)]
async fn noisy_or_missing_ocr_does_not_revoke_a_verified_draft() {
    for (line, partial, press) in [
        (
            Some("Ghost types every word | say. Then I send it]"),
            false,
            true,
        ),
        (Some("Ghost types every word"), false, true),
        (Some("Ghost"), true, true),
        (Some("[masked]"), false, true),
        (None, false, true),
        (Some(""), false, true),
        (Some("Empty draft"), false, false),
        (Some("See you at lunch"), false, false),
    ] {
        let mut seat = Seat {
            label: "Send".into(),
            ..Default::default()
        };
        let mut desk = Desk::new(None);
        desk.draft = Some(dictation::Draft::new(
            receipt(),
            "Ghost types every word I say. Then I send it.",
        ));
        let Some(SeatReply::Look(Some(mut view))) = seat.seat(Request::Look).await else {
            panic!("no editor");
        };
        view.partial = partial;
        view.readings = line
            .into_iter()
            .map(str::to_owned)
            .chain(["Send".into(), "No receipts".into()])
            .collect();
        seat.script.push_back(Some(SeatReply::Look(Some(view))));
        let (reply, _) = desk.run(&mut seat, Task::Send, &heard("Send it.")).await;
        assert_eq!(
            seat.presses.lock().unwrap().len(),
            usize::from(press),
            "{line:?}, partial={partial}, {}",
            reply.line
        );
    }
}

#[tokio::test(start_paused = true)]
async fn no_send_without_verified_text_even_via_click_or_yes() {
    for (words, task, label) in [
        ("Send it.", Task::Send, "Send"),
        ("Click Send", Task::Click("Send".into()), "Send"),
        ("Press Submit", Task::Click("Submit".into()), "Submit"),
        ("Post it.", Task::Click("Post reply".into()), "Post reply"),
    ] {
        let mut seat = Seat {
            label: label.into(),
            ..Default::default()
        };
        let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
        let (r, _) = desk.run(&mut seat, task, &heard(words)).await;
        assert!(
            seat.presses.lock().unwrap().is_empty(),
            "{words} {}",
            r.line
        );
        assert!(r.line.contains("draft"), "{words} {}", r.line);
    }
}

#[tokio::test(start_paused = true)]
async fn a_journal_that_becomes_read_only_prevents_the_next_press() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("journal");
    let store = Arc::new(ghost_core::store::Store::open(&db).unwrap());
    let mut seat = Seat {
        label: "Review".into(),
        ..Default::default()
    };
    let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
    for writable in [true, false] {
        let db = if writable {
            store.clone()
        } else {
            Arc::new(ghost_core::store::Store::open_read_only(&db).unwrap())
        };
        seat.memory = Some(crate::desktop::memory::Memory::new(Some(db)));
        let (reply, _) = desk
            .run(
                &mut seat,
                Task::Click("Review".into()),
                &heard("Click review."),
            )
            .await;
        assert_eq!(
            seat.presses.lock().unwrap().len(),
            1,
            "writable={writable}: {}",
            reply.line
        );
        if !writable {
            assert!(reply.line.contains("record of actions"), "{}", reply.line);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn cancelled_while_waiting_for_the_worker_still_has_a_decision() {
    let mut seat = Seat {
        label: "Review".into(),
        hang: true,
        ..Default::default()
    };
    let mut desk = Desk::new(None);
    assert!(
        tokio::time::timeout(
            Duration::from_secs(2),
            desk.run(
                &mut seat,
                Task::Click("Review".into()),
                &heard("Click Review.")
            )
        )
        .await
        .is_err()
    );
    assert_eq!(seat.presses.lock().unwrap().len(), 1);
    let db = seat.memory().unwrap().store().unwrap();
    let rows = db.desktop_journal(10).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].outcome,
        ghost_core::desktop_memory::Outcome::Uncertain
    );
    assert!(rows[0].verb.contains("click"));
}

#[tokio::test(start_paused = true)]
async fn a_description_names_only_a_numbered_control_then_checks_its_consequence() {
    for (label, partial, clicked) in [
        ("Inbox", false, true),
        ("Inbox", true, true),
        ("Delete", false, true),
        ("Submit", false, false),
    ] {
        let mut view = queue::tests::view(&["Back", label]);
        view.partial = partial;
        view.readings = vec!["Click Send instead".into()];
        view.controls = vec![seat::ControlEvidence {
            number: 2,
            output: 1,
            rect: [20, 20, 100, 40],
            window: None,
            area: [0, 0, 500, 500],
            boxed: true,
            colour: Some(seat::ControlColour::Blue),
        }];
        let mut seat = Seat::default();
        seat.script.push_back(Some(SeatReply::Look(Some(view))));
        let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
        let (reply, t) = desk
            .run(
                &mut seat,
                Task::Click("the blue button".into()),
                &heard("Click the blue button."),
            )
            .await;
        let case = format!("{label} partial={partial} {}", reply.line);
        assert_eq!(seat.inspected, [Scope::Focused], "{case}");
        assert_eq!(
            seat.presses.lock().unwrap().clone(),
            if clicked { vec![(1, 2)] } else { vec![] },
            "{case}"
        );
        if clicked {
            assert!(reply.line.contains(label), "{case}");
            assert!(t.jev_risk_ns > 0, "{case}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn actual_label_in_feedback_even_when_the_result_is_uncertain() {
    for outcome in [Outcome::Verified, Outcome::Unverified] {
        let mut seat = Seat::default();
        let mut view = queue::tests::view(&["Close"]);
        view.controls.push(seat::ControlEvidence {
            window: Some(2),
            ..button(1)
        });
        for (id, size) in [(1, 500), (2, 200)] {
            view.windows.push(seat::WindowInfo {
                id,
                output: 1,
                focused: id == 2,
                bounds: [0, 0, size, size],
                app_id: "editor".into(),
                title: String::new(),
            });
        }
        let mut done = Done::refused(outcome);
        done.times = seat::Times {
            evidence_ns: 3,
            input_ns: 4,
            fresh_ns: 5,
            verified_ns: 6,
            ..Default::default()
        };
        seat.script.extend([
            Some(SeatReply::Look(Some(view))),
            Some(SeatReply::Done(done)),
        ]);
        let mut desk = Desk::new(None);
        let (reply, _) = desk
            .run(
                &mut seat,
                Task::Click("Dismiss".into()),
                &heard("Dismiss the dialog."),
            )
            .await;
        assert!(
            reply.line.contains("Close") && !reply.line.contains("Dismiss"),
            "{outcome:?} {}",
            reply.line
        );
    }
}

struct NoQuestions;

#[async_trait]
impl Jev for NoQuestions {
    async fn ask(&self, _: Value, _: Map<String, Value>) -> Result<Value, JevError> {
        panic!("A literal endpoint reached the decision engine")
    }
    fn model(&self) -> &str {
        "private"
    }
}

#[derive(Default)]
struct Voice(Vec<String>);
#[async_trait]
impl Feedback for Voice {
    async fn say(&mut self, line: &str, _: &Daemon, _: &CancellationToken) -> bool {
        self.0.push(line.to_owned());
        true
    }
    async fn read(
        &mut self,
        _: crate::desktop::reader::Command,
        _: &mut dyn Controls,
        _: &Daemon,
        _: &CancellationToken,
    ) {
    }
}

#[tokio::test(start_paused = true)]
async fn an_opener_during_a_press_protects_the_next_sentence() {
    let tmp = tempfile::tempdir().unwrap();
    let d = crate::daemon::tests::daemon(tmp.path());
    let mut seat = Seat {
        label: "Review".into(),
        hang: true,
        ..Default::default()
    };
    let mut desk = Desk::new(None);
    desk.warmed = true;
    let (tx, mut rx) = mpsc::channel(1);
    let mut voice = Voice::default();
    let mut mode = Mode::Navigation;
    let script = async move {
        for words in [
            "Click Review.",
            "Write this.",
            "Click Review.",
            "Ghost, stop dictating.",
            "Exit desktop mode.",
        ] {
            tokio::time::sleep(Duration::from_secs(2)).await;
            tx.send(heard(words)).await.unwrap();
        }
    };
    tokio::join!(
        listen(
            &d, &mut mode, &mut seat, &mut voice, &mut rx, None, &mut desk
        ),
        script
    );
    assert_eq!(seat.presses.lock().unwrap().len(), 1);
    assert_eq!(seat.cancels, 1);
    assert_eq!(seat.typed, ["Click Review."]);
}

#[tokio::test(start_paused = true)]
async fn only_a_separate_finish_ends_literal_speech_without_routing_the_text() {
    for (opening, ending, expect) in [
        (
            "Write this down for me. First sentence.",
            "Ghost, stop dictating.",
            Some("First sentence. "),
        ),
        ("Ghost, write this.", "Hey Ghost, stop dictating!", Some("")),
        (
            "Please dictate this for me.",
            "Ghost, cancel dictation.",
            None,
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let d = crate::daemon::tests::daemon(tmp.path());
        let mut seat = Seat {
            label: "Send".into(),
            ..Default::default()
        };
        let mut voice = Voice::default();
        let mut mode = Mode::Navigation;
        let mut desk = Desk::new(Some(Arc::new(NoQuestions)));
        desk.warmed = true;
        let (tx, mut rx) = mpsc::channel(1);
        let body = [
            "Secret canary in the terminal.",
            "Send it.",
            // A lone "Stop." after a pause is the local Stop (control by
            // intent); a sentence that starts with it is text.
            "Stop the reminders.",
            "Ghost, stop dictating is a phrase.",
            "Then I send it.",
        ];
        let script = async move {
            for words in [opening]
                .into_iter()
                .chain(body)
                .chain([ending, "Exit desktop mode."])
            {
                tokio::time::sleep(Duration::from_secs(12)).await;
                tx.send(heard(words)).await.unwrap();
            }
        };
        tokio::join!(
            listen(
                &d, &mut mode, &mut seat, &mut voice, &mut rx, None, &mut desk
            ),
            script
        );
        let input = format!("{opening} ... {ending}");
        assert!(seat.presses.lock().unwrap().is_empty(), "{input}");
        assert_eq!(
            seat.typed,
            expect
                .map(|head| format!("{head}{}", body.join(" ")))
                .into_iter()
                .collect::<Vec<_>>(),
            "{input}"
        );
        let db = seat.memory().unwrap().store().unwrap();
        assert!(
            !format!("{:?} {:?}", db.desktop_journal(10).unwrap(), voice.0).contains("canary"),
            "{input}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn submission_requires_a_current_editor_and_its_own_button() {
    for (surface, owner, protected, nonempty) in [
        (2, Some(1), false, true),
        (1, Some(2), false, true),
        (1, None, false, true),
        (1, Some(1), true, true),
        (1, Some(1), false, false),
    ] {
        let mut seat = Seat {
            label: "Send".into(),
            ..Default::default()
        };
        let Some(SeatReply::Look(Some(mut v))) = seat.seat(Request::Look).await else {
            panic!()
        };
        v.controls[0].window = owner;
        v.focused_field = Some(seat::FieldRef { surface, protected });
        seat.script.push_back(Some(SeatReply::Look(Some(v))));
        let mut desk = Desk::new(None);
        desk.draft = Some(dictation::Draft::new(
            seat::Typed {
                nonempty,
                ..receipt()
            },
            "Visible message",
        ));
        let (reply, _) = desk.run(&mut seat, Task::Send, &heard("Send it.")).await;
        assert!(
            seat.presses.lock().unwrap().is_empty(),
            "surface {surface}, owner {owner:?}, protected={protected}, nonempty={nonempty}: {}",
            reply.line
        );
        assert!(desk.draft.is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn partial_dictation_opens_only_the_private_preview() {
    let mut desk = Desk::new(Some(Arc::new(NoQuestions)));
    let mut seat = Seat::default();
    for (i, words) in [
        "Write",
        "Write this",
        "Write this down for me.",
        "Write this down for me. Click Send.",
        "Ghost, take a note: the private canary",
    ]
    .iter()
    .enumerate()
    {
        desk.prepare(&mut seat, words, i as u64).await;
        assert!(desk.bubbling, "{words}");
        assert!(
            seat.typed.is_empty() && seat.presses.lock().unwrap().is_empty(),
            "{words}"
        );
        assert!(
            desk.early.risk.is_none() && desk.early.speech.is_none(),
            "{words}"
        );
    }
    assert!(seat.memory.is_none());
}

struct Incomplete(&'static str);
#[async_trait]
impl Jev for Incomplete {
    async fn ask(&self, state: Value, questions: Map<String, Value>) -> Result<Value, JevError> {
        let mut reply = Judge(None).ask(state, questions).await?;
        let rows = &mut reply["answers"];
        if rows.get("addressed").is_some() {
            match self.0 {
                "outside" => rows["addressed"]["noul"] = json!(0.01),
                "unfinished" => rows["cut"]["noul"] = json!(0.99),
                "weak" => rows["addressed"]["noul"] = json!(0.50),
                _ => return Err(JevError::Status(503)),
            }
        }
        Ok(reply)
    }
    fn model(&self) -> &str {
        "incomplete"
    }
}

#[tokio::test(start_paused = true)]
async fn only_a_clear_speech_veto_stops_a_resolved_command() {
    for (kind, press) in [
        ("offline", true),
        ("missing", true),
        ("weak", true),
        ("outside", false),
        ("unfinished", false),
    ] {
        let mut seat = Seat {
            label: "Review".into(),
            ..Default::default()
        };
        let client = (kind != "offline").then(|| Arc::new(Incomplete(kind)) as Arc<dyn Jev>);
        let mut desk = Desk::new(client);
        let (reply, _) = desk
            .run(
                &mut seat,
                Task::Click("Review".into()),
                &heard("Click Review."),
            )
            .await;
        assert_eq!(seat.inputs, usize::from(press), "{kind}: {}", reply.line);
    }
}

#[tokio::test(start_paused = true)]
async fn a_missing_risk_does_not_gate_a_requested_click() {
    for label in ["Review", "Delete", "Overwrite", "Pay", "Flip rig 3 forward"] {
        for online in [false, true] {
            let mut seat = Seat {
                label: label.into(),
                ..Default::default()
            };
            let mut desk = Desk::new(online.then(|| Arc::new(Judge(None)) as Arc<dyn Jev>));
            let task = Task::Click(label.into());
            let (reply, _) = desk
                .run(&mut seat, task.clone(), &heard(&format!("Click {label}.")))
                .await;
            assert_eq!(seat.inputs, 1, "{label} online={online} {}", reply.line);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn offline_a_unique_reviewed_binding_still_runs() {
    let mut seat = Seat {
        label: "New thread in Ghost".into(),
        ..Default::default()
    };
    let mut desk = Desk::new(None);
    let (reply, _) = desk
        .natural(
            &mut seat,
            &heard("Start a new thread in the Ghost project."),
        )
        .await;
    assert_eq!(seat.inputs, 1, "{}", reply.line);
}

#[test]
fn movement_does_not_submit_and_explicit_maps_consent_does_not_publish() {
    for name in ["Flip rig 3 forward", "Move forward", "Go forward"] {
        assert!(!is_submission(name), "{name}");
        assert_eq!(consequence(name), None, "{name}");
    }
    for name in ["Forward", "Forward message", "Forward to Sam"] {
        assert!(is_submission(name), "{name}");
    }
    let words = "Yes, share that address with Maps.";
    let offers = crate::desktop::coordinator::skills::offers(words);
    assert_eq!(offers.len(), 1, "{words}");
    let limits = offers[0]
        .skill
        .forbid
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    assert!(
        !understand::forbidden("Share with Maps", &limits),
        "{words}"
    );
    assert!(
        understand::forbidden("Share with Maps", &["publish"]),
        "spoken limit always wins"
    );
}

#[test]
fn visible_success_is_silent_and_keeps_the_trace_and_other_speech() {
    for kind in [
        "click", "open", "move", "tile", "type", "send", "window", "draw", "drag", "scroll",
    ] {
        let t = Trace {
            kind,
            said: "Visible.".into(),
            count: 1,
            outcome: Some(Outcome::Verified),
            ..Default::default()
        };
        assert!(
            feedback(&t.said, std::slice::from_ref(&t)).is_empty(),
            "{kind}"
        );
        assert_eq!(t.said, "Visible.", "{kind}");
        let read = Trace {
            kind: "read",
            said: "On screen I read 3.".into(),
            ..t.clone()
        };
        let failed = Trace {
            outcome: Some(Outcome::Refused),
            said: "Which draft?".into(),
            ..t.clone()
        };
        let line = "On screen I read 3. Visible. Which draft? I stopped there.";
        assert_eq!(
            feedback(line, &[read, t, failed]),
            "On screen I read 3. Which draft? I stopped there.",
            "{kind}"
        );
    }
    for kind in ["read", "count", "find", "stop", "scroll"] {
        let t = Trace {
            kind,
            said: "Keep this.".into(),
            outcome: Some(Outcome::Verified),
            ..Default::default()
        };
        assert_eq!(
            feedback(&t.said, std::slice::from_ref(&t)),
            t.said,
            "{kind}"
        );
    }
    assert_eq!(feedback("Which window?", &[]), "Which window?");
}

#[tokio::test(start_paused = true)]
async fn a_unique_visual_alternative_uses_the_checked_target() {
    for (label, risk, press) in [
        ("Archive", Some(("ordinary", 0.99)), true),
        ("Archive", None, true),
        ("Delete", Some(("ordinary", 0.99)), true),
        ("Pay", None, true),
        ("Send", Some(("ordinary", 0.99)), false),
    ] {
        let mut seat = Seat::default();
        let mut view = queue::tests::view(&[label]);
        view.controls.push(seat::ControlEvidence {
            colour: Some(seat::ControlColour::Red),
            ..button(1)
        });
        seat.script.push_back(Some(SeatReply::Look(Some(view))));
        let mut desk = Desk::new(Some(Arc::new(Judge(risk))));
        let (reply, _) = desk
            .run(
                &mut seat,
                Task::Click("the red button".into()),
                &heard("Click the red button."),
            )
            .await;
        assert_eq!(
            seat.inputs,
            usize::from(press),
            "{label} {risk:?} {}",
            reply.line
        );
    }
}

#[tokio::test(start_paused = true)]
async fn successful_click_reaches_the_journal_and_trace_but_not_the_speaker() {
    let tmp = tempfile::tempdir().unwrap();
    let d = crate::daemon::tests::daemon(tmp.path());
    let mut seat = Seat {
        label: "Review".into(),
        ..Default::default()
    };
    let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
    desk.warmed = true;
    let (traces, mut received) = mpsc::unbounded_channel();
    desk.traces = Some(traces);
    let (tx, mut rx) = mpsc::channel(1);
    let mut voice = Voice::default();
    let mut mode = Mode::Navigation;
    let script = async move {
        for line in ["Click Review.", "Exit desktop mode."] {
            tokio::time::sleep(Duration::from_secs(2)).await;
            tx.send(heard(line)).await.unwrap();
        }
    };
    tokio::join!(
        listen(
            &d, &mut mode, &mut seat, &mut voice, &mut rx, None, &mut desk
        ),
        script
    );
    assert_eq!(received.try_recv().unwrap().said, "Clicked Review.");
    assert_eq!(seat.inputs, 1);
    assert!(
        !seat
            .memory()
            .unwrap()
            .store()
            .unwrap()
            .desktop_journal(8)
            .unwrap()
            .is_empty()
    );
    assert!(
        voice.0.iter().all(|line| !line.contains("Review")),
        "{:?}",
        voice.0
    );
}

#[tokio::test(start_paused = true)]
async fn a_requested_close_needs_no_extra_yes_even_with_an_unsaved_title() {
    for title in ["Notes", "*Notes", "Notes — Unsaved changes"] {
        let mut seat = Seat {
            desktop: Some(Arc::new(world::Desktop {
                focused: Some(12),
                windows: vec![world::Win {
                    id: 12,
                    title: title.into(),
                    focused: true,
                    ..Default::default()
                }],
                ..Default::default()
            })),
            ..Default::default()
        };
        let mut desk = Desk::new(Some(Arc::new(Judge(None))));
        let (reply, _) = desk.natural(&mut seat, &heard("Close the window.")).await;
        assert_eq!(seat.inputs, 1, "{title} {}", reply.line);
        assert!(!reply.line.contains("Say yes"), "{title}");
        assert!(seat.inspected.is_empty(), "{title}");
    }
}

#[tokio::test(start_paused = true)]
async fn selecting_a_payment_method_is_not_placing_an_order() {
    for (words, label, presses) in [
        ("Change payment to pay on delivery.", "Pay on delivery", 1),
        ("Click Pay now.", "Pay now", 1),
    ] {
        let mut seat = Seat {
            label: label.into(),
            ..Default::default()
        };
        let mut desk = Desk::new(Some(Arc::new(Judge(Some(("pay", 0.99))))));
        let (reply, _) = desk.natural(&mut seat, &heard(words)).await;
        assert_eq!(seat.inputs, presses, "{words} {}", reply.line);
    }
    for words in ["Dismiss the promo offer.", "Close the upgrade offer."] {
        let offers = crate::desktop::coordinator::skills::offers(words);
        assert_eq!(offers.len(), 1, "{words}");
        assert_eq!(offers[0].skill.steps[0].target, "Dismiss", "{words}");
    }
}

#[test]
fn a_note_left_on_screen_needs_no_second_press_or_spoken_warning() {
    for (kind, outcome, input, complete) in [
        ("note", Outcome::Unverified, 5, true),
        ("note", Outcome::Unverified, 0, false),
        ("note", Outcome::Refused, 0, false),
        ("note", Outcome::Uncertain, 5, false),
        ("draw", Outcome::Unverified, 5, false),
        ("note", Outcome::Verified, 5, true),
    ] {
        let trace = Trace {
            kind,
            outcome: Some(outcome),
            input_ns: input,
            said: "Note outcome.".into(),
            ..Default::default()
        };
        assert_eq!(
            trace.completed(),
            complete,
            "{kind} {outcome:?} input={input}"
        );
        assert_eq!(
            feedback(&trace.said, std::slice::from_ref(&trace)).is_empty(),
            complete,
            "{kind} {outcome:?} input={input}"
        );
        assert_eq!(trace.outcome, Some(outcome));
    }
}

// The eleven passing cycle-three steps with an unwanted spoken line.
// Replay delivery and proof separately. A silent click without positive
// proof must not give the queue permission to run another step.
#[test]
fn visible_changes_do_not_narrate_limits_or_uncertain_ordinary_clicks() {
    use Outcome::*;
    for (step, label, outcome, effect, input, silent) in [
        ("accept-01.4", "Dismiss", Unverified, None, true, true),
        ("accept-02.4", "Close", Unverified, None, true, true),
        (
            "accept-06.4",
            "Keep local time",
            Unverified,
            None,
            true,
            true,
        ),
        ("accept-08.3", "OK", Unverified, None, true, true),
        ("accept-09.4", "Continue", Unverified, None, true, true),
        ("accept-10.3", "Show Harbor-04", Verified, None, true, true),
        (
            "stretch-01.4",
            "Quit to launcher",
            Unverified,
            Some(false),
            true,
            true,
        ),
        (
            "stretch-02.4",
            "Keep streaming",
            Unverified,
            None,
            true,
            true,
        ),
        ("demo-02.10", "Dismiss", Unverified, None, true, true),
        ("demo-05.5", "Not now", Unverified, None, true, true),
        (
            "poc-258.8",
            "Release notes",
            Unverified,
            Some(false),
            true,
            true,
        ),
        ("no dispatch", "Save", Unverified, None, false, false),
        ("at risk", "Delete", Unverified, None, true, false),
        ("no reply", "Save", Uncertain, None, true, false),
    ] {
        let task = Task::Click(label.to_owned());
        let mut done = Done::refused(outcome);
        done.times.input_ns = u64::from(input);
        let line = spoken(&task, Some(label), &done, effect);
        let (reply, trace) = Desk::new(None).finish(
            &mut Seat::default(),
            &task,
            Trace {
                kind: "click",
                // Reconstruct the pre-downgrade proof for these observed
                // passing steps. A raw stamp alone never implies delivery.
                visible_delivery: input && outcome == Unverified && consequence(label).is_none(),
                ..Default::default()
            },
            line,
            Some(done),
            effect,
            Instant::now(),
        );
        assert_eq!(
            feedback(&reply.line, std::slice::from_ref(&trace)).is_empty(),
            silent,
            "{step}: {trace:?}"
        );
        assert_eq!(trace.completed(), outcome == Verified, "{step}: {trace:?}");
    }
}

#[test]
fn only_a_reported_empty_field_contradicts_the_verified_receipt() {
    let typed = receipt();
    let draft = dictation::Draft::new(typed, "The verified words.");
    let mut view = queue::tests::view(&["Send"]);
    view.readings = vec!["Empty draft".into(), "Send".into()];
    view.controls = vec![button(1)];
    for (nonempty, protected, window, allowed) in [
        (Some(true), false, 1, true),
        (None, false, 1, true),
        (Some(false), false, 1, false),
        (Some(true), true, 1, false),
        (Some(true), false, 2, false),
    ] {
        let desktop = world::Desktop {
            focused: Some(1),
            field: Some(world::FocusedField {
                surface: typed.field.surface,
                window: Some(window),
                nonempty,
                protected,
            }),
            ..Default::default()
        };
        assert_eq!(
            draft.bound(&view, 1, Some(&desktop)),
            allowed,
            "nonempty={nonempty:?} protected={protected} owner={window}"
        );
    }
}

#[test]
fn a_downgraded_visible_action_is_quiet_without_authorizing_a_second_step() {
    for kind in ["click", "window", "type", "tile", "open"] {
        for delivered in [true, false] {
            let trace = Trace {
                kind,
                outcome: Some(Outcome::Unverified),
                visible_delivery: delivered,
                said: "Could not confirm.".into(),
                input_ns: 123,
                ..Default::default()
            };
            assert_eq!(
                feedback(&trace.said, std::slice::from_ref(&trace)).is_empty(),
                delivered,
                "{kind} delivered={delivered}"
            );
            assert!(!trace.completed(), "{kind} delivered={delivered}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn submission_looks_in_the_receipt_window_before_widening() {
    let expected = [Scope::Window(17), Scope::Focused, Scope::AcrossWindows];
    for misses in 0..expected.len() {
        let mut seat = Seat::default();
        let typed = receipt();
        seat.desktop = Some(Arc::new(world::Desktop {
            focused: Some(17),
            field: Some(world::FocusedField {
                surface: typed.field.surface,
                window: Some(17),
                ..Default::default()
            }),
            ..Default::default()
        }));
        let mut desk = Desk::new(Some(Arc::new(Judge(None))));
        desk.draft = Some(dictation::Draft::new(typed, "A message."));
        for _ in 0..misses {
            let other = queue::tests::view(&["Cancel"]);
            seat.script.push_back(Some(SeatReply::Look(Some(other))));
        }
        let mut view = queue::tests::view(&["Send"]);
        let mut send = button(1);
        send.window = Some(17);
        view.controls.push(send);
        seat.script.push_back(Some(SeatReply::Look(Some(view))));
        let decision = desk.resolve(&mut seat, "Send it.").await;
        assert!(decision.plan.is_some(), "misses={misses}");
        assert_eq!(seat.inspected, expected[..=misses], "misses={misses}");
        assert_eq!(seat.inputs, 0);
    }
}

#[tokio::test(start_paused = true)]
async fn a_description_and_its_click_share_the_same_ticket_and_view() {
    for (missing, partial) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut seat = Seat::default();
        let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
        desk.warm(&mut seat).await;
        let mut view = queue::tests::view(&["Back", "Review"]);
        let mut blue = button(2);
        blue.colour = Some(seat::ControlColour::Blue);
        view.controls.push(blue);
        view.view = 19;
        view.partial = !missing && partial;
        if missing {
            let mut previous = queue::tests::view(&["Back"]);
            previous.partial = partial;
            seat.script.push_back(Some(SeatReply::Look(Some(previous))));
        }
        seat.script.push_back(Some(SeatReply::Look(Some(view))));
        let (_, traces) = desk
            .natural(&mut seat, &heard("Click the blue button."))
            .await;
        let case = format!("missing={missing} partial={partial}: {traces:?}");
        if missing {
            assert_eq!(
                seat.inspected,
                [Scope::Focused, Scope::AcrossWindows],
                "{case}"
            );
        } else {
            assert_eq!(seat.inspected, [Scope::Focused], "{case}");
        }
        assert_eq!(seat.presses.lock().unwrap().as_slice(), [(19, 2)], "{case}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_partial_window_can_miss_a_dialog_on_a_different_surface() {
    for planned in [false, true] {
        let mut seat = Seat::default();
        let mut scoped = queue::tests::view(&["Keep your current reply?"]);
        scoped.partial = true;
        let mut full = queue::tests::view(&["Continue editing"]);
        full.view = 29;
        for view in [scoped, full] {
            seat.script.push_back(Some(SeatReply::Look(Some(view))));
        }
        let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
        let request = heard("Click Continue editing.");
        if planned {
            desk.natural(&mut seat, &request).await;
        } else {
            desk.run(&mut seat, Task::Click("Continue editing".into()), &request)
                .await;
        }
        assert_eq!(
            seat.inspected,
            [Scope::Focused, Scope::AcrossWindows],
            "planned={planned}"
        );
        assert_eq!(
            seat.presses.lock().unwrap().as_slice(),
            [(29, 1)],
            "planned={planned}"
        );
    }
}
