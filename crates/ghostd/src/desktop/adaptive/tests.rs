//! Deterministic tests for adaptive desktop input, scanning, preferences,
//! accessible feedback, and a voice-only end-to-end task on a simulated clock
//! (ADR 0082, #241). No real desktop, microphone or speaker.

use std::collections::BTreeSet;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use super::super::targets::{Candidate, Choice, Outcome};
use super::super::worker::ObservationId;
use super::*;

fn obs(generation: u128, revision: u64) -> ObservationId {
    serde_json::from_str(&format!(
        r#"{{"generation":{generation},"revision":{revision}}}"#
    ))
    .unwrap()
}

fn button(number: u64, name: &str) -> Choice {
    Choice {
        number,
        target: Candidate {
            object: format!("obj-{number}"),
            modal: None,
            name: name.into(),
            role: "button".into(),
            verbs: BTreeSet::from(["click".into()]),
            visible: true,
            enabled: true,
            label_for: None,
        },
        labels: BTreeSet::new(),
    }
}

fn control_with_role(number: u64, name: &str, role: &str, verb: &str) -> Choice {
    Choice {
        number,
        target: Candidate {
            object: format!("obj-{number}"),
            modal: None,
            name: name.into(),
            role: role.into(),
            verbs: BTreeSet::from([verb.into()]),
            visible: true,
            enabled: true,
            label_for: None,
        },
        labels: BTreeSet::new(),
    }
}

fn ms(v: u64) -> Duration {
    Duration::from_millis(v)
}

#[test]
fn preferences_validation_and_atomic_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let path = AdaptivePreferences::path_in(dir.path());
    assert!(AdaptivePreferences::load_file(&path).unwrap().is_none());

    let mut prefs = AdaptivePreferences {
        enabled: true,
        ..Default::default()
    };
    prefs.aliases.next = vec!["hop".into(), "next".into()];
    prefs.aliases.pick = vec!["tap".into()];
    prefs.endpoint.vad_stop_secs = 2.4;
    prefs.scan.pace_ms = 2_000;
    prefs.scan.group_size = 5;

    prefs.save_file(&path).unwrap();
    assert!(!path.with_extension("json.tmp").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "preferences file must be owner-only");
    }

    let loaded = AdaptivePreferences::load_file(&path)
        .unwrap()
        .expect("saved preferences should load");
    assert_eq!(loaded, prefs);

    let ctrl = AdaptiveController::load_or_default(dir.path());
    assert!(ctrl.enabled());
    assert_eq!(ctrl.endpoint_timing().vad_stop_secs, 2.4);

    // Table of invalid preference mutations; every one must fail validation.
    type Mutation = Box<dyn FnOnce(&mut AdaptivePreferences)>;
    let cases: Vec<(&str, Mutation)> = vec![
        ("unsupported_version", Box::new(|p| p.version = 99)),
        ("empty_stop_aliases", Box::new(|p| p.aliases.stop.clear())),
        (
            "stop_reassigned_to_next",
            Box::new(|p| p.aliases.next.push("Stop!".into())),
        ),
        (
            "alias_collision",
            Box::new(|p| {
                p.aliases.next = vec!["go".into()];
                p.aliases.pick = vec!["GO".into()];
            }),
        ),
        (
            "reserved_dictation_opening",
            Box::new(|p| p.aliases.pick.push("write this".into())),
        ),
        (
            "alias_too_many_words",
            Box::new(|p| p.aliases.next.push("one two three four".into())),
        ),
        (
            "alias_empty_after_norm",
            Box::new(|p| p.aliases.back.push("!!!".into())),
        ),
        (
            "nan_endpoint_stop",
            Box::new(|p| p.endpoint.vad_stop_secs = f32::NAN),
        ),
        (
            "endpoint_stop_too_high",
            Box::new(|p| p.endpoint.vad_stop_secs = 25.0),
        ),
        ("pace_too_fast", Box::new(|p| p.scan.pace_ms = 100)),
        ("group_size_one", Box::new(|p| p.scan.group_size = 1)),
        (
            "all_feedback_disabled",
            Box::new(|p| {
                p.feedback.speech = false;
                p.feedback.enlarged_text = false;
                p.feedback.audible_cues = false;
            }),
        ),
        (
            "sounds_enabled_empty_bindings",
            Box::new(|p| {
                p.sounds.enabled = true;
                p.sounds.bindings.clear();
            }),
        ),
    ];

    for (label, mutate) in cases {
        let mut bad = AdaptivePreferences::default();
        mutate(&mut bad);
        assert!(
            bad.validate().is_err(),
            "expected invalid preferences for case {label}"
        );
    }

    // Unknown fields and oversized files must be rejected.
    for unknown in [
        r#"{"version":1,"mystery_option":true}"#,
        r#"{"version":1,"feedback":{"mystery_option":true}}"#,
        r#"{"version":1,"scan":{"braille":true}}"#,
    ] {
        assert!(
            AdaptivePreferences::from_json_str(unknown).is_err(),
            "unknown field must fail deny_unknown_fields: {unknown}"
        );
    }
    let huge = " ".repeat(prefs::MAX_PREFS_BYTES + 16);
    assert!(
        matches!(
            AdaptivePreferences::from_json_str(&huge),
            Err(PrefsError::FileTooLarge)
        ),
        "oversized JSON must fail FileTooLarge"
    );
}

#[test]
fn a_file_with_retired_hardware_settings_still_loads() {
    // adaptive.json written while Ghost offered switch, dwell, eye-tracker and
    // braille output: those keys are ignored and everything else is kept.
    let cases = [
        (
            "switch_and_dwell",
            r#"{"version":1,"enabled":true,
                "switch":{"mode":"step_single_switch","debounce_ms":40,"hold_ms":700,"emergency_stop_hold_ms":2000},
                "dwell":{"enabled":false,"dwell_ms":900,"cooldown_ms":500}}"#,
        ),
        (
            "eye_tracker",
            r#"{"version":1,"enabled":true,"eye_tracker":{"enabled":true}}"#,
        ),
        (
            "braille_feedback",
            r#"{"version":1,"enabled":true,
                "feedback":{"speech":true,"enlarged_text":true,"text_scale_pt":28,"high_contrast":true,
                            "audible_cues":true,"cue_volume":0.25,"braille":true,"braille_width":40}}"#,
        ),
        (
            "invalid_legacy_values_are_not_checked",
            r#"{"version":1,"enabled":true,"switch":{"hold_ms":1},"feedback":{"braille_width":2}}"#,
        ),
    ];
    for (label, raw) in cases {
        let loaded = AdaptivePreferences::from_json_str(raw)
            .unwrap_or_else(|e| panic!("{label}: legacy file must load, got {e}: {raw}"));
        assert!(loaded.enabled, "{label}: other settings kept: {raw}");
        assert_eq!(
            loaded.feedback,
            FeedbackPreferences::default(),
            "{label}: {raw}"
        );
        let saved = loaded.to_json_pretty().unwrap();
        for retired in ["switch", "dwell", "eye_tracker", "braille"] {
            assert!(
                !saved.contains(retired),
                "{label}: {retired:?} must be dropped on save: {saved}"
            );
        }
    }

    // A legacy file on disk loads through the controller instead of falling
    // back to defaults.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        AdaptivePreferences::path_in(dir.path()),
        r#"{"version":1,"enabled":true,"switch":{"mode":"two_switch"},"dwell":{"enabled":true}}"#,
    )
    .unwrap();
    assert!(AdaptiveController::load_or_default(dir.path()).enabled());

    // Adaptive stays off by default.
    assert!(!AdaptivePreferences::default().enabled);
}

#[test]
fn spoken_aliases_and_shared_background_speech_guard() {
    let mut prefs = AdaptivePreferences {
        enabled: true,
        ..Default::default()
    };
    prefs.aliases.next = vec!["hop".into(), "next".into()];
    prefs.aliases.pick = vec!["tap".into()];
    prefs.aliases.back = vec!["undo".into()];
    prefs.aliases.stop = vec!["halt".into(), "stop".into()];
    prefs.endpoint.background_speech_guard = true;
    prefs.endpoint.background_speech_margin_db = 10.0;

    let ctrl = AdaptiveController::new(prefs.clone());

    let accepted = [
        ("hop", SelectionCommand::Next),
        ("Ghost, tap!", SelectionCommand::Pick),
        ("Hey Ghost, please undo", SelectionCommand::Back),
        ("Halt please.", SelectionCommand::Stop),
        ("OK Ghost, pause scan", SelectionCommand::PauseScan),
        ("resume scan", SelectionCommand::ResumeScan),
    ];
    for (words, expected) in accepted {
        let ev = ctrl
            .match_spoken(words, UtteranceMeta::clean(ms(2_000)))
            .unwrap_or_else(|e| panic!("expected {expected:?} for {words:?}, got {e:?}"));
        assert_eq!(ev.command, expected, "{words:?}");
        assert_eq!(ev.source, InputSource::SpokenAlias, "{words:?}");
    }

    // Shared background speech: sentences containing command words never match.
    for background in [
        "we should hop on a call",
        "she said ghost stop",
        "please tap the link tomorrow",
        "do not go back there",
        "write this stop now",
    ] {
        assert_eq!(
            ctrl.match_spoken(background, UtteranceMeta::clean(ms(3_000))),
            Err(SpokenRejection::NoAliasMatch),
            "background sentence must not match: {background:?}"
        );
    }

    // Quiet roommate saying exact alias ("hop" / "tap") 18 dB below operator.
    let quiet_room = UtteranceMeta {
        began: ms(4_000),
        recognized: ms(4_300),
        level_dbfs: Some(-42.0),
        operator_dbfs: Some(-24.0),
        while_speaking: false,
        accept_after: ms(1_000),
    };
    for alias in ["hop", "tap", "undo"] {
        assert_eq!(
            ctrl.match_spoken(alias, quiet_room),
            Err(SpokenRejection::BackgroundSpeech),
            "quiet background speaker must be rejected for {alias:?}"
        );
    }

    // Operator speaking at normal margin (-28 dBFS vs -24 dBFS) passes.
    let operator_meta = UtteranceMeta {
        level_dbfs: Some(-28.0),
        ..quiet_room
    };
    assert_eq!(
        ctrl.match_spoken("hop", operator_meta).unwrap().command,
        SelectionCommand::Next
    );

    // Echo / while-speaking rejects Next/Pick, but Stop always cuts through.
    let during_speech = UtteranceMeta {
        began: ms(500),
        recognized: ms(900),
        level_dbfs: Some(-24.0),
        operator_dbfs: Some(-24.0),
        while_speaking: true,
        accept_after: ms(2_000),
    };
    assert_eq!(
        ctrl.match_spoken("tap", during_speech),
        Err(SpokenRejection::WhileSpeaking)
    );
    assert_eq!(
        ctrl.match_spoken("halt", during_speech).unwrap().command,
        SelectionCommand::Stop,
        "Stop must cut across speech"
    );

    // Operator with variable voice volume can disable the level guard.
    let mut variable_prefs = prefs;
    variable_prefs.endpoint.background_speech_guard = false;
    let variable_ctrl = AdaptiveController::new(variable_prefs);
    assert_eq!(
        variable_ctrl
            .match_spoken("tap", quiet_room)
            .unwrap()
            .command,
        SelectionCommand::Pick
    );
}

#[test]
fn long_pauses_never_require_a_timed_response() {
    // 1. Step-scan mode: 5-minute silent pauses between every step.
    let mut step_prefs = AdaptivePreferences {
        enabled: true,
        ..Default::default()
    };
    step_prefs.scan.auto_advance = false;
    step_prefs.scan.group_size = 3;
    step_prefs.scan.confirm_item_pick = true;

    let mut ctrl = AdaptiveController::new(step_prefs);
    let choices: Vec<Choice> = (1..=6).map(|n| button(n, &format!("Action {n}"))).collect();
    ctrl.offer_controls(obs(1, 1), &choices, ms(0));
    assert_eq!(ctrl.next_step_at(), None, "step-scan schedules no timer");
    assert!(ctrl.tick(Duration::from_secs(300)).is_none());

    // Wait 5 minutes, advance to group 2, wait 5 more minutes, enter group 2.
    let e1 = ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Next,
        InputSource::SpokenAlias,
        Duration::from_secs(300),
    ));
    assert!(matches!(
        e1.scan,
        ScanEffect::Updated(ScanView::Group { group_index: 1, .. })
    ));
    let e2 = ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Pick,
        InputSource::SpokenAlias,
        Duration::from_secs(600),
    ));
    assert!(matches!(
        e2.scan,
        ScanEffect::EnteredGroup(ScanView::Item {
            group_index: 1,
            item_index: 0,
            ..
        })
    ));

    // Pick item #4 -> pending confirmation -> wait 15 minutes -> still waiting!
    let e3 = ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Pick,
        InputSource::SpokenAlias,
        Duration::from_secs(605),
    ));
    assert!(matches!(e3.scan, ScanEffect::PendingConfirmation(_)));
    assert!(ctrl.tick(Duration::from_secs(1_505)).is_none());
    assert!(matches!(ctrl.view(), ScanView::Confirming { .. }));

    // Confirm after 15 minutes -> activates #4.
    let e4 = ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Pick,
        InputSource::SpokenAlias,
        Duration::from_secs(1_510),
    ));
    match e4.scan {
        ScanEffect::Activate {
            observation, item, ..
        } => {
            assert_eq!(observation, obs(1, 1));
            assert_eq!(item.number, 4);
        }
        other => panic!("expected Activate #4, got {other:?}"),
    }

    // 2. Auto-scan mode: pauses gently after idle cycles instead of timing out.
    let mut auto_prefs = AdaptivePreferences {
        enabled: true,
        ..Default::default()
    };
    auto_prefs.scan.auto_advance = true;
    auto_prefs.scan.pace_ms = 1_000;
    auto_prefs.scan.group_size = 3;
    auto_prefs.scan.max_idle_cycles = 2;

    let mut auto = AdaptiveController::new(auto_prefs.clone());
    auto.offer_controls(obs(2, 1), &choices, ms(0));

    // 2 groups * 2 cycles = 4 ticks -> pauses gently on tick 4.
    let mut saw_auto_pause = false;
    for step in 1..=4 {
        let eff = auto
            .tick(Duration::from_secs(step))
            .unwrap_or_else(|| panic!("expected auto-scan tick at {step}s"));
        if matches!(eff.scan, ScanEffect::AutoPaused(_)) {
            saw_auto_pause = true;
        }
    }
    assert!(
        saw_auto_pause,
        "auto-scan must gently pause after idle cycles"
    );
    assert!(auto.scanning(), "auto-pause must preserve active choices");
    assert_eq!(auto.next_step_at(), None);
    // 10 more minutes pass while paused: still preserved!
    assert!(auto.tick(Duration::from_secs(604)).is_none());
    let resumed = auto.apply(SelectionEvent::sequential(
        SelectionCommand::ResumeScan,
        InputSource::SpokenAlias,
        Duration::from_secs(605),
    ));
    assert!(matches!(
        resumed.scan,
        ScanEffect::PauseChanged { paused: false, .. }
    ));
    // Mistaken Pick on the parked group -> one Back -> auto-scan steps to
    // Group 2 after one pace.
    let entered = auto.apply(SelectionEvent::sequential(
        SelectionCommand::Pick,
        InputSource::SpokenAlias,
        Duration::from_secs(605) + ms(200),
    ));
    assert!(
        matches!(entered.scan, ScanEffect::EnteredGroup(_)),
        "{:?}",
        entered.scan
    );
    let back_to_g1 = auto.apply(SelectionEvent::sequential(
        SelectionCommand::Back,
        InputSource::SpokenAlias,
        Duration::from_secs(606),
    ));
    assert!(
        matches!(
            back_to_g1.scan,
            ScanEffect::Recovered(ScanView::Group { group_index: 0, .. })
        ),
        "{:?}",
        back_to_g1.scan
    );
    let stepped = auto
        .tick(Duration::from_secs(607))
        .expect("auto-scan should advance to Group 2 after one pace");
    assert!(
        matches!(
            stepped.scan,
            ScanEffect::Updated(ScanView::Group { group_index: 1, .. })
        ),
        "{:?}",
        stepped.scan
    );
}

#[test]
fn mistaken_selection_recovery_with_one_back() {
    let mut prefs = AdaptivePreferences {
        enabled: true,
        ..Default::default()
    };
    prefs.scan.group_size = 3;
    prefs.scan.confirm_item_pick = true;

    let mut ctrl = AdaptiveController::new(prefs);
    let choices = vec![
        button(1, "Open"),
        button(2, "Format"),
        button(3, "Print"),
        button(4, "Delete draft"),
        button(5, "Save draft"),
        button(6, "Send"),
    ];
    ctrl.offer_controls(obs(3, 1), &choices, ms(0));

    // Mistakenly enter Group 1 instead of Group 2.
    let entered = ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Pick,
        InputSource::SpokenAlias,
        ms(100),
    ));
    assert!(matches!(entered.scan, ScanEffect::EnteredGroup(_)));

    // ONE Back returns straight to Group 1 at group level.
    let recovered_group = ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Back,
        InputSource::SpokenAlias,
        ms(200),
    ));
    assert!(matches!(
        recovered_group.scan,
        ScanEffect::Recovered(ScanView::Group { group_index: 0, .. })
    ));
    assert_eq!(recovered_group.feedback.cue, Some(AudibleCue::Back));

    // Move to Group 2 and enter it.
    ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Next,
        InputSource::SpokenAlias,
        ms(300),
    ));
    ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Pick,
        InputSource::SpokenAlias,
        ms(400),
    ));

    // Accidentally pick #4 ("Delete draft") -> enters Confirming (NOT dispatched).
    let accidental = ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Pick,
        InputSource::SpokenAlias,
        ms(500),
    ));
    assert!(matches!(
        accidental.scan,
        ScanEffect::PendingConfirmation(ScanView::Confirming { ref item, .. }) if item.number == 4
    ));

    // ONE Back cancels the mistaken item pick and stays on #4.
    let recovered_item = ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Back,
        InputSource::SpokenAlias,
        ms(600),
    ));
    assert!(matches!(
        recovered_item.scan,
        ScanEffect::Recovered(ScanView::Item {
            group_index: 1,
            item_index: 0,
            ..
        })
    ));

    // Step to #5 ("Save draft") and confirm.
    ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Next,
        InputSource::SpokenAlias,
        ms(700),
    ));
    ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Pick,
        InputSource::SpokenAlias,
        ms(800),
    ));
    let activated = ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Pick,
        InputSource::SpokenAlias,
        ms(900),
    ));
    match activated.scan {
        ScanEffect::Activate { item, .. } => assert_eq!(item.number, 5),
        other => panic!("expected Save draft (#5), got {other:?}"),
    }

    // Uncertain outcome retires menu and never retries automatically.
    let uncertain = ctrl.on_action_outcome(Outcome::Uncertain);
    assert!(!ctrl.scanning());
    assert!(
        uncertain
            .spoken
            .as_deref()
            .unwrap()
            .contains("could not verify")
    );
    assert_eq!(uncertain.enlarged.as_ref().unwrap().headline, "Unverified");

    // ByRole grouping splits buttons vs links cleanly.
    let mut role_prefs = AdaptivePreferences::default();
    role_prefs.scan.grouping = GroupingStrategy::ByRole;
    role_prefs.scan.group_size = 2;
    let mut role_ctrl = AdaptiveController::new(role_prefs);
    let mixed = vec![
        control_with_role(1, "Save", "button", "click"),
        control_with_role(2, "Docs", "link", "activate"),
        control_with_role(3, "Send", "button", "click"),
    ];
    role_ctrl.offer_controls(obs(3, 2), &mixed, ms(0));
    match role_ctrl.view() {
        ScanView::Group {
            group_count, group, ..
        } => {
            assert_eq!(group_count, 2);
            assert!(group.label.starts_with("Buttons"), "{}", group.label);
            assert_eq!(group.items.len(), 2);
        }
        other => panic!("expected role group view, got {other:?}"),
    }
}

#[test]
fn failed_recognition_engine_keeps_choices_and_feedback() {
    let mut prefs = AdaptivePreferences {
        enabled: true,
        ..Default::default()
    };
    prefs.scan.confirm_item_pick = false;

    let mut ctrl = AdaptiveController::new(prefs);
    let choices = vec![button(1, "Cancel"), button(2, "Review draft")];
    ctrl.offer_controls(obs(4, 1), &choices, ms(0));

    // Speech recognizer crashes mid-menu.
    let alert = ctrl.on_recognition_failed("parakeet onnx\nsession unavailable");
    assert!(!ctrl.recognition_healthy());
    assert!(ctrl.scanning(), "active menu must survive STT failure");
    assert!(alert.speech_input_degraded);
    assert_eq!(alert.cue, Some(AudibleCue::Error));
    let spoken = alert.spoken.as_deref().unwrap();
    assert!(
        spoken.contains("Speech recognition is unavailable"),
        "{spoken:?}"
    );
    let card = alert.enlarged.as_ref().unwrap();
    assert_eq!(card.headline, "Speech recognition unavailable");
    assert!(
        !card.hint.contains('\n'),
        "reason must be sanitized: {:?}",
        card.hint
    );

    // Frames rendered while degraded say so; the kept choices still work
    // through the shared interface (here a non-speech sound source).
    let step = ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Next,
        InputSource::NonSpeechSound(NonSpeechSound::TongueClick),
        ms(100),
    ));
    assert!(step.feedback.speech_input_degraded);
    let headline = &step.feedback.enlarged.as_ref().unwrap().headline;
    assert!(headline.contains("#2 Review draft"), "{headline:?}");

    let recovered = ctrl.on_recognition_recovered();
    assert!(ctrl.recognition_healthy());
    assert!(!recovered.speech_input_degraded);
    assert!(ctrl.scanning(), "recovery keeps the active menu");

    let done = ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Pick,
        InputSource::SpokenAlias,
        ms(500),
    ));
    assert!(!done.feedback.speech_input_degraded);
    match done.scan {
        ScanEffect::Activate { item, source, .. } => {
            assert_eq!(item.number, 2);
            assert_eq!(source, InputSource::SpokenAlias);
        }
        other => panic!("expected activation of #2, got {other:?}"),
    }
}

#[test]
fn non_speech_sounds_and_named_numbers_drive_same_interface() {
    let mut prefs = AdaptivePreferences {
        enabled: true,
        ..Default::default()
    };
    prefs.sounds.enabled = true;
    prefs.sounds.min_confidence = 0.75;
    prefs.sounds.cooldown_ms = 250;
    prefs.scan.confirm_item_pick = false;

    let mut ctrl = AdaptiveController::new(prefs);
    let choices = vec![
        button(1, "One"),
        button(2, "Two"),
        control_with_role(3, "Read-only label", "label", "copy"),
    ];
    ctrl.offer_controls(obs(5, 1), &choices, ms(0));

    // Low confidence ignored.
    assert!(
        ctrl.on_non_speech(SoundDetection {
            sound: NonSpeechSound::TongueClick,
            confidence: 0.50,
            at: ms(100),
            while_speaking: false,
        })
        .is_none()
    );
    // Confident tongue click -> Next (#2).
    let eff = ctrl
        .on_non_speech(SoundDetection {
            sound: NonSpeechSound::TongueClick,
            confidence: 0.90,
            at: ms(200),
            while_speaking: false,
        })
        .expect("tongue click should advance");
    assert!(matches!(
        eff.scan,
        ScanEffect::Updated(ScanView::Item { item_index: 1, .. })
    ));
    // Bounce inside 250 ms cooldown ignored.
    assert!(
        ctrl.on_non_speech(SoundDetection {
            sound: NonSpeechSound::Pop,
            confidence: 0.95,
            at: ms(300),
            while_speaking: false,
        })
        .is_none()
    );
    // Hiss -> Stop cuts across cooldown and speech playback!
    let stop = ctrl
        .on_non_speech(SoundDetection {
            sound: NonSpeechSound::Hiss,
            confidence: 0.88,
            at: ms(320),
            while_speaking: true,
        })
        .expect("Hiss Stop must preempt");
    assert!(matches!(
        stop.scan,
        ScanEffect::Stopped {
            source: InputSource::NonSpeechSound(NonSpeechSound::Hiss),
            ..
        }
    ));

    // A directly named number picks that choice, or is refused safely.
    let cases = [(3, "not_activatable"), (99, "stale"), (2, "activate")];
    for (revision, (number, expected)) in (2u64..).zip(cases) {
        ctrl.offer_controls(obs(5, revision), &choices, ms(1_000));
        let eff = ctrl.apply(SelectionEvent::targeted(
            SelectionCommand::Pick,
            InputSource::SpokenAlias,
            number,
            ms(1_100),
        ));
        let ok = match (expected, &eff.scan) {
            ("not_activatable", ScanEffect::NotActivatable { item }) => item.number == number,
            ("stale", ScanEffect::StaleTarget { number: n }) => *n == number,
            (
                "activate",
                ScanEffect::Activate {
                    item,
                    source: InputSource::SpokenAlias,
                    ..
                },
            ) => item.number == number,
            _ => false,
        };
        assert!(
            ok,
            "number {number}: expected {expected}, got {:?}",
            eff.scan
        );
    }
}

#[test]
fn accessible_feedback_enlarged_and_audible_invariants() {
    let mut prefs = AdaptivePreferences {
        enabled: true,
        ..Default::default()
    };
    prefs.feedback.high_contrast = true;
    prefs.feedback.cue_volume = 0.30;

    // App text with control chars, ANSI escape, emoji, and newline injection.
    let hostile = Choice {
        number: 7,
        target: Candidate {
            object: "obj-7".into(),
            modal: None,
            name: "Review\n\x1b[31m🚀 draft\tnow".into(),
            role: "button".into(),
            verbs: BTreeSet::from(["click".into()]),
            visible: true,
            enabled: true,
            label_for: None,
        },
        labels: BTreeSet::new(),
    };

    for scale in [16u8, 36, 64] {
        prefs.feedback.text_scale_pt = scale;
        let mut ctrl = AdaptiveController::new(prefs.clone());
        let frame = ctrl.offer_controls(obs(6, 1), std::slice::from_ref(&hostile), ms(0));

        let card = frame.enlarged.as_ref().expect("enlarged text enabled");
        assert_eq!(card.scale_pt, scale, "scale={scale}");
        assert!(card.high_contrast, "scale={scale}");
        assert!(
            card.headline.contains("#7 Review"),
            "scale={scale}: {:?}",
            card.headline
        );
        let status = card.status_line();
        assert!(
            status.chars().count() <= 128,
            "scale={scale}: status line too long: {status:?}"
        );
        assert!(
            !status.chars().any(char::is_control),
            "scale={scale}: status line must be plain: {status:?}"
        );

        // Redacted Debug: raw app text must not leak into Debug representations.
        let dbg_frame = format!("{frame:?}");
        assert!(
            !dbg_frame.contains("Review"),
            "FeedbackFrame Debug leaked app text: {dbg_frame}"
        );
    }

    // Every audible cue synthesizes valid 24 kHz PCM bounded by cue_volume.
    let cues = [
        AudibleCue::StepGroup,
        AudibleCue::StepItem,
        AudibleCue::EnterGroup,
        AudibleCue::PendingConfirm,
        AudibleCue::Activated,
        AudibleCue::Back,
        AudibleCue::Paused,
        AudibleCue::Stop,
        AudibleCue::Error,
    ];
    for cue in cues {
        let pcm = synthesize_cue(cue, 0.25);
        assert!(!pcm.is_empty(), "{cue:?} empty");
        assert_eq!(pcm[0], 0, "{cue:?} should ramp cleanly from zero");
        let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!(
            peak > 1_000 && peak <= 8_300,
            "{cue:?} peak {peak} out of expected 0.25-scale band"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn synthetic_multi_step_task_completed_by_voice_through_the_multiplexer() {
    // Step-scan with confirmation; every event is a spoken alias forwarded
    // through `InputMultiplexer` the way the coordinator receives them.
    let mut prefs = AdaptivePreferences {
        enabled: true,
        ..Default::default()
    };
    prefs.scan.auto_advance = false;
    prefs.scan.group_size = 4;
    prefs.scan.confirm_item_pick = true;

    // Stage 0 (Editor): Group 1 (#1..#4), Group 2 (#5 Review draft, #6 Print)
    // Stage 1 (Modal after Review draft): #10 Save draft, #11 Keep editing, #12 Save draft
    // Stage 2 (Editor ready to send): #20 Save draft, #21 Send
    let editor_stage_0 = vec![
        button(1, "Open"),
        button(2, "Format"),
        button(3, "Bold"),
        button(4, "Italic"),
        button(5, "Review draft"),
        button(6, "Print"),
    ];
    let modal_stage_1 = vec![
        button(10, "Save draft"),
        button(11, "Keep editing"),
        button(12, "Save draft"),
    ];
    let editor_stage_2 = vec![button(20, "Save draft"), button(21, "Send")];

    use SelectionCommand::{Back, Next, Pick, Stop};
    let script = [
        // Stage 0: to Group 2, enter, pick #5, confirm.
        (Next, 100),
        (Pick, 500),
        (Pick, 1_600),
        (Pick, 2_700),
        // Stage 1: mistaken pick of #10, one Back cancels it, then #11.
        (Pick, 4_000),
        (Back, 5_200),
        (Next, 5_400),
        (Pick, 5_600),
        (Pick, 6_800),
        // Stage 2 after a 45-second fatigue pause: #21 Send.
        (Next, 52_000),
        (Pick, 53_000),
        (Pick, 54_500),
        // Stop is always local and unconditional.
        (Stop, 58_000),
    ];

    let (tx, rx) = tokio::sync::mpsc::channel(script.len());
    for (command, at) in script {
        tx.send(SelectionEvent::sequential(
            command,
            InputSource::SpokenAlias,
            ms(at),
        ))
        .await
        .unwrap();
    }
    drop(tx);

    let cancel = CancellationToken::new();
    let spoken = ChannelInput::new("spoken", InputSource::SpokenAlias, rx);
    let mut mux = InputMultiplexer::start(vec![Box::new(spoken)], &cancel);

    let mut ctrl = AdaptiveController::new(prefs);
    ctrl.offer_controls(obs(10, 1), &editor_stage_0, ms(0));

    let mut activated: Vec<(ObservationId, u64, String)> = Vec::new();
    let mut receipts = 0usize;
    let mut saw_stop_at = None;
    let mut saw_mistaken_recovery = false;

    while let Some(event) = mux.recv().await {
        assert_eq!(event.source, InputSource::SpokenAlias);
        let eff = ctrl.apply(event);
        match eff.scan {
            ScanEffect::Recovered(_) => {
                saw_mistaken_recovery = true;
            }
            ScanEffect::Activate {
                observation, item, ..
            } => {
                activated.push((observation, item.number, item.label.clone()));
                ctrl.on_action_outcome(Outcome::Done);
                match item.number {
                    5 => {
                        ctrl.offer_controls(obs(10, 2), &modal_stage_1, ms(3_600));
                    }
                    11 => {
                        ctrl.offer_controls(obs(10, 3), &editor_stage_2, ms(7_700));
                    }
                    21 => {
                        receipts += 1;
                    }
                    other => panic!("unexpected control activated: #{other}"),
                }
            }
            ScanEffect::Stopped { at, .. } => {
                saw_stop_at = Some(at);
                break;
            }
            _ => {}
        }
    }

    mux.shutdown().await;

    assert!(
        saw_mistaken_recovery,
        "must recover from accidental Save draft pick"
    );
    assert_eq!(
        activated,
        vec![
            (obs(10, 1), 5, "Review draft".into()),
            (obs(10, 2), 11, "Keep editing".into()),
            (obs(10, 3), 21, "Send".into()),
        ]
    );
    assert_eq!(receipts, 1, "exactly one mock receipt must be recorded");
    assert_eq!(saw_stop_at, Some(ms(58_000)), "Stop must arrive");
}

#[test]
fn existing_window_and_overlay_pages_work_through_same_scanner() {
    use super::super::{overlay, windows};

    let mut prefs = AdaptivePreferences {
        enabled: true,
        ..Default::default()
    };
    prefs.scan.confirm_item_pick = false;
    let mut ctrl = AdaptiveController::new(prefs);

    let window_menu = windows::Menu {
        places: vec![
            windows::Place {
                handle: "h1".into(),
                target: Some("h1".into()),
                app_id: Some("org.gnome.TextEditor.desktop".into()),
                workspace: Some(0),
                focused: true,
                dialog: false,
            },
            windows::Place {
                handle: "h2".into(),
                target: Some("h2".into()),
                app_id: Some("org.gnome.Nautilus.desktop".into()),
                workspace: Some(0),
                focused: false,
                dialog: false,
            },
        ],
        previous: Some("h2".into()),
    };
    let frame = ctrl.offer_windows(obs(20, 1), &window_menu, ms(0));
    let headline = &frame.enlarged.as_ref().unwrap().headline;
    assert!(headline.contains("#1 Text editor, current"), "{headline:?}");
    ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Next,
        InputSource::SpokenAlias,
        ms(100),
    ));
    let picked = ctrl.apply(SelectionEvent::sequential(
        SelectionCommand::Pick,
        InputSource::SpokenAlias,
        ms(200),
    ));
    match picked.scan {
        ScanEffect::Activate { kind, item, .. } => {
            assert_eq!(kind, MenuKind::Windows);
            assert_eq!(item.number, 2);
            assert_eq!(item.window_handle.as_deref(), Some("h2"));
        }
        other => panic!("expected window focus activation, got {other:?}"),
    }

    let page = overlay::Page {
        items: vec![overlay::Item {
            number: 9,
            name: "Approve".into(),
            role: "button".into(),
            verbs: vec!["click".into()],
        }],
        ..Default::default()
    };
    let page_frame = ctrl.offer_page(obs(20, 2), &page, ms(300));
    assert!(
        page_frame
            .enlarged
            .as_ref()
            .unwrap()
            .headline
            .contains("#9 Approve")
    );
}
