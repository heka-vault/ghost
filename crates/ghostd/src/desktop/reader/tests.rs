//! Voice scripts with both devices replaced. No session bus or sound device.
use std::future::{pending, ready};

use super::*;

#[derive(Default)]
struct Devices {
    speech: Vec<String>,
    screen: Vec<String>,
    fallback: Vec<String>,
    slow: bool,
    missing_synth: bool,
    missing_dispatcher: bool,
    missing_screen: bool,
    stall: Option<String>,
}

impl Output for Devices {
    async fn display(&mut self, line: &str) -> bool {
        self.screen.push(line.into());
        !self.missing_screen
    }
    async fn kokoro(&mut self, line: &str, slow: bool) -> bool {
        if self.stall.as_deref() == Some(line) {
            pending::<()>().await;
        }
        self.speech.push(line.into());
        self.slow = slow;
        !self.missing_synth
    }
    async fn dispatcher(&mut self, line: &str, _: bool) -> bool {
        self.fallback.push(line.into());
        !self.missing_dispatcher
    }
}

fn editor() -> Document {
    Document {
        context: "worker/editor/draft".into(),
        role: "text".into(),
        name: "Draft".into(),
        state: "editable".into(),
        text: Some("Meet Thursday. Bring tea.\nReview.\n\nSend later.".into()),
        headings: vec!["Plan".into(), "Review".into()],
        selection: Some("tea".into()),
        links: Some(2),
        ..Default::default()
    }
}

async fn ask(reader: &mut Session, devices: &mut Devices, doc: &Document, phrase: &str) {
    let command = parse(phrase).unwrap();
    assert!(
        reader.run(command, ready(Ok(doc.clone())), devices).await,
        "{phrase}"
    );
}

#[tokio::test(start_paused = true)]
async fn audio_only_script_resume_mid_paragraph_after_a_dialog() {
    let mut reader = Session::default();
    let mut devices = Devices {
        stall: Some("Bring tea.".into()),
        ..Default::default()
    };
    let doc = editor();
    ask(&mut reader, &mut devices, &doc, "audio only").await;
    // Drop the playback future in the second sentence as the coordinator does.
    let read = reader.run(
        Command::Move(Unit::Paragraph, 0),
        ready(Ok(doc.clone())),
        &mut devices,
    );
    assert!(timeout(Duration::from_secs(1), read).await.is_err());
    assert_eq!(devices.speech, ["Speech on.", "Exact text. Meet Thursday."]);
    devices.stall = None;
    let dialog = Document {
        context: "worker/dialog".into(),
        role: "button".into(),
        name: "Close".into(),
        ..Default::default()
    };
    ask(&mut reader, &mut devices, &dialog, "where am i").await;
    ask(&mut reader, &mut devices, &doc, "slower").await;
    ask(&mut reader, &mut devices, &doc, "resume reading").await;
    assert_eq!(&devices.speech[4..], ["Bring tea.", "Review."]);
    assert!(devices.slow);
    assert!(devices.screen.is_empty() && devices.fallback.is_empty());
}

#[tokio::test(start_paused = true)]
async fn visual_only_script_navigate_repeat_spell_and_compare() {
    let mut reader = Session::default();
    let mut devices = Devices::default();
    let mut doc = editor();
    for (phrase, expected) in [
        ("visual only", "Speech off."),
        ("where am i", "Focus summary. Draft. text. editable."),
        ("what changed", "No change detected here."),
        ("next heading", "Heading 1. Plan"),
        ("next heading", "Heading 2. Review"),
        ("next line", "Exact text. Review."),
        ("repeat", "Exact text. Review."),
        ("next paragraph", "Exact text. Send later."),
        ("previous sentence", "Exact text. Review."),
        ("read selection", "Selected text. tea"),
        ("spell that", "Spelling. t, e, a"),
        ("read links", "Links, 2."),
    ] {
        ask(&mut reader, &mut devices, &doc, phrase).await;
        assert!(
            devices.screen.last().unwrap().starts_with(expected),
            "{phrase}: {:?}",
            devices.screen
        );
    }
    doc.text = Some("Revised.".into());
    ask(&mut reader, &mut devices, &doc, "what changed").await;
    assert!(devices.screen.last().unwrap().starts_with("Text changed."));
    assert!(devices.speech.is_empty() && devices.fallback.is_empty());
}

#[tokio::test(start_paused = true)]
async fn failed_delivery_never_consumes_the_passage_or_replays_changed_content() {
    for change in [false, true] {
        let mut reader = Session::default();
        let mut devices = Devices {
            missing_synth: true,
            missing_dispatcher: true,
            missing_screen: true,
            ..Default::default()
        };
        let mut doc = editor();
        assert!(
            !reader
                .run(Command::Text, ready(Ok(doc.clone())), &mut devices)
                .await
        );
        assert_eq!(devices.speech, devices.fallback);
        assert_eq!(devices.speech, devices.screen);
        devices.missing_dispatcher = false;
        if change {
            doc.text = Some("Other text.".into());
        }
        ask(&mut reader, &mut devices, &doc, "resume").await;
        let resumed = &devices.fallback[1..];
        if change {
            assert_eq!(
                resumed,
                ["The document changed. Say read text to start again."]
            );
        } else {
            assert_eq!(
                resumed,
                [
                    "Exact text. Meet Thursday.",
                    "Bring tea.",
                    "Review.",
                    "Send later."
                ]
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn protected_and_unavailable_fields_never_fall_back_to_guessing() {
    let mut reader = Session::default();
    let mut devices = Devices::default();
    let hidden = Document {
        masked: true,
        value: Some("secret".into()),
        ..editor()
    };
    for phrase in [
        "where am i",
        "read text",
        "read selection",
        "spell",
        "repeat",
        "read headings",
    ] {
        ask(&mut reader, &mut devices, &hidden, phrase).await;
    }
    assert!(
        devices
            .speech
            .iter()
            .all(|s| s == "Protected field. Its contents are hidden.")
    );
    assert_eq!(format!("{hidden:?}"), "Document(..)");
    let unknown = Document {
        role: "slider".into(),
        state: "value unavailable".into(),
        ..Default::default()
    };
    ask(&mut reader, &mut devices, &unknown, "where am i").await;
    assert_eq!(
        devices.speech.last().unwrap(),
        "Focus summary. slider. value unavailable."
    );
    ask(&mut reader, &mut devices, &unknown, "read text").await;
    assert!(
        devices
            .speech
            .last()
            .unwrap()
            .starts_with("Text unavailable.")
    );
}

#[tokio::test(start_paused = true)]
async fn slow_source_expires_and_offline_help_never_polls_it() {
    let mut reader = Session::default();
    let mut devices = Devices::default();
    let start = Instant::now();
    assert!(reader.run(Command::Where, pending(), &mut devices).await);
    assert_eq!(start.elapsed(), Duration::from_secs(3));
    assert!(devices.speech[0].contains("too long"));
    assert!(
        reader
            .run(
                Command::Help,
                async { panic!("help opened the desktop") },
                &mut devices
            )
            .await
    );
    assert!(devices.speech.join(" ").contains("resume reading"));
    assert!(parse("please repeat and click send").is_none());
}

#[tokio::test(start_paused = true)]
async fn duplicate_focus_is_coalesced_but_new_state_and_repeat_are_announced() {
    let mut reader = Session::default();
    let mut devices = Devices::default();
    let mut doc = editor();
    for _ in 0..3 {
        ask(&mut reader, &mut devices, &doc, "where am i").await;
    }
    assert_eq!(devices.speech.len(), 1);
    doc.state = "read only".into();
    ask(&mut reader, &mut devices, &doc, "where am i").await;
    ask(&mut reader, &mut devices, &doc, "repeat").await;
    assert_eq!(devices.speech.len(), 3);
    assert_eq!(devices.speech[1], devices.speech[2]);
    assert!(devices.speech[1].contains("read only"));
}
