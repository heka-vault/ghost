//! The tools the model reaches (the port of `test_prompt_and_tools.py` and
//! `test_conversation_runtime.py`): what is offered, a read's round trip, a change at
//! each level, the dispatch to the active agent's reach, and the in-session side of
//! conversations (ADR 0014): prompt, seeded context, transfer frames, save-as, records
//! and compaction persistence. No audio.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use ghost_core::conversations::{
    CompactionSource, Conversations, ConversationsOptions, GHOST, Profile, SOURCE,
    SUMMARY_TEMPLATE, conversations_source,
};
use ghost_core::fakes::{FakeWriter, changeset};
use ghost_core::gate::Request;
use ghost_core::models::{AppChange, AppSnapshot, AppTarget, FakeIssue, SetLabels};
use ghost_core::source::{Operation, Prepared, ReadTool, Writer};
use ghost_core::{
    AutonomyPolicy, Change, ChangeSet, Risk, Snapshot, Store, Target, ToolSource, WriteGate,
};
use ghost_llm::Message;
use ghost_voice::conversation::ConversationRuntime;
use ghost_voice::frames::Frame;
use ghost_voice::intercept::{SessionAction, no_action};
use ghost_voice::tools::{CHANGE_TOOL, SWITCH_TOOL, ToolDispatcher, ToolsParams};
use serde_json::{Map, Value, json};

fn args(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

// --- a fake source for the tools tests ------------------------------------------------

fn doc(name: &str) -> FakeIssue {
    FakeIssue {
        owner: "doc".into(),
        repo: name.into(),
        number: 1,
    }
}

fn fake_source(writer: Arc<FakeWriter>) -> ToolSource {
    let echo: ReadTool = ReadTool {
        name: "echo".into(),
        description: "Echo.".into(),
        properties: json!({"x": {"type": "string"}}),
        required: vec!["x".into()],
        handler: Arc::new(|a| {
            Box::pin(async move {
                let mut m = Map::new();
                m.insert("echo".into(), Value::Object(a));
                Ok(m)
            })
        }),
        operation: String::new(),
    };
    let op = |name: &str, risk: Risk| {
        let w = writer.clone();
        Operation {
            name: name.into(),
            description: format!("{name}."),
            properties: json!({"name": {"type": "string"}}),
            required: vec!["name".into()],
            prepare: Arc::new(move |a| {
                Box::pin(async move {
                    let name = a
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if name == "forbidden" {
                        anyhow::bail!("bad name");
                    }
                    Ok(Prepared {
                        target: Target::FakeIssue(doc(&name)),
                        changes: changeset(vec![Change::SetLabels(SetLabels {
                            add: vec!["flagged".into()],
                            remove: vec![],
                        })]),
                        rationale: String::new(),
                        asked_by: Vec::new(),
                    })
                })
            }),
            writer: w,
            risk,
            allowed: Arc::new(|t| !matches!(t, Target::FakeIssue(i) if i.repo == "other")),
            asked_by: Vec::new(),
            tool_name: None,
        }
    };
    ToolSource {
        name: "fake".into(),
        prompt: "FAKE FRAGMENT".into(),
        read_tools: vec![echo],
        operations: vec![
            op("flag", Risk::Low),
            op("nuke", Risk::High),
            op("never", Risk::Low),
        ],
        ..Default::default()
    }
}

struct Wired {
    tools: Arc<ToolDispatcher>,
    gate: Arc<WriteGate>,
    slept: Arc<Mutex<Vec<bool>>>,
    writer: Arc<FakeWriter>,
}

fn sleeper() -> (SessionAction, Arc<Mutex<Vec<bool>>>) {
    let slept = Arc::new(Mutex::new(Vec::new()));
    let s = slept.clone();
    let action: SessionAction = Arc::new(move || {
        let s = s.clone();
        Box::pin(async move {
            s.lock().unwrap().push(true);
        })
    });
    (action, slept)
}

fn wired() -> Wired {
    let writer = Arc::new(FakeWriter::default());
    for name in ["readme", "x", "y", "other"] {
        writer.seed(&doc(name));
    }
    let loaded = fake_source(writer.clone());
    let gate = Arc::new(
        WriteGate::new(Arc::new(Store::in_memory().unwrap())).with_autonomy(
            AutonomyPolicy::parse(
                "[permissions]\nblock = [\"fake.never\"]\nask = [\"fake.nuke\"]\n",
                "test",
            )
            .unwrap(),
        ),
    );
    gate.register("fake", loaded.operations.clone());
    let (on_sleep, slept) = sleeper();
    let tools = ToolDispatcher::new(ToolsParams {
        sources: vec![loaded],
        gate: gate.clone(),
        session_id: "s".into(),
        on_hang_up: on_sleep,
        on_hold: None,
        turns: None,
        events: None,
        conversations: None,
        on_call: None,
        last_request: None,
        probe: None,
    });
    Wired {
        tools,
        gate,
        slept,
        writer,
    }
}

fn pending(gate: &WriteGate, session: &str) -> bool {
    matches!(gate.pending(session, None), Ok(Some(_)))
}

#[tokio::test]
async fn tool_schemas_exposure_permissions_no_undo_and_sanitization() {
    let w = wired();
    let schemas = w.tools.schemas();
    let mut names: Vec<&str> = schemas.names();
    names.sort_unstable();
    assert_eq!(names, vec!["bring_up_change", "change", "echo", "hang_up"]);
    assert!(schemas.get("undo").is_none());
    let change = schemas.get("change").unwrap();
    assert!(change.description.contains("fake.flag") && change.description.contains("fake.nuke"));
    assert!(!change.description.contains("fake.never"));

    // Model API refuses duplicate or invalid tool names: Ghost's own tools win clashes,
    // invalid/overlong app tool names are excluded and rejected on dispatch.
    fn named(name: &str, description: &str, tag: &'static str) -> ReadTool {
        ReadTool {
            name: name.into(),
            description: description.into(),
            properties: json!({}),
            required: vec![],
            handler: Arc::new(move |_| {
                Box::pin(async move {
                    let mut m = Map::new();
                    m.insert("from".into(), json!(tag));
                    Ok(m)
                })
            }),
            operation: String::new(),
        }
    }
    let skills = ToolSource {
        name: "skills".into(),
        read_tools: vec![named("read_skill", "Ghost's.", "skills")],
        ..Default::default()
    };
    let app = ToolSource {
        name: "read".into(),
        read_tools: vec![
            named("read_skill", "An app's.", "app"),
            named("hang_up", "An app's.", "app"),
            named("bad.name", "Bad.", "app"),
            named(&"x".repeat(65), "Long.", "app"),
        ],
        ..Default::default()
    };
    let other = ToolSource {
        name: "other".into(),
        read_tools: vec![named("read_skill", "Another.", "other")],
        ..Default::default()
    };
    let gate = Arc::new(WriteGate::new(Arc::new(Store::in_memory().unwrap())));
    let tools = ToolDispatcher::new(ToolsParams {
        sources: vec![app, other, skills],
        gate,
        session_id: "s".into(),
        on_hang_up: no_action(),
        on_hold: None,
        turns: None,
        events: None,
        conversations: None,
        on_call: None,
        last_request: None,
        probe: None,
    });
    let schemas = tools.schemas();
    let names = schemas.names();
    let mut unique = names.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(names.len(), unique.len(), "{names:?}");
    let ok = regex::Regex::new(r"^[a-zA-Z0-9_-]{1,64}$").unwrap();
    assert!(names.iter().all(|n| ok.is_match(n)), "{names:?}");
    assert_eq!(schemas.get("read_skill").unwrap().description, "Ghost's.");
    let r = tools.call("read_skill", Map::new(), "c").await;
    assert_eq!(Value::Object(r.result), json!({"from": "skills"}));
    let r = tools.call("bad.name", Map::new(), "c").await;
    assert!(r.error_text().unwrap().contains("not available"));
}

fn call(op: &str, name: &str) -> Map<String, Value> {
    args(json!({"ability": "fake", "operation": op, "args": {"name": name}}))
}

#[tokio::test]
async fn read_and_change_dispatch_levels_and_validation() {
    let w = wired();

    // Read round trip.
    let r = w.tools.call("echo", args(json!({"x": "hi"})), "c").await;
    assert_eq!(Value::Object(r.result), json!({"echo": {"x": "hi"}}));

    // Low-risk allowed change executes immediately.
    let r = w.tools.call(CHANGE_TOOL, call("flag", "readme"), "c").await;
    assert_eq!(r.status(), Some("done"));
    assert!(r.result["result"].as_str().unwrap().contains("add flagged"));
    assert!(r.result["state_now"].as_str().unwrap().contains("flagged"));
    assert!(!pending(&w.gate, "s"));
    assert_eq!(
        w.writer.issue(&doc("readme")).labels,
        vec!["needs-signoff", "flagged"]
    );

    // Ask-rule change parks for confirmation without mutating the target.
    let r = w.tools.call(CHANGE_TOOL, call("nuke", "x"), "c").await;
    assert_eq!(r.status(), Some("needs_confirmation"));
    assert!(
        r.result["summary"]
            .as_str()
            .unwrap()
            .contains("add flagged")
    );
    assert!(pending(&w.gate, "s"));
    assert_eq!(w.writer.issue(&doc("x")).labels, vec!["needs-signoff"]);
    w.gate.cancel("s", "cleanup").unwrap();

    // Denied operation errors and leaves nothing pending.
    let r = w
        .tools
        .call(CHANGE_TOOL, call("never", "readme"), "c")
        .await;
    assert!(r.error_text().is_some() && !pending(&w.gate, "s"));

    // Disallowed target and prepare-time bad args both fail cleanly.
    let r = w.tools.call(CHANGE_TOOL, call("flag", "other"), "c").await;
    assert!(r.error_text().unwrap().contains("not allowed"));
    let r = w
        .tools
        .call(CHANGE_TOOL, call("flag", "forbidden"), "c")
        .await;
    assert_eq!(Value::Object(r.result), json!({"error": "bad name"}));

    // Dotted operation name ("fake.flag") and omitted ability are tolerated.
    let r = w
        .tools
        .call(
            CHANGE_TOOL,
            args(json!({"ability": "fake", "operation": "fake.flag", "args": {"name": "x"}})),
            "c",
        )
        .await;
    assert_eq!(r.status(), Some("done"));
    assert!(
        w.writer
            .issue(&doc("x"))
            .labels
            .contains(&"flagged".to_string())
    );
    let r = w
        .tools
        .call(
            CHANGE_TOOL,
            args(json!({"operation": "flag", "args": {"name": "y"}})),
            "c",
        )
        .await;
    assert_eq!(r.status(), Some("done"));
}

#[tokio::test]
async fn hang_up_and_hold_session_controls() {
    let w = wired();
    let r = w.tools.call("hang_up", Map::new(), "c").await;
    assert_eq!(*w.slept.lock().unwrap(), vec![true]);
    assert!(r.after.is_empty() && !r.run_llm);

    // 2026-10-30: hold asked for during a barge-in is refused; ordinary turn holds.
    use ghost_voice::turns::TurnControl;
    let gate = Arc::new(WriteGate::new(Arc::new(Store::in_memory().unwrap())));
    let (on_hang_up, _) = sleeper();
    let (on_hold, held) = sleeper();
    let turns = TurnControl::new(tokio_util::sync::CancellationToken::new());
    let tools = ToolDispatcher::new(ToolsParams {
        sources: Vec::new(),
        gate,
        session_id: "s".into(),
        on_hang_up,
        on_hold: Some(on_hold),
        turns: Some(turns.clone()),
        events: None,
        conversations: None,
        on_call: None,
        last_request: None,
        probe: None,
    });
    turns.began(true);
    let r = tools.call("hold", Map::new(), "c1").await;
    assert_eq!(r.result["ok"], json!(false), "{:?}", r.result);
    assert!(held.lock().unwrap().is_empty());
    turns.began(false);
    let r = tools.call("hold", Map::new(), "c2").await;
    assert_eq!(r.result["ok"], json!(true));
    assert_eq!(held.lock().unwrap().len(), 1);
}

// --- the in-session side of conversations ----------------------------------------------

/// Ghost's folder (ADR 0035), with an AGENTS.md when `rules` is given.
fn layout(tmp: &Path, rules: &str) -> PathBuf {
    let cfg = tmp.join("ghost");
    std::fs::create_dir_all(&cfg).unwrap();
    if !rules.is_empty() {
        std::fs::write(cfg.join("AGENTS.md"), rules).unwrap();
    }
    cfg
}

struct World {
    convs: Arc<Conversations>,
    gate: Arc<WriteGate>,
    rt: Arc<ConversationRuntime>,
    tools: Arc<ToolDispatcher>,
}

fn record_call(rt: &Arc<ConversationRuntime>) -> ghost_voice::tools::OnCall {
    let rt = rt.clone();
    Arc::new(move |name, a| rt.record_call(name, a))
}

fn world(tmp: &Path) -> World {
    let store = Arc::new(Store::in_memory().unwrap());
    let convs = Arc::new(
        Conversations::new(
            store.clone(),
            layout(tmp, ""),
            ConversationsOptions {
                default_voice: "af_heart".into(),
                ..Default::default()
            },
        )
        .unwrap(),
    );
    let gate = Arc::new(WriteGate::new(store).with_autonomy(
        AutonomyPolicy::parse(&format!("[{SOURCE}]\nset_persona = 'announce'\n"), "test").unwrap(),
    ));
    let loaded = conversations_source(&convs);
    gate.register(SOURCE, loaded.operations.clone());
    let rt = ConversationRuntime::new(
        convs.clone(),
        gate.clone(),
        "s1",
        vec!["FRAG".into()],
        24000,
        2,
        GHOST,
        None,
        None,
    );
    let tools = ToolDispatcher::new(ToolsParams {
        sources: vec![loaded],
        gate: gate.clone(),
        session_id: "s1".into(),
        on_hang_up: no_action(),
        on_hold: None,
        turns: None,
        events: None,
        conversations: Some(rt.clone()),
        on_call: Some(record_call(&rt)),
        last_request: None,
        probe: None,
    });
    World {
        convs,
        gate,
        rt,
        tools,
    }
}

async fn create(gate: &WriteGate, name: &str, extra: Value) {
    let op = gate.operation(SOURCE, "create").unwrap();
    let mut a = args(extra);
    a.insert("name".into(), json!(name));
    let prepared = (op.prepare)(a).await.unwrap();
    gate.submit(Request::new(
        "setup",
        SOURCE,
        "create",
        prepared.target,
        prepared.changes,
        "",
    ))
    .await
    .unwrap();
}

fn turns(convs: &Conversations, slug: &str) -> Vec<String> {
    convs
        .turns(slug, 100)
        .unwrap()
        .into_iter()
        .map(|t| t.text)
        .collect()
}

fn user_text(m: &Message) -> &str {
    match m {
        Message::User(t) => t,
        _ => "",
    }
}

#[tokio::test]
async fn conversation_prompt_seeding_call_recording_and_compaction() {
    let tmp = tempfile::tempdir().unwrap();
    let w = world(tmp.path());
    assert_eq!(w.rt.active().slug, GHOST);
    let prompt = w.rt.system_prompt(None);
    assert!(prompt.contains("You are Ghost") && prompt.contains("FRAG"));
    assert!(w.rt.initial_messages(None).is_empty());
    assert!(matches!(
        &w.rt.start_frames()[0],
        Frame::VoiceChange { voice, .. } if voice == "af_heart"
    ));

    // Read tool call is recorded in the active conversation's transcript.
    let r = w.tools.call("list_agents", Map::new(), "c").await;
    assert_eq!(r.result["agents"][0]["name"], json!("Ghost"));
    assert_eq!(turns(&w.convs, GHOST), vec!["list_agents()"]);

    // Memory, notes, and recent turns seed initial_messages.
    w.convs
        .files
        .write(GHOST, "memory.md", "We were triaging acme/app.")
        .unwrap();
    w.convs
        .files
        .write(GHOST, "notes.md", "Sam owns payroll")
        .unwrap();
    w.rt.record("user", "hello");
    w.rt.record("assistant", "Hi.");
    let msgs = w.rt.initial_messages(None);
    let prefix = SUMMARY_TEMPLATE.split('{').next().unwrap();
    assert!(user_text(&msgs[0]).starts_with(prefix));
    assert!(user_text(&msgs[0]).contains("Sam owns payroll"));
    assert!(matches!(msgs.last(), Some(Message::User(_))));
    assert!(
        user_text(msgs.last().unwrap()).ends_with("Operator: hello\nYou: Hi.\n(end of the record)")
    );

    // Compaction persists memory, keeps last keep_messages=2 turns raw, and ignores non-summary messages.
    let tmp = tempfile::tempdir().unwrap();
    let w = world(tmp.path());
    for i in 0..6 {
        w.rt.record("user", &format!("u{i}"));
        w.rt.record("assistant", &format!("a{i}"));
    }
    let before = w.convs.last_turn_id(GHOST).unwrap().unwrap();
    w.rt.on_summary_applied(&[
        Message::user(SUMMARY_TEMPLATE.replace("{summary}", "Six exchanges.")),
        Message::user("u5"),
        Message::assistant("a5"),
    ])
    .await;
    assert_eq!(
        w.convs.files.memory(GHOST).unwrap().trim(),
        "Six exchanges."
    );
    let versions = w.convs.compactions(GHOST).unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].source, CompactionSource::Auto);
    let recent: Vec<String> = w
        .convs
        .resume(GHOST)
        .unwrap()
        .recent
        .into_iter()
        .map(|t| t.text)
        .collect();
    assert_eq!(recent, vec!["u5", "a5"]);
    assert_eq!(versions[0].through_turn_id, Some(before - 2));
    w.rt.on_summary_applied(&[Message::user("just a turn")])
        .await;
    assert_eq!(w.convs.compactions(GHOST).unwrap().len(), 1);
}

fn context_update(after: &[Frame]) -> &Vec<Message> {
    after
        .iter()
        .find_map(|f| match f {
            Frame::ContextUpdate { messages, .. } => Some(messages),
            _ => None,
        })
        .unwrap()
}

#[tokio::test]
async fn conversation_switching_save_as_pending_cancel_and_policy() {
    // Unknown target and already-here return status without emitting frames.
    let tmp = tempfile::tempdir().unwrap();
    let w = world(tmp.path());
    assert!(w.tools.schemas().get(SWITCH_TOOL).is_some());
    let r = w
        .tools
        .call(SWITCH_TOOL, args(json!({"name": "marketing"})), "c")
        .await;
    assert_eq!(r.status(), Some("no_match"));
    assert_eq!(r.result["known"], json!(["Ghost"]));
    let r = w
        .tools
        .call(SWITCH_TOOL, args(json!({"name": "ghost"})), "c")
        .await;
    assert_eq!(r.status(), Some("already_here"));
    assert!(r.after.is_empty());

    // Transferring emits Speak/AudioOut/VoiceChange/Marker/SystemPrompt/ContextUpdate and attributes by marker.
    create(
        &w.gate,
        "Accounting",
        json!({"voice": "am_adam", "speed": 1.1}),
    )
    .await;
    w.convs
        .files
        .write("accounting", "persona.md", "Dry, precise, hates surprises.")
        .unwrap();
    w.convs
        .files
        .write("accounting", "memory.md", "Reconciling September.")
        .unwrap();
    w.rt.record("user", "patch me to accounting");

    let r = w
        .tools
        .call(
            SWITCH_TOOL,
            args(json!({"name": "the accounting team", "handoff": "Q3 invoices"})),
            "c",
        )
        .await;
    assert_eq!(
        Value::Object(r.result.clone()),
        json!({"status": "transferred", "to": "Accounting"})
    );
    assert!(!r.run_llm && !w.rt.settled());
    let kinds: Vec<&str> = r.after.iter().map(Frame::kind).collect();
    assert_eq!(
        kinds,
        vec![
            "Speak",
            "AudioOut",
            "VoiceChange",
            "Marker",
            "SystemPrompt",
            "ContextUpdate"
        ]
    );
    assert!(matches!(&r.after[0], Frame::Speak(t) if t == "Transferring you to Accounting."));
    assert!(matches!(
        &r.after[2],
        Frame::VoiceChange { voice, speed } if voice == "am_adam" && (*speed - 1.1).abs() < 1e-9
    ));
    assert!(matches!(&r.after[3], Frame::Marker(s) if s == "accounting"));
    let Frame::SystemPrompt(prompt) = &r.after[4] else {
        panic!()
    };
    assert!(prompt.contains("You are Accounting, one of the operator's agents"));
    assert!(prompt.contains("hates surprises") && prompt.contains("FRAG"));
    let Frame::ContextUpdate { messages, run_llm } = &r.after[5] else {
        panic!()
    };
    assert!(*run_llm);
    assert!(user_text(&messages[0]).contains("Reconciling September"));
    let last = user_text(messages.last().unwrap());
    assert!(last.contains("transferred to you from Ghost") && last.contains("Q3 invoices"));
    assert_eq!(w.rt.active().slug, "accounting");

    w.rt.record("assistant", "Transferring you to Accounting.");
    assert!(!w.rt.settled());
    w.rt.on_marker("accounting");
    w.rt.record(
        "assistant",
        "Accounting here. We were reconciling September.",
    );
    assert!(w.rt.settled());
    assert_eq!(
        turns(&w.convs, GHOST),
        vec![
            "switch_conversation(name=marketing)",
            "switch_conversation(name=ghost)",
            "patch me to accounting",
            "switch_conversation(handoff=Q3 invoices, name=the accounting team)",
            "transferred to Accounting",
            "Transferring you to Accounting.",
        ]
    );
    assert_eq!(
        turns(&w.convs, "accounting"),
        vec![
            "transferred from Ghost",
            "Accounting here. We were reconciling September.",
        ]
    );

    let r = w
        .tools
        .call(SWITCH_TOOL, args(json!({"name": "ghost"})), "c")
        .await;
    assert!(matches!(&r.after[0], Frame::Speak(t) if t == "Back to Ghost."));
    assert_eq!(w.rt.active().slug, GHOST);

    // Switching cancels any pending gate change; policy deny blocks further switches.
    create(&w.gate, "Legal", json!({})).await;
    let op = w.gate.operation(SOURCE, "set_persona").unwrap();
    let prepared = (op.prepare)(args(json!({"_active": GHOST, "text": "x"})))
        .await
        .unwrap();
    w.gate
        .prepare(Request::new(
            "s1",
            SOURCE,
            "set_persona",
            prepared.target,
            prepared.changes,
            "",
        ))
        .await
        .unwrap();
    assert!(pending(&w.gate, "s1"));
    let _ = w
        .tools
        .call(SWITCH_TOOL, args(json!({"name": "legal"})), "c")
        .await;
    assert!(!pending(&w.gate, "s1"));
    assert_eq!(w.rt.active().slug, "legal");
    w.gate.set_autonomy(
        AutonomyPolicy::parse(&format!("[{SOURCE}]\nswitch = 'deny'\n"), "test").unwrap(),
    );
    let r = w
        .tools
        .call(SWITCH_TOOL, args(json!({"name": "ghost"})), "c")
        .await;
    assert!(r.error_text().unwrap().contains("not allowed"));
    assert_eq!(w.rt.active().slug, "legal");

    // Save-as creates a new agent, switches to it, and carries prior turns along.
    let tmp = tempfile::tempdir().unwrap();
    let w = world(tmp.path());
    w.rt.record("user", "let's go over the invoices");
    w.rt.record("assistant", "Sure, which ones?");
    w.rt.record("user", "save this as accounting");
    let r = w
        .tools
        .call(
            CHANGE_TOOL,
            args(json!({"ability": SOURCE, "operation": "create", "args": {"name": "Accounting"}})),
            "c",
        )
        .await;
    assert_eq!(r.status(), Some("done"));
    assert_eq!(w.rt.active().slug, "accounting");
    assert_eq!(
        &turns(&w.convs, "accounting")[..3],
        [
            "let's go over the invoices",
            "Sure, which ones?",
            "save this as accounting"
        ]
    );
    assert_eq!(turns(&w.convs, GHOST), vec!["transferred to Accounting"]);
    let messages = context_update(&r.after);
    assert!(
        user_text(&messages[0])
            .contains("Operator: let's go over the invoices\nYou: Sure, which ones?")
    );
    assert!(user_text(messages.last().unwrap()).contains("was just hired"));
}

// --- every agent's reach: one set of permissions (ADR 0034, ADR 0035) ----------------

/// Like a connected GitHub app's writer: applies a label to an app target.
#[derive(Default)]
struct RepoWriter {
    applied: Mutex<Vec<(String, i64, String)>>,
}

#[async_trait]
impl Writer for RepoWriter {
    async fn fetch(&self, _target: &Target) -> anyhow::Result<Snapshot> {
        Ok(Snapshot::App(AppSnapshot {
            version: "1".into(),
            checked: false,
            result: None,
        }))
    }

    async fn apply(&self, target: &Target, change: &Change, _key: &str) -> anyhow::Result<()> {
        let Target::App(t) = target else {
            anyhow::bail!("not an app target")
        };
        let Change::App(c) = change else {
            anyhow::bail!("not an app change")
        };
        self.applied.lock().unwrap().push((
            t.fields["repo"].as_str().unwrap().to_string(),
            t.fields["number"].as_i64().unwrap(),
            c.arguments["tag"].as_str().unwrap().to_string(),
        ));
        Ok(())
    }
}

/// Like a connected GitHub app (ADR 0034): every agent reaches it, under the operator's
/// one set of permissions (ADR 0035).
fn repo_source(writer: Arc<RepoWriter>, name: &str) -> ToolSource {
    let list = ReadTool {
        name: format!("{name}_list_issues"),
        description: "List.".into(),
        properties: json!({"repo": {"type": "string"}}),
        required: vec![],
        handler: Arc::new(|a| {
            Box::pin(async move {
                let repos = match a.get("repo").and_then(Value::as_str) {
                    Some(r) if !r.is_empty() => json!([r]),
                    _ => json!(["acme/app", "acme/infra"]),
                };
                let mut m = Map::new();
                m.insert("repos".into(), repos);
                Ok(m)
            })
        }),
        operation: "list_issues".into(),
    };
    let n = name.to_string();
    let set_labels = Operation {
        name: "set_labels".into(),
        description: "Label.".into(),
        properties: json!({"repo": {"type": "string"}, "number": {"type": "integer"}}),
        required: vec!["number".into()],
        prepare: Arc::new(move |a| {
            let n = n.clone();
            Box::pin(async move {
                let mut fields = Map::new();
                fields.insert("repo".into(), a["repo"].clone());
                fields.insert("number".into(), json!(a["number"].as_i64().unwrap_or(0)));
                let mut arguments = Map::new();
                arguments.insert("tag".into(), json!("bug"));
                Ok(Prepared {
                    target: Target::App(AppTarget {
                        app: n,
                        tool: "set_labels".into(),
                        fields,
                        title: String::new(),
                    }),
                    changes: ChangeSet::one(Change::App(AppChange {
                        tool: "set_labels".into(),
                        arguments,
                    })),
                    rationale: String::new(),
                    asked_by: Vec::new(),
                })
            })
        }),
        writer,
        risk: Risk::Medium,
        allowed: Arc::new(|_| true),
        asked_by: Vec::new(),
        tool_name: Some(format!("{name}_set_labels")),
    };
    ToolSource {
        name: name.into(),
        prompt: format!("{} is connected.", name.to_uppercase()),
        read_tools: vec![list],
        operations: vec![set_labels],
        ..Default::default()
    }
}

const RULES: &str = "# Ghost\n\nUK dates.\n";
const BLOCK_SECRET: &str = "[permissions]\nblock = [\"github.*(repo=acme/secret)\"]\n";

struct Agents {
    convs: Arc<Conversations>,
    gate: Arc<WriteGate>,
    rt: Arc<ConversationRuntime>,
    tools: Arc<ToolDispatcher>,
    writer: Arc<RepoWriter>,
}

/// Ghost and a hired agent reach one github app; the operator's permissions block every
/// call about acme/secret, whichever agent makes it.
fn agents(tmp: &Path) -> Agents {
    let store = Arc::new(Store::in_memory().unwrap());
    let writer = Arc::new(RepoWriter::default());
    let convs = Arc::new(
        Conversations::new(
            store.clone(),
            layout(tmp, RULES),
            ConversationsOptions {
                default_voice: "af_heart".into(),
                voices: vec!["af_heart".into(), "am_adam".into(), "bf_emma".into()],
                ..Default::default()
            },
        )
        .unwrap(),
    );
    let gate = Arc::new(
        WriteGate::new(store).with_autonomy(AutonomyPolicy::parse(BLOCK_SECRET, "test").unwrap()),
    );
    let agents = conversations_source(&convs);
    gate.register(SOURCE, agents.operations.clone());
    let github = repo_source(writer.clone(), "github");
    gate.register("github", github.operations.clone());
    let (g, a) = (github.clone(), agents.clone());
    let rt = ConversationRuntime::new(
        convs.clone(),
        gate.clone(),
        "s1",
        vec!["FRAG".into()],
        24000,
        20,
        GHOST,
        None,
        Some(Arc::new(move |_p: &Profile| vec![g.clone(), a.clone()])),
    );
    let tools = ToolDispatcher::new(ToolsParams {
        sources: vec![github, agents],
        gate: gate.clone(),
        session_id: "s1".into(),
        on_hang_up: no_action(),
        on_hold: None,
        turns: None,
        events: None,
        conversations: Some(rt.clone()),
        on_call: Some(record_call(&rt)),
        last_request: Some(Arc::new(|| {
            ("label app seventeen bug".into(), String::new())
        })),
        probe: None,
    });
    Agents {
        convs,
        gate,
        rt,
        tools,
        writer,
    }
}

async fn hire(gate: &WriteGate, name: &str, extra: Value) {
    create(gate, name, extra).await;
}

#[tokio::test]
async fn agents_share_apps_rules_permissions_hire_transfer_and_retire() {
    let tmp = tempfile::tempdir().unwrap();
    let a = agents(tmp.path());
    hire(
        &a.gate,
        "Brand",
        json!({"job": "the look", "aliases": ["the brand agent"]}),
    )
    .await;

    // Ghost sees connected apps, shared AGENTS.md rules, and roster (never "department").
    let prompt = a.rt.system_prompt(None);
    assert!(prompt.contains("GITHUB is connected.") && !prompt.contains("FRAG"));
    assert!(prompt.contains("standing instructions, for every agent:\n# Ghost\n\nUK dates."));
    assert!(prompt.contains("other agents, for transfers:\n- Brand: the look"));
    assert!(!prompt.to_lowercase().contains("department"));
    let r = a.tools.call("github_list_issues", Map::new(), "c").await;
    assert_eq!(
        Value::Object(r.result),
        json!({"repos": ["acme/app", "acme/infra"]})
    );

    // Name/alias resolution and switching by name.
    assert_eq!(a.rt.resolve("Brand").unwrap().slug, "brand");
    assert_eq!(a.rt.resolve("the brand agent").unwrap().slug, "brand");
    assert!(a.rt.resolve("marketing").is_none());
    let r = a
        .tools
        .call(SWITCH_TOOL, args(json!({"name": "marketing"})), "c")
        .await;
    assert_eq!(r.status(), Some("no_match"));
    assert_eq!(r.result["known"], json!(["Ghost", "Brand"]));

    // Permissions block rules apply identically to Ghost and every hired agent.
    for slug in [GHOST, "brand"] {
        let p = a.convs.get(slug).unwrap().unwrap();
        a.rt.switch(&p, "", "").await;
        let r = a
            .tools
            .call(
                "github_list_issues",
                args(json!({"repo": "acme/secret"})),
                "c",
            )
            .await;
        assert!(r.error_text().unwrap().contains("blocked"));
        let r = a
            .tools
            .call(
                "github_set_labels",
                args(json!({"repo": "acme/secret", "number": 17})),
                "c",
            )
            .await;
        assert!(r.error_text().unwrap().contains("blocked"));
        assert!(a.writer.applied.lock().unwrap().is_empty());
        assert!(!pending(&a.gate, "s1"));
    }

    // Active agent Brand reaches the same apps and AGENTS.md without transfer roster.
    let prompt = a.rt.system_prompt(None);
    assert!(prompt.contains("GITHUB is connected.") && prompt.contains("UK dates."));
    assert!(prompt.contains("You are Brand, one of the operator's agents, hired for the look"));
    assert!(!prompt.contains("for transfers") && !prompt.to_lowercase().contains("department"));
    let r = a
        .tools
        .call(
            "github_set_labels",
            args(json!({"repo": "acme/app", "number": 17})),
            "c",
        )
        .await;
    assert_eq!(r.status(), Some("done"));
    assert_eq!(
        *a.writer.applied.lock().unwrap(),
        vec![("acme/app".to_string(), 17, "bug".to_string())]
    );

    // Retiring active agent returns to Ghost; retiring another stays on Ghost.
    let r = a
        .tools
        .call(
            CHANGE_TOOL,
            args(json!({"ability": SOURCE, "operation": "retire", "args": {}})),
            "c",
        )
        .await;
    assert_eq!(r.status(), Some("done"));
    assert!(a.convs.get("brand").unwrap().unwrap().retired());
    assert_eq!(a.rt.active().slug, GHOST);
    assert!(matches!(&r.after[0], Frame::Speak(t) if t == "Back to Ghost."));
    assert!(a.convs.resolve("brand", false).unwrap().is_none());

    hire(&a.gate, "Social", json!({})).await;
    let r = a
        .tools
        .call(
            CHANGE_TOOL,
            args(json!({"ability": SOURCE, "operation": "retire", "args": {"conversation": "social"}})),
            "c",
        )
        .await;
    assert_eq!(r.status(), Some("done"));
    assert_eq!(a.rt.active().slug, GHOST);

    // Voice-hired agent activates with job, voice, and full tool reach.
    a.rt.record("user", "hire someone for the release notes");
    let r = a
        .tools
        .call(
            CHANGE_TOOL,
            args(json!({
                "ability": SOURCE,
                "operation": "create",
                "args": {"name": "Release Notes", "job": "release notes", "voice": "am_adam"},
            })),
            "c",
        )
        .await;
    assert_eq!(r.status(), Some("done"));
    assert_eq!(a.rt.active().slug, "release-notes");
    let agent = a.convs.get("release-notes").unwrap().unwrap();
    assert_eq!(agent.job, "release notes");
    assert_eq!(agent.voice.as_deref(), Some("am_adam"));
    assert!(
        a.rt.system_prompt(None).contains(
            "You are Release Notes, one of the operator's agents, hired for release notes"
        )
    );
    let names: Vec<String> = a.rt.sources_for(None).into_iter().map(|s| s.name).collect();
    assert_eq!(names, vec!["github", SOURCE]);
}

#[tokio::test]
async fn test_tools_connected_after_the_session_was_built_are_dispatched() {
    // Every read goes through one catch-all dispatched to the active agent's reach, so an
    // app connected since is there at once (ADR 0034).
    let tmp = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::in_memory().unwrap());
    let convs = Arc::new(
        Conversations::new(
            store.clone(),
            layout(tmp.path(), ""),
            ConversationsOptions {
                default_voice: "af_heart".into(),
                ..Default::default()
            },
        )
        .unwrap(),
    );
    let gate = Arc::new(WriteGate::new(store).with_autonomy(AutonomyPolicy::default()));
    let agents = conversations_source(&convs);
    gate.register(SOURCE, agents.operations.clone());
    let figma = ToolSource {
        name: "figma".into(),
        read_tools: vec![ReadTool {
            name: "figma_get_file".into(),
            description: "x".into(),
            properties: json!({}),
            required: vec![],
            handler: Arc::new(|_| {
                Box::pin(async {
                    let mut m = Map::new();
                    m.insert("ok".into(), json!(true));
                    Ok(m)
                })
            }),
            operation: "get_file".into(),
        }],
        operations: vec![Operation {
            name: "export".into(),
            description: "x".into(),
            properties: json!({}),
            required: vec![],
            prepare: Arc::new(|_| Box::pin(async { anyhow::bail!("unused") })),
            writer: Arc::new(RepoWriter::default()),
            risk: Risk::Medium,
            allowed: Arc::new(|_| true),
            asked_by: vec![],
            tool_name: Some("figma_export".into()),
        }],
        ..Default::default()
    };
    let connected: Arc<Mutex<Vec<ToolSource>>> = Arc::new(Mutex::new(Vec::new())); // figma connects later
    let (c, a) = (connected.clone(), agents.clone());
    let rt = ConversationRuntime::new(
        convs.clone(),
        gate.clone(),
        "s",
        vec![],
        24000,
        20,
        GHOST,
        None,
        Some(Arc::new(move |_p: &Profile| {
            let mut out = c.lock().unwrap().clone();
            out.push(a.clone());
            out
        })),
    );
    let tools = ToolDispatcher::new(ToolsParams {
        sources: vec![agents],
        gate: gate.clone(),
        session_id: "s".into(),
        on_hang_up: no_action(),
        on_hold: None,
        turns: None,
        events: None,
        conversations: Some(rt.clone()),
        on_call: None,
        last_request: None,
        probe: None,
    });
    *connected.lock().unwrap() = vec![figma.clone()];
    gate.register("figma", figma.operations.clone());
    let advertised: Vec<String> = rt
        .tool_schemas(&rt.sources_for(None))
        .unwrap()
        .names()
        .into_iter()
        .map(String::from)
        .collect();
    assert!(advertised.contains(&"figma_get_file".to_string()));
    assert!(advertised.contains(&"figma_export".to_string()));
    let r = tools.call("figma_get_file", Map::new(), "c").await;
    assert_eq!(Value::Object(r.result), json!({"ok": true}));
    gate.set_autonomy(
        AutonomyPolicy::parse("[permissions]\nblock = [\"figma\"]\n", "test").unwrap(),
    );
    let advertised: Vec<String> = rt
        .tool_schemas(&rt.sources_for(None))
        .unwrap()
        .names()
        .into_iter()
        .map(String::from)
        .collect();
    assert!(!advertised.contains(&"figma_get_file".to_string()));
    let r = tools.call("figma_get_file", Map::new(), "c").await;
    assert!(r.error_text().unwrap().contains("not available here"));
}

// --- Ghost's own app (ADR 0045) ---------------------------------------------------------

mod ghosts_own_app {
    use super::*;
    use ghost_core::apps::Apps;
    use ghost_core::ghost_app::{self, GhostServer, Parts, item_key};
    use ghost_core::outputs::Outputs;
    use ghost_core::questions::Questions;
    use ghost_core::rules::{Rules, rules_source};
    use ghost_core::skills::Skills;
    use ghost_core::waiting::{Items, WaitingList, waiting_source};

    struct Own {
        convs: Arc<Conversations>,
        gate: Arc<WriteGate>,
        rt: Arc<ConversationRuntime>,
        tools: Arc<ToolDispatcher>,
        waiting: Arc<WaitingList>,
        /// What a session reached before Ghost was an app: the skills, the agents, the
        /// rules, the outputs and the waiting list.
        before: Vec<ToolSource>,
        _attached: ghost_app::Attached,
    }

    /// A session as the daemon builds it, with no app the operator connected: Ghost's own
    /// app in process, then Ghost's in-tree sources.
    async fn own(tmp: &Path) -> Own {
        own_with(tmp, None, None).await
    }

    type MakeQuestions = dyn Fn(Arc<Store>, Arc<WaitingList>) -> Arc<Questions>;

    /// The same, with the questions (ADR 0051) and what the operator last said.
    async fn own_with(
        tmp: &Path,
        questions: Option<&MakeQuestions>,
        heard: Option<Arc<Mutex<String>>>,
    ) -> Own {
        let store = Arc::new(Store::in_memory().unwrap());
        let cfg = layout(tmp, RULES);
        let convs = Arc::new(
            Conversations::new(
                store.clone(),
                &cfg,
                ConversationsOptions {
                    default_voice: "af_heart".into(),
                    ..Default::default()
                },
            )
            .unwrap(),
        );
        let gate = Arc::new(WriteGate::new(store.clone()));
        let apps = Arc::new(Apps::new(
            Vec::new(),
            Arc::new(std::collections::HashMap::<String, String>::new()),
            None,
        ));
        let waiting = Arc::new(WaitingList::new(Items::new(store.clone())));
        let mut server = GhostServer::new(Parts {
            store: store.clone(),
            waiting: waiting.clone(),
            apps: Arc::downgrade(&apps),
            status: Arc::new(Map::new),
        });
        if let Some(make) = questions {
            server = server.with_questions(make(store.clone(), waiting.clone()));
        }
        let attached = ghost_app::attach(&apps, server).await.unwrap();
        gate.register(ghost_app::NAME, attached.app.operations());
        let skills = Arc::new(Skills::new(&cfg.join("skills"), None));
        let rules = Arc::new(Rules::new(&cfg));
        let outputs = Arc::new(Outputs::new(&cfg));
        let before = vec![
            skills.source(),
            conversations_source(&convs),
            rules_source(&rules),
            outputs.source(),
            waiting_source(waiting.clone()),
        ];
        for s in &before {
            gate.register(&s.name, s.operations.clone());
        }
        let reach = {
            let (apps, before) = (apps.clone(), before.clone());
            Arc::new(move |_p: &Profile| {
                let mut out = apps.sources();
                out.extend(before.clone());
                out
            })
        };
        let rt = ConversationRuntime::new(
            convs.clone(),
            gate.clone(),
            "s1",
            Vec::new(),
            24000,
            20,
            GHOST,
            None,
            Some(reach),
        );
        let tools = ToolDispatcher::new(ToolsParams {
            sources: Vec::new(),
            gate: gate.clone(),
            session_id: "s1".into(),
            on_hang_up: no_action(),
            on_hold: Some(no_action()),
            turns: None,
            events: None,
            conversations: Some(rt.clone()),
            on_call: Some(record_call(&rt)),
            last_request: heard.map(|h| {
                Arc::new(move || (h.lock().unwrap().clone(), String::new()))
                    as ghost_voice::tools::LastRequest
            }),
            probe: None,
        });
        Own {
            convs,
            gate,
            rt,
            tools,
            waiting,
            before,
            _attached: attached,
        }
    }

    fn open(o: &Own) -> Vec<(String, String)> {
        o.waiting
            .items
            .open(None)
            .unwrap()
            .into_iter()
            .map(|i| (i.source, i.key))
            .collect()
    }

    #[tokio::test]
    async fn ghost_app_caller_identity_docs_and_permissions() {
        let tmp = tempfile::tempdir().unwrap();
        let o = own(tmp.path()).await;

        // Docs return whole without external acknowledgment; Ghost prompt paragraph is present.
        let r = o
            .tools
            .call(
                "ghost_docs_read",
                args(json!({"name": "architecture", "section": "Conversation flow"})),
                "c0",
            )
            .await;
        let text = r.result["text"].as_str().unwrap();
        assert!(text.chars().count() > 4_000 && !text.ends_with('…'));
        assert!(o.tools.outside("ghost_docs_search").is_none());
        assert!(o.tools.outside("ghost_notify").is_none());
        assert!(o.rt.system_prompt(None).contains(ghost_app::PROMPT));

        // Caller identity comes from the active session agent, never a forged _agent argument;
        // items deduplicate and can only be resolved by their owning agent.
        hire(&o.gate, "Brand", json!({})).await;
        let brand = o.convs.get("brand").unwrap().unwrap();
        o.rt.switch(&brand, "", "").await;
        let r = o
            .tools
            .call(
                "ghost_notify",
                args(json!({"title": "The logo is ready", "_agent": "ghost"})),
                "c1",
            )
            .await;
        assert_eq!(r.status(), Some("done"), "{:?}", r.result);
        assert_eq!(r.result["how_to_say_it"], "only if asked, or if it failed");
        let key = item_key("brand", "The logo is ready");
        assert_eq!(open(&o), vec![("agent:brand".to_string(), key.clone())]);
        o.tools
            .call(
                "ghost_notify",
                args(json!({"title": "The logo is ready"})),
                "c2",
            )
            .await;
        assert_eq!(open(&o).len(), 1);

        let home = o.convs.get(GHOST).unwrap().unwrap();
        o.rt.switch(&home, "", "").await;
        let r = o
            .tools
            .call("ghost_resolve", args(json!({"key": key})), "c3")
            .await;
        assert!(
            Value::Object(r.result.clone())
                .to_string()
                .contains("not an open item of yours"),
            "{:?}",
            r.result
        );
        assert_eq!(open(&o).len(), 1);
        o.rt.switch(&brand, "", "").await;
        let r = o
            .tools
            .call("ghost_resolve", args(json!({"key": key})), "c4")
            .await;
        assert_eq!(r.status(), Some("done"));
        assert!(open(&o).is_empty());

        // Blocking ghost.notify hides it from schemas and rejects calls.
        o.gate.set_autonomy(
            AutonomyPolicy::parse("[permissions]\nblock = [\"ghost.notify\"]\n", "test").unwrap(),
        );
        let names: Vec<String> = o
            .tools
            .schemas()
            .names()
            .into_iter()
            .map(String::from)
            .collect();
        assert!(!names.contains(&"ghost_notify".to_string()));
        assert!(names.contains(&"ghost_resolve".to_string()));
        let r = o
            .tools
            .call("ghost_notify", args(json!({"title": "x"})), "c5")
            .await;
        assert!(r.error_text().is_some());
        assert!(open(&o).is_empty());
    }

    /// ADR 0051: in a session, an answer is recorded only with words the operator said in
    /// their last turn; the model cannot make one up, nor write `_heard` itself.
    #[tokio::test]
    async fn an_answer_in_a_session_is_the_operators_own_words_or_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let made: Arc<Mutex<Option<Arc<Questions>>>> = Arc::new(Mutex::new(None));
        let heard = Arc::new(Mutex::new(String::new()));
        let make = {
            let made = made.clone();
            move |store: Arc<Store>, waiting: Arc<WaitingList>| {
                let q = Arc::new(Questions::new(store, waiting));
                *made.lock().unwrap() = Some(q.clone());
                q
            }
        };
        let o = own_with(tmp.path(), Some(&make), Some(heard.clone())).await;
        let qs = made.lock().unwrap().clone().unwrap();
        let mut a = ghost_core::questions::Ask::new("agent:ledger", "Ledger", "Send it today?");
        a.choices = vec!["Yes".into(), "No".into()];
        let q = qs.ask(a, None).unwrap();

        // The operator said something else; the model claims an answer and forges _heard.
        *heard.lock().unwrap() = "what's on my calendar".into();
        let r = o
            .tools
            .call(
                "ghost_answer",
                args(json!({"key": q.key, "text": "yes", "_heard": "s1"})),
                "c1",
            )
            .await;
        let said = Value::Object(r.result.clone()).to_string();
        assert!(
            said.contains("not in what the operator just said"),
            "{said}"
        );
        assert!(qs.get(&q.key).unwrap().unwrap().is_open());

        // They answered: their words are recorded as they said them.
        *heard.lock().unwrap() = "yeah, send it today".into();
        let r = o
            .tools
            .call(
                "ghost_answer",
                args(json!({"key": q.key, "text": "yeah, send it today"})),
                "c2",
            )
            .await;
        assert_eq!(r.status(), Some("done"), "{:?}", r.result);
        let done = qs.get(&q.key).unwrap().unwrap();
        assert_eq!(done.answer.as_deref(), Some("yeah, send it today"));
        assert_eq!(done.choice.as_deref(), Some("Yes"));
        assert_eq!(done.answered_via.as_deref(), Some("voice"));
    }

    /// ADR 0018: what the nine tools cost on every turn. Run with `--no-capture` to read
    /// the numbers; the bound keeps a later tool from growing it unnoticed.
    #[tokio::test]
    async fn what_ghosts_own_tools_add_to_every_turn() {
        let tmp = tempfile::tempdir().unwrap();
        let o = own(tmp.path()).await;
        let size = |tools: &ghost_llm::Tools| {
            (
                tools.len(),
                serde_json::to_string(&tools.anthropic()).unwrap().len(),
            )
        };
        let (before_n, before_bytes) = size(&o.tools.schemas_for(&o.before));
        let (after_n, after_bytes) = size(&o.tools.schemas());
        let paragraph = ghost_app::PROMPT.len();
        println!(
            "tool list: {before_n} tools, {before_bytes} bytes of JSON before; \
             {after_n} tools, {after_bytes} bytes after; +{} tools, +{} bytes; \
             prompt paragraph +{paragraph} bytes",
            after_n - before_n,
            after_bytes - before_bytes
        );
        // Its core (ADR 0052): the rest are found with ghost_tools_search.
        assert_eq!(after_n - before_n, 7);
        assert!(after_bytes - before_bytes < 3_500, "{after_bytes}");
        assert!(paragraph < 900);
    }
}

// --- two connections to the same service (2026-11-12) -----------------------------------

/// A GitHub connection that sees only the issues it is given, as an account sees the
/// repositories it has access to.
fn account(
    name: &str,
    sees: &'static [&'static str],
    twins: &[&str],
    reads: Arc<Mutex<Vec<String>>>,
) -> ToolSource {
    let app = name.to_string();
    let issue_read = ReadTool {
        name: format!("{name}_issue_read"),
        description: "Read an issue.".into(),
        properties: json!({"repo": {"type": "string"}, "issue_number": {"type": "integer"}}),
        required: vec![],
        handler: Arc::new(move |a| {
            let (app, reads) = (app.clone(), reads.clone());
            Box::pin(async move {
                let key = format!("{}#{}", a["repo"].as_str().unwrap_or(""), a["issue_number"]);
                reads.lock().unwrap().push(format!("{app} {key}"));
                if sees.contains(&key.as_str()) {
                    let mut m = Map::new();
                    m.insert("title".into(), json!(format!("issue {key}")));
                    Ok(m)
                } else {
                    // What GitHub's app answers for a repository the account cannot see.
                    anyhow::bail!("failed to get issue: GET {key}: 404 Not Found []")
                }
            })
        }),
        operation: "issue_read".into(),
    };
    ToolSource {
        name: name.into(),
        title: "GitHub".into(),
        app: true,
        read_tools: vec![issue_read],
        twins: twins.iter().map(|t| t.to_string()).collect(),
        ..Default::default()
    }
}

fn two_accounts(policy: &str) -> (Arc<ToolDispatcher>, Arc<Mutex<Vec<String>>>) {
    let reads = Arc::new(Mutex::new(Vec::new()));
    let gate = Arc::new(
        WriteGate::new(Arc::new(Store::in_memory().unwrap()))
            .with_autonomy(AutonomyPolicy::parse(policy, "test").unwrap()),
    );
    let (on_sleep, _) = sleeper();
    let tools = ToolDispatcher::new(ToolsParams {
        sources: vec![
            account("github_work", &["app#1"], &["github_home"], reads.clone()),
            account("github_home", &["web#413"], &["github_work"], reads.clone()),
        ],
        gate,
        session_id: "s".into(),
        on_hang_up: on_sleep,
        on_hold: None,
        turns: None,
        events: None,
        conversations: None,
        on_call: None,
        last_request: None,
        probe: None,
    });
    (tools, reads)
}

#[tokio::test]
async fn a_read_one_connection_cannot_see_is_read_through_its_twin() {
    // Live, 2026-11-12 23:07: "read me issue 413" went through the first of two GitHub
    // connections (the twin line said one of them, never both), which answered 404, and
    // Ghost said it could not find the issue. The other account could see it. A read a
    // connection says it cannot find is read through its twin, in the same call.
    let (tools, reads) = two_accounts("[permissions]\n");
    let r = tools
        .call(
            "github_work_issue_read",
            args(json!({"repo": "web", "issue_number": 413})),
            "c",
        )
        .await;
    assert_eq!(r.result["title"], json!("issue web#413"), "{:?}", r.result);
    assert!(
        r.result["read_through"]
            .as_str()
            .unwrap()
            .contains("github_home"),
        "{:?}",
        r.result
    );
    assert_eq!(
        *reads.lock().unwrap(),
        ["github_work web#413", "github_home web#413"]
    );
    // Found through the first: the twin is not asked.
    reads.lock().unwrap().clear();
    let r = tools
        .call(
            "github_work_issue_read",
            args(json!({"repo": "app", "issue_number": 1})),
            "c",
        )
        .await;
    assert_eq!(r.result["title"], json!("issue app#1"));
    assert_eq!(*reads.lock().unwrap(), ["github_work app#1"]);
    // Found by neither: the first connection's answer, and that the other was tried.
    reads.lock().unwrap().clear();
    let r = tools
        .call(
            "github_work_issue_read",
            args(json!({"repo": "x", "issue_number": 9})),
            "c",
        )
        .await;
    assert!(
        r.result["error"].as_str().unwrap().contains("404"),
        "{:?}",
        r.result
    );
    assert!(
        r.result["also_tried"]
            .as_str()
            .unwrap()
            .contains("github_home")
    );
    assert_eq!(reads.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn the_twin_is_not_read_when_the_operator_blocks_it() {
    // The fallback is a read like any other: a block rule on the twin holds.
    let (tools, reads) = two_accounts("[permissions]\nblock = [\"github_home.issue_read\"]\n");
    let r = tools
        .call(
            "github_work_issue_read",
            args(json!({"repo": "web", "issue_number": 413})),
            "c",
        )
        .await;
    assert!(
        r.result["error"].as_str().unwrap().contains("404"),
        "{:?}",
        r.result
    );
    assert_eq!(*reads.lock().unwrap(), ["github_work web#413"]);
}
