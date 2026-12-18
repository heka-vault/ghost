use std::os::unix::fs::PermissionsExt;

use super::*;

fn session(started: DateTime<Utc>) -> SessionId {
    let mut s = SessionId::of(std::process::id()).expect("this process in /proc");
    s.started = started;
    s
}

/// This test process's session key: every `session(..)` here shares it.
fn key() -> String {
    session(Utc::now()).key()
}

fn on(root: &Path) {
    write_switch(
        root,
        &Switch {
            on_at: Utc::now(),
            max_mb: DEFAULT_MAX_MB,
            session: Some(key()),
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
    // The session the switch names keeps it (a daemon restart), whatever the
    // clocks say: here its start is stamped an hour after the switch.
    let mut t = Trial::new(
        root.clone(),
        session(Utc::now() + chrono::Duration::hours(1)),
    );
    assert_eq!(t.poll(), Change::TurnedOn);
    assert_eq!(mode(&t.session_dir()), 0o700);
    assert_eq!(mode(&t.session_dir().join(FRAMES)), 0o700);
    // Another session (another process, another boot) removes it, whatever
    // the clocks say: here its start is stamped an hour before the switch.
    for other in [
        SessionId {
            pid: 1,
            ..session(Utc::now() - chrono::Duration::hours(1))
        },
        SessionId {
            boot: "another-boot".into(),
            ..session(Utc::now() - chrono::Duration::hours(1))
        },
    ] {
        on(&root);
        let later = Trial::new(root.clone(), other.clone());
        assert!(read_switch(&root).is_none(), "{other:?}");
        assert!(!later.active());
    }
    // A switch turned on with no session running names none: off next time.
    write_switch(
        &root,
        &Switch {
            on_at: Utc::now(),
            max_mb: DEFAULT_MAX_MB,
            session: None,
        },
    )
    .unwrap();
    let mut mine = Trial::new(root.clone(), session(Utc::now()));
    assert!(read_switch(&root).is_none());
    assert_eq!(mine.poll(), Change::Same);
    assert!(!SessionId::alive("another-boot:1:1"));
    assert!(SessionId::alive(&key()));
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
            session: Some(key()),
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
            frames.join(format!("after-click-1-{}.{PENDING}", i * 10 + 5)),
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
    // The installed session's ununderstood sentence: looks, a drawing and the
    // trace's own question, nothing done, nothing shown.
    let ununderstood = json!({"id": 5, "at": "2026-12-17T12:00:15Z", "route": "natural",
        "heard": {"words": "make the purple elephant dance on the ceiling"},
        "done": [{"request": "look focused"}, {"request": "answer", "detail": "Begin"},
                 {"request": "trace moment", "outcome": "Verified"}],
        "traces": [],
        "shown": {"line": "", "kind": "visible success"}});
    for (r, stage, kind) in [
        (&ununderstood, "understood", "ended in silence"),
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
        let code = cli::run(&args, &root, Some(key()), &mut out, &mut err);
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

/// The text of `source` from `from` up to `to`, which must both be there.
fn between<'a>(name: &str, source: &'a str, from: &str, to: &str) -> &'a str {
    let i = source
        .find(from)
        .unwrap_or_else(|| panic!("{name}: {from}"));
    let j = source[i..]
        .find(to)
        .unwrap_or_else(|| panic!("{name}: {to}"));
    &source[i..i + j]
}

/// The trace is a store of its own: no code of it, wherever it lives, writes
/// a log line or to stderr, sends an event, keeps anything in the audit, the
/// store or the journal, or reaches the network.
#[test]
fn the_trace_code_reaches_no_log_event_audit_store_or_network() {
    let worker = include_str!("../worker/desk.rs");
    let desk = include_str!("../../../ghostd/src/desktop/coordinator/desk.rs");
    let intent = include_str!("../../../ghostd/src/desktop/coordinator/desk/intent.rs");
    let main = include_str!("../../../ghostd/src/main.rs");
    let parts = [
        ("trial/mod.rs", include_str!("mod.rs")),
        ("trial/show.rs", include_str!("show.rs")),
        ("trial/cli.rs", include_str!("cli.rs")),
        (
            "coordinator/desk/trace.rs",
            include_str!("../../../ghostd/src/desktop/coordinator/desk/trace.rs"),
        ),
        (
            "worker/desk.rs: the picture hooks",
            between(
                "worker",
                worker,
                "/// The trial trace's frames folder",
                "fn plain_png(frame",
            ),
        ),
        (
            "worker/desk.rs: after an action",
            between(
                "worker",
                worker,
                "/// The trial trace after an action.",
                "/// Field areas of protected labels",
            ),
        ),
        (
            "coordinator/desk.rs: follow",
            between(
                "desk",
                desk,
                "/// Follow the operator's trace switch",
                "\n}\n",
            ),
        ),
        (
            "intent.rs: traced",
            between("intent", intent, "fn traced(", "fn unresolved("),
        ),
        (
            "main.rs: desktop_trace",
            between("main", main, "fn desktop_trace(", "\n}\n"),
        ),
    ];
    for (name, source) in parts {
        let code = source.split("#[cfg(test)]\nmod tests").next().unwrap();
        for forbidden in [
            "tracing::",
            "info!(",
            "warn!(",
            "debug!(",
            "error!(",
            "trace!(",
            "debug(format_args",
            "eprintln!",
            "eprint!",
            "println!",
            "std::io::stderr()",
            ".audit",
            "events",
            ".bus",
            "reqwest",
            "std::net",
            "TcpStream",
            "rusqlite",
            "store()",
            "ghost_reports",
            "record_desktop_action",
        ] {
            // The command's own terminal is where the operator reads it.
            if name == "trial/cli.rs" && forbidden == "std::io::stderr()" {
                continue;
            }
            assert!(!code.contains(forbidden), "{name} uses {forbidden}");
        }
    }
    // Every line in the listen loop that touches the recorder only calls it.
    for line in desk.lines().filter(|l| l.contains("rec.")) {
        assert!(
            !["tracing", "eprintln", "bus", "audit"]
                .iter()
                .any(|w| line.contains(w)),
            "{line}"
        );
    }
}

fn paired(fields: Vec<crate::compositor::Field>) -> std::sync::Arc<crate::capture::Frame> {
    crate::capture::Frame::for_test_paired(test_stamp(), vec![200; 8 * 8 * 4], fields)
}

fn test_stamp() -> crate::compositor::Stamp {
    crate::compositor::Stamp {
        output: 1,
        sequence: 1,
        epoch: 1,
        generation: 1,
        sample_ns: 1,
        commit: 1,
        origin: [0, 0],
        size: [8, 8],
        scale_milli: 1000,
        transform: 0,
        pointer: [0.0, 0.0],
    }
}

fn record_field(flags: u64, purpose: u32, hint: u32) -> crate::compositor::Field {
    crate::compositor::Field {
        surface: 7,
        flags,
        purpose,
        hint,
        scale_milli: 1000,
        visible: [0, 0, 8, 8],
        cursor: [0, 0, 1, 1],
    }
}

#[test]
fn the_field_records_of_the_moment_decide_and_unknown_fails_closed() {
    use crate::compositor::Field as F;
    let editing = F::TEXT_ENABLED;
    for (case, fields, withheld) in [
        ("unknown records", None, true),
        ("no field", Some(vec![]), false),
        (
            "a plain field",
            Some(vec![record_field(editing, 0, 0)]),
            false,
        ),
        (
            "a password field",
            Some(vec![record_field(editing | F::PROTECTED_INPUT, 8, 0)]),
            true,
        ),
        (
            "a PIN",
            Some(vec![record_field(editing, purpose::PIN, 0)]),
            true,
        ),
        (
            "digits (a one-time code?)",
            Some(vec![record_field(editing, purpose::DIGITS, 0)]),
            true,
        ),
        (
            "a number",
            Some(vec![record_field(editing, purpose::NUMBER, 0)]),
            true,
        ),
        (
            "sensitive text",
            Some(vec![record_field(editing, 0, purpose::SENSITIVE_DATA)]),
            true,
        ),
        (
            "a password manager, not typing",
            Some(vec![record_field(F::PROTECTED_APP, 0, 0)]),
            true,
        ),
        // A password box on screen that does not have the keyboard: its
        // pixels are painted over, the words are not about it.
        (
            "a password box not focused",
            Some(vec![record_field(F::PROTECTED_INPUT, 8, 0)]),
            false,
        ),
    ] {
        assert_eq!(
            fields_withhold(fields.as_deref()).is_some(),
            withheld,
            "{case}"
        );
    }
}

/// The worker's own picture hook: a picture only of a known, safe, current
/// moment; a marker for everything else; a marker it cannot write turns the
/// trace off.
#[test]
fn the_worker_keeps_a_picture_only_of_a_known_safe_moment() {
    use crate::compositor::Field as F;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trace");
    on(&root);
    let frames = root.join("session").join(FRAMES);
    private_dir(&frames).unwrap();
    let unpaired = crate::capture::Frame::for_test(test_stamp(), vec![200; 8 * 8 * 4], vec![]);
    for (what, frame, current, kept) in [
        (
            "safe",
            paired(vec![record_field(F::TEXT_ENABLED, 0, 0)]),
            true,
            PENDING,
        ),
        (
            "stale",
            paired(vec![record_field(F::TEXT_ENABLED, 0, 0)]),
            false,
            NOPICTURE,
        ),
        (
            "password",
            paired(vec![record_field(
                F::TEXT_ENABLED | F::PROTECTED_INPUT,
                8,
                0,
            )]),
            true,
            WITHHELD,
        ),
        (
            "code",
            paired(vec![record_field(F::TEXT_ENABLED, purpose::DIGITS, 0)]),
            true,
            WITHHELD,
        ),
        ("unpaired", unpaired, true, WITHHELD),
    ] {
        crate::worker::trial_hook_for_test(&frames, what, frame, current);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let names = loop {
            let names: Vec<String> = std::fs::read_dir(&frames)
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with(&format!("{what}-")) && !n.ends_with(".tmp"))
                .collect();
            if !names.is_empty() || std::time::Instant::now() > deadline {
                break names;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert_eq!(names.len(), 1, "{what}: {names:?}");
        assert!(names[0].ends_with(&format!(".{kept}")), "{what}: {names:?}");
    }
    // A marker that cannot be written: the trace turns itself off.
    let gone = root.join("gone").join(FRAMES);
    crate::worker::trial_hook_for_test(&gone, "lost", paired(vec![]), true);
    assert!(
        read_switch(&root).is_some(),
        "a safe picture needs no marker"
    );
    let gone = root.join("session-gone").join(FRAMES);
    crate::worker::trial_hook_for_test(
        &gone,
        "lost",
        paired(vec![record_field(
            F::TEXT_ENABLED | F::PROTECTED_INPUT,
            8,
            0,
        )]),
        true,
    );
    assert!(
        read_switch(&root).is_none(),
        "an unwritable marker turns it off"
    );
}

/// The writer publishes a pending picture only with a record written whole,
/// deletes a withheld record's pictures (one landing late too) and orphans.
#[test]
fn the_writer_publishes_or_deletes_the_workers_pictures() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trace");
    on(&root);
    let mut t = Trial::new(
        root.clone(),
        session(Utc::now() - chrono::Duration::minutes(1)),
    );
    t.poll();
    let frames = t.session_dir().join(FRAMES);
    let put = |name: &str| std::fs::write(frames.join(name), b"png").unwrap();
    put(&format!("after-click-1-15.{PENDING}"));
    put(&format!("after-type-1-35.{PENDING}"));
    put(&format!("after-type-1-36.{WITHHELD}"));
    put(&format!("look-9-1-5.{PENDING}"));
    t.write(draft("click it", 10, 20));
    let mut secret = draft("type it", 30, 40);
    secret.withheld = Some("a password or PIN field had the keyboard".into());
    t.write(secret);
    t.sync();
    // A picture of the withheld request lands late.
    put(&format!("after-type-1-38.{PENDING}"));
    t.sync();
    let mut names: Vec<String> = std::fs::read_dir(&frames)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "after-click-1-15.png".to_string(),
            format!("after-type-1-36.{WITHHELD}")
        ],
        "published, withheld and orphan pictures"
    );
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
        "ghost-desktop-seat/src/lib.rs",
        "ghost-desktop-seat/src/worker/desk.rs",
        // `seat::Request::TraceMoment`, the trace's question to the worker.
        "ghost-desktop-seat/src/seat.rs",
        // The lab check of the trace through the real seat worker.
        "ghost-desktop-seat/src/seat/trace_lab.rs",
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
        if rel.starts_with("ghost-desktop-seat/src/trial/") || allowed.contains(&rel.as_str()) {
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

fn names(dir: &Path) -> Vec<String> {
    let mut n: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    n.sort();
    n
}

/// A picture is published only once its record is appended, and a cut-off
/// record keeps none; after off nothing more is flagged or published.
#[test]
fn a_picture_is_published_only_with_its_record() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trace");
    on(&root);
    let mut t = Trial::new(
        root.clone(),
        session(Utc::now() - chrono::Duration::minutes(1)),
    );
    t.poll();
    let frames = t.session_dir().join(FRAMES);
    // The records file cannot be appended to (a full disk, say).
    std::fs::create_dir(t.session_dir().join(RECORDS)).unwrap();
    std::fs::write(frames.join(format!("after-click-1-15.{PENDING}")), b"png").unwrap();
    t.write(draft("click it", 10, 20));
    t.sync();
    assert_eq!(
        names(&frames),
        Vec::<String>::new(),
        "no record, no picture"
    );
    std::fs::remove_dir(t.session_dir().join(RECORDS)).unwrap();
    // A cut-off record keeps no picture, its stretched end claims none.
    std::fs::write(frames.join(format!("after-click-1-35.{PENDING}")), b"png").unwrap();
    let mut cut = draft("cut off", 30, 40);
    cut.interrupted = true;
    t.write(cut);
    t.sync();
    assert_eq!(
        names(&frames),
        Vec::<String>::new(),
        "a cut-off record's picture"
    );
    // Off: a flag and a late picture of a written record go nowhere.
    std::fs::write(frames.join(format!("after-click-1-55.{PENDING}")), b"png").unwrap();
    t.write(draft("kept", 50, 60));
    t.sync();
    assert_eq!(names(&frames), ["after-click-1-55.png"]);
    remove_switch(&root);
    std::fs::write(frames.join(format!("after-click-1-58.{PENDING}")), b"png").unwrap();
    t.flag_last();
    t.sync();
    let text = std::fs::read_to_string(t.session_dir().join(RECORDS)).unwrap();
    assert!(!text.contains("\"flag\""), "{text}");
    assert!(
        names(&frames)
            .iter()
            .all(|n| !n.starts_with("after-click-1-58.png"))
    );
    // Turning off sweeps what is pending.
    assert_eq!(t.poll(), Change::TurnedOff);
    assert_eq!(names(&frames), ["after-click-1-55.png"]);
}

/// Pending pictures never outlive a start or a worker that failed closed.
#[test]
fn pending_pictures_are_swept_at_start_and_when_failing_closed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trace");
    on(&root);
    let s = session(Utc::now() - chrono::Duration::minutes(1));
    let frames = root.join(s.dir_name()).join(FRAMES);
    private_dir(&frames).unwrap();
    std::fs::write(frames.join(format!("look-3-1-9.{PENDING}")), b"png").unwrap();
    let mut t = Trial::new(root.clone(), s);
    assert_eq!(t.poll(), Change::TurnedOn);
    assert!(names(&frames).is_empty(), "swept at start");
    std::fs::write(frames.join(format!("look-4-1-9.{PENDING}")), b"png").unwrap();
    fail_closed(&frames);
    assert!(names(&frames).is_empty(), "swept when failing closed");
    assert!(read_switch(&root).is_none());
}

/// The worker's trace hooks are where the requests are answered: deleting
/// either one, or the work after the reply, fails here. (A worker `Desk`
/// needs a compositor; the hooks' behaviour is tested through
/// `trial_hook_for_test` and the coordinator's tests.)
#[test]
fn the_workers_trace_hooks_are_in_place() {
    let worker = include_str!("../worker/desk.rs");
    let server = include_str!("../worker/server.rs");
    let handle = between(
        "worker",
        worker,
        "pub async fn handle(",
        "pub async fn after_reply(",
    );
    assert!(handle.contains("self.trace_work.push(TraceWork::Action"));
    let look = between("worker", worker, "async fn look(", "Some(View {");
    assert!(look.contains("self.trace_work.push(TraceWork::Look"));
    let after = between(
        "worker",
        worker,
        "pub async fn after_reply(",
        "async fn fields_now(",
    );
    assert!(after.contains("self.trial_after(") && after.contains("trial_frame("));
    let sent = between(
        "server",
        server,
        "send(&mut stream, &reply).await?;",
        "\n    }\n}",
    );
    assert!(sent.contains("desk.after_reply()"), "{sent}");
    let moment = between("worker", worker, "Request::TraceMoment => {", "}\n");
    assert!(moment.contains("fields_now"));
}

/// A trace started for this test's session, on.
fn started(root: &Path) -> Trial {
    on(root);
    let mut t = Trial::new(root.to_path_buf(), session(Utc::now()));
    assert_eq!(t.poll(), Change::TurnedOn);
    t
}

#[test]
fn the_pointer_names_one_folder_inside_the_trace() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trace");
    private_dir(&root).unwrap();
    for (dir, followed) in [
        ("2026-12-17T100000Z-1", true),
        ("../ghost-session", false),
        ("/tmp/elsewhere", false),
        ("a/b", false),
        ("", false),
        (".", false),
        ("..", false),
    ] {
        let current = Current {
            dir: dir.into(),
            session: key(),
        };
        private_file(
            &root.join(CURRENT),
            serde_json::to_string(&current).unwrap().as_bytes(),
        )
        .unwrap();
        assert_eq!(read_current(&root).is_some(), followed, "{dir:?}");
    }
}

#[test]
fn no_file_of_the_trace_is_read_or_written_through_a_link() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside.txt");
    std::fs::write(&outside, b"keep me").unwrap();
    // The records file is a link out of the trace: nothing is appended there.
    let root = tmp.path().join("trace");
    let mut t = started(&root);
    symlink(&outside, t.session_dir().join(RECORDS)).unwrap();
    t.write(draft("not through the link", 1, 2));
    t.sync();
    assert_eq!(std::fs::read(&outside).unwrap(), b"keep me");
    // A file written over a link replaces the link, never its target.
    let link = root.join("over.json");
    symlink(&outside, &link).unwrap();
    private_file(&link, b"new").unwrap();
    assert_eq!(std::fs::read(&outside).unwrap(), b"keep me");
    assert!(
        !std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    // A switch that is a link is not read.
    let real = tmp.path().join("switch.json");
    std::fs::write(&real, std::fs::read(root.join(SWITCH)).unwrap()).unwrap();
    std::fs::remove_file(root.join(SWITCH)).unwrap();
    symlink(&real, root.join(SWITCH)).unwrap();
    assert!(read_switch(&root).is_none());
    // A trace folder that is a link is not started.
    let elsewhere = tmp.path().join("elsewhere");
    private_dir(&elsewhere).unwrap();
    let linked = tmp.path().join("linked");
    symlink(&elsewhere, &linked).unwrap();
    on(&elsewhere);
    let mut t = Trial::new(linked.clone(), session(Utc::now()));
    assert_eq!(t.poll(), Change::Same);
    assert!(!elsewhere.join(CURRENT).exists());
}

#[test]
fn cleared_and_turned_on_again_starts_over() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trace");
    let mut t = started(&root);
    t.write(draft("before the clear", 1, 2));
    t.sync();
    // Between two polls: cleared, then on again.
    clear(&root).unwrap();
    on(&root);
    assert_eq!(t.poll(), Change::Restarted);
    assert!(t.flag_last().is_none(), "nothing from before the clear");
    assert_eq!(t.write(draft("after the clear", 3, 4)), Some(1));
    t.sync();
    let kept = show::records(&t.session_dir());
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0]["heard"]["words"], "after the clear");
}

#[test]
fn a_line_cut_short_does_not_spoil_the_next_record() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trace");
    let mut t = started(&root);
    std::fs::write(t.session_dir().join(RECORDS), b"{\"id\": 9, \"heard").unwrap();
    t.write(draft("whole", 1, 2));
    t.sync();
    let kept = show::records(&t.session_dir());
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0]["heard"]["words"], "whole");
}

#[test]
fn pruning_keeps_the_newest_record() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trace");
    write_switch(
        &root,
        &Switch {
            on_at: Utc::now(),
            max_mb: 1,
            session: Some(key()),
        },
    )
    .unwrap();
    let mut t = Trial::new(root.clone(), session(Utc::now()));
    t.poll();
    let frames = t.session_dir().join(FRAMES);
    // One request whose own pictures weigh more than the whole bound.
    std::fs::write(
        frames.join(format!("after-click-1-15.{PENDING}")),
        vec![0u8; 1_500_000],
    )
    .unwrap();
    t.write(draft("heavy", 10, 20));
    t.sync();
    let kept = show::records(&t.session_dir());
    assert_eq!(kept.len(), 1, "the newest record stays");
    assert_eq!(kept[0]["heard"]["words"], "heavy");
}

#[test]
fn a_full_queue_drops_and_says_how_many() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trace");
    let (tx, rx) = mpsc::sync_channel(1);
    let mut t = Trial {
        root,
        session: session(Utc::now()),
        on: Some(Switch {
            on_at: Utc::now(),
            max_mb: DEFAULT_MAX_MB,
            session: Some(key()),
        }),
        writer: Some(tx),
        next_id: 1,
        last: None,
        dropped: 0,
    };
    assert_eq!(t.write(draft("one", 1, 2)), Some(1));
    assert_eq!(t.write(draft("two", 3, 4)), None, "the queue is full");
    assert_eq!(t.write(draft("three", 5, 6)), None);
    let Ok(Job::Record(first)) = rx.try_recv() else {
        panic!("the first record")
    };
    assert_eq!(first.heard.words, "one");
    assert_eq!(t.write(draft("four", 7, 8)), Some(2));
    let Ok(Job::Record(next)) = rx.try_recv() else {
        panic!("the next record")
    };
    assert_eq!(
        (next.heard.words.as_str(), next.dropped_before),
        ("four", 2)
    );
}

#[test]
fn a_relative_home_names_no_folder() {
    let got = root_from(|k| (k == "HOME").then(|| "relative/home".to_owned()));
    assert_eq!(got, None);
}

/// What the trace's file work costs, per call (run by hand:
/// `cargo nextest run -p ghostd --run-ignored only -E 'test(/measure_the_trace/)' --no-capture`).
#[test]
#[ignore = "a measurement, not a check"]
fn measure_the_trace_on_a_request_path() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trace");
    let time = |name: &str, n: u32, mut f: Box<dyn FnMut()>| {
        let start = std::time::Instant::now();
        for _ in 0..n {
            f();
        }
        println!(
            "{name}: {:.1} us",
            start.elapsed().as_nanos() as f64 / f64::from(n) / 1000.0
        );
    };
    // Off: what the worker's once-a-second lookup and the tick do.
    let r = root.clone();
    time(
        "off: frames folder lookup (one stat)",
        10_000,
        Box::new(move || {
            assert!(frames_dir(&r).is_none());
        }),
    );
    let mut t = Trial::new(root.clone(), session(Utc::now()));
    time(
        "off: poll (the 2 s tick)",
        10_000,
        Box::new(move || {
            assert_eq!(t.poll(), Change::Same);
        }),
    );
    // On.
    let mut t = started(&root);
    let r = root.clone();
    time(
        "on: frames folder lookup",
        10_000,
        Box::new(move || {
            assert!(frames_dir(&r).is_some());
        }),
    );
    let r = root.clone();
    time(
        "on: read the switch",
        10_000,
        Box::new(move || {
            assert!(read_switch(&r).is_some());
        }),
    );
    let frames = t.session_dir().join(FRAMES);
    let mut i = 0u64;
    time(
        "on: write a marker",
        2_000,
        Box::new(move || {
            i += 1;
            private_file(
                &frames.join(format!("after-click-0-{i}.{WITHHELD}")),
                b"why",
            )
            .unwrap();
        }),
    );
    time(
        "on: hand a record to the writer",
        2_000,
        Box::new(move || {
            t.write(draft("measured", 1, 2));
        }),
    );
}
