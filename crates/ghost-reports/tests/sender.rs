//! The sender against a stub standing in for PostHog: no test sends to the real service.

use std::path::Path;
use std::sync::Arc;

use ghost_reports::{
    CAPTURE_PATH, Component, Context, Failure, FailureKind, KEY_SHOWN_AS, MAX_PER_DAY, Reporter,
    Scrubber, What,
};
use serde_json::Value;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn ctx() -> Context {
    Context {
        version: "2026.11.1".into(),
        component: Component::Daemon,
        os_name: "Ubuntu".into(),
        os_version: "24.04".into(),
        session_type: "x11".into(),
        arch: "x86_64".into(),
        installed_as: "deb".into(),
        page_chunks: None,
    }
}

fn reporter(dir: &Path, key: Option<&str>, url: &str) -> Reporter {
    Reporter::new(
        dir,
        key.map(str::to_string),
        url,
        ctx(),
        Scrubber::new(Some("/home/alice".into()), Some("alice".into()), None),
    )
}

async fn stub(status: u16) -> MockServer {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(CAPTURE_PATH))
        .respond_with(ResponseTemplate::new(status))
        .mount(&s)
        .await;
    s
}

async fn bodies(s: &MockServer) -> Vec<Value> {
    s.received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect()
}

fn failure(kind: FailureKind) -> What {
    What::Failure(Failure::new(kind))
}

#[tokio::test]
async fn reports_send_with_key_survive_restart_and_attach_page_chunks() {
    let s = stub(200).await;

    // Basic send: key added on the wire, masked in kept ledger, 0600 files.
    let dir = tempfile::tempdir().unwrap();
    let r = reporter(dir.path(), Some("phc_testkey"), &s.uri());
    assert!(r.report(&failure(FailureKind::DaemonLost)));
    assert_eq!(r.send_pending().await, 1);
    let sent = bodies(&s).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["api_key"], "phc_testkey");
    assert_eq!(sent[0]["event"], "$exception");
    let id = r.current_install_id().unwrap();
    assert_eq!(sent[0]["distinct_id"], id.as_str());
    let kept = r.kept();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].event["api_key"], KEY_SHOWN_AS);
    let mut as_sent = sent[0].clone();
    as_sent["api_key"] = KEY_SHOWN_AS.into();
    assert_eq!(
        kept[0].event, as_sent,
        "kept exactly as sent but for the key"
    );
    assert_eq!(r.pending(), 0);
    use std::os::unix::fs::PermissionsExt;
    for p in ["reports/install-id", "reports/ledger.json"] {
        let mode = std::fs::metadata(dir.path().join(p))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "{p}");
    }

    // Spool survives a restart and is sent exactly once.
    let restart_dir = tempfile::tempdir().unwrap();
    {
        let r = reporter(restart_dir.path(), Some("k"), &s.uri());
        r.report(&failure(FailureKind::DaemonStartFailed));
    }
    let r = reporter(restart_dir.path(), Some("k"), &s.uri());
    assert_eq!(r.pending(), 1);
    assert_eq!(r.send_pending().await, 1);
    assert_eq!(r.send_pending().await, 0);
    let again = reporter(restart_dir.path(), Some("k"), &s.uri());
    assert_eq!(again.send_pending().await, 0);
    assert_eq!(bodies(&s).await.len(), 2);

    // Page error carries resolved web:javascript frames with chunk ids.
    let page_dir = tempfile::tempdir().unwrap();
    let r = reporter(page_dir.path(), Some("k"), &s.uri());
    let chunk_id = "1b7a3c6e-2f1d-5e8a-9b0c-4d3e2f1a0b9c";
    r.set_page_chunks(
        ghost_reports::chunks::PageChunks::parse(
            format!(r#"{{"assets/index-AbC12.js": "{chunk_id}"}}"#).as_bytes(),
        )
        .unwrap(),
    );
    r.report(&What::Page(ghost_reports::PageError {
        page: "main".into(),
        source: ghost_reports::PageSource::Boundary,
        error_type: "TypeError".into(),
        message: "x is undefined".into(),
        stack: "Ft@tauri://localhost/assets/index-AbC12.js:1:52011\n\
                xe@tauri://localhost/assets/index-AbC12.js:1:9030"
            .into(),
    }));
    assert_eq!(r.send_pending().await, 1);
    let sent = bodies(&s).await;
    let frames = sent[2]["properties"]["$exception_list"][0]["stacktrace"]["frames"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(frames.len(), 2);
    for f in &frames {
        assert_eq!(f["platform"], "web:javascript");
        assert_eq!(f["chunk_id"], chunk_id);
        assert_eq!(f["filename"], "assets/index-AbC12.js");
        assert!(f["lineno"].is_u64() && f["colno"].is_u64());
    }
    // The failing frame last, as posthog-js orders them.
    assert_eq!(frames[1]["function"], "Ft");
}

#[tokio::test]
async fn disabled_or_unkeyed_reporter_sends_and_spools_nothing() {
    // CI and `cargo test` build without GHOST_POSTHOG_PROJECT_TOKEN: only the release workflow
    // sets it.
    assert!(ghost_reports::compiled_key().is_none());
    assert_eq!(ghost_reports::key_from(|_| None), None);
    assert_eq!(
        ghost_reports::key_from(|k| (k == "GHOST_POSTHOG_PROJECT_TOKEN").then(|| "dev".into())),
        Some("dev".into())
    );

    let s = stub(200).await;
    let dir = tempfile::tempdir().unwrap();
    let r = reporter(dir.path(), Some("k"), &s.uri());
    r.install_id().unwrap();
    r.set(false).unwrap();
    assert!(r.current_install_id().is_none());
    assert!(!r.report(&failure(FailureKind::DaemonLost)));
    assert_eq!(r.pending(), 0);
    assert_eq!(r.send_pending().await, 0);
    assert!(bodies(&s).await.is_empty());
    // Turned off with a report waiting: it goes, unsent.
    r.set(true).unwrap();
    let first = r.install_id().unwrap();
    assert!(r.report(&failure(FailureKind::DaemonLost)));
    r.set(false).unwrap();
    assert_eq!(r.pending(), 0);
    assert_eq!(r.send_pending().await, 0);
    assert!(bodies(&s).await.is_empty());
    // On again: a new id.
    r.set(true).unwrap();
    assert_ne!(r.install_id().unwrap(), first);

    // No key: no sender loop and nothing written on disk.
    let unkeyed_dir = tempfile::tempdir().unwrap();
    let unkeyed = Arc::new(reporter(unkeyed_dir.path(), None, &s.uri()));
    assert!(!unkeyed.available());
    assert!(!unkeyed.report(&failure(FailureKind::DaemonLost)));
    assert_eq!(unkeyed.send_pending().await, 0);
    tokio::time::timeout(std::time::Duration::from_secs(1), unkeyed.clone().run())
        .await
        .expect("no sender loop without a key");
    assert!(bodies(&s).await.is_empty());
    assert!(
        !unkeyed_dir.path().join("reports").exists(),
        "nothing written"
    );
}

#[tokio::test]
async fn send_and_spool_bounds_are_enforced() {
    let s = stub(200).await;

    // Hourly dedup: same failure goes once an hour, not spooled twice while pending.
    let hourly_dir = tempfile::tempdir().unwrap();
    let r = reporter(hourly_dir.path(), Some("k"), &s.uri());
    r.report(&failure(FailureKind::OutputUnavailable));
    assert!(!r.report(&failure(FailureKind::OutputUnavailable)));
    assert_eq!(r.send_pending().await, 1);
    assert!(r.report(&failure(FailureKind::OutputUnavailable)));
    assert_eq!(r.send_pending().await, 0, "held by the hourly bound");
    assert_eq!(r.pending(), 0, "and dropped, not queued");
    assert_eq!(bodies(&s).await.len(), 1);

    // Daily cap and kept-ledger cap.
    let daily_dir = tempfile::tempdir().unwrap();
    let r = reporter(daily_dir.path(), Some("k"), &s.uri());
    let mut total = 0;
    for i in 0..40u32 {
        r.report(&What::Panic {
            message: format!("broke at step {i}"),
            file: Some("crates/ghostd/src/x.rs".into()),
            line: Some(i),
            col: Some(1),
            thread: None,
            backtrace: String::new(),
        });
        total += r.send_pending().await;
    }
    assert_eq!(total, MAX_PER_DAY as usize);
    assert_eq!(bodies(&s).await.len(), 1 + MAX_PER_DAY as usize);
    assert_eq!(r.kept().len(), ghost_reports::KEEP_SENT);

    // Spool cap when offline.
    let spool_dir = tempfile::tempdir().unwrap();
    let r = reporter(spool_dir.path(), Some("k"), "http://127.0.0.1:9");
    for i in 0..(ghost_reports::MAX_SPOOL as u32 + 10) {
        r.report(&What::Panic {
            message: format!("step {i}"),
            file: Some("crates/x.rs".into()),
            line: Some(i),
            col: None,
            thread: None,
            backtrace: String::new(),
        });
    }
    assert_eq!(r.pending(), ghost_reports::MAX_SPOOL);
}

#[tokio::test]
async fn failed_and_unreachable_sends_retry_bounded_and_drop() {
    let s = stub(500).await;
    let dir = tempfile::tempdir().unwrap();
    let r = reporter(dir.path(), Some("k"), &s.uri());
    r.report(&failure(FailureKind::UpdateFailed));
    for _ in 0..5 {
        assert_eq!(r.send_pending().await, 0);
    }
    assert_eq!(bodies(&s).await.len(), ghost_reports::MAX_TRIES as usize);
    assert_eq!(r.pending(), 0);
    assert!(r.kept().is_empty());

    // Nothing listens on the discard port: a connect error, well under SEND_TIMEOUT.
    let dead_dir = tempfile::tempdir().unwrap();
    let dead = reporter(dead_dir.path(), Some("k"), "http://127.0.0.1:9");
    dead.report(&failure(FailureKind::UpdateFailed));
    let t = std::time::Instant::now();
    dead.send_pending().await;
    assert!(t.elapsed() < ghost_reports::SEND_TIMEOUT);
}

#[tokio::test]
async fn hostile_text_never_reaches_the_wire() {
    let s = stub(200).await;
    let dir = tempfile::tempdir().unwrap();
    let r = Reporter::new(
        dir.path(),
        Some("k".into()),
        &s.uri(),
        ctx(),
        Scrubber::new(
            Some("/home/alice".into()),
            Some("alice".into()),
            Some("alices-desk".into()),
        )
        .with_redact(Arc::new(|t: &str| {
            t.replace("vault-value-1234", "[password: GITHUB_TOKEN]")
        })),
    );
    let hostile = "token vault-value-1234 for alice at /home/alice/x on alices-desk \
                   https://api.github.com/repos?access_token=zzz9 from 192.168.4.4 \
                   mail alice@example.com said: \"Ghost, the transcript words\"";
    r.report(&What::Panic {
        message: hostile.into(),
        file: Some("crates/ghostd/src/x.rs".into()),
        line: Some(1),
        col: Some(1),
        thread: None,
        backtrace: String::new(),
    });
    r.report(&What::Page(ghost_reports::PageError {
        page: "main".into(),
        source: ghost_reports::PageSource::Error,
        error_type: "TypeError".into(),
        message: hostile.into(),
        stack: format!("f@tauri://localhost/assets/a.js?{hostile}:1:2"),
    }));
    assert_eq!(r.send_pending().await, 2);
    let wire = serde_json::to_string(&bodies(&s).await).unwrap();
    for never in [
        "vault-value-1234",
        "alice",
        "/home/",
        "alices-desk",
        "access_token",
        "zzz9",
        "192.168",
        "example.com",
        "transcript words",
    ] {
        assert!(!wire.contains(never), "{never} reached the wire: {wire}");
    }
}
