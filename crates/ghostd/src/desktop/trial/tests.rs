use std::os::unix::fs::PermissionsExt;

use super::*;

fn session(started: DateTime<Utc>) -> SessionId {
    let mut s = SessionId::of(std::process::id()).expect("this process in /proc");
    s.started = started;
    s
}

fn on(root: &Path) {
    write_switch(
        root,
        &Switch {
            on_at: Utc::now(),
            max_mb: DEFAULT_MAX_MB,
        },
    )
    .unwrap();
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn draft(words: &str, start: u64, end: u64) -> Draft {
    let mut d = Draft {
        start_ns: start,
        end_ns: end,
        route: "natural".into(),
        ..Default::default()
    };
    d.heard.words = words.into();
    d
}

#[test]
fn the_folder_is_under_the_state_home_or_the_home() {
    for (state, home, want) in [
        (Some("/s"), Some("/h"), Some("/s/ghost-desktop/trace")),
        (
            None,
            Some("/h"),
            Some("/h/.local/state/ghost-desktop/trace"),
        ),
        // A relative XDG_STATE_HOME is ignored, as the spec says.
        (
            Some("rel"),
            Some("/h"),
            Some("/h/.local/state/ghost-desktop/trace"),
        ),
        (None, None, None),
    ] {
        let got = root_from(|k| match k {
            "XDG_STATE_HOME" => state.map(str::to_owned),
            "HOME" => home.map(str::to_owned),
            _ => None,
        });
        assert_eq!(got, want.map(PathBuf::from), "{state:?} {home:?}");
    }
}

#[test]
fn the_switch_is_private_and_a_new_session_starts_with_it_off() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trace");
    on(&root);
    assert_eq!(mode(&root), 0o700);
    assert_eq!(mode(&root.join(SWITCH)), 0o600);
    // A session that began before the switch keeps it (a daemon restart).
    let mut t = Trial::new(
        root.clone(),
        session(Utc::now() - chrono::Duration::hours(1)),
    );
    assert_eq!(t.poll(), Change::TurnedOn);
    assert_eq!(mode(&t.session_dir()), 0o700);
    assert_eq!(mode(&t.session_dir().join(FRAMES)), 0o700);
    // A session that began after it: the switch was an ended session's.
    let later = Trial::new(
        root.clone(),
        session(Utc::now() + chrono::Duration::hours(1)),
    );
    assert!(read_switch(&root).is_none());
    assert!(!later.active());
}

#[test]
fn off_and_on_follow_the_file_and_off_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trace");
    let mut t = Trial::new(root.clone(), session(Utc::now()));
    assert_eq!(t.poll(), Change::Same);
    assert!(t.write(draft("not kept", 1, 2)).is_none());
    assert!(!root.exists(), "off leaves no folder behind");
    on(&root);
    assert_eq!(t.poll(), Change::TurnedOn);
    assert_eq!(t.write(draft("kept", 1, 2)), Some(1));
    t.sync();
    remove_switch(&root);
    assert_eq!(t.poll(), Change::TurnedOff);
    assert!(t.write(draft("after off", 3, 4)).is_none());
    t.sync();
    let kept = show::records(&t.session_dir());
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0]["heard"]["words"], "kept");
    assert_eq!(mode(&t.session_dir().join(RECORDS)), 0o600);
}

#[test]
fn a_flag_marks_the_previous_request_and_numbers_survive_a_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trace");
    on(&root);
    let s = session(Utc::now() - chrono::Duration::minutes(5));
    let mut t = Trial::new(root.clone(), s.clone());
    t.poll();
    assert!(t.flag_last().is_none(), "nothing to flag yet");
    t.write(draft("first", 1, 2));
    t.write(draft("second", 3, 4));
    assert_eq!(t.flag_last(), Some(2));
    t.sync();
    // The daemon restarts within the same session.
    let mut again = Trial::new(root.clone(), s);
    again.poll();
    assert_eq!(again.write(draft("third", 5, 6)), Some(3));
    again.sync();
    let kept = show::records(&again.session_dir());
    let flagged: Vec<_> = kept
        .iter()
        .filter(|r| r["flagged"] == true)
        .map(|r| r["id"].clone())
        .collect();
    assert_eq!(flagged, [json!(2)]);
}

#[test]
fn a_protected_field_withholds_words_and_frames_and_passwords_are_redacted() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trace");
    on(&root);
    let mut t = Trial::new(
        root.clone(),
        session(Utc::now() - chrono::Duration::minutes(1)),
    );
    t.poll();
    ghost_core::redact::also_redact(
        "desktop-trace-test",
        [(
            "TRACE_TEST_TOKEN".to_string(),
            "vault-value-8c1f9d27".to_string(),
        )],
    );
    // The worker's marker for a look it did not keep a picture of: the second
    // request used that view (taken while the person was still speaking).
    std::fs::write(
        t.session_dir()
            .join(FRAMES)
            .join(format!("look-4-1-110.{WITHHELD}")),
        "a password or PIN field had the keyboard",
    )
    .unwrap();
    t.write(draft("paste vault-value-8c1f9d27 here", 1, 100));
    let mut secret = draft("my code is 493817", 120, 200);
    secret
        .seen
        .push(json!({"source": "look", "view": 4, "words": ["493817"]}));
    t.write(secret);
    t.sync();
    let kept = show::records(&t.session_dir());
    assert_eq!(
        kept[0]["heard"]["words"],
        "paste [password: TRACE_TEST_TOKEN] here"
    );
    let text = kept[1].to_string();
    assert!(!text.contains("493817"), "{text}");
    assert_eq!(kept[1]["heard"]["words"], "[withheld]");
    assert_eq!(kept[1]["route"], "natural", "kinds stay readable");
    assert!(kept[1]["withheld"].as_str().unwrap().contains("password"));
}

#[test]
fn the_focused_field_decides_what_is_withheld() {
    for (protected, purpose, hint, withheld) in [
        (false, 0, 0, false),
        (true, 0, 0, true),
        (false, purpose::PASSWORD, 0, true),
        (false, purpose::PIN, 0, true),
        (false, 0, purpose::SENSITIVE_DATA, true),
        (false, 0, purpose::HIDDEN_TEXT, true),
        // No one-time-code purpose exists: a digits or number field stands in.
        (false, purpose::DIGITS, 0, true),
        (false, purpose::NUMBER, 0, true),
        // Email, URL, terminal: kept.
        (false, 6, 0, false),
        (false, 5, 0, false),
        (false, 13, 0, false),
    ] {
        assert_eq!(
            withholds(protected, purpose, hint).is_some(),
            withheld,
            "{protected} {purpose} {hint}"
        );
    }
}

#[test]
fn the_cap_drops_the_oldest_requests_and_their_frames_first() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trace");
    let old = root.join("2026-01-01T000000-1");
    private_dir(&old.join(FRAMES)).unwrap();
    std::fs::write(old.join(FRAMES).join("look-1-1-5.png"), vec![0u8; 600_000]).unwrap();
    write_switch(
        &root,
        &Switch {
            on_at: Utc::now(),
            max_mb: 1,
        },
    )
    .unwrap();
    let mut t = Trial::new(
        root.clone(),
        session(Utc::now() - chrono::Duration::minutes(1)),
    );
    t.poll();
    let frames = t.session_dir().join(FRAMES);
    for i in 0..4u64 {
        std::fs::write(
            frames.join(format!("after-click-1-{}.png", i * 10 + 5)),
            vec![0u8; 300_000],
        )
        .unwrap();
        t.write(draft(&format!("request {i}"), i * 10, i * 10 + 9));
        t.sync();
    }
    assert!(!old.exists(), "an earlier session goes first");
    let kept = show::records(&t.session_dir());
    assert!(size_of(&root) <= 1024 * 1024, "{}", size_of(&root));
    assert!(!kept.is_empty() && kept.len() < 4, "{}", kept.len());
    assert_eq!(
        kept.last().unwrap()["heard"]["words"],
        "request 3",
        "the newest stays"
    );
    let first_kept = kept[0]["start_ns"].as_u64().unwrap();
    for e in std::fs::read_dir(&frames).unwrap().flatten() {
        let ns = frame_ns(&e.file_name().to_string_lossy()).unwrap();
        assert!(ns >= first_kept, "a dropped request's frame stayed: {ns}");
    }
}

fn trace(kind: &str, outcome: &str, said: &str, input_ns: u64) -> Value {
    json!({"kind": kind, "outcome": outcome, "said": said, "input_ns": input_ns,
           "final_ns": 1_000_000_000u64, "feedback_ns": 1_400_000_000u64, "jev": []})
}

#[test]
fn the_reader_names_the_failing_stage_first() {
    let worked = json!({"id": 1, "at": "2026-12-17T12:00:01Z", "route": "natural",
        "heard": {"words": "open the calculator"},
        "traces": [trace("open", "Verified", "", 5)],
        "shown": {"line": "", "kind": "visible success"}});
    let silent = json!({"id": 2, "at": "2026-12-17T12:00:05Z", "route": "natural",
        "heard": {"words": "make it nicer"},
        "understood": [{"words": "make it nicer", "offered": [],
            "why": "no reviewed procedure was offered for these words"}],
        "traces": [trace("intent", "Refused", "", 0)],
        "shown": {"line": "", "kind": "visible success"}});
    let refused = json!({"id": 3, "at": "2026-12-17T12:00:09Z", "route": "natural",
        "heard": {"words": "click export"},
        "seen": [{"source": "look", "view": 7, "labels": 12, "readings": 30}],
        "traces": [trace("click", "Refused", "I can't find Export.", 0)],
        "shown": {"line": "I can't find Export.", "kind": "note"}});
    let unverified = json!({"id": 4, "at": "2026-12-17T12:00:12Z", "route": "natural",
        "heard": {"words": "save"},
        "traces": [trace("click", "Unverified", "I clicked Save once.", 5)],
        "shown": {"line": "I clicked Save once.", "kind": "note"}, "flagged": true});
    for (r, stage, kind) in [
        (&worked, "none", "worked"),
        (&silent, "understood", "ended in silence"),
        (&refused, "done", "could not find or do it"),
        (&unverified, "verified", "did it but could not verify"),
    ] {
        let v = show::verdict(r);
        assert_eq!((v.stage, v.kind), (stage, kind), "{r}");
    }
    let tmp = tempfile::tempdir().unwrap();
    let block = show::block(tmp.path(), &silent);
    assert!(
        block.starts_with(
            "#2 12:00:05  FAILED at understood: ended in silence (no reviewed procedure"
        ),
        "{block}"
    );
    assert!(show::block(tmp.path(), &unverified).contains("FLAGGED WRONG; failed at verified"));
}

#[test]
fn the_command_turns_it_on_off_shows_and_clears() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trace");
    let run = |args: &[&str]| {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = cli::run(&args, &root, true, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    };
    assert_eq!(run(&["status"]).1.lines().next(), Some("off"));
    let (code, out, _) = run(&["on", "--max-mb", "64"]);
    assert_eq!(code, 0);
    assert!(
        out.contains("until you run `ghostd desktop-trace off` or the session ends"),
        "{out}"
    );
    assert_eq!(read_switch(&root).unwrap().max_mb, 64);
    assert_eq!(run(&["on", "--max-mb", "1"]).0, 2, "too small a bound");
    let mut t = Trial::new(
        root.clone(),
        session(Utc::now() - chrono::Duration::minutes(1)),
    );
    t.poll();
    t.write(draft("open files", 1, 2));
    t.sync();
    let (_, shown, _) = run(&["show", "--last", "5"]);
    assert!(shown.contains("\"open files\""), "{shown}");
    let (_, json, _) = run(&["show", "--json"]);
    let v: Value = serde_json::from_str(json.lines().next().unwrap()).unwrap();
    assert!(v["verdict"]["stage"].is_string());
    assert_eq!(run(&["show", "--flagged"]).1.trim(), "No requests kept.");
    assert_eq!(run(&["off"]).0, 0);
    assert!(read_switch(&root).is_none());
    assert_eq!(run(&["clear"]).0, 0);
    assert!(!root.exists());
    assert_eq!(run(&["sideways"]).0, 2);
}

/// The trace is a store of its own: its code writes no log line, sends no
/// event, keeps nothing in the audit or the database and reaches no network.
#[test]
fn the_trace_code_reaches_no_log_event_audit_store_or_network() {
    for (name, source) in [
        ("mod.rs", include_str!("mod.rs")),
        ("show.rs", include_str!("show.rs")),
        ("cli.rs", include_str!("cli.rs")),
        (
            "coordinator/desk/trace.rs",
            include_str!("../coordinator/desk/trace.rs"),
        ),
    ] {
        let code = source.split("#[cfg(test)]\nmod tests").next().unwrap();
        for forbidden in [
            "tracing::",
            "info!(",
            "warn!(",
            "debug!(",
            "eprintln!",
            "println!",
            ".audit",
            "events",
            "reqwest",
            "ghost_reports",
            "record_desktop_action",
            "TcpStream",
        ] {
            assert!(!code.contains(forbidden), "{name} uses {forbidden}");
        }
    }
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Only the operator's command, the session's coordinator and the seat
/// worker reach the trace. No tool of Ghost's own app, route of the control
/// API, phone route or outside client names it, so none can turn it on, read
/// it or learn it exists.
#[test]
fn the_trace_is_reached_by_no_tool_route_or_client() {
    let api = serde_json::to_string(&ghost_api::openapi::document()).unwrap();
    for word in [
        "desktop-trace",
        "desktop_trace",
        "trial trace",
        "ghost-desktop/trace",
    ] {
        assert!(!api.contains(word), "the control API names {word}");
    }
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let allowed = [
        "ghostd/src/main.rs",
        "ghostd/src/desktop/mod.rs",
        "ghostd/src/desktop/coordinator.rs",
        "ghostd/src/desktop/coordinator/desk.rs",
        "ghostd/src/desktop/coordinator/desk/trace.rs",
        "ghostd/src/desktop/worker/desk.rs",
        // The lab rig (a test build only): GHOST_E2E_DESKTOP_TRACE.
        "ghostd/src/desktop/coordinator/e2e.rs",
        // The uninstall list names the folder (`ghostd uninstall`).
        "ghost-core/src/leftovers.rs",
        "ghost-core/src/leftovers_tests.rs",
        // The test that no tool of Ghost's own app names it.
        "ghost-core/src/ghost_app/wide_tests.rs",
    ];
    let mut files = Vec::new();
    rust_files(crates, &mut files);
    for file in files {
        let rel = file
            .strip_prefix(crates)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        if rel.starts_with("ghostd/src/desktop/trial/") || allowed.contains(&rel.as_str()) {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        for word in [
            "desktop::trial",
            "trial::",
            "desktop-trace",
            "ghost-desktop/trace",
            "desk::trace",
            "trace::Recorder",
        ] {
            assert!(!text.contains(word), "{rel} reaches the trace ({word})");
        }
    }
}

#[test]
fn a_name_like_word_is_evidence_with_its_place() {
    for (words, want) in [
        ("Ghost, open files.", Some(("Ghost", 1, true))),
        ("Go stop dictating.", None),
        ("Gost stop dictating.", Some(("Gost", 1, false))),
        ("Open the ghost's notes", Some(("ghost's", 3, true))),
        ("Hey host, save it.", Some(("host", 2, false))),
        ("Open the calculator.", None),
        ("Most of it.", None),
    ] {
        let got = name_heard(words).map(|n| (n.word, n.position, n.exact));
        assert_eq!(got, want.map(|(w, p, e)| (w.to_owned(), p, e)), "{words}");
    }
}

#[test]
fn a_look_frame_belongs_by_its_view_and_its_time() {
    let s = 100 * EARLY_LOOK_NS;
    let e = s + 5_000_000_000;
    for (name, want) in [
        // An action's frame during the request.
        (format!("after-click-3-{}.png", s + 1), true),
        (format!("after-click-3-{}.png", e + 1), false),
        // A look the request used, taken while the person spoke.
        (format!("look-7-3-{}.png", s - 1_000_000_000), true),
        // The same view number from an earlier worker, long before.
        (format!("look-7-3-{}.png", s - 2 * EARLY_LOOK_NS), false),
        // A look the request did not use.
        (format!("look-8-3-{}.png", s + 1), false),
        (format!("look-7-3-{}.{WITHHELD}", s + 1), true),
    ] {
        assert_eq!(belongs(&name, s, e, &[7]), want, "{name}");
    }
}
