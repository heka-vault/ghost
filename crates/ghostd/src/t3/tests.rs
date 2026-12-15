use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tempfile::TempDir;

use super::*;

/// Harness backed by a real executable fake `t3` Python script in a temporary directory.
///
/// The fake `t3` reads its scenario state from `<temp>/state.json`, appends every invocation's
/// `{ argv, stdin }` to `<temp>/calls.jsonl`, and mutates `state.json` atomically so multi-step
/// flows and TOCTOU races are exercised through real OS subprocess spawning, pipes, and exit codes.
struct FakeT3Harness {
    _dir: TempDir,
    t3_bin: PathBuf,
    state_path: PathBuf,
    calls_path: PathBuf,
    link_store: LinkStore,
}

impl FakeT3Harness {
    fn new(initial_state: serde_json::Value) -> Self {
        let dir = TempDir::new().expect("tempdir");
        let state_path = dir.path().join("state.json");
        let calls_path = dir.path().join("calls.jsonl");
        let t3_bin = dir.path().join("t3");
        let link_store = LinkStore::in_dir(dir.path());

        fs::write(
            &state_path,
            serde_json::to_vec_pretty(&initial_state).expect("serialize state"),
        )
        .expect("write state");

        let script = FAKE_T3_SCRIPT
            .replace("__STATE_PATH__", state_path.to_str().expect("utf8"))
            .replace("__CALLS_PATH__", calls_path.to_str().expect("utf8"));

        fs::write(&t3_bin, script).expect("write fake t3");
        let mut perms = fs::metadata(&t3_bin).expect("metadata").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&t3_bin, perms).expect("chmod +x");

        Self {
            _dir: dir,
            t3_bin,
            state_path,
            calls_path,
            link_store,
        }
    }

    fn config(&self) -> CliConfig {
        let mut config = CliConfig::with_program(&self.t3_bin);
        config.list_timeout = Duration::from_secs(5);
        config.show_timeout = Duration::from_secs(5);
        config.enqueue_timeout = Duration::from_secs(5);
        config.wait_timeout = Duration::from_secs(5);
        config
    }

    fn transport(&self) -> T3Transport {
        T3Transport::new(self.config(), self.link_store.clone())
    }

    fn transport_with_wait_timeout(&self, wait_timeout: Duration) -> T3Transport {
        let mut config = CliConfig::with_program(&self.t3_bin);
        config.wait_timeout = wait_timeout;
        config.enqueue_timeout = wait_timeout;
        T3Transport::new(config, self.link_store.clone())
    }

    fn set_state(&self, state: serde_json::Value) {
        fs::write(
            &self.state_path,
            serde_json::to_vec_pretty(&state).expect("serialize state"),
        )
        .expect("write state");
    }

    fn calls(&self) -> Vec<RecordedCall> {
        let Ok(raw) = fs::read_to_string(&self.calls_path) else {
            return Vec::new();
        };
        raw.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).expect("parse recorded call"))
            .collect()
    }

    fn dir(&self) -> &Path {
        self._dir.path()
    }
}

#[derive(Debug, serde::Deserialize)]
struct RecordedCall {
    argv: Vec<String>,
    stdin: Option<String>,
}

const FAKE_T3_SCRIPT: &str = r#"#!/usr/bin/env python3
import json
import os
import sys
import time

STATE_PATH = "__STATE_PATH__"
CALLS_PATH = "__CALLS_PATH__"

with open(STATE_PATH, "r", encoding="utf-8") as f:
    state = json.load(f)

argv = sys.argv[1:]
stdin_text = None
if not sys.stdin.isatty():
    data = sys.stdin.read()
    if data != "":
        stdin_text = data

with open(CALLS_PATH, "a", encoding="utf-8") as f:
    f.write(json.dumps({"argv": argv, "stdin": stdin_text}) + "\n")

def save_state():
    tmp = STATE_PATH + "." + str(os.getpid())
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(state, f)
    os.replace(tmp, STATE_PATH)

# Strip optional --base-dir <val>
clean = []
i = 0
while i < len(argv):
    if argv[i] == "--base-dir" and i + 1 < len(argv):
        i += 2
        continue
    clean.append(argv[i])
    i += 1

if len(clean) >= 2 and clean[0] == "environment" and clean[1] == "list":
    if state.get("server_not_running"):
        sys.stderr.write("No running T3 Code server uses /tmp/fake. Start T3 Code, then retry.\n")
        sys.exit(1)
    print(json.dumps(state.get("environments", [])))
    sys.exit(0)

if len(clean) >= 2 and clean[0] == "project" and clean[1] == "list":
    mode = state.get("project_list_mode", "unsupported")
    if mode == "unsupported":
        sys.stdout.write("DESCRIPTION\n  Manage projects.\nUSAGE\n  t3 project <subcommand> [flags]\nSUBCOMMANDS\n  add\n  remove\n  rename\n")
        sys.exit(0)
    if mode == "array":
        print(json.dumps(state.get("projects", [])))
        sys.exit(0)
    if mode == "wrapped":
        print(json.dumps({"projects": state.get("projects", [])}))
        sys.exit(0)

if len(clean) >= 2 and clean[0] == "thread" and clean[1] == "list":
    if state.get("server_not_running"):
        sys.stderr.write("No running T3 Code server uses /tmp/fake. Start T3 Code, then retry.\n")
        sys.exit(1)
    project_arg = None
    if "--project" in clean:
        idx = clean.index("--project")
        project_arg = clean[idx + 1]
    projects = state.get("projects_by_selector", {})
    if project_arg not in projects:
        sys.stderr.write(f"No T3 Code project matches '{project_arg}'. Pass a project id or a path inside a project.\n")
        sys.exit(1)
    print(json.dumps(projects[project_arg]))
    sys.exit(0)

if len(clean) >= 2 and clean[0] == "thread" and clean[1] == "show":
    if state.get("server_not_running"):
        sys.stderr.write("No running T3 Code server uses /tmp/fake. Start T3 Code, then retry.\n")
        sys.exit(1)
    thread_id = clean[-1]
    # Optional sequence of show snapshots for wait_for_run / race testing
    seq = state.get("show_sequence", {}).get(thread_id)
    if seq is not None and len(seq) > 0:
        snap = seq.pop(0)
        save_state()
        print(json.dumps(snap))
        sys.exit(0)
    threads = state.get("threads", {})
    if thread_id not in threads:
        sys.stderr.write(f"Thread '{thread_id}' not found.\n")
        sys.exit(1)
    # Apply optional hook that mutates state right after a show call (to test TOCTOU races!)
    snap = threads[thread_id]
    hook = state.get("after_show_race")
    if hook and hook.get("threadId") == thread_id:
        action = hook.get("action")
        if action == "clear_pending":
            snap_copy = json.loads(json.dumps(snap))
            threads[thread_id]["thread"]["pendingRequestCount"] = 0
            threads[thread_id]["thread"]["pendingQuestionRequestIds"] = []
            state["after_show_race"] = None
            save_state()
            print(json.dumps(snap_copy))
            sys.exit(0)
        elif action == "swap_pending":
            snap_copy = json.loads(json.dumps(snap))
            threads[thread_id]["thread"]["pendingRequestCount"] = 1
            threads[thread_id]["thread"]["pendingQuestionRequestIds"] = [hook["newRequestId"]]
            state["after_show_race"] = None
            save_state()
            print(json.dumps(snap_copy))
            sys.exit(0)
    print(json.dumps(snap))
    sys.exit(0)

if len(clean) >= 2 and clean[0] == "thread" and clean[1] == "send":
    if state.get("send_exit_127"):
        sys.stderr.write("T3 Code has moved or been removed.\n")
        sys.exit(127)
    if state.get("send_server_not_running"):
        sys.stderr.write("No running T3 Code server uses /tmp/fake. Start T3 Code, then retry.\n")
        sys.exit(1)
    if state.get("send_unreachable"):
        sys.stderr.write("Could not reach the T3 Code server at http://127.0.0.1:3773. ECONNRESET\n")
        sys.exit(1)
    if state.get("send_malformed"):
        sys.stdout.write("{not-valid-json")
        sys.exit(0)

    wait_flag = "--wait" in clean
    thread_id = clean[-2]
    msg_arg = clean[-1]
    if msg_arg != "-":
        sys.stderr.write("TEST ASSERTION FAILED: message must be passed via stdin '-'\n")
        sys.exit(99)

    # The client can time out while the server keeps working.
    sleep_s = state.get("send_sleep_secs", 0)
    if sleep_s > 0:
        time.sleep(sleep_s)

    threads = state.get("threads", {})
    if thread_id not in threads:
        sys.stderr.write(f"Thread '{thread_id}' not found.\n")
        sys.exit(1)

    t_entry = threads[thread_id]
    t = t_entry["thread"]
    pending_ids = t.get("pendingQuestionRequestIds", [])
    pending_count = t.get("pendingRequestCount", 0)

    # Mirror real binCli behavior: if pending questions exist, `t3 thread send` answers them!
    if pending_count > 1 or len(pending_ids) > 1:
        sys.stderr.write(f"Thread {thread_id} is waiting on {max(pending_count, len(pending_ids))} questions. Answer them in T3 Code.\n")
        sys.exit(1)

    if pending_count == 1:
        req_id = pending_ids[0] if pending_ids else "req-implicit"
        t["pendingRequestCount"] = 0
        t["pendingQuestionRequestIds"] = []
        if not wait_flag:
            t["status"] = "running"
            t["updatedAt"] = "2026-12-14T20:10:00Z"
            save_state()
            print(json.dumps({
                "threadId": thread_id,
                "requestId": req_id,
                "delivery": "answered"
            }))
            sys.exit(0)
        # With --wait after answering
        outcome = state.get("answer_wait_outcome", {"type": "completed", "reply": "Done after answer."})
        if outcome["type"] == "completed":
            t["status"] = "completed"
            t["activeRunId"] = None
            t["itemCount"] = t.get("itemCount", 0) + 1
            t["updatedAt"] = "2026-12-14T20:11:00Z"
            t_entry["messages"].append({"role": "assistant", "runId": t.get("latestRunId"), "text": outcome["reply"]})
            save_state()
            print(json.dumps({
                "threadId": thread_id,
                "runId": t.get("latestRunId"),
                "status": "completed",
                "reply": outcome["reply"],
                "error": None
            }))
            sys.exit(0)
        elif outcome["type"] == "needs_input":
            next_req = outcome["requestId"]
            t["status"] = "waiting"
            t["pendingRequestCount"] = 1
            t["pendingQuestionRequestIds"] = [next_req]
            t_entry["messages"].append({"role": "assistant", "runId": t.get("latestRunId"), "text": outcome.get("assistantText", "Follow-up question?")})
            save_state()
            print(json.dumps({
                "threadId": thread_id,
                "runId": t.get("latestRunId"),
                "status": "waiting",
                "reply": None,
                "error": None
            }))
            sys.stderr.write(f"Thread {thread_id} is waiting for an answer. Open it in T3 Code to respond.\n")
            sys.exit(2)

    # Normal message send (no pending question)
    is_busy = t.get("status") in ("preparing", "queued", "starting", "running")
    new_run_id = f"run-{t.get('runCount', 0) + 1}"
    t["runCount"] = t.get("runCount", 0) + 1
    t["itemCount"] = t.get("itemCount", 0) + 1
    t["latestRunId"] = new_run_id
    t["updatedAt"] = "2026-12-14T20:05:00Z"

    if not wait_flag:
        delivery = "queued" if is_busy else "started"
        status = "queued" if is_busy else "running"
        t["status"] = status
        t["activeRunId"] = new_run_id
        save_state()
        print(json.dumps({
            "threadId": thread_id,
            "messageId": f"msg-{t['itemCount']}",
            "runId": new_run_id,
            "status": status,
            "delivery": delivery
        }))
        sys.exit(0)

    # Wait mode outcomes
    outcome = state.get("send_wait_outcome", {"type": "completed", "reply": "All tests passed."})
    if outcome["type"] == "completed":
        t["status"] = "completed"
        t["activeRunId"] = None
        t["itemCount"] = t["itemCount"] + 1
        t_entry["messages"].append({"role": "assistant", "runId": new_run_id, "text": outcome["reply"]})
        save_state()
        payload = {
            "threadId": thread_id,
            "runId": new_run_id,
            "status": "completed",
            "reply": outcome["reply"],
            "error": None
        }
        if "output" in outcome:
            payload["output"] = outcome["output"]
        print(json.dumps(payload))
        sys.exit(0)
    elif outcome["type"] == "needs_input":
        req_id = outcome["requestId"]
        t["status"] = "waiting"
        t["activeRunId"] = new_run_id
        t["pendingRequestCount"] = 1
        t["pendingQuestionRequestIds"] = [req_id]
        if "assistantText" in outcome:
            t_entry["messages"].append({"role": "assistant", "runId": new_run_id, "text": outcome["assistantText"]})
        save_state()
        print(json.dumps({
            "threadId": thread_id,
            "runId": new_run_id,
            "status": "waiting",
            "reply": None,
            "error": None
        }))
        sys.stderr.write(f"Thread {thread_id} is waiting for an answer. Open it in T3 Code to respond.\n")
        sys.exit(2)
    elif outcome["type"] == "failed":
        t["status"] = "failed"
        t["activeRunId"] = None
        t_entry["error"] = outcome.get("error", "provider failed")
        save_state()
        print(json.dumps({
            "threadId": thread_id,
            "runId": new_run_id,
            "status": "failed",
            "reply": None,
            "error": outcome.get("error", "provider failed")
        }))
        sys.stderr.write(f"Thread {thread_id} stopped with status failed: {outcome.get('error', 'provider failed')}\n")
        sys.exit(1)

sys.stderr.write(f"Unexpected invocation: {argv}\n")
sys.exit(1)
"#;

fn thread_show_fixture(
    thread_id: &str,
    project_id: &str,
    title: &str,
    status: &str,
) -> serde_json::Value {
    serde_json::json!({
        "thread": {
            "threadId": thread_id,
            "projectId": project_id,
            "title": title,
            "link": format!("http://127.0.0.1:3773/threads/{thread_id}"),
            "status": status,
            "latestRunId": "run-0",
            "activeRunId": null,
            "providerInstanceId": "codex",
            "model": "gpt-5.4",
            "branch": "main",
            "worktreePath": null,
            "parentThreadId": null,
            "relationshipToParent": null,
            "readOnly": false,
            "runCount": 1,
            "itemCount": 2,
            "pendingRequestCount": 0,
            "pendingQuestionRequestIds": [],
            "archived": false,
            "settled": false,
            "snoozed": false,
            "pinned": false,
            "blockedOnThreadWait": false,
            "createdAt": "2026-12-14T19:00:00Z",
            "updatedAt": "2026-12-14T20:00:00Z"
        },
        "messages": [
            { "role": "user", "runId": "run-0", "text": "hello" },
            { "role": "assistant", "runId": "run-0", "text": "ready" }
        ],
        "error": null
    })
}

fn thread_summary_fixture(
    thread_id: &str,
    project_id: &str,
    title: &str,
    status: &str,
    relationship: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "threadId": thread_id,
        "projectId": project_id,
        "title": title,
        "link": format!("http://127.0.0.1:3773/threads/{thread_id}"),
        "status": status,
        "latestRunId": "run-0",
        "providerInstanceId": "codex",
        "model": "gpt-5.4",
        "waitingForInput": status == "waiting",
        "settled": false,
        "snoozed": false,
        "pinned": false,
        "blockedOnThreadWait": false,
        "parentThreadId": null,
        "relationshipToParent": relationship,
        "readOnly": false,
        "itemCount": 2,
        "createdAt": "2026-12-14T19:00:00Z",
        "updatedAt": "2026-12-14T20:00:00Z"
    })
}

// --- Link store tests -----------------------------------------------------------------------

#[test]
fn link_store_persists_only_stable_identifiers_with_0600_mode() {
    let dir = TempDir::new().expect("tempdir");
    let store = LinkStore::in_dir(dir.path());

    assert_eq!(store.load().expect("load empty"), None);

    let link = ThreadLink::local("proj-alpha", "thread-123").expect("valid link");
    store.save(&link).expect("save");

    let reloaded = LinkStore::in_dir(dir.path())
        .load()
        .expect("reload")
        .expect("some link");
    assert_eq!(reloaded, link);

    let mode = fs::metadata(store.path())
        .expect("meta")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);

    // Ensure persisted JSON contains ONLY version + identifiers + linked_at (no private fields).
    let json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(store.path()).expect("read")).expect("json");
    let obj = json.as_object().expect("object");
    let mut keys: Vec<&String> = obj.keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        vec![
            "environment_id",
            "linked_at",
            "project_id",
            "thread_id",
            "version"
        ]
    );

    assert!(store.clear().expect("clear first"));
    assert!(!store.clear().expect("clear second"));
    assert_eq!(store.load().expect("load after clear"), None);
}

#[test]
fn link_store_rejects_invalid_identifiers_corrupt_files_and_symlinks() {
    assert!(matches!(
        ThreadLink::local("", "thread-1"),
        Err(T3Error::InvalidIdentifier {
            kind: "project_id",
            ..
        })
    ));
    assert!(matches!(
        ThreadLink::local("proj-1", "--wait"),
        Err(T3Error::InvalidIdentifier {
            kind: "thread_id",
            ..
        })
    ));
    assert!(matches!(
        ThreadLink::local("proj-1", "thread with space"),
        Err(T3Error::InvalidIdentifier {
            kind: "thread_id",
            ..
        })
    ));
    assert!(matches!(
        ThreadLink::local("proj-1", "thread/escape"),
        Err(T3Error::InvalidIdentifier {
            kind: "thread_id",
            ..
        })
    ));
    assert!(matches!(
        ThreadLink::new("env\n1", "proj-1", "thread-1"),
        Err(T3Error::InvalidIdentifier {
            kind: "environment_id",
            ..
        })
    ));

    let dir = TempDir::new().expect("tempdir");
    let store = LinkStore::in_dir(dir.path());

    // Corrupt JSON fails cleanly rather than auto-resetting.
    fs::write(store.path(), "{not json").expect("write corrupt");
    assert!(matches!(
        store.load(),
        Err(T3Error::InvalidLinkState { .. })
    ));

    // Unsupported schema version rejected.
    fs::write(
        store.path(),
        r#"{"version":99,"environment_id":"local","project_id":"p1","thread_id":"t1","linked_at":"2026-12-14T20:00:00Z"}"#,
    )
    .expect("write v99");
    assert!(matches!(
        store.load(),
        Err(T3Error::InvalidLinkState { .. })
    ));

    // Unknown extra fields (e.g. accidental private title) rejected by deny_unknown_fields.
    fs::write(
        store.path(),
        r#"{"version":1,"environment_id":"local","project_id":"p1","thread_id":"t1","linked_at":"2026-12-14T20:00:00Z","title":"secret"}"#,
    )
    .expect("write extra field");
    assert!(matches!(
        store.load(),
        Err(T3Error::InvalidLinkState { .. })
    ));

    // Symlink refused on load, save, and clear.
    let target = dir.path().join("other.json");
    fs::write(&target, "{}").expect("write target");
    let symlink_path = dir.path().join("link-sym.json");
    std::os::unix::fs::symlink(&target, &symlink_path).expect("symlink");
    let sym_store = LinkStore::new(&symlink_path);
    assert!(matches!(
        sym_store.load(),
        Err(T3Error::InvalidLinkState { .. })
    ));
    let valid = ThreadLink::local("p1", "t1").expect("valid");
    assert!(matches!(
        sym_store.save(&valid),
        Err(T3Error::InvalidLinkState { .. })
    ));
    assert!(matches!(
        sym_store.clear(),
        Err(T3Error::InvalidLinkState { .. })
    ));
}

// --- Project, environment, thread listing & deterministic matching --------------------------

#[tokio::test]
async fn listing_projects_environments_and_threads_never_auto_links_latest() {
    let harness = FakeT3Harness::new(serde_json::json!({
        "environments": [
            {
                "environmentId": "env-mac",
                "label": "Work Mac",
                "status": "reachable",
                "access": "full-access",
                "urls": ["http://100.64.0.2:3773"],
                "lastError": null
            }
        ],
        "project_list_mode": "unsupported",
        "projects": [
            { "id": "proj-ghost", "title": "Ghost", "workspaceRoot": "/work/ghost" }
        ],
        "projects_by_selector": {
            "proj-ghost": [
                thread_summary_fixture("t-newest", "proj-ghost", "Documentation updates", "idle", None),
                thread_summary_fixture("t-sub", "proj-ghost", "Subagent worker", "running", Some("subagent")),
                thread_summary_fixture("t-older", "proj-ghost", "Voice interface", "completed", None)
            ],
            "/work/ghost": [
                thread_summary_fixture("t-newest", "proj-ghost", "Documentation updates", "idle", None),
                thread_summary_fixture("t-older", "proj-ghost", "Voice interface", "completed", None)
            ]
        }
    }));

    let transport = harness.transport();

    // Environments list works.
    let envs = transport.list_environments().await.expect("list envs");
    assert_eq!(envs.len(), 1);
    assert_eq!(envs[0].environment_id, "env-mac");

    // Current CLI without `t3 project list` returns UnsupportedCliSubcommand cleanly.
    assert!(matches!(
        transport.list_projects().await,
        Err(T3Error::UnsupportedCliSubcommand {
            subcommand: "project list"
        })
    ));

    // When a CLI supports `t3 project list --json` (array or wrapped), it parses cleanly.
    harness.set_state(serde_json::json!({
        "project_list_mode": "array",
        "projects": [
            { "id": "proj-ghost", "title": "Ghost", "workspaceRoot": "/work/ghost" }
        ],
        "projects_by_selector": {
            "proj-ghost": [
                thread_summary_fixture("t-newest", "proj-ghost", "Documentation updates", "idle", None),
                thread_summary_fixture("t-sub", "proj-ghost", "Subagent worker", "running", Some("subagent")),
                thread_summary_fixture("t-older", "proj-ghost", "Voice interface", "completed", None)
            ],
            "/work/ghost": [
                thread_summary_fixture("t-newest", "proj-ghost", "Documentation updates", "idle", None),
                thread_summary_fixture("t-older", "proj-ghost", "Voice interface", "completed", None)
            ]
        }
    }));
    let projects = transport
        .list_projects()
        .await
        .expect("list projects array");
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].id, "proj-ghost");

    // Listing threads filters out subagents and NEVER auto-links a thread.
    let threads = transport
        .list_threads(&ProjectSelector::Id("proj-ghost".into()))
        .await
        .expect("list threads");
    assert_eq!(threads.len(), 2);
    assert_eq!(threads[0].thread_id, "t-newest");
    assert_eq!(threads[1].thread_id, "t-older");
    assert_eq!(transport.current_link().expect("link"), None);

    // Discovering projects from explicit workspace roots skips unregistered paths and deduplicates.
    let discovered = transport
        .list_projects_from_roots(&[
            PathBuf::from("/work/ghost"),
            PathBuf::from("/work/unregistered"),
            PathBuf::from("/work/ghost"),
        ])
        .await
        .expect("discover");
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].project_id.as_deref(), Some("proj-ghost"));
    assert_eq!(discovered[0].threads.len(), 2);
}

#[test]
fn deterministic_thread_matching_never_falls_back_to_newest() {
    let candidates: Vec<ThreadSummary> = vec![
        serde_json::from_value(thread_summary_fixture(
            "t-1",
            "p-1",
            "Documentation guide",
            "idle",
            None,
        ))
        .unwrap(),
        serde_json::from_value(thread_summary_fixture(
            "t-2",
            "p-1",
            "Documentation API",
            "idle",
            None,
        ))
        .unwrap(),
        serde_json::from_value(thread_summary_fixture(
            "t-3",
            "p-1",
            "Voice transport",
            "completed",
            None,
        ))
        .unwrap(),
    ];

    // Empty query NEVER picks newest.
    assert_eq!(
        match_threads(&candidates, "", 5),
        ThreadMatchResult::NoMatch
    );
    assert_eq!(
        match_threads(&candidates, "   ", 5),
        ThreadMatchResult::NoMatch
    );

    // Ambiguous prefix returns choices instead of picking newest.
    match match_threads(&candidates, "documentation", 5) {
        ThreadMatchResult::Ambiguous(list) => {
            assert_eq!(list.len(), 2);
            assert_eq!(select_thread_by_number(&list, 0), None);
            assert_eq!(
                select_thread_by_number(&list, 1).map(|t| t.thread_id.as_str()),
                Some("t-1")
            );
            assert_eq!(
                select_thread_by_number(&list, 2).map(|t| t.thread_id.as_str()),
                Some("t-2")
            );
            assert_eq!(select_thread_by_number(&list, 3), None);
        }
        other => panic!("expected Ambiguous, got {other:?}"),
    }

    // Unique match resolves directly.
    match match_threads(&candidates, "voice transport", 5) {
        ThreadMatchResult::Unique(t) => assert_eq!(t.thread_id, "t-3"),
        other => panic!("expected Unique, got {other:?}"),
    }

    // Exact ID resolves uniquely.
    match match_threads(&candidates, "t-2", 5) {
        ThreadMatchResult::Unique(t) => assert_eq!(t.thread_id, "t-2"),
        other => panic!("expected Unique, got {other:?}"),
    }
}

// --- Explicit linking, inspection, and stdin-only sending -----------------------------------

#[tokio::test]
async fn link_validates_project_and_sends_private_text_only_on_stdin() {
    let mut ro = thread_show_fixture("t-ro", "proj-1", "Readonly subagent", "idle");
    ro["thread"]["readOnly"] = serde_json::json!(true);

    let harness = FakeT3Harness::new(serde_json::json!({
        "threads": {
            "t-main": thread_show_fixture("t-main", "proj-1", "Main work", "idle"),
            "t-ro": ro
        },
        "send_wait_outcome": {
            "type": "completed",
            "reply": "All 42 tests passed."
        }
    }));

    let transport = harness.transport();

    // Unlinked send fails cleanly without spawning `t3 thread send`.
    assert!(matches!(
        transport.send_to_linked("run tests", SendMode::Wait).await,
        Err(T3Error::NoLinkedThread)
    ));

    // Wrong project ID refused and nothing persisted.
    assert!(matches!(
        transport
            .link_thread(ThreadLink::local("proj-wrong", "t-main").unwrap())
            .await,
        Err(T3Error::LinkProjectMismatch { .. })
    ));
    assert_eq!(transport.current_link().unwrap(), None);

    // Read-only thread refused.
    assert!(matches!(
        transport
            .link_thread(ThreadLink::local("proj-1", "t-ro").unwrap())
            .await,
        Err(T3Error::ThreadReadOnly { .. })
    ));

    // Valid explicit link succeeds and persists.
    let linked = transport
        .link_thread(ThreadLink::local("proj-1", "t-main").unwrap())
        .await
        .expect("link valid thread");
    assert_eq!(linked.health, LinkHealth::Ready);
    assert_eq!(linked.link.thread_id, "t-main");

    // Send a sensitive instruction containing flag-like tokens & newlines.
    let secret_instruction = "Run the tests --secret-token=TOPSECRET999\nand report failures.";
    let outcome = transport
        .send_to_linked(secret_instruction, SendMode::Wait)
        .await
        .expect("send completed");

    match outcome {
        SendOutcome::Replied(reply) => {
            assert_eq!(reply.thread_id, "t-main");
            assert_eq!(reply.project_id, "proj-1");
            assert_eq!(reply.text.as_deref(), Some("All 42 tests passed."));
        }
        other => panic!("expected Replied, got {other:?}"),
    }

    // Verify private instruction NEVER appeared in argv or persisted link state, ONLY on stdin!
    let calls = harness.calls();
    let send_calls: Vec<&RecordedCall> = calls
        .iter()
        .filter(|c| {
            c.argv.first().map(String::as_str) == Some("thread")
                && c.argv.get(1).map(String::as_str) == Some("send")
        })
        .collect();
    assert_eq!(send_calls.len(), 1);
    assert_eq!(
        send_calls[0].argv,
        vec!["thread", "send", "--wait", "--json", "t-main", "-"]
    );
    assert_eq!(send_calls[0].stdin.as_deref(), Some(secret_instruction));
    for call in &calls {
        for arg in &call.argv {
            assert!(
                !arg.contains("TOPSECRET999"),
                "private content leaked into argv: {arg}"
            );
        }
    }
    let link_disk = fs::read_to_string(harness.link_store.path()).expect("read link file");
    assert!(!link_disk.contains("TOPSECRET999"));
    assert!(!link_disk.contains("Main work"));
}

#[tokio::test]
async fn enqueue_confirms_queued_only_when_thread_is_busy() {
    let harness = FakeT3Harness::new(serde_json::json!({
        "threads": {
            "t-busy": thread_show_fixture("t-busy", "proj-1", "Busy thread", "running"),
            "t-idle": thread_show_fixture("t-idle", "proj-1", "Idle thread", "idle")
        }
    }));
    let transport = harness.transport();

    transport
        .link_thread(ThreadLink::local("proj-1", "t-busy").unwrap())
        .await
        .expect("link busy");
    match transport
        .send_to_linked("check logs next", SendMode::Enqueue)
        .await
        .expect("enqueue busy")
    {
        SendOutcome::Dispatched(r) => {
            assert_eq!(r.delivery, DeliveryKind::Queued);
            assert!(r.is_confirmed_queued());
        }
        other => panic!("expected Dispatched, got {other:?}"),
    }

    transport
        .link_thread(ThreadLink::local("proj-1", "t-idle").unwrap())
        .await
        .expect("link idle");
    match transport
        .send_to_linked("check logs now", SendMode::Enqueue)
        .await
        .expect("enqueue idle")
    {
        SendOutcome::Dispatched(r) => {
            assert_eq!(r.delivery, DeliveryKind::Started);
            assert!(!r.is_confirmed_queued());
        }
        other => panic!("expected Dispatched, got {other:?}"),
    }
}

// --- Pending questions & race-safe answering ------------------------------------------------

#[tokio::test]
async fn exit_code_2_returns_correlated_pending_question_and_blocks_unrelated_sends() {
    let harness = FakeT3Harness::new(serde_json::json!({
        "threads": {
            "t-q": thread_show_fixture("t-q", "proj-1", "Question thread", "idle")
        },
        "send_wait_outcome": {
            "type": "needs_input",
            "requestId": "req-deploy-1",
            "assistantText": "Should I deploy to staging or production?"
        },
        "answer_wait_outcome": {
            "type": "completed",
            "reply": "Deployed to staging."
        }
    }));
    let transport = harness.transport();
    transport
        .link_thread(ThreadLink::local("proj-1", "t-q").unwrap())
        .await
        .expect("link");

    // 1. Send instruction -> exit code 2 -> PendingQuestion populated via follow-up show.
    let pending_ref = match transport
        .send_to_linked("deploy the branch", SendMode::Wait)
        .await
        .expect("wait hit exit 2")
    {
        SendOutcome::PendingQuestion { pending, .. } => {
            let single = pending.as_single().expect("single pending question");
            assert_eq!(single.reference.request_id.as_deref(), Some("req-deploy-1"));
            assert_eq!(
                single.latest_assistant_context.as_deref(),
                Some("Should I deploy to staging or production?")
            );
            single.reference.clone()
        }
        other => panic!("expected PendingQuestion, got {other:?}"),
    };

    // 2. Sending a NEW instruction while question is pending is refused before invoking `send`.
    let calls_before = harness.calls().len();
    let blocked = transport
        .send_to_linked("unrelated instruction", SendMode::Wait)
        .await;
    assert!(matches!(
        blocked,
        Err(T3Error::PendingQuestionBlocksSend { .. })
    ));
    let send_calls_added = harness.calls()[calls_before..]
        .iter()
        .filter(|c| c.argv.get(1).map(String::as_str) == Some("send"))
        .count();
    assert_eq!(
        send_calls_added, 0,
        "must not invoke t3 thread send when blocked"
    );

    // 3. Answering with wrong thread reference is refused without touching `t3`.
    let mut wrong_ref = pending_ref.clone();
    wrong_ref.thread_id = "t-other".to_string();
    assert!(matches!(
        transport
            .answer_pending_question(&wrong_ref, "staging", AnswerMode::Submit)
            .await,
        Err(T3Error::QuestionThreadMismatch { .. })
    ));

    // 4. Answering the exact correlated question succeeds (SubmitAndWait).
    match transport
        .answer_pending_question(&pending_ref, "staging", AnswerMode::SubmitAndWait)
        .await
        .expect("answer succeeded")
    {
        AnswerOutcome::Replied(reply) => {
            assert_eq!(reply.text.as_deref(), Some("Deployed to staging."));
        }
        other => panic!("expected Replied, got {other:?}"),
    }
}

#[tokio::test]
async fn answer_rejects_stale_changed_multiple_and_toctou_raced_questions() {
    let mut waiting = thread_show_fixture("t-race", "proj-1", "Race thread", "waiting");
    waiting["thread"]["pendingRequestCount"] = serde_json::json!(1);
    waiting["thread"]["pendingQuestionRequestIds"] = serde_json::json!(["req-1"]);

    let harness = FakeT3Harness::new(serde_json::json!({
        "threads": { "t-race": waiting }
    }));
    let transport = harness.transport();
    transport
        .link_thread(ThreadLink::local("proj-1", "t-race").unwrap())
        .await
        .expect("link");

    let req1 = PendingQuestionRef {
        environment_id: LOCAL_ENVIRONMENT_ID.into(),
        project_id: "proj-1".into(),
        thread_id: "t-race".into(),
        request_id: Some("req-1".into()),
        run_id: Some("run-0".into()),
    };

    // Race A: answered elsewhere BEFORE our pre-check show.
    harness.set_state(serde_json::json!({
        "threads": { "t-race": thread_show_fixture("t-race", "proj-1", "Race thread", "running") }
    }));
    assert!(matches!(
        transport
            .answer_pending_question(&req1, "yes", AnswerMode::Submit)
            .await,
        Err(T3Error::QuestionNoLongerPending { .. })
    ));

    // Race B: req-1 was answered elsewhere and a DIFFERENT question req-2 is now waiting.
    let mut changed = thread_show_fixture("t-race", "proj-1", "Race thread", "waiting");
    changed["thread"]["pendingRequestCount"] = serde_json::json!(1);
    changed["thread"]["pendingQuestionRequestIds"] = serde_json::json!(["req-2"]);
    harness.set_state(serde_json::json!({
        "threads": { "t-race": changed }
    }));
    assert!(matches!(
        transport
            .answer_pending_question(&req1, "yes", AnswerMode::Submit)
            .await,
        Err(T3Error::QuestionChanged {
            expected_request_id: Some(ref exp),
            current_request_id: Some(ref cur),
            ..
        }) if exp == "req-1" && cur == "req-2"
    ));

    // Race C: multiple questions pending.
    let mut multi = thread_show_fixture("t-race", "proj-1", "Race thread", "waiting");
    multi["thread"]["pendingRequestCount"] = serde_json::json!(2);
    multi["thread"]["pendingQuestionRequestIds"] = serde_json::json!(["req-1", "req-2"]);
    harness.set_state(serde_json::json!({
        "threads": { "t-race": multi }
    }));
    assert!(matches!(
        transport
            .answer_pending_question(&req1, "yes", AnswerMode::Submit)
            .await,
        Err(T3Error::MultiplePendingQuestions { count: 2, .. })
    ));

    // Race D: server omits pendingQuestionRequestIds when we require exact req-1 -> unverifiable.
    let mut no_ids = thread_show_fixture("t-race", "proj-1", "Race thread", "waiting");
    no_ids["thread"]["pendingRequestCount"] = serde_json::json!(1);
    no_ids["thread"]["pendingQuestionRequestIds"] = serde_json::json!([]);
    harness.set_state(serde_json::json!({
        "threads": { "t-race": no_ids }
    }));
    assert!(matches!(
        transport
            .answer_pending_question(&req1, "yes", AnswerMode::Submit)
            .await,
        Err(T3Error::QuestionIdentityUnverifiable { .. })
    ));

    // Race E (sub-millisecond TOCTOU): req-1 is visible on pre-check `show`, then cleared in
    // T3 UI BEFORE `send` runs -> `AnswerMode::Submit` detects AnswerRacedToNewTurn!
    let mut toctou_clear = thread_show_fixture("t-race", "proj-1", "Race thread", "waiting");
    toctou_clear["thread"]["pendingRequestCount"] = serde_json::json!(1);
    toctou_clear["thread"]["pendingQuestionRequestIds"] = serde_json::json!(["req-1"]);
    harness.set_state(serde_json::json!({
        "threads": { "t-race": toctou_clear },
        "after_show_race": { "threadId": "t-race", "action": "clear_pending" }
    }));
    assert!(matches!(
        transport
            .answer_pending_question(&req1, "yes", AnswerMode::Submit)
            .await,
        Err(T3Error::AnswerRacedToNewTurn {
            delivery: DeliveryKind::Started,
            ..
        })
    ));

    // Race F (sub-millisecond TOCTOU): req-1 is visible on `show`, then swapped to req-2 before
    // `send` runs -> `AnswerMode::Submit` detects AnsweredDifferentRequest!
    let mut toctou_swap = thread_show_fixture("t-race", "proj-1", "Race thread", "waiting");
    toctou_swap["thread"]["pendingRequestCount"] = serde_json::json!(1);
    toctou_swap["thread"]["pendingQuestionRequestIds"] = serde_json::json!(["req-1"]);
    harness.set_state(serde_json::json!({
        "threads": { "t-race": toctou_swap },
        "after_show_race": {
            "threadId": "t-race",
            "action": "swap_pending",
            "newRequestId": "req-2"
        }
    }));
    assert!(matches!(
        transport
            .answer_pending_question(&req1, "yes", AnswerMode::Submit)
            .await,
        Err(T3Error::AnsweredDifferentRequest {
            expected_request_id,
            actual_request_id,
            ..
        }) if expected_request_id == "req-1" && actual_request_id == "req-2"
    ));

    // Happy path with AnswerMode::Submit confirms exact requestId.
    let mut happy = thread_show_fixture("t-race", "proj-1", "Race thread", "waiting");
    happy["thread"]["pendingRequestCount"] = serde_json::json!(1);
    happy["thread"]["pendingQuestionRequestIds"] = serde_json::json!(["req-1"]);
    harness.set_state(serde_json::json!({
        "threads": { "t-race": happy }
    }));
    match transport
        .answer_pending_question(&req1, "option A", AnswerMode::Submit)
        .await
        .expect("submit answer")
    {
        AnswerOutcome::Answered(receipt) => {
            assert_eq!(receipt.thread_id, "t-race");
            assert_eq!(receipt.request_id, "req-1");
        }
        other => panic!("expected Answered, got {other:?}"),
    }
}

// --- Definite errors vs uncertain delivery & reconciliation (no blind retry) ----------------

#[tokio::test]
async fn distinguishes_definite_errors_from_uncertain_delivery_and_reconciles() {
    let harness = FakeT3Harness::new(serde_json::json!({
        "threads": {
            "t-err": thread_show_fixture("t-err", "proj-1", "Error thread", "idle")
        },
        "send_server_not_running": true
    }));
    let transport = harness.transport();
    transport
        .link_thread(ThreadLink::local("proj-1", "t-err").unwrap())
        .await
        .expect("link");

    // 1. Definite pre-delivery failure: ServerNotRunning, zero retries.
    let err = transport
        .send_to_linked("run build", SendMode::Wait)
        .await
        .unwrap_err();
    assert!(matches!(err, T3Error::ServerNotRunning));
    assert!(err.is_definite_non_delivery());
    let send_count = harness
        .calls()
        .iter()
        .filter(|c| c.argv.get(1).map(String::as_str) == Some("send"))
        .count();
    assert_eq!(send_count, 1, "must never blindly retry");

    // 2. Definite post-delivery run failure: RunFailed (exit 1 with structured status).
    harness.set_state(serde_json::json!({
        "threads": {
            "t-err": thread_show_fixture("t-err", "proj-1", "Error thread", "idle")
        },
        "send_wait_outcome": {
            "type": "failed",
            "error": "model overloaded"
        }
    }));
    let err = transport
        .send_to_linked("run build", SendMode::Wait)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        T3Error::RunFailed {
            status: RunStatus::Failed,
            ..
        }
    ));
    assert!(!err.is_definite_non_delivery());

    // 3. Mid-flight unreachable during send -> UncertainDelivery (NOT definite non-delivery).
    harness.set_state(serde_json::json!({
        "threads": {
            "t-err": thread_show_fixture("t-err", "proj-1", "Error thread", "idle")
        },
        "send_unreachable": true
    }));
    let err = transport
        .send_to_linked("run build", SendMode::Wait)
        .await
        .unwrap_err();
    let uncertain = err
        .as_uncertain_delivery()
        .expect("unreachable during send must be UncertainDelivery");
    assert_eq!(uncertain.reason, UncertaintyReason::ServerUnreachable);
    assert!(!err.is_definite_non_delivery());

    // Reconcile when nothing changed on server -> NoStateChangeObserved.
    harness.set_state(serde_json::json!({
        "threads": {
            "t-err": thread_show_fixture("t-err", "proj-1", "Error thread", "idle")
        }
    }));
    assert!(matches!(
        transport.reconcile(uncertain).await.expect("reconcile"),
        Reconciliation::NoStateChangeObserved { .. }
    ));

    // 4. Timeout during send where server actually accepted the turn -> reconcile observes progress!
    harness.set_state(serde_json::json!({
        "threads": {
            "t-err": thread_show_fixture("t-err", "proj-1", "Error thread", "idle")
        },
        "send_sleep_secs": 2
    }));
    let fast_timeout = harness.transport_with_wait_timeout(Duration::from_millis(200));
    let err = fast_timeout
        .send_to_linked("slow build", SendMode::Wait)
        .await
        .unwrap_err();
    let uncertain = err.as_uncertain_delivery().expect("timeout -> uncertain");
    assert_eq!(uncertain.reason, UncertaintyReason::Timeout);

    // Advance the fake server independently of the killed CLI. Python startup
    // and a JSON write need not both fit within the client's 200 ms timeout.
    let mut finished = thread_show_fixture("t-err", "proj-1", "Error thread", "completed");
    finished["thread"]["runCount"] = 2.into();
    finished["thread"]["itemCount"] = 4.into();
    finished["thread"]["latestRunId"] = "run-2".into();
    finished["thread"]["updatedAt"] = "2026-12-14T20:20:00Z".into();
    finished["messages"].as_array_mut().unwrap().extend([
        serde_json::json!({"role": "user", "runId": "run-2", "text": "slow build"}),
        serde_json::json!({
            "role": "assistant",
            "runId": "run-2",
            "text": "Finished while client timed out."
        }),
    ]);
    harness.set_state(serde_json::json!({ "threads": { "t-err": finished } }));

    match fast_timeout.reconcile(uncertain).await.expect("reconcile") {
        Reconciliation::ObservedCompleted { latest_reply, .. } => {
            assert_eq!(
                latest_reply.as_deref(),
                Some("Finished while client timed out.")
            );
        }
        other => panic!("expected ObservedCompleted, got {other:?}"),
    }

    // 5. Missing `t3` binary returns CliNotFound (definite non-delivery).
    let missing = T3Transport::new(
        CliConfig::with_program(harness.dir().join("does-not-exist-t3")),
        harness.link_store.clone(),
    );
    let err = missing.inspect_linked(1).await.unwrap_err();
    assert!(matches!(err, T3Error::CliNotFound));
    assert!(err.is_definite_non_delivery());
}

#[tokio::test]
async fn reconcile_uncertain_answer_and_wait_for_run() {
    let mut waiting = thread_show_fixture("t-w", "proj-1", "Wait thread", "waiting");
    waiting["thread"]["pendingRequestCount"] = serde_json::json!(1);
    waiting["thread"]["pendingQuestionRequestIds"] = serde_json::json!(["req-9"]);

    let harness = FakeT3Harness::new(serde_json::json!({
        "threads": { "t-w": waiting },
        "send_malformed": true
    }));
    let transport = harness.transport();
    transport
        .link_thread(ThreadLink::local("proj-1", "t-w").unwrap())
        .await
        .expect("link");

    let qref = PendingQuestionRef {
        environment_id: LOCAL_ENVIRONMENT_ID.into(),
        project_id: "proj-1".into(),
        thread_id: "t-w".into(),
        request_id: Some("req-9".into()),
        run_id: Some("run-0".into()),
    };

    // Malformed stdout during answer -> UncertainDelivery.
    let err = transport
        .answer_pending_question(&qref, "yes", AnswerMode::Submit)
        .await
        .unwrap_err();
    let uncertain = err.as_uncertain_delivery().expect("malformed -> uncertain");
    assert_eq!(uncertain.reason, UncertaintyReason::MalformedResponse);

    // Reconcile while req-9 is STILL pending -> QuestionStillPending.
    match transport
        .reconcile(uncertain)
        .await
        .expect("reconcile still")
    {
        Reconciliation::QuestionStillPending { pending, .. } => {
            assert_eq!(pending.reference.request_id.as_deref(), Some("req-9"));
        }
        other => panic!("expected QuestionStillPending, got {other:?}"),
    }

    // Reconcile after req-9 was cleared -> QuestionNoLongerPending / ObservedCompleted.
    harness.set_state(serde_json::json!({
        "threads": {
            "t-w": thread_show_fixture("t-w", "proj-1", "Wait thread", "completed")
        }
    }));
    assert!(matches!(
        transport
            .reconcile(uncertain)
            .await
            .expect("reconcile done"),
        Reconciliation::ObservedCompleted { .. }
    ));

    // wait_for_run polls show snapshots until run completes.
    let mut running = thread_show_fixture("t-w", "proj-1", "Wait thread", "running");
    running["thread"]["latestRunId"] = serde_json::json!("run-5");
    running["thread"]["activeRunId"] = serde_json::json!("run-5");

    let mut done = thread_show_fixture("t-w", "proj-1", "Wait thread", "completed");
    done["thread"]["latestRunId"] = serde_json::json!("run-5");
    done["thread"]["activeRunId"] = serde_json::json!(null);
    done["messages"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "role": "assistant",
            "runId": "run-5",
            "text": "Run 5 finished."
        }));

    harness.set_state(serde_json::json!({
        "threads": { "t-w": done },
        "show_sequence": { "t-w": [running, done] }
    }));

    match transport
        .wait_for_run(
            "t-w",
            "run-5",
            Duration::from_millis(50),
            Duration::from_secs(2),
        )
        .await
        .expect("wait_for_run")
    {
        RunWaitOutcome::Completed { reply, .. } => {
            assert_eq!(reply.as_deref(), Some("Run 5 finished."));
        }
        other => panic!("expected Completed, got {other:?}"),
    }
}

#[test]
fn debug_formatting_redacts_private_cli_payloads() {
    let req = CliRequest {
        operation: "thread send",
        args: vec![
            "thread".into(),
            "send".into(),
            "--json".into(),
            "t-1".into(),
            "-".into(),
        ],
        stdin: Some(zeroize::Zeroizing::new("SUPER_PRIVATE_SPEECH".into())),
        timeout: Duration::from_secs(5),
    };
    let req_dbg = format!("{req:?}");
    assert!(!req_dbg.contains("SUPER_PRIVATE_SPEECH"));
    assert!(req_dbg.contains("stdin_bytes"));

    let out = CliOutput {
        exit_code: Some(0),
        stdout: b"SUPER_PRIVATE_REPLY".to_vec(),
        stderr: b"SUPER_PRIVATE_STDERR".to_vec(),
    };
    let out_dbg = format!("{out:?}");
    assert!(!out_dbg.contains("SUPER_PRIVATE_REPLY"));
    assert!(!out_dbg.contains("SUPER_PRIVATE_STDERR"));
    assert!(out_dbg.contains("stdout_bytes"));
}

#[tokio::test]
async fn environment_mismatch_and_base_dir_forwarding_work() {
    let harness = FakeT3Harness::new(serde_json::json!({
        "threads": {
            "t-env": thread_show_fixture("t-env", "proj-1", "Env thread", "idle")
        }
    }));

    let mut cfg = CliConfig::with_program(&harness.t3_bin);
    cfg.base_dir = Some(harness.dir().join("custom-t3-home"));
    let transport = T3Transport::new(cfg, harness.link_store.clone());

    // Non-local environment link is refused on a local transport (never silently redirected).
    let remote_link = ThreadLink::new("env-remote", "proj-1", "t-env").expect("valid link");
    assert!(matches!(
        transport.link_thread(remote_link.clone()).await,
        Err(T3Error::EnvironmentMismatch { expected, actual })
            if expected == LOCAL_ENVIRONMENT_ID && actual == "env-remote"
    ));

    // Persist a remote link directly into store; inspect_linked refuses it too.
    harness.link_store.save(&remote_link).expect("save remote");
    assert!(matches!(
        transport.inspect_linked(1).await,
        Err(T3Error::EnvironmentMismatch { .. })
    ));

    // Switching back to a matching local link forwards `--base-dir` cleanly.
    transport
        .link_thread(ThreadLink::local("proj-1", "t-env").unwrap())
        .await
        .expect("link local");
    let calls = harness.calls();
    assert!(calls.iter().any(|c| {
        c.argv
            .windows(2)
            .any(|w| w[0] == "--base-dir" && w[1].ends_with("custom-t3-home"))
    }));
}

#[tokio::test]
async fn enqueue_detects_toctou_race_into_newly_arrived_question() {
    let harness = FakeT3Harness::new(serde_json::json!({
        "threads": {
            "t-r": thread_show_fixture("t-r", "proj-1", "Race enqueue", "idle")
        }
    }));
    let transport = harness.transport();
    transport
        .link_thread(ThreadLink::local("proj-1", "t-r").unwrap())
        .await
        .expect("link");

    // Simulate a pending question appearing right after pre-check `show`, before `send` runs.
    harness.set_state(serde_json::json!({
        "threads": {
            "t-r": thread_show_fixture("t-r", "proj-1", "Race enqueue", "idle")
        },
        "after_show_race": {
            "threadId": "t-r",
            "action": "swap_pending",
            "newRequestId": "req-sudden"
        }
    }));

    let err = transport
        .send_to_linked("start tests", SendMode::Enqueue)
        .await
        .unwrap_err();
    let uncertain = err
        .as_uncertain_delivery()
        .expect("race into question answer must be UncertainDelivery");
    assert_eq!(
        uncertain.reason,
        UncertaintyReason::RacedIntoQuestionAnswer {
            request_id: "req-sudden".to_string()
        }
    );
}

/// Wraps [`ProcessCli`] (running the real fake `t3` script) and invokes a one-shot hook
/// immediately after a `thread show` subprocess completes, deterministically simulating the
/// Settings API switching or clearing `t3-link.json` while preflight awaits `thread show`.
struct LinkMutatingCli {
    on_show: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl LinkMutatingCli {
    fn new(hook: impl FnOnce() + Send + 'static) -> Self {
        Self {
            on_show: std::sync::Mutex::new(Some(Box::new(hook))),
        }
    }
}

#[async_trait::async_trait]
impl T3Cli for LinkMutatingCli {
    async fn run(&self, config: &CliConfig, request: CliRequest) -> Result<CliOutput, T3Error> {
        let is_show =
            request.args.len() >= 2 && request.args[0] == "thread" && request.args[1] == "show";
        let out = ProcessCli.run(config, request).await;
        if is_show && let Some(hook) = self.on_show.lock().unwrap().take() {
            hook();
        }
        out
    }
}

fn question_on_a() -> PendingQuestionRef {
    PendingQuestionRef {
        environment_id: LOCAL_ENVIRONMENT_ID.into(),
        project_id: "proj-1".into(),
        thread_id: "t-a".into(),
        request_id: Some("req-1".into()),
        run_id: Some("run-1".into()),
    }
}

/// Both destinations have the same pending request ID in the answer tests.
/// Only the original thread may be inspected, even if the replacement looks valid.
fn change_during_show(next: Option<&'static str>, pending: bool) -> (FakeT3Harness, T3Transport) {
    let thread = |id, name| {
        let mut show =
            thread_show_fixture(id, "proj-1", name, if pending { "waiting" } else { "idle" });
        if pending {
            show["thread"]["pendingRequestCount"] = 1.into();
            show["thread"]["pendingQuestionRequestIds"] = serde_json::json!(["req-1"]);
        }
        show
    };
    let harness = FakeT3Harness::new(serde_json::json!({
        "threads": {"t-a": thread("t-a", "Thread A"), "t-b": thread("t-b", "Thread B")}
    }));
    let store = harness.link_store.clone();
    store
        .save(&ThreadLink::local("proj-1", "t-a").unwrap())
        .unwrap();
    let cli = LinkMutatingCli::new(move || match next {
        Some(id) => store
            .save(&ThreadLink::local("proj-1", id).unwrap())
            .unwrap(),
        None => assert!(store.clear().unwrap()),
    });
    let transport =
        T3Transport::with_cli(harness.config(), harness.link_store.clone(), Arc::new(cli));
    (harness, transport)
}

fn assert_only_checked_a(
    h: &FakeT3Harness,
    err: T3Error,
    next: Option<&str>,
    mode: impl std::fmt::Debug,
) {
    assert!(
        err.is_definite_non_delivery(),
        "{mode:?}, {next:?}: {err:?}"
    );
    let T3Error::LinkChanged {
        expected_thread_id,
        current_thread_id,
    } = err
    else {
        panic!("{mode:?}, {next:?}: {err:?}")
    };
    assert_eq!(expected_thread_id.as_deref(), Some("t-a"), "{mode:?}");
    assert_eq!(current_thread_id.as_deref(), next, "{mode:?}");
    let calls = h.calls();
    assert_eq!(calls.len(), 1, "{mode:?}, {next:?}: only preflight may run");
    assert_eq!(&calls[0].argv[..2], ["thread", "show"], "{mode:?}");
    assert_eq!(calls[0].argv.last().unwrap(), "t-a", "{mode:?}");
    assert_eq!(
        h.link_store.load().unwrap().map(|l| l.thread_id).as_deref(),
        next,
        "{mode:?}"
    );
}

#[tokio::test]
async fn send_to_linked_aborts_when_the_link_changes_during_show() {
    for mode in [SendMode::Enqueue, SendMode::Wait] {
        for next in [Some("t-b"), None] {
            let (h, transport) = change_during_show(next, false);
            let err = transport
                .send_to_linked("run tests", mode)
                .await
                .unwrap_err();
            assert_only_checked_a(&h, err, next, mode);
        }
    }
}

#[tokio::test]
async fn answer_pending_question_aborts_without_sending_when_link_switches_or_clears_during_show() {
    for mode in [AnswerMode::Submit, AnswerMode::SubmitAndWait] {
        for next in [Some("t-b"), None] {
            let (h, transport) = change_during_show(next, true);
            let err = transport
                .answer_pending_question(&question_on_a(), "Staging", mode)
                .await
                .unwrap_err();
            assert_only_checked_a(&h, err, next, mode);
        }
    }
}

#[tokio::test]
async fn answer_pending_question_rejects_pre_show_switch_or_unlink_without_cli_calls() {
    let harness = FakeT3Harness::new(serde_json::json!({
        "threads": {
            "t-a": thread_show_fixture("t-a", "proj-1", "Thread A", "idle"),
            "t-b": thread_show_fixture("t-b", "proj-1", "Thread B", "idle"),
        }
    }));
    let transport = harness.transport();
    let q_ref = question_on_a();

    // Switched to t-b before answering.
    harness
        .link_store
        .save(&ThreadLink::local("proj-1", "t-b").unwrap())
        .unwrap();
    let err = transport
        .answer_pending_question(&q_ref, "Staging", AnswerMode::Submit)
        .await
        .unwrap_err();
    assert!(err.is_definite_non_delivery());
    assert!(matches!(
        err,
        T3Error::QuestionThreadMismatch {
            ref expected_thread_id,
            ref actual_thread_id,
        } if expected_thread_id == "t-b" && actual_thread_id == "t-a"
    ));

    // Cleared before answering.
    harness.link_store.clear().unwrap();
    let err = transport
        .answer_pending_question(&q_ref, "Staging", AnswerMode::Submit)
        .await
        .unwrap_err();
    assert!(err.is_definite_non_delivery());
    assert!(matches!(err, T3Error::NoLinkedThread));

    assert!(
        harness.calls().is_empty(),
        "no CLI calls should run when link already moved away or cleared"
    );
}

/// A draft written for one thread is sent only to that thread: a link that
/// names another thread, or none, refuses before the CLI is called, and a
/// switch while the destination is inspected refuses before anything is sent.
#[tokio::test]
async fn send_to_sends_only_to_the_thread_the_caller_holds() {
    let a = ThreadLink::local("proj-1", "t-a").unwrap();
    let b = ThreadLink::local("proj-1", "t-b").unwrap();
    let fixture = || {
        FakeT3Harness::new(serde_json::json!({
            "threads": {
                "t-a": thread_show_fixture("t-a", "proj-1", "Thread A", "idle"),
                "t-b": thread_show_fixture("t-b", "proj-1", "Thread B", "idle"),
            }
        }))
    };

    // Refused before any CLI call: another thread linked, nothing linked,
    // or no text.
    for (linked, text, case) in [
        (Some(&b), "run tests", "another thread is linked"),
        (None, "run tests", "nothing is linked"),
        (Some(&a), "   ", "the message is empty"),
    ] {
        let harness = fixture();
        if let Some(link) = linked {
            harness.link_store.save(link).unwrap();
        }
        let err = harness
            .transport()
            .send_to(&a, text, SendMode::Enqueue)
            .await
            .unwrap_err();
        assert!(err.is_definite_non_delivery(), "{case}: {err:?}");
        match case {
            "another thread is linked" => assert!(
                matches!(
                    &err,
                    T3Error::LinkChanged { expected_thread_id, current_thread_id }
                        if expected_thread_id.as_deref() == Some("t-a")
                            && current_thread_id.as_deref() == Some("t-b")
                ),
                "{case}: {err:?}"
            ),
            "nothing is linked" => {
                assert!(matches!(err, T3Error::NoLinkedThread), "{case}: {err:?}")
            }
            _ => assert!(matches!(err, T3Error::EmptyMessage), "{case}: {err:?}"),
        }
        assert!(harness.calls().is_empty(), "{case}: no CLI call");
        assert_eq!(
            harness.link_store.load().unwrap().map(|l| l.thread_id),
            linked.map(|l| l.thread_id.clone()),
            "{case}: the link is untouched"
        );
    }

    // The link switches or clears while t-a is inspected: only t-a was read.
    for mode in [SendMode::Enqueue, SendMode::Wait] {
        for next in [Some("t-b"), None] {
            let (h, transport) = change_during_show(next, false);
            let err = transport.send_to(&a, "run tests", mode).await.unwrap_err();
            assert_only_checked_a(&h, err, next, mode);
        }
    }

    // The held thread is still the linked one: it is sent there.
    let harness = fixture();
    harness.link_store.save(&a).unwrap();
    match harness
        .transport()
        .send_to(&a, "run tests", SendMode::Enqueue)
        .await
        .expect("send to the held thread")
    {
        SendOutcome::Dispatched(r) => assert_eq!(r.delivery, DeliveryKind::Started),
        other => panic!("expected Dispatched, got {other:?}"),
    }
    let calls = harness.calls();
    assert!(
        calls.iter().all(|c| c.argv.iter().all(|arg| arg != "t-b")),
        "{calls:?}"
    );
}
