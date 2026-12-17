//! In-memory utterances, worker and speaker. No subprocess, microphone,
//! models or workstation session. All delays are on Tokio's paused clock.

use super::*;
use crate::desktop::targets::{Candidate, Choice, Context};
use ghost_voice::wakeword::Spoken;
use std::sync::Mutex;
use tokio::time::sleep;

#[derive(Default)]
struct Fake {
    edits: Vec<edit::Command>,
    hidden: usize,
    focused: Option<String>,
    observations: usize,
    calls: Vec<(ObservationId, u64, String)>,
    blocked: bool,
    stall_dispatch: bool,
    attempted: usize,
    cancelled: Vec<Instant>,
    answers: Vec<super::super::output::Drawing>,
}

fn id() -> ObservationId {
    serde_json::from_str(r#"{"generation":31,"revision":7}"#).unwrap()
}

#[async_trait]
impl Controls for Fake {
    async fn reading(&mut self) -> Result<reader::Document, atspi::Failure> {
        Err(atspi::Failure::Unavailable)
    }

    async fn edit(&mut self, command: edit::Command) -> edit::Outcome {
        self.edits.push(command);
        if self.stall_dispatch {
            std::future::pending::<()>().await;
        }
        edit::Outcome::Uncertain
    }

    async fn present(
        &mut self,
        observed: ObservationId,
        command: Mark,
    ) -> Result<overlay::Page, overlay::Failure> {
        if matches!(command, Mark::Hide) {
            self.hidden += 1;
            return Ok(overlay::Page::default());
        }
        assert_eq!(observed, id());
        assert!(matches!(
            command,
            Mark::Show | Mark::Buttons | Mark::Describe(2) | Mark::Highlight(2)
        ));
        Ok(overlay::Page {
            items: vec![overlay::Item {
                number: 2,
                name: "Review draft".into(),
                role: "button".into(),
                verbs: vec!["click".into()],
            }],
            selected: matches!(command, Mark::Describe(2) | Mark::Highlight(2)).then_some(2),
            ..Default::default()
        })
    }

    async fn windows(&mut self) -> Result<(ObservationId, windows::Menu), windows::Failure> {
        let places = [("editor", "TextEditor"), ("files", "Nautilus")]
            .map(|(handle, app)| windows::Place {
                handle: handle.into(),
                target: Some(handle.into()),
                app_id: Some(format!("org.gnome.{app}.desktop")),
                workspace: Some(0),
                focused: handle == "editor",
                dialog: false,
            })
            .into();
        Ok((
            id(),
            windows::Menu {
                places,
                previous: None,
            },
        ))
    }

    async fn navigate(
        &mut self,
        observed: ObservationId,
        command: windows::Command,
    ) -> Result<(), windows::Failure> {
        assert_eq!(observed, id());
        let windows::Command::Focus(handle) = command else {
            panic!("expected window focus")
        };
        self.focused = Some(handle);
        Ok(())
    }

    async fn observe(&mut self, name: Option<&str>) -> Result<Observation, Failure> {
        if let Some(name) = name {
            assert_eq!(name, "review draft");
        }
        self.observations += 1;
        if self.blocked {
            std::future::pending::<()>().await;
        }
        Ok(Observation {
            id: id(),
            context: Context::default(),
            choices: vec![Choice {
                number: 2,
                target: Candidate {
                    object: "field-2".into(),
                    modal: None,
                    name: "Review draft".into(),
                    role: "button".into(),
                    verbs: ["click".into()].into(),
                    visible: true,
                    enabled: true,
                    label_for: None,
                },
                labels: Default::default(),
            }],
        })
    }

    async fn perform(&mut self, id: ObservationId, number: u64, verb: &str) -> Outcome {
        self.attempted += 1;
        if self.stall_dispatch {
            sleep(Duration::from_secs(10)).await;
        }
        self.calls.push((id, number, verb.to_owned()));
        Outcome::Done
    }

    fn cancel(&mut self) {
        self.cancelled.push(Instant::now());
    }

    async fn seat(
        &mut self,
        request: super::super::seat::Request,
    ) -> Option<super::super::seat::Reply> {
        if let super::super::seat::Request::Answer(answer) = request {
            self.answers.push(answer);
        }
        None
    }
}

#[derive(Default)]
struct Speaker {
    lines: Mutex<Vec<String>>,
    blocked: bool,
    playback: Mutex<Option<CancellationToken>>,
}

#[async_trait]
impl Feedback for Speaker {
    async fn read(
        &mut self,
        _: reader::Command,
        _: &mut dyn Controls,
        d: &Daemon,
        stop: &CancellationToken,
    ) {
        self.say("Reading", d, stop).await;
    }

    async fn say(&mut self, line: &str, _: &Daemon, cancel: &CancellationToken) -> bool {
        lock(&self.lines).push(line.to_owned());
        *lock(&self.playback) = Some(cancel.clone());
        if self.blocked {
            std::future::pending::<()>().await;
        }
        true
    }
}

fn utterance(words: &str) -> Utterance {
    let now = Instant::now();
    Utterance {
        words: Zeroizing::new(words.to_string()),
        began: now,
        endpoint: now,
        recognized: now,
    }
}

async fn say(tx: &mpsc::Sender<Utterance>, words: &str) {
    sleep(Duration::from_secs(2)).await;
    tx.send(utterance(words)).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn desktop_voice_is_opt_in_and_readback_is_always_available() {
    use super::super::{
        output::{Drawing, READ_ANSWERS_ALOUD},
        world::DrawnKind,
    };

    let tmp = tempfile::tempdir().unwrap();
    let d = crate::daemon::tests::daemon(tmp.path());
    let mut controls = Fake::default();
    let mut speaker = Speaker::default();
    let mut mode = Mode::Navigation;
    let mut desk = desk::Desk::new(None);
    let (tx, mut rx) = mpsc::channel(1);
    let script = async {
        for words in [
            "help",
            "read it aloud",
            "read answers aloud",
            "help",
            "stop reading answers aloud",
            "help",
            "got it",
            "stop",
            "exit desktop mode",
        ] {
            say(&tx, words).await;
        }
    };
    let (wake, ()) = tokio::join!(
        desk::listen(
            &d,
            &mut mode,
            &mut controls,
            &mut speaker,
            &mut rx,
            None,
            &mut desk
        ),
        script
    );
    assert!(wake.is_none());
    assert_eq!(
        *lock(&speaker.lines),
        [HELP, "Reading desktop answers aloud.", HELP],
        "default, explicit readback, on, and off"
    );
    assert_eq!(
        controls
            .answers
            .iter()
            .filter(|a| matches!(
                a, Drawing::Show { kind: DrawnKind::Answer, text, .. } if text == HELP
            ))
            .count(),
        3,
        "all three requests still draw"
    );
    assert!(matches!(controls.answers.last(), Some(Drawing::Dismiss)));
    assert_eq!(controls.cancelled.len(), 1, "Stop reached the seat");
    let saved = ghost_core::envfile::read_env(&d.cfg().settings_path).unwrap();
    assert_eq!(saved.get(READ_ANSWERS_ALOUD).map(String::as_str), Some("0"));
}

#[tokio::test]
async fn only_the_answer_to_a_question_retires_its_card() {
    use super::super::{
        output::{Drawing, Kind, Session, Turn},
        world::DrawnKind,
    };

    let tmp = tempfile::tempdir().unwrap();
    let d = crate::daemon::tests::daemon(tmp.path());
    let mut controls = Fake::default();
    let mut speaker = Speaker::default();
    let mut session = Session::default();
    for (line, kind) in [
        ("VS Code or Cursor?", Kind::Question),
        ("Opened Calculator.", Kind::VisibleSuccess),
        ("Opened VS Code.", Kind::VisibleSuccess.resolved()),
    ] {
        session
            .deliver(
                Reply {
                    line: line.into(),
                    kind,
                    menu: None,
                },
                Turn::Reply,
                &mut controls,
                &mut speaker,
                &d,
                &d.stop,
            )
            .await;
        assert!(lock(&speaker.lines).is_empty(), "{line}");
        assert_eq!(
            controls.answers.len(),
            if line == "Opened VS Code." { 2 } else { 1 },
            "{line}"
        );
    }
    assert!(matches!(
        &controls.answers[..],
        [
            Drawing::Show {
                kind: DrawnKind::Question,
                ..
            },
            Drawing::Resolve
        ]
    ));
}

#[tokio::test(start_paused = true)]
async fn only_a_fresh_audible_offer_can_receive_one_number() {
    let tmp = tempfile::tempdir().unwrap();
    let d = crate::daemon::tests::daemon(tmp.path());
    let mut controls = Fake::default();
    let mut mouth = Speaker::default();
    let mut mode = Mode::Navigation;
    let (tx, mut rx) = mpsc::channel(1);
    let script = async move {
        say(&tx, "two").await;
        let stale = utterance("two");
        say(&tx, "show choices").await;
        // An echo recognized immediately and an old answer that only
        // finished recognition after playback and its grace both lose.
        tx.send(utterance("two")).await.unwrap();
        sleep(Duration::from_secs(2)).await;
        tx.send(stale).await.unwrap();
        say(&tx, "stop reading").await;
        say(&tx, "number two").await;
        say(&tx, "two").await;
        say(&tx, "show choices").await;
        say(&tx, "stop").await;
        say(&tx, "two").await;
        say(&tx, "exit desktop mode").await;
    };
    let (wake, ()) = tokio::join!(
        listen(&d, &mut mode, None, &mut controls, &mut mouth, &mut rx),
        script
    );
    assert!(wake.is_none());
    assert_eq!(controls.calls, [(id(), 2, "click".into())]);
    assert_eq!(controls.observations, 2);
    assert_eq!(controls.cancelled.len(), 1);
    let lines = lock(&mouth.lines);
    assert_eq!(lines[0], REFRESH);
    assert!(lines[1].contains("Review draft"));
    assert_eq!(lines[2], "Done.");
    assert_eq!(lines.last().unwrap(), REFRESH);
}

#[tokio::test(start_paused = true)]
async fn stop_preempts_a_blocked_read_or_speech_and_discards_waiting_input() {
    for reading in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let d = crate::daemon::tests::daemon(tmp.path());
        let mut controls = Fake {
            blocked: !reading,
            ..Default::default()
        };
        let mut mouth = Speaker {
            blocked: reading,
            ..Default::default()
        };
        let mut mode = Mode::Navigation;
        let (tx, mut rx) = mpsc::channel(1);
        let script = async move {
            say(&tx, "two").await;
            say(&tx, "show choices").await;
            let mut stop = utterance("Stop!");
            sleep(Duration::from_millis(600)).await;
            stop.recognized = Instant::now();
            let recognized = stop.recognized;
            tx.send(stop).await.unwrap();
            sleep(Duration::from_secs(1)).await;
            recognized
        };
        let (_, recognized) = tokio::join!(
            listen(
                &d,
                &mut mode,
                Some(Action::Show),
                &mut controls,
                &mut mouth,
                &mut rx
            ),
            script
        );
        assert_eq!(controls.observations, 1, "reading={reading}");
        assert!(controls.calls.is_empty(), "reading={reading}");
        assert_eq!(
            controls.cancelled.first(),
            Some(&recognized),
            "reading={reading}"
        );
        if reading {
            assert!(lock(&mouth.playback).as_ref().unwrap().is_cancelled());
        } else {
            assert!(lock(&mouth.lines).is_empty());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn pause_has_a_local_resume_but_microphone_off_ends_the_listener() {
    let tmp = tempfile::tempdir().unwrap();
    let d = crate::daemon::tests::daemon(tmp.path());
    let mut controls = Fake::default();
    let mut mode = Mode::Navigation;
    let mut mouth = Speaker::default();
    let (tx, mut rx) = mpsc::channel(1);
    let script = async move {
        for words in [
            "pause commands",
            "show choices",
            "two",
            "resume commands",
            "show choices",
            "microphone off",
        ] {
            say(&tx, words).await;
        }
    };
    let (wake, ()) = tokio::join!(
        listen(&d, &mut mode, None, &mut controls, &mut mouth, &mut rx),
        script
    );
    assert!(wake.is_none());
    assert!(d.mic.is_off());
    assert_eq!(controls.observations, 1);
    assert!(controls.calls.is_empty());
}

#[test]
fn command_words_inside_literal_text_never_change_its_destination() {
    for (words, expected) in [
        ("Ghost, read the screen.", false),
        ("What changed on screen?", true),
    ] {
        assert!(
            matches!(action(words), Action::Read(reader::Command::Screen { changes }) if changes == expected),
            "{words}"
        );
    }
    for words in ["Spell", "spell that!", "Ghost, spell it."] {
        assert!(
            matches!(action(words), Action::Read(reader::Command::Spell)),
            "{words}"
        );
    }
    assert!(matches!(action("spell C A T"), Action::Edit(_)));
    for (prefix, kind) in [
        ("Ghost, write this down", Spoken::Note),
        ("Dictate this", Spoken::Dictate),
    ] {
        let text = "Stop, Ghost, show choices, two. Microphone off.";
        let Action::Note(actual, first) = action(&format!("{prefix}, {text}")) else {
            panic!("lost literal opening {prefix}");
        };
        assert_eq!(actual, kind, "{prefix}");
        assert_eq!(&*first, text, "{prefix}");
    }
    for text in [
        "we should stop",
        "she said Ghost, stop",
        "only show choices tomorrow",
    ] {
        assert!(matches!(action(text), Action::Other(_)), "{text}");
    }
}

#[tokio::test]
async fn both_numeric_and_spelled_out_numbers_must_match_the_current_page() {
    let mut controls = Fake::default();
    for (words, number) in [("2.", 2), ("number twenty three", 23), ("activate 42", 42)] {
        let mut view = controls.observe(None).await.unwrap();
        view.choices[0].number = number;
        let menu = Menu::Controls(
            view.id,
            overlay::Page {
                items: view.choices.iter().map(overlay::Item::from).collect(),
                ..Default::default()
            },
        );
        assert!(ghost_voice::spoken::spoken(&menu.read()).contains(&number.to_string()));
        let result = navigate(&mut controls, action(words), Some(menu)).await;
        assert_eq!(result.line, "Done.", "{words}");
        assert_eq!(controls.calls.last().unwrap().1, number, "{words}");
    }
    assert!(matches!(action("stop 2"), Action::Other(_)));
}

#[tokio::test(start_paused = true)]
async fn stop_drops_a_pending_dispatch_and_the_next_number_cannot_retry_it() {
    let tmp = tempfile::tempdir().unwrap();
    let d = crate::daemon::tests::daemon(tmp.path());
    let mut controls = Fake {
        stall_dispatch: true,
        ..Default::default()
    };
    let mut mode = Mode::Navigation;
    let mut mouth = Speaker::default();
    let (tx, mut rx) = mpsc::channel(1);
    let script = async move {
        say(&tx, "show choices").await;
        say(&tx, "two").await;
        say(&tx, "stop").await;
        say(&tx, "two").await;
        sleep(Duration::from_secs(20)).await;
    };
    let _ = tokio::join!(
        listen(&d, &mut mode, None, &mut controls, &mut mouth, &mut rx),
        script
    );
    assert_eq!(controls.attempted, 1);
    assert_eq!(controls.cancelled.len(), 1);
    assert!(controls.calls.is_empty());
    assert_eq!(lock(&mouth.lines).last().unwrap(), REFRESH);
}

#[tokio::test]
async fn a_named_activation_and_a_window_number_reach_different_targets() {
    let mut controls = Fake::default();
    let reply = navigate(&mut controls, action("activate Review draft"), None).await;
    assert_eq!(reply.line, "Done.");
    assert_eq!(controls.calls, [(id(), 2, "click".into())]);
    let mut menu = None;
    for words in ["only buttons", "describe two", "highlight that"] {
        let reply = navigate(&mut controls, action(words), menu).await;
        assert!(reply.line.contains("Number 2"), "{words}");
        if words == "highlight that" {
            assert!(reply.line.contains("can't place"));
        }
        menu = reply.menu;
    }
    let windows = navigate(&mut controls, action("list windows"), menu).await;
    assert!(windows.line.contains("Number 2, Files"));
    let reply = navigate(&mut controls, action("two"), windows.menu).await;
    assert_eq!(reply.line, "Done.");
    assert_eq!(controls.focused.as_deref(), Some("files"));
    assert_eq!(controls.calls.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn stop_reading_retires_the_partial_offer_without_stopping_the_worker() {
    let tmp = tempfile::tempdir().unwrap();
    let d = crate::daemon::tests::daemon(tmp.path());
    let mut controls = Fake::default();
    let mut mouth = Speaker {
        blocked: true,
        ..Default::default()
    };
    let mut mode = Mode::Navigation;
    let (tx, mut rx) = mpsc::channel(1);
    let script = async move {
        say(&tx, "stop reading").await;
        say(&tx, "two").await;
        sleep(Duration::from_secs(2)).await;
    };
    let _ = tokio::join!(
        listen(
            &d,
            &mut mode,
            Some(Action::Show),
            &mut controls,
            &mut mouth,
            &mut rx
        ),
        script
    );
    assert_eq!(controls.hidden, 1);
    assert!(controls.cancelled.is_empty());
    assert!(controls.calls.is_empty());
    assert_eq!(lock(&mouth.lines).last().unwrap(), REFRESH);
}

#[tokio::test(start_paused = true)]
async fn literal_edit_keeps_unicode_and_command_words_and_uncertainty_drops_the_menu() {
    let tmp = tempfile::tempdir().unwrap();
    let d = crate::daemon::tests::daemon(tmp.path());
    let mut controls = Fake::default();
    let mut output = Speaker::default();
    let mut mode = Mode::Navigation;
    let (tx, mut rx) = mpsc::channel(1);
    let literal = "write this Déjà vu, 東京. Stop, two!";
    let expected = edit::parse(literal).unwrap();
    let script = async move {
        say(&tx, "show choices").await;
        say(&tx, &format!("Ghost, {literal}")).await;
        say(&tx, "two").await;
        say(&tx, "exit desktop mode").await;
    };
    let _ = tokio::join!(
        listen(&d, &mut mode, None, &mut controls, &mut output, &mut rx),
        script
    );
    assert_eq!(controls.edits, [expected]);
    assert_eq!(controls.cancelled.len(), 1);
    assert!(controls.calls.is_empty());
    assert!(!d.mic.is_off());
    assert_eq!(lock(&output.lines).last().unwrap(), REFRESH);
}

#[tokio::test(start_paused = true)]
async fn pausing_the_reader_interrupts_only_playback_and_a_fresh_resume_can_be_stopped() {
    let tmp = tempfile::tempdir().unwrap();
    let d = crate::daemon::tests::daemon(tmp.path());
    let mut controls = Fake::default();
    let mut output = Speaker {
        blocked: true,
        ..Default::default()
    };
    let mut mode = Mode::Navigation;
    let (tx, mut rx) = mpsc::channel(1);
    let script = async move {
        for words in [
            "where am I",
            "pause reading",
            "resume reading",
            "stop",
            "exit desktop mode",
        ] {
            say(&tx, words).await;
        }
    };
    let _ = tokio::join!(
        listen(&d, &mut mode, None, &mut controls, &mut output, &mut rx),
        script
    );
    assert_eq!(*lock(&output.lines), ["Reading", "Reading"]);
    assert_eq!(controls.cancelled.len(), 1);
    assert!(lock(&output.playback).as_ref().unwrap().is_cancelled());
    assert!(controls.calls.is_empty());
    assert!(controls.edits.is_empty());
}

#[tokio::test(start_paused = true)]
async fn stop_during_an_edit_cancels_the_worker_without_replaying_or_claiming_success() {
    let tmp = tempfile::tempdir().unwrap();
    let d = crate::daemon::tests::daemon(tmp.path());
    let mut controls = Fake {
        stall_dispatch: true,
        ..Default::default()
    };
    let mut output = Speaker::default();
    let mut mode = Mode::Navigation;
    let (tx, mut rx) = mpsc::channel(1);
    let script = async move {
        for words in ["write this Tuesday", "stop", "two", "exit desktop mode"] {
            say(&tx, words).await;
        }
    };
    let _ = tokio::join!(
        listen(&d, &mut mode, None, &mut controls, &mut output, &mut rx),
        script
    );
    assert_eq!(controls.edits, [edit::parse("write this Tuesday").unwrap()]);
    assert_eq!(controls.cancelled.len(), 1);
    assert!(controls.calls.is_empty());
    assert_eq!(*lock(&output.lines), [REFRESH]);
}
