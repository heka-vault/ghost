use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::time::{sleep, timeout};

use super::*;
use crate::desktop::edit::{Command, Outcome, parse};
use crate::t3::types::{
    DeliveryKind, DispatchReceipt, Reconciliation, RunStatus, SendOutcome, T3Error, ThreadLink,
    UncertainDelivery,
};

fn link(thread: &str) -> ThreadLink {
    ThreadLink::local("project-1", thread).unwrap()
}

fn done() -> DraftOutcome {
    DraftOutcome::Edited(Outcome::Done)
}

async fn write(drafts: &mut Drafts, thread: &ThreadLink, words: &str) -> DraftOutcome {
    drafts.edit(Some(thread), parse(words).unwrap()).await
}

fn text(drafts: &Drafts, thread: &ThreadLink) -> Option<String> {
    drafts.read(thread).map(|(t, _)| t.as_str().to_owned())
}

#[tokio::test]
async fn dictate_change_a_word_and_hear_it_back() {
    let a = link("thread-a");
    let mut drafts = Drafts::default();
    for (words, expected, after) in [
        ("write this Meet on Tuesday.", done(), "Meet on Tuesday."),
        ("change Tuesday to Thursday", done(), "Meet on Thursday."),
        (
            "read it back",
            DraftOutcome::Edited(Outcome::ReadBack("Thursday".into())),
            "Meet on Thursday.",
        ),
        (
            "write this  café 東京",
            done(),
            "Meet on Thursday. café 東京",
        ),
        (
            "scratch that",
            DraftOutcome::Edited(Outcome::Undone),
            "Meet on Thursday.",
        ),
    ] {
        assert_eq!(write(&mut drafts, &a, words).await, expected, "{words}");
        assert_eq!(text(&drafts, &a).as_deref(), Some(after), "{words}");
    }
}

#[tokio::test]
async fn identical_threads_never_share_an_edit() {
    let (a, b) = (link("thread-a"), link("thread-b"));
    let mut drafts = Drafts::default();
    // (thread, command, outcome, draft of A, draft of B)
    let steps: [(&ThreadLink, &str, DraftOutcome, &str, Option<&str>); 6] = [
        (
            &a,
            "write this Fix the login.",
            done(),
            "Fix the login.",
            None,
        ),
        (
            &b,
            "write this Fix the login.",
            done(),
            "Fix the login.",
            Some("Fix the login."),
        ),
        // B's edit was the last; A must not undo or read it back.
        (
            &a,
            "scratch that",
            DraftOutcome::ThreadChanged,
            "Fix the login.",
            Some("Fix the login."),
        ),
        (
            &a,
            "read it back",
            DraftOutcome::Edited(Outcome::NoEdit),
            "Fix the login.",
            Some("Fix the login."),
        ),
        (
            &a,
            "change login to logout",
            done(),
            "Fix the logout.",
            Some("Fix the login."),
        ),
        (
            &b,
            "scratch that",
            DraftOutcome::ThreadChanged,
            "Fix the logout.",
            Some("Fix the login."),
        ),
    ];
    for (thread, words, expected, in_a, in_b) in steps {
        assert_eq!(write(&mut drafts, thread, words).await, expected, "{words}");
        assert_eq!(text(&drafts, &a).as_deref(), Some(in_a), "{words}");
        assert_eq!(text(&drafts, &b).as_deref(), in_b, "{words}");
    }
}

#[tokio::test]
async fn no_link_keeps_nothing_and_says_so() {
    let mut drafts = Drafts::default();
    assert_eq!(
        drafts.edit(None, Command::Insert("hello".into())).await,
        DraftOutcome::Held(Held::NoLink)
    );
    assert!(drafts.read(&link("thread-a")).is_none());
}

#[tokio::test]
async fn least_recent_draft_goes_first_and_a_sending_one_stays() {
    let mut drafts = Drafts::default();
    let mut ledger = Ledger::default();
    let first = link("thread-0");
    write(&mut drafts, &first, "write this keep me").await;
    let (_, revision) = drafts.read(&first).unwrap();
    let _ticket = drafts
        .begin_send(&mut ledger, Some(&first), revision)
        .unwrap();
    for i in 1..=draft::MAX_DRAFTS {
        write(&mut drafts, &link(&format!("thread-{i}")), "write this x").await;
    }
    assert!(
        drafts.read(&first).is_some(),
        "the sending draft was dropped"
    );
    assert!(
        drafts.read(&link("thread-1")).is_none(),
        "oldest idle draft kept"
    );
}

/// T3's thread tools, faked. Each send takes `delay` on the paused clock.
#[derive(Default)]
struct FakeT3 {
    link: RefCell<Option<ThreadLink>>,
    replies: RefCell<VecDeque<Result<SendOutcome, T3Error>>>,
    reconciled: RefCell<VecDeque<Result<Reconciliation, T3Error>>>,
    delay: Duration,
    sent: RefCell<Vec<String>>,
    reconciles: Cell<usize>,
}

impl ThreadPort for FakeT3 {
    fn current_link(&self) -> Result<Option<ThreadLink>, T3Error> {
        Ok(self.link.borrow().clone())
    }

    async fn send(&self, _: &ThreadLink, text: &str) -> Result<SendOutcome, T3Error> {
        self.sent.borrow_mut().push(text.to_owned());
        sleep(self.delay).await;
        self.replies
            .borrow_mut()
            .pop_front()
            .unwrap_or(Err(T3Error::ServerNotRunning))
    }

    async fn reconcile(&self, _: &UncertainDelivery) -> Result<Reconciliation, T3Error> {
        self.reconciles.set(self.reconciles.get() + 1);
        self.reconciled
            .borrow_mut()
            .pop_front()
            .unwrap_or(Err(T3Error::ServerNotRunning))
    }
}

fn dispatched(thread: &str) -> Result<SendOutcome, T3Error> {
    Ok(SendOutcome::Dispatched(DispatchReceipt {
        thread_id: thread.into(),
        project_id: "project-1".into(),
        message_id: "msg-7".into(),
        run_id: "run-3".into(),
        status: RunStatus::Running,
        delivery: DeliveryKind::Started,
    }))
}

async fn drafted(thread: &ThreadLink, words: &str) -> (Drafts, u64) {
    let mut drafts = Drafts::default();
    assert_eq!(write(&mut drafts, thread, words).await, done(), "{words}");
    let revision = drafts.read(thread).unwrap().1;
    (drafts, revision)
}

#[tokio::test(start_paused = true)]
async fn a_delayed_send_posts_once_and_counts_one_receipt() {
    let a = link("thread-a");
    let port = FakeT3 {
        link: RefCell::new(Some(a.clone())),
        replies: RefCell::new([dispatched("thread-a")].into()),
        delay: Duration::from_secs(30),
        ..FakeT3::default()
    };
    let (mut drafts, revision) = drafted(&a, "write this Ship it.").await;
    let mut ledger = Ledger::default();
    let ticket = drafts.begin_send(&mut ledger, Some(&a), revision).unwrap();
    let call = deliver(&port, ticket);
    tokio::pin!(call);
    assert!(timeout(Duration::from_secs(10), &mut call).await.is_err());
    // Still out after ten seconds: asking again sends nothing and edits wait.
    for _ in 0..3 {
        assert_eq!(
            drafts
                .begin_send(&mut ledger, Some(&a), revision)
                .unwrap_err(),
            Delivery::Sending
        );
    }
    assert_eq!(
        write(&mut drafts, &a, "write this more").await,
        DraftOutcome::Held(Held::Sending)
    );
    let attempt = call.await;
    let Delivery::Sent(receipt) = drafts.finish(&mut ledger, attempt) else {
        panic!("not sent");
    };
    assert_eq!(
        (receipt.message_id.as_deref(), receipt.kind),
        (Some("msg-7"), "started")
    );
    assert_eq!(
        drafts
            .begin_send(&mut ledger, Some(&a), revision)
            .unwrap_err(),
        Delivery::AlreadySent(receipt)
    );
    assert_eq!(*port.sent.borrow(), ["Ship it."]);
    assert_eq!(ledger.receipts().len(), 1);
    assert!(
        drafts.read(&a).is_none(),
        "a delivered draft stays in Ghost"
    );
}

#[tokio::test(start_paused = true)]
async fn send_refuses_before_any_call_unless_thread_and_revision_match() {
    let (a, b) = (link("thread-a"), link("thread-b"));
    // (case, link at send, revision offset, link T3 has, expected, calls)
    for (case, at, offset, current, expected, calls) in [
        (
            "no link",
            None,
            0,
            None,
            Delivery::Unavailable(Unavailable::NoLink),
            0,
        ),
        ("other thread", Some(&b), 0, Some(&b), Delivery::Empty, 0),
        (
            "stale revision",
            Some(&a),
            1,
            Some(&a),
            Delivery::DraftChanged,
            0,
        ),
        (
            "link moved in T3",
            Some(&a),
            0,
            Some(&b),
            Delivery::Unavailable(Unavailable::LinkChanged),
            0,
        ),
    ] {
        let port = FakeT3 {
            link: RefCell::new(current.cloned()),
            replies: RefCell::new([dispatched("thread-b")].into()),
            ..FakeT3::default()
        };
        let (mut drafts, revision) = drafted(&a, "write this Ship it.").await;
        let mut ledger = Ledger::default();
        let outcome = match drafts.begin_send(&mut ledger, at, revision + offset) {
            Err(refused) => refused,
            Ok(ticket) => {
                let attempt = deliver(&port, ticket).await;
                drafts.finish(&mut ledger, attempt)
            }
        };
        assert_eq!(outcome, expected, "{case}");
        assert_eq!(port.sent.borrow().len(), calls, "{case}");
        assert_eq!(text(&drafts, &a).as_deref(), Some("Ship it."), "{case}");
        assert_eq!(
            write(&mut drafts, &a, "write this again").await,
            done(),
            "{case}: the draft stays editable"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn an_unconfirmed_send_is_checked_never_repeated() {
    let a = link("thread-a");
    let uncertain = || {
        Err(T3Error::UncertainDelivery(Box::new(UncertainDelivery {
            operation: crate::t3::types::UncertainOperation::SendInstruction,
            pre_send: serde_json::from_value(serde_json::json!({
                "thread_id": "thread-a", "project_id": "project-1", "run_count": 1,
                "item_count": 2, "latest_run_id": "run-0", "active_run_id": null,
                "status": "idle", "updated_at": "2026-12-14T20:00:00Z"
            }))
            .unwrap(),
            reason: crate::t3::types::UncertaintyReason::Timeout,
        })))
    };
    let snapshot = || crate::t3::types::ThreadSnapshot {
        thread: serde_json::from_value(show_json("thread-a")["thread"].clone()).unwrap(),
        messages: Vec::new(),
        error: None,
        pending_question: crate::t3::types::PendingQuestionState::None,
    };
    // (case, what the check sees, outcome of the check, draft kept)
    for (case, seen, expected, kept) in [
        (
            "no change",
            Ok(Reconciliation::NoStateChangeObserved {
                snapshot: snapshot(),
            }),
            Delivery::NotObserved,
            true,
        ),
        (
            "in progress",
            Ok(Reconciliation::ObservedInProgress {
                snapshot: snapshot(),
            }),
            Delivery::Sent(Receipt {
                thread: ThreadKey::from(&a),
                revision: 2,
                message_id: None,
                run_id: None,
                kind: "observed",
            }),
            false,
        ),
        (
            "t3 gone",
            Err(T3Error::ServerNotRunning),
            Delivery::Uncertain,
            true,
        ),
    ] {
        let port = FakeT3 {
            link: RefCell::new(Some(a.clone())),
            replies: RefCell::new([uncertain()].into()),
            reconciled: RefCell::new([seen].into()),
            ..FakeT3::default()
        };
        let (mut drafts, revision) = drafted(&a, "write this Ship it.").await;
        let mut ledger = Ledger::default();
        let ticket = drafts.begin_send(&mut ledger, Some(&a), revision).unwrap();
        let attempt = deliver(&port, ticket).await;
        assert_eq!(
            drafts.finish(&mut ledger, attempt),
            Delivery::Uncertain,
            "{case}"
        );
        assert_eq!(
            drafts
                .begin_send(&mut ledger, Some(&a), revision)
                .unwrap_err(),
            Delivery::Uncertain,
            "{case}: no second post before a check"
        );
        assert_eq!(
            drafts.check(&mut ledger, &port, Some(&a)).await,
            expected,
            "{case}"
        );
        assert_eq!(port.sent.borrow().len(), 1, "{case}");
        assert_eq!(drafts.read(&a).is_some(), kept, "{case}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_receipt_for_another_thread_is_reported_and_frozen() {
    let a = link("thread-a");
    let port = FakeT3 {
        link: RefCell::new(Some(a.clone())),
        replies: RefCell::new([dispatched("thread-b")].into()),
        ..FakeT3::default()
    };
    let (mut drafts, revision) = drafted(&a, "write this Ship it.").await;
    let mut ledger = Ledger::default();
    let ticket = drafts.begin_send(&mut ledger, Some(&a), revision).unwrap();
    let attempt = deliver(&port, ticket).await;
    assert_eq!(drafts.finish(&mut ledger, attempt), Delivery::Misdirected);
    assert_eq!(
        drafts
            .begin_send(&mut ledger, Some(&a), revision)
            .unwrap_err(),
        Delivery::Uncertain
    );
    assert!(ledger.receipts().is_empty());
    assert!(
        drafts.release(&mut ledger, &a),
        "keep editing takes it back"
    );
    assert_eq!(write(&mut drafts, &a, "write this again").await, done());
    assert_eq!(port.sent.borrow().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_late_attempt_for_a_settled_ticket_changes_nothing() {
    let a = link("thread-a");
    let port = FakeT3 {
        link: RefCell::new(Some(a.clone())),
        replies: RefCell::new([dispatched("thread-a")].into()),
        ..FakeT3::default()
    };
    let (mut drafts, revision) = drafted(&a, "write this Ship it.").await;
    let mut ledger = Ledger::default();
    let ticket = drafts.begin_send(&mut ledger, Some(&a), revision).unwrap();
    let attempt = deliver(&port, ticket).await;
    assert!(matches!(
        drafts.finish(&mut ledger, attempt),
        Delivery::Sent(_)
    ));
    // The same ticket confirmed again, as a reply that arrives twice.
    let replay = Attempt::confirmed_for_test(1);
    assert_eq!(drafts.finish(&mut ledger, replay), Delivery::Settled);
    assert_eq!(ledger.receipts().len(), 1);
}

/// `t3 thread show --json` for an idle, writable thread.
fn show_json(thread: &str) -> serde_json::Value {
    serde_json::json!({
        "thread": {
            "threadId": thread, "projectId": "project-1", "title": "Fix login",
            "status": "idle", "latestRunId": "run-1", "activeRunId": null,
            "readOnly": false, "runCount": 1, "itemCount": 2, "pendingRequestCount": 0,
            "pendingQuestionRequestIds": [], "archived": false,
            "createdAt": "2026-12-14T19:00:00Z", "updatedAt": "2026-12-14T20:00:00Z"
        },
        "messages": [],
        "error": null
    })
}

/// The real transport over a scripted `t3`: `thread show` and `thread send`
/// as T3's CLI prints them. The send reply comes 30 s later.
struct ScriptedCli {
    calls: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl crate::t3::cli::T3Cli for ScriptedCli {
    async fn run(
        &self,
        _: &crate::t3::cli::CliConfig,
        request: crate::t3::cli::CliRequest,
    ) -> Result<crate::t3::cli::CliOutput, T3Error> {
        self.calls.lock().unwrap().push(request.operation.into());
        let stdout = match request.operation {
            "thread show" => serde_json::to_vec(&show_json("thread-a")),
            "thread send" => {
                assert!(
                    request.args.last().is_some_and(|a| a == "-"),
                    "text on stdin only"
                );
                assert!(
                    !request.args.iter().any(|a| a.contains("Ship")),
                    "no text in argv"
                );
                assert_eq!(
                    request.stdin.as_deref().map(String::as_str),
                    Some("Ship it.")
                );
                sleep(Duration::from_secs(30)).await;
                serde_json::to_vec(&serde_json::json!({
                    "threadId": "thread-a", "messageId": "msg-3", "runId": "run-2",
                    "status": "running", "delivery": "started"
                }))
            }
            other => panic!("unexpected t3 call {other}"),
        };
        Ok(crate::t3::cli::CliOutput {
            exit_code: Some(0),
            stdout: stdout.unwrap(),
            stderr: Vec::new(),
        })
    }
}

#[tokio::test(start_paused = true)]
async fn t3_transport_sends_the_draft_once_through_thread_send() {
    let dir = tempfile::TempDir::new().unwrap();
    let store = crate::t3::link::LinkStore::in_dir(dir.path());
    let a = link("thread-a");
    store.save(&a).unwrap();
    let cli = Arc::new(ScriptedCli {
        calls: Mutex::new(Vec::new()),
    });
    let mut config = crate::t3::cli::CliConfig::with_program("/nonexistent/t3");
    config.enqueue_timeout = Duration::from_secs(60);
    let transport = crate::t3::T3Transport::with_cli(config, store, cli.clone());

    let (mut drafts, revision) = drafted(&a, "write this Ship it.").await;
    let mut ledger = Ledger::default();
    let ticket = drafts.begin_send(&mut ledger, Some(&a), revision).unwrap();
    let call = deliver(&transport, ticket);
    tokio::pin!(call);
    assert!(timeout(Duration::from_secs(10), &mut call).await.is_err());
    assert_eq!(
        drafts
            .begin_send(&mut ledger, Some(&a), revision)
            .unwrap_err(),
        Delivery::Sending
    );
    let delivery = drafts.finish(&mut ledger, call.await);
    assert!(
        matches!(&delivery, Delivery::Sent(r) if r.message_id.as_deref() == Some("msg-3")),
        "{delivery:?}"
    );
    assert_eq!(*cli.calls.lock().unwrap(), ["thread show", "thread send"]);
}
