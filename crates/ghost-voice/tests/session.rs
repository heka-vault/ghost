//! A whole session through every stage, with fakes for the models and the scripted
//! devices for the transport: a voice turn end to end, a barge-in that stops playback
//! within 100 ms, a goodbye that ends the session, a turn that closes sooner when its end
//! is sure and is reopened when the operator goes on (ADR 0049), and a fast model that
//! speaks first and hands real work to the main one (ADR 0050).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ghost_core::source::{ReadTool, ToolSource};
use ghost_core::{AutonomyPolicy, Store, WriteGate};
use ghost_infer::TurnVerdict;
use ghost_voice::acks::{Acks, CHANGE, Clip, READ, Voiced};
use ghost_voice::config::VoiceSettings;
use ghost_voice::frames::{Audio, Frame};
use ghost_voice::llm::{ModelPort, ScriptedModel, ScriptedReply};
use ghost_voice::pipeline::{Greeting, Models, SessionHooks, SessionParams, build_session};
use ghost_voice::stt::{Recognizer, SharedRecognizer};
use ghost_voice::tap::OnTurn;
use ghost_voice::transport::{Ear, Mouth, scripted_media};
use ghost_voice::tts::{SharedSynth, Synth};
use ghost_voice::turns::TurnModel;
use serde_json::{Map, Value, json};

struct FakeParakeet(Arc<Mutex<Vec<String>>>);

impl Recognizer for FakeParakeet {
    fn transcribe(&mut self, _audio: &[f32]) -> ghost_infer::Result<String> {
        std::thread::sleep(Duration::from_millis(30)); // Parakeet's 0.16 s, scaled
        Ok(self.0.lock().unwrap().pop().unwrap_or_default())
    }
}

/// A clause takes `secs` of audio at 24 kHz and `render` to make (Kokoro's is about 0.5 s).
struct FakeKokoro {
    secs: f64,
    render: Duration,
    spoken: Arc<Mutex<Vec<String>>>,
    /// 0: renders a clause whole. More: in this many windows, each made in its share of
    /// `render` and handed on as it is made (ADR 0053).
    windows: usize,
    rendering: Rendering,
}

/// What the windowed fake did: windows handed on, renders finished, renders stopped.
#[derive(Clone, Default)]
struct Rendering(Arc<Mutex<(usize, usize, usize)>>);

impl Rendering {
    fn get(&self) -> (usize, usize, usize) {
        *self.0.lock().unwrap()
    }
}

impl Synth for FakeKokoro {
    fn voices(&self) -> Vec<String> {
        vec!["af_heart".into()]
    }
    fn synthesize(
        &mut self,
        text: &str,
        _voice: &str,
        _speed: f32,
    ) -> ghost_infer::Result<Vec<i16>> {
        self.spoken.lock().unwrap().push(text.to_string());
        std::thread::sleep(self.render);
        Ok(vec![20000; (24000.0 * self.secs) as usize])
    }
    fn render(
        &mut self,
        text: &str,
        voice: &str,
        speed: f32,
        emit: &mut dyn FnMut(Vec<i16>) -> bool,
    ) -> ghost_infer::Result<()> {
        if self.windows == 0 {
            let pcm = self.synthesize(text, voice, speed)?;
            emit(pcm);
            return Ok(());
        }
        self.spoken.lock().unwrap().push(text.to_string());
        let each = (24000.0 * self.secs) as usize / self.windows;
        for _ in 0..self.windows {
            std::thread::sleep(self.render / self.windows as u32);
            self.rendering.0.lock().unwrap().0 += 1;
            if !emit(vec![20000; each]) {
                self.rendering.0.lock().unwrap().2 += 1;
                return Ok(());
            }
        }
        self.rendering.0.lock().unwrap().1 += 1;
        Ok(())
    }
}

/// Smart Turn calling every end done, this sure of it.
struct Complete(f32);

impl TurnModel for Complete {
    fn predict(&mut self, _audio: &[f32]) -> ghost_infer::Result<TurnVerdict> {
        Ok(TurnVerdict {
            probability: self.0,
            complete: true,
        })
    }
}

/// The scripted model, keeping the operator's turns of every context it is sent, and
/// the tools it was offered each time.
struct Asked {
    model: Arc<ScriptedModel>,
    asked: Arc<Mutex<Vec<Vec<String>>>>,
    offered: Arc<Mutex<Vec<Vec<String>>>>,
    /// Each warm-up: the tools, the system prompt and the thinking setting it carried.
    warmed: Arc<Mutex<Vec<Warmed>>>,
}

type Warmed = (Vec<String>, String, Option<String>);

impl ModelPort for Asked {
    fn stream(
        &self,
        context: ghost_llm::Context,
        tools: &ghost_llm::Tools,
        options: &ghost_llm::Options,
    ) -> futures::stream::BoxStream<'static, Result<ghost_llm::Event, ghost_llm::LlmError>> {
        let users = context
            .messages
            .iter()
            .filter_map(|m| match m {
                ghost_llm::Message::User(t) => Some(t.clone()),
                _ => None,
            })
            .collect();
        self.asked.lock().unwrap().push(users);
        self.offered
            .lock()
            .unwrap()
            .push(tools.names().iter().map(|n| n.to_string()).collect());
        self.model.stream(context, tools, options)
    }

    fn complete(
        &self,
        system: String,
        user: String,
        max_tokens: u32,
    ) -> ghost_core::source::BoxFuture<'_, Result<String, ghost_llm::LlmError>> {
        self.model.complete(system, user, max_tokens)
    }

    fn model_name(&self) -> String {
        self.model.model_name()
    }

    fn warm_cache(
        &self,
        context: ghost_llm::Context,
        tools: &ghost_llm::Tools,
        options: &ghost_llm::Options,
    ) -> ghost_core::source::BoxFuture<'static, Result<Option<ghost_llm::Usage>, ghost_llm::LlmError>>
    {
        self.warmed.lock().unwrap().push((
            tools.names().iter().map(|n| n.to_string()).collect(),
            context.system.clone(),
            options.thinking.clone(),
        ));
        Box::pin(async { Ok(Some(ghost_llm::Usage::default())) })
    }
}

struct World {
    session: ghost_voice::pipeline::GhostSession,
    mouth: Mouth,
    ear: Ear,
    records: Arc<Mutex<Vec<Value>>>,
    turns: Arc<Mutex<Vec<(String, String)>>>,
    spoken: Arc<Mutex<Vec<String>>>,
    /// The operator's turns in each context the model was sent.
    asked: Arc<Mutex<Vec<Vec<String>>>>,
    /// The same for the fast model, when the session has one, and what each was offered.
    fast_asked: Arc<Mutex<Vec<Vec<String>>>>,
    offered: Arc<Mutex<Vec<Vec<String>>>>,
    fast_offered: Arc<Mutex<Vec<Vec<String>>>>,
    warmed: Arc<Mutex<Vec<Warmed>>>,
    fast_warmed: Arc<Mutex<Vec<Warmed>>>,
    /// The windowed fake's counts (ADR 0053).
    rendering: Rendering,
    /// What the desktop's screen is told (ADR 0058): `heard:<text>`, `reopened`,
    /// `said:<reply>:<from>-<to>`, `result:<name>:<json>`.
    screen: Arc<Mutex<Vec<String>>>,
}

/// What a session's world is made of. `Setup::new` is the plain one.
struct Setup {
    transcripts: Vec<String>,
    replies: Vec<Vec<ScriptedReply>>,
    /// The fast model's script, when the session has one (ADR 0050).
    fast: Option<Vec<Vec<ScriptedReply>>>,
    /// A clause is this long at the speaker, and takes `render_ms` to make.
    clause_secs: f64,
    render_ms: u64,
    grace: f64,
    /// How sure Smart Turn is of every end.
    sure: f32,
    /// `GHOST_*` settings over the test's own.
    vars: Vec<(&'static str, String)>,
    sources: Vec<ToolSource>,
    /// The voice renders in this many windows a clause; 0, whole.
    windows: usize,
    /// How the session opens, and what the operator said with the name.
    greeting: Greeting,
    first: Option<String>,
    /// A model of its own in place of the scripted one (the operator's Claude Code).
    model: Option<Arc<dyn ModelPort>>,
}

impl Setup {
    fn new(transcripts: &[&str], replies: Vec<Vec<ScriptedReply>>) -> Self {
        Self {
            transcripts: transcripts.iter().map(|s| s.to_string()).collect(),
            replies,
            fast: None,
            clause_secs: 0.3,
            render_ms: 40,
            grace: 0.1,
            sure: 0.99,
            vars: Vec::new(),
            sources: Vec::new(),
            windows: 0,
            greeting: Greeting::Text("Yeah?".into()),
            first: None,
            model: None,
        }
        // Asking the main model beside the fast one (GHOST_LLM_RACE) is off here, so
        // "the main model was asked" means it was needed; the race has its own tests.
        .set("GHOST_LLM_RACE", "false")
    }

    fn set(mut self, name: &'static str, value: &str) -> Self {
        self.vars.push((name, value.to_string()));
        self
    }

    /// The short grace of ADR 0049, scaled: the grace `grace`, the short one `short`.
    fn graces(mut self, grace: f64, short: f64) -> Self {
        self.grace = grace;
        self.set("GHOST_TURN_CONFIDENT_GRACE_SECS", &short.to_string())
    }

    fn build(self) -> World {
        world_setup(self)
    }
}

fn world(
    transcripts: &[&str],
    replies: Vec<Vec<ScriptedReply>>,
    clause_secs: f64,
    grace: f64,
    render_ms: u64,
) -> World {
    world_with(
        transcripts,
        replies,
        clause_secs,
        grace,
        render_ms,
        Vec::new(),
    )
}

/// The acknowledgments, rendered ahead as the daemon does at load: short and loud.
fn rendered_acks() -> Arc<Acks> {
    let clips = |lines: &[&'static str]| -> Vec<Clip> {
        lines
            .iter()
            .map(|text| Clip {
                text,
                pcm: Arc::new(vec![20000; 24000 / 5]),
            })
            .collect()
    };
    let acks = Acks::new(None);
    acks.insert(
        "af_heart",
        1.0,
        Voiced {
            read: clips(READ),
            change: clips(CHANGE),
        },
    );
    acks
}

/// A connected app with one read tool.
fn github_app() -> ToolSource {
    ToolSource {
        name: "github".into(),
        title: "GitHub".into(),
        app: true,
        read_tools: vec![ReadTool {
            name: "github_search_issues".into(),
            description: "Search issues.".into(),
            properties: json!({}),
            required: Vec::new(),
            handler: Arc::new(|_| {
                Box::pin(async move {
                    tokio::time::sleep(Duration::from_millis(300)).await; // the app, away
                    let mut m = Map::new();
                    m.insert("issues".into(), json!([{"number": 3, "title": "Redis"}]));
                    Ok(m)
                })
            }),
            operation: String::new(),
        }],
        ..Default::default()
    }
}

fn world_with(
    transcripts: &[&str],
    replies: Vec<Vec<ScriptedReply>>,
    clause_secs: f64,
    grace: f64,
    render_ms: u64,
    sources: Vec<ToolSource>,
) -> World {
    world_setup(Setup {
        clause_secs,
        grace,
        render_ms,
        sources,
        ..Setup::new(transcripts, replies)
    })
}

fn world_setup(setup: Setup) -> World {
    let Setup {
        transcripts,
        replies,
        fast,
        clause_secs,
        render_ms,
        grace,
        sure,
        vars,
        sources,
        windows,
        greeting,
        first,
        model,
    } = setup;
    let settings = VoiceSettings::from_vars(|name| {
        if let Some((_, v)) = vars.iter().find(|(k, _)| *k == name) {
            return Some(v.clone());
        }
        match name {
            "GHOST_TURN_GRACE_SECS" => Some(grace.to_string()),
            "GHOST_THINKING_DELAY_SECS" => Some("0.1".into()),
            "GHOST_LATENCY" => Some("1".into()),
            _ => None,
        }
    })
    .unwrap();
    let mut heard = transcripts;
    heard.reverse();
    let stt: SharedRecognizer = Arc::new(Mutex::new(FakeParakeet(Arc::new(Mutex::new(heard)))));
    let spoken = Arc::new(Mutex::new(Vec::new()));
    let rendering = Rendering::default();
    let tts: SharedSynth = Arc::new(Mutex::new(FakeKokoro {
        secs: clause_secs,
        render: Duration::from_millis(render_ms),
        spoken: spoken.clone(),
        windows,
        rendering: rendering.clone(),
    }));
    let models = Arc::new(Models {
        stt,
        tts,
        turn: Arc::new(Mutex::new(Complete(sure))),
        silero: "/nonexistent/silero.onnx".into(),
        voices: vec!["af_heart".into()],
        acks: rendered_acks(),
        problem: None,
        loads: Vec::new(),
    });
    let gate = Arc::new(
        WriteGate::new(Arc::new(Store::in_memory().unwrap()))
            .with_autonomy(AutonomyPolicy::default()),
    );
    let (media, mouth, ear) = scripted_media();
    let records = Arc::new(Mutex::new(Vec::new()));
    let r = records.clone();
    let turns = Arc::new(Mutex::new(Vec::new()));
    let t = turns.clone();
    let on_turn: OnTurn = Arc::new(move |role, text| {
        let t = t.clone();
        Box::pin(async move {
            t.lock().unwrap().push((role.to_string(), text));
        })
    });
    let asked = Arc::new(Mutex::new(Vec::new()));
    let offered = Arc::new(Mutex::new(Vec::new()));
    let fast_asked = Arc::new(Mutex::new(Vec::new()));
    let fast_offered = Arc::new(Mutex::new(Vec::new()));
    let warmed = Arc::new(Mutex::new(Vec::new()));
    let fast_warmed = Arc::new(Mutex::new(Vec::new()));
    let fast_model = fast.map(|script| {
        Arc::new(Asked {
            model: ScriptedModel::paced(script, Duration::from_millis(20), None, "fast"),
            asked: fast_asked.clone(),
            offered: fast_offered.clone(),
            warmed: fast_warmed.clone(),
        }) as Arc<dyn ModelPort>
    });
    let screen = Arc::new(Mutex::new(Vec::new()));
    let session = build_session(SessionParams {
        settings: Arc::new(settings),
        models,
        model: model.unwrap_or_else(|| {
            Arc::new(Asked {
                model: ScriptedModel::new(replies, Duration::from_millis(50)),
                asked: asked.clone(),
                offered: offered.clone(),
                warmed: warmed.clone(),
            })
        }),
        fast_model,
        sources,
        gate,
        events: None,
        media,
        greeting,
        first_utterance: first,
        first_typed: false,
        hooks: SessionHooks {
            on_turn: Some(on_turn),
            on_phase: None,
            on_hang_up: None,
            on_conversation: None,
            on_latency: Some(Arc::new(move |rec| r.lock().unwrap().push(rec.clone()))),
            on_level: Some(Arc::new(|_| {})),
            on_activity: None,
            on_heard: Some({
                let screen = screen.clone();
                Arc::new(move |rec| {
                    screen.lock().unwrap().push(match rec {
                        ghost_voice::tap::TurnRecord::Closed(t) => format!("heard:{t}"),
                        ghost_voice::tap::TurnRecord::Reopened => "reopened".into(),
                    });
                    Box::pin(async {})
                })
            }),
            on_said: Some({
                let screen = screen.clone();
                Arc::new(move |s| {
                    screen
                        .lock()
                        .unwrap()
                        .push(format!("said:{}:{}-{}", s.reply, s.from, s.to))
                })
            }),
            on_result: Some({
                let screen = screen.clone();
                Arc::new(move |c| {
                    screen.lock().unwrap().push(format!(
                        "result:{}:{}",
                        c.name,
                        Value::Object(c.result)
                    ))
                })
            }),
            on_read: None,
            on_too_loud: None,
        },
        wake_phrases: None,
        wake_fuzzy: 0.0,
        conversations: None,
        start_in: "ghost".into(),
        latency_log: None,
        reach: None,
        context_note: None,
        realtime: None,
    });
    World {
        session,
        mouth,
        ear,
        records,
        turns,
        spoken,
        asked,
        fast_asked,
        offered,
        fast_offered,
        warmed,
        fast_warmed,
        rendering,
        screen,
    }
}

/// What Ghost said, as the transcript has it.
fn said_by_ghost(w: &World) -> Vec<String> {
    w.turns
        .lock()
        .unwrap()
        .iter()
        .filter(|(r, _)| r == "assistant")
        .map(|(_, t)| t.clone())
        .collect()
}

/// Every latency record so far.
fn all_records(w: &World) -> Vec<Value> {
    w.records.lock().unwrap().clone()
}

/// A connected app whose one read tool counts its calls.
fn counting_app(calls: Arc<AtomicUsize>) -> ToolSource {
    let mut app = github_app();
    app.read_tools[0].handler = Arc::new(move |_| {
        let calls = calls.clone();
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(100)).await;
            let mut m = Map::new();
            m.insert("issues".into(), json!([{"number": 3, "title": "Redis"}]));
            Ok(m)
        })
    });
    app
}

async fn finish(w: &World) {
    w.session.end().await;
    let _ = tokio::time::timeout(Duration::from_secs(5), w.session.run()).await;
    let _ = (&w.mouth, &w.ear, &w.spoken, &w.asked);
}

/// The operator says something: a VAD segment with `secs` of audio, as the STT stage
/// takes it from a transport with its own VAD.
async fn say(w: &World, secs: f64) {
    w.session
        .inject(vec![Frame::VadStarted { start_secs: 0.2 }])
        .await;
    let frames = (secs / 0.02) as usize;
    for _ in 0..frames {
        w.session
            .inject(vec![Frame::AudioIn(Audio::new(vec![500; 320], 16000))])
            .await;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    w.session
        .inject(vec![Frame::VadStopped { stop_secs: 0.2 }])
        .await;
}

async fn wait_for(records: &Arc<Mutex<Vec<Value>>>, kind: &str, within: Duration) -> Option<Value> {
    let deadline = Instant::now() + within;
    loop {
        if let Some(r) = records
            .lock()
            .unwrap()
            .iter()
            .find(|r| r["kind"] == kind && r["spoke"] == true)
        {
            return Some(r.clone());
        }
        if Instant::now() > deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A fake `claude` (ghost-llm's, speaking the recorded stream-json) whose start takes
/// `start_secs`, as the real program's does on a cold machine, its scenario `turns`.
fn slow_fake_claude(
    tmp: &std::path::Path,
    turns: Value,
    start_secs: f64,
) -> ghost_llm::claude_code::ClaudeCode {
    use std::os::unix::fs::PermissionsExt;
    let fixtures = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ghost-llm/tests/fixtures/claude-code"
    );
    let help = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ghost-core/src/other_tools/fixtures/claude-help.txt"
    );
    let home = tmp.join("home");
    let dir = home.join(".fake-claude");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("scenario.json"),
        json!({"help": help, "turns": turns}).to_string(),
    )
    .unwrap();
    let bin = tmp.join("claude");
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\nsleep {start_secs}\nexec python3 -I {fixtures}/fake_claude.py \"$@\"\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let started: std::collections::HashMap<String, String> = [
        ("HOME".to_string(), home.display().to_string()),
        ("PATH".to_string(), std::env::var("PATH").unwrap()),
    ]
    .into_iter()
    .collect();
    let mut settings = ghost_llm::claude_code::Settings::new(bin, "haiku", started);
    settings.runtime_dir = tmp.join("run");
    ghost_llm::claude_code::ClaudeCode::new(settings)
}

/// The first meeting (ADR 0059 as amended 2026-11-14) with the operator's own Claude Code as
/// the model: its process starts with the session's first model call, and Ghost's own line is
/// said before it, not after the program has started, and before any word the program writes.
#[tokio::test]
async fn the_first_meeting_is_said_before_claude_code_has_even_started() {
    let tmp = tempfile::tempdir().unwrap();
    let hello = "Hi, I'm Ghost. Good to meet you.";
    let cc = slow_fake_claude(
        tmp.path(),
        json!([[{"text": "Paris is the capital."}]]),
        2.0,
    );
    let w = world_setup(Setup {
        greeting: Greeting::Intro(hello.into()),
        first: Some("What's the capital of France?".into()),
        model: Some(Arc::new(cc) as Arc<dyn ModelPort>),
        ..Setup::new(&[], Vec::new())
    });
    let t0 = Instant::now();
    w.session.start(true).await;
    // Ghost's own line reaches the voice at once, while the program is still starting.
    let deadline = t0 + Duration::from_secs(1);
    while Instant::now() < deadline && w.spoken.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let first_sound = t0.elapsed();
    // The voice renders a clause at a time: the line's first clause is the first sound.
    let early = w.spoken.lock().unwrap().clone();
    assert_eq!(
        early.first().map(String::as_str),
        Some("Hi, I'm Ghost."),
        "{early:?}"
    );
    assert!(first_sound < Duration::from_secs(1), "{first_sound:?}");
    assert!(
        !tmp.path().join("home/.fake-claude/runs.jsonl").exists(),
        "said before the program had even started"
    );
    // Then the program's answer, after the line, and never in front of it.
    let deadline = t0 + Duration::from_secs(30);
    while Instant::now() < deadline && !w.spoken.lock().unwrap().iter().any(|s| s.contains("Paris"))
    {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let spoken = w.spoken.lock().unwrap().clone();
    let at_answer = spoken
        .iter()
        .position(|s| s.contains("Paris"))
        .expect("the program answered");
    // The whole line, then the program's words: nothing of the answer in front of it.
    assert_eq!(spoken[..at_answer].join(" "), hello, "{spoken:?}");
    finish(&w).await;
}

#[tokio::test]
async fn voice_turn_screen_ack_and_goodbye_workflow() {
    // One session exercising: app lookup with ADR 0058 screen events and fixed ack,
    // app lookup with dropped narration, direct answer with no ack and clause splitting,
    // and quick_intents goodbye ending the session without the model.
    let w = world_with(
        &[
            "any critical issues in acme",
            "read out number three",
            "what needs my sign off",
            "That's all for now, bye.",
        ],
        vec![
            vec![
                ScriptedModel::call("", "github_search_issues", Map::new()),
                ScriptedModel::say("Two are critical, both in the login flow."),
            ],
            vec![
                ScriptedModel::call("Let me check.", "github_search_issues", Map::new()),
                ScriptedModel::say("Number three is the Redis timeout."),
            ],
            vec![ScriptedModel::say(
                "Three issues are waiting, the oldest from Monday.",
            )],
            vec![],
        ],
        0.2,
        0.1,
        40,
        vec![github_app()],
    );
    w.session.start(true).await;
    assert!(
        wait_for(&w.records, "opening", Duration::from_secs(5))
            .await
            .is_some(),
        "the greeting was spoken"
    );

    // Turn 1: app call without narration -> screen events (heard, result, said spans) + ack < reply.
    say(&w, 0.3).await;
    let recs = voice_records(&w, 1).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let ack1 = recs[0]["ack"].as_f64().expect("acknowledged");
    assert!(ack1 < recs[0]["reply"].as_f64().unwrap(), "{:?}", recs[0]);
    let screen = w.screen.lock().unwrap().clone();
    assert!(
        screen.contains(&"heard:any critical issues in acme".to_string()),
        "{screen:?}"
    );
    assert!(
        screen
            .iter()
            .any(|s| s.starts_with("result:github_search_issues:") && s.contains("Redis")),
        "{screen:?}"
    );
    let said_spans: Vec<&String> = screen.iter().filter(|s| s.starts_with("said:")).collect();
    assert_eq!(
        said_spans.first().map(|s| s.as_str()),
        Some("said:0:0-1"),
        "{screen:?}"
    );
    let answer: Vec<&&String> = said_spans
        .iter()
        .filter(|s| !s.starts_with("said:0:"))
        .collect();
    assert!(!answer.is_empty(), "{screen:?}");
    assert!(answer[0].starts_with("said:2:0-"), "{screen:?}");
    assert!(answer.last().unwrap().ends_with("-8"), "{screen:?}");

    // Turn 2: app call with narration -> acknowledged before answer, narration & ack lines kept out of transcript.
    say(&w, 0.3).await;
    let recs = voice_records(&w, 2).await;
    let ack2 = recs[1]["ack"].as_f64().expect("acknowledged");
    assert!(ack2 < recs[1]["reply"].as_f64().unwrap(), "{:?}", recs[1]);

    // Turn 3: direct answer -> no ack, full stage latency breakdown, clauses spoken in order.
    say(&w, 0.4).await;
    let recs = voice_records(&w, 3).await;
    let direct = &recs[2];
    assert!(direct.get("ack").is_none(), "{direct:#?}");
    assert!(direct["reply"].as_f64().unwrap() > 0.0);
    assert!(direct["hear"]["total"].as_f64().is_some());
    assert_eq!(direct["llm"]["calls"].as_array().unwrap().len(), 1);
    assert!(direct["tts"]["total"].as_f64().is_some());

    let transcript: Vec<String> = w
        .turns
        .lock()
        .unwrap()
        .iter()
        .map(|(r, t)| format!("{r}:{t}"))
        .collect();
    for line in READ.iter().chain(CHANGE) {
        assert!(
            !transcript.iter().any(|s| s.ends_with(line)),
            "{line} reached the transcript: {transcript:?}"
        );
    }
    assert!(
        !transcript.iter().any(|s| s.contains("Let me check")),
        "{transcript:?}"
    );
    assert!(
        transcript.contains(&"user:what needs my sign off".to_string()),
        "{transcript:?}"
    );
    assert!(
        transcript
            .contains(&"assistant:Three issues are waiting, the oldest from Monday.".to_string()),
        "{transcript:?}"
    );
    let spoken = w.spoken.lock().unwrap().clone();
    assert_eq!(spoken.first().map(String::as_str), Some("Yeah?"));
    assert!(
        spoken
            .windows(2)
            .any(|p| p == ["Three issues are waiting,", "the oldest from Monday."]),
        "{spoken:?}"
    );

    // Turn 4: goodbye ends the session via quick_intents without hitting the model.
    say(&w, 0.3).await;
    tokio::time::timeout(Duration::from_secs(10), w.session.run())
        .await
        .expect("the goodbye ends the session");
    let all = all_records(&w);
    let goodbye = all
        .iter()
        .find(|r| r["intercepted"] == "quick_intents")
        .expect("intercepted");
    assert!(goodbye["llm"].is_null());
    let _ = (&w.mouth, &w.ear);
}

#[tokio::test]
async fn a_barge_in_stops_playback_within_100ms() {
    // A long reply (3 s a clause); three heard words while Ghost speaks (GHOST_BARGE_IN_MIN_WORDS) cut it off.
    let w = world(
        &["tell me everything", "stop that now"],
        vec![vec![ScriptedModel::say(
            "Here is everything, in great detail, for a long while.",
        )]],
        3.0,
        0.1,
        40,
    );
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;
    say(&w, 0.3).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while w.ear.seconds_played() < 3.5 {
        assert!(Instant::now() < deadline, "Ghost never spoke the reply");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let at = Instant::now();
    w.session
        .inject(vec![Frame::VadStarted { start_secs: 0.2 }])
        .await;
    w.session
        .inject(vec![Frame::Interim("stop that now".into())])
        .await;
    let took = cleared_after(&w, at).await;
    eprintln!("barge-in: playback cleared {took:?} after the operator's words");
    assert!(
        took < Duration::from_millis(100),
        "cleared {took:?} after the barge-in"
    );
    say(&w, 0.3).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let noted = w.asked.lock().unwrap().iter().any(|users| {
            users.last().is_some_and(|u| {
                u.starts_with("stop that now") && u.contains("Said over your reply")
            })
        });
        if noted {
            break;
        }
        assert!(Instant::now() < deadline, "{:?}", w.asked.lock().unwrap());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    w.session.cancel().await;
    let _ = tokio::time::timeout(Duration::from_secs(5), w.session.run()).await;
    let _ = &w.mouth;
}

/// Ghost's reply just reaching the speaker, as the echo tests want it: the greeting (3 s)
/// has played, the reply's first clause has started, and the TTS stage is still rendering
/// the second and third (0.5 s each, Kokoro's pace), with the `BotStarted` frame queued
/// behind that work. The first half second of a reply is where the echo canceller leaks.
async fn speaking_a_long_reply(transcripts: &[&str]) -> World {
    let w = world(
        transcripts,
        vec![vec![ScriptedModel::say(
            "Here is everything, in great detail, for a long while.",
        )]],
        3.0,
        0.1,
        500,
    );
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while w.ear.seconds_played() < 2.99 {
        assert!(Instant::now() < deadline, "the greeting never finished");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    say(&w, 0.3).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while w.ear.seconds_played() < 3.01 {
        assert!(Instant::now() < deadline, "Ghost never spoke the reply");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    w
}

async fn plays_on(w: &World, at: Instant, secs: f64) {
    let before = w.ear.seconds_played();
    tokio::time::sleep(Duration::from_secs_f64(secs)).await;
    let cleared: Vec<_> = w.ear.cleared().into_iter().filter(|c| *c > at).collect();
    assert!(cleared.is_empty(), "the speaker was cleared {cleared:?}");
    assert!(
        w.ear.seconds_played() > before,
        "Ghost stopped speaking: {before} s played before, {} after",
        w.ear.seconds_played()
    );
}

#[tokio::test]
async fn vad_start_and_echo_interim_do_not_cut_off_reply() {
    // Neither VAD activity alone nor an interim matching Ghost's current clause cuts off playback.
    let w = speaking_a_long_reply(&["tell me everything"]).await;
    let at = Instant::now();
    w.session
        .inject(vec![Frame::VadStarted { start_secs: 0.2 }])
        .await;
    plays_on(&w, at, 1.0).await;
    let at2 = Instant::now();
    w.session
        .inject(vec![Frame::Interim("here is everything".into())])
        .await;
    plays_on(&w, at2, 1.0).await;
    w.session.cancel().await;
    let _ = tokio::time::timeout(Duration::from_secs(5), w.session.run()).await;
    let _ = &w.mouth;
}

/// The voice turns' latency records, once `n` of them have been spoken.
async fn voice_records(w: &World, n: usize) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let recs: Vec<Value> = w
            .records
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r["kind"] == "voice" && r["spoke"] == true)
            .cloned()
            .collect();
        if recs.len() >= n {
            return recs;
        }
        assert!(
            Instant::now() < deadline,
            "{} voice turn(s) spoken, wanted {n}: {:#?}",
            recs.len(),
            w.records.lock().unwrap()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn reopening_before_answer_merges_turn_and_drops_prerender() {
    // Continuing while the first half's answer is still rendering merges into one model turn,
    // records `reopened: "unheard"`, and drops the prerendered clause of the first half.
    let mut setup = Setup::new(
        &["What's waiting for triage?", "in the app repo"],
        vec![vec![ScriptedModel::say("Three are waiting.")]],
    )
    .graces(0.6, 0.1);
    setup.render_ms = 800;
    let w = setup.build();
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;
    say(&w, 0.3).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        w.asked.lock().unwrap().last().cloned(),
        Some(vec!["What's waiting for triage?".to_string()])
    );
    say(&w, 0.3).await;
    let recs = voice_records(&w, 1).await;
    assert_eq!(
        w.asked.lock().unwrap().last().cloned(),
        Some(vec![
            "What's waiting for triage? in the app repo".to_string()
        ])
    );
    assert_eq!(recs[0]["hear"]["reopened"], json!("unheard"), "{}", recs[0]);
    let dropped: u64 = all_records(&w)
        .iter()
        .map(|r| r["prerender"]["dropped"].as_u64().unwrap_or(0))
        .sum();
    assert_eq!(dropped, 1, "{:#?}", all_records(&w));
    assert_eq!(said_by_ghost(&w), vec!["Yeah?", "Three are waiting."]);
    finish(&w).await;
}

// --- a confident turn closes sooner (ADR 0049) --------------------------------------------

#[tokio::test]
async fn confident_and_middling_grace_bands_and_post_close_speculation_call() {
    // Smart Turn sure + stop -> short grace; less sure or unpunctuated -> full grace.
    for (sure, heard, band, hold) in [
        (0.97, "What time is it?", "confident", 0.08..0.35),
        (0.7, "What time is it?", "grace", 0.55..0.9),
        (0.97, "what time is it", "grace", 0.55..0.9),
    ] {
        let mut setup = Setup::new(&[heard], vec![vec![ScriptedModel::say("Half past nine.")]])
            .graces(0.6, 0.1);
        setup.sure = sure;
        let w = setup.build();
        w.session.start(true).await;
        wait_for(&w.records, "opening", Duration::from_secs(5)).await;
        say(&w, 0.3).await;
        let rec = voice_records(&w, 1).await.remove(0);
        assert_eq!(
            rec["hear"]["close"],
            json!(band),
            "{heard:?} at {sure}: {rec}"
        );
        let held = rec["hear"]["hold"].as_f64().unwrap();
        assert!(hold.contains(&held), "{heard:?} at {sure}: held {held}s");
        assert_eq!(rec["hear"]["speculation"]["kept"], json!(1), "{rec}");
        finish(&w).await;
    }

    // 2026-10-30: a speculative answer confirmed at the close that later emits a tool call still runs it.
    let w = world_with(
        &["read me the redis issue"],
        vec![vec![
            ScriptedModel::call("", "github_search_issues", Map::new())
                .after(Duration::from_millis(400)),
            ScriptedModel::say("The redis issue is open."),
        ]],
        0.2,
        0.1,
        40,
        vec![github_app()],
    );
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;
    say(&w, 0.3).await;
    let rec = voice_records(&w, 1).await.remove(0);
    assert_eq!(rec["hear"]["speculation"]["kept"], json!(1), "{rec}");
    assert!(rec["ack"].is_number(), "{rec}");
    assert_eq!(said_by_ghost(&w), vec!["Yeah?", "The redis issue is open."]);
    finish(&w).await;
}

#[tokio::test]
async fn confident_close_defers_calls_until_grace_and_cancels_on_reopen() {
    // Going on from a confident close cancels the half-turn call so the app runs once for the whole turn.
    let calls = Arc::new(AtomicUsize::new(0));
    let mut setup = Setup::new(
        &["What's waiting for triage?", "in the app repo"],
        vec![vec![
            ScriptedModel::call("", "github_search_issues", Map::new())
                .after(Duration::from_millis(350)),
            ScriptedModel::say("Three are waiting in the app repo."),
        ]],
    )
    .graces(0.6, 0.1);
    setup.sources = vec![counting_app(calls.clone())];
    let w = setup.build();
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;
    say(&w, 0.3).await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(
        w.asked.lock().unwrap().last().cloned(),
        Some(vec!["What's waiting for triage?".to_string()])
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    say(&w, 0.3).await;
    let recs = voice_records(&w, 1).await;
    assert_eq!(
        w.asked.lock().unwrap().last().cloned(),
        Some(vec![
            "What's waiting for triage? in the app repo".to_string()
        ])
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(recs[0]["hear"]["reopened"], json!("unheard"), "{}", recs[0]);
    assert_eq!(
        said_by_ghost(&w),
        vec!["Yeah?", "Three are waiting in the app repo."]
    );
    let closes: Vec<Value> = all_records(&w)
        .iter()
        .map(|r| r["hear"]["close"].clone())
        .filter(|c| !c.is_null())
        .collect();
    assert_eq!(closes.first(), Some(&json!("confident")), "{closes:?}");
    finish(&w).await;

    // Even when a model's tool call is ready immediately after the short grace, it waits out the full grace.
    let calls = Arc::new(AtomicUsize::new(0));
    let mut setup = Setup::new(
        &["What's waiting for triage?"],
        vec![vec![
            ScriptedModel::call("", "github_search_issues", Map::new()),
            ScriptedModel::say("Three are waiting."),
        ]],
    )
    .graces(0.6, 0.1);
    setup.sources = vec![counting_app(calls.clone())];
    let w = setup.build();
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;
    say(&w, 0.3).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let rec = voice_records(&w, 1).await.remove(0);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(rec["hear"]["close"], json!("confident"), "{rec}");
    let ran = rec["tools"]["calls"][0]["at"].as_f64().unwrap();
    assert!(ran >= 0.75, "the call ran {ran}s after speech ended: {rec}");
    finish(&w).await;
}

/// A turn closed on a sure end whose answer has just reached the speaker: the greeting
/// (3 s) played, the turn was said and closed, and the reply's first clause began.
async fn the_answer_just_began(transcripts: &[&str]) -> (World, Instant) {
    let mut setup = Setup::new(
        transcripts,
        vec![vec![ScriptedModel::say(
            "Three are waiting, and the oldest is from Monday.",
        )]],
    )
    .graces(0.6, 0.1)
    .set("GHOST_TURN_REOPEN_STARTED_SECS", "0.6");
    setup.clause_secs = 3.0;
    let w = setup.build();
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while w.ear.seconds_played() < 2.99 {
        assert!(Instant::now() < deadline, "the greeting never finished");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    say(&w, 0.3).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while w.ear.seconds_played() < 3.01 {
        assert!(Instant::now() < deadline, "Ghost never spoke the reply");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    (w, Instant::now())
}

async fn cleared_after(w: &World, at: Instant) -> Duration {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(c) = w.ear.cleared().into_iter().find(|c| *c > at) {
            return c.duration_since(at);
        }
        assert!(Instant::now() < deadline, "the speaker was never cleared");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn words_a_moment_after_ghost_began_are_the_same_turn_not_an_interruption() {
    let (w, began) =
        the_answer_just_began(&["What's waiting for triage?", "in the app repo"]).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    w.session
        .inject(vec![Frame::VadStarted { start_secs: 0.2 }])
        .await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(
        w.ear.cleared().into_iter().all(|c| c < began),
        "the VAD alone stopped Ghost"
    );
    let at = Instant::now();
    w.session
        .inject(vec![Frame::Interim("in the app repo".into())])
        .await;
    let took = cleared_after(&w, at).await;
    assert!(took < Duration::from_millis(100), "stopped after {took:?}");
    for _ in 0..10 {
        w.session
            .inject(vec![Frame::AudioIn(Audio::new(vec![500; 320], 16000))])
            .await;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    w.session
        .inject(vec![Frame::VadStopped { stop_secs: 0.2 }])
        .await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let last = w.asked.lock().unwrap().last().cloned();
        if last
            == Some(vec![
                "What's waiting for triage? in the app repo".to_string(),
            ])
        {
            break;
        }
        assert!(Instant::now() < deadline, "{:?}", w.asked.lock().unwrap());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if all_records(&w)
            .iter()
            .any(|r| r["hear"]["reopened"] == "started")
        {
            break;
        }
        assert!(Instant::now() < deadline, "{:#?}", all_records(&w));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    w.session.cancel().await;
    let _ = tokio::time::timeout(Duration::from_secs(5), w.session.run()).await;
    let _ = &w.mouth;
}

// --- the voice is ready when the turn closes (ADR 0049) -----------------------------------

#[tokio::test]
async fn the_first_clause_is_rendered_while_the_turn_waits_and_plays_at_its_close() {
    let mut tts = Vec::new();
    for ahead in ["true", "false"] {
        let mut setup = Setup::new(
            &["what needs my sign off"],
            vec![vec![ScriptedModel::say(
                "Three issues are waiting, the oldest from Monday.",
            )]],
        )
        .set("GHOST_TTS_PRERENDER", ahead);
        setup.grace = 0.6;
        setup.render_ms = 300;
        let w = setup.build();
        w.session.start(true).await;
        wait_for(&w.records, "opening", Duration::from_secs(5)).await;
        say(&w, 0.3).await;
        let rec = voice_records(&w, 1).await.remove(0);
        tts.push(rec["tts"]["total"].as_f64().unwrap());
        if ahead == "true" {
            assert_eq!(rec["prerender"], json!({"rendered": 1, "used": 1}), "{rec}");
        } else {
            assert!(rec.get("prerender").is_none(), "{rec}");
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while w.spoken.lock().unwrap().len() < 3 {
            assert!(Instant::now() < deadline, "{:?}", w.spoken.lock().unwrap());
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            *w.spoken.lock().unwrap(),
            vec![
                "Yeah?",
                "Three issues are waiting,",
                "the oldest from Monday."
            ]
        );
        finish(&w).await;
    }
    assert!(tts[0] < 0.15, "ready at the close: voice {}s", tts[0]);
    assert!(tts[1] > 0.28, "rendered at the close: voice {}s", tts[1]);
}

const NO_COMMA: &str = "I found three issues waiting and two of them need your sign-off today.";

async fn speaks_with_first_clause(
    first_words: &str,
    render_ms: u64,
) -> (Vec<String>, Value, Vec<Duration>) {
    let mut setup = Setup::new(
        &["what needs my sign off"],
        vec![vec![ScriptedModel::say(NO_COMMA)]],
    )
    .set("GHOST_TTS_FIRST_CLAUSE_WORDS", first_words)
    .set("GHOST_TTS_PRERENDER", "false");
    setup.render_ms = render_ms;
    setup.clause_secs = 0.3;
    let w = setup.build();
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;
    let began = Instant::now();
    say(&w, 0.3).await;
    let rec = voice_records(&w, 1).await.remove(0);
    let deadline = Instant::now() + Duration::from_secs(5);
    while w.spoken.lock().unwrap().len() < 2 || w.ear.seconds_played() < 0.6 {
        assert!(Instant::now() < deadline, "{:?}", w.spoken.lock().unwrap());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(400)).await;
    let spoken = w.spoken.lock().unwrap().clone();
    let gaps = w.ear.gaps_after(began);
    finish(&w).await;
    (spoken, rec, gaps)
}

#[tokio::test]
async fn first_clause_early_cut_seam_and_underrun_gap() {
    let (spoken, _, _) = speaks_with_first_clause("0", 200).await;
    assert_eq!(spoken, vec!["Yeah?".to_string(), NO_COMMA.to_string()]);

    let (spoken, _, gaps) = speaks_with_first_clause("4", 200).await;
    assert_eq!(
        spoken,
        vec![
            "Yeah?",
            "I found three issues waiting",
            "and two of them need your sign-off today.",
        ]
    );
    assert!(
        gaps.iter().all(|g| *g <= Duration::from_millis(40)),
        "silence inside the reply: {gaps:?}"
    );

    let (_, _, gaps) = speaks_with_first_clause("4", 450).await;
    assert!(
        gaps.iter().any(|g| *g >= Duration::from_millis(100)),
        "no gap seen: {gaps:?}"
    );
}

// --- a fast model speaks first (ADR 0050) -------------------------------------------------

#[tokio::test]
async fn fast_model_plain_speech_cache_warming_and_think_harder() {
    // Session open warms both prompt caches with their exact first-call prefixes; Turn 1 is
    // plain speech answered by fast alone; Turn 2 calls think_harder to hand over cleanly.
    let mut setup = Setup::new(
        &[
            "what's a good name for a gray cat",
            "how should we split the billing service",
        ],
        vec![vec![ScriptedModel::say("By tenant first, then by region.")]],
    )
    .set("GHOST_TTS_PRERENDER", "false");
    setup.fast = Some(vec![
        vec![ScriptedModel::say("Ash, or Pepper.")],
        vec![ScriptedModel::call(
            "Hmm, that is a hard one.",
            "think_harder",
            Map::new(),
        )],
    ]);
    setup.sources = vec![github_app()];
    let w = setup.build();
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;

    let main_warm = w.warmed.lock().unwrap().clone();
    let fast_warm = w.fast_warmed.lock().unwrap().clone();
    assert_eq!(main_warm.len(), 1, "{main_warm:?}");
    assert_eq!(fast_warm.len(), 1, "{fast_warm:?}");
    assert!(main_warm[0].2.is_some());
    assert_eq!(fast_warm[0].2, None);
    assert_eq!(main_warm[0].1, fast_warm[0].1);

    // Turn 1: fast model handles plain speech without asking main model.
    say(&w, 0.3).await;
    let rec1 = voice_records(&w, 1).await.remove(0);
    assert_eq!(said_by_ghost(&w), vec!["Yeah?", "Ash, or Pepper."]);
    assert!(w.asked.lock().unwrap().is_empty());
    assert_eq!(rec1["model"], json!("fast"), "{rec1}");
    assert!(rec1.get("handover").is_none(), "{rec1}");
    assert!(rec1.get("ack").is_none(), "{rec1}");
    let fast_tools = w.fast_offered.lock().unwrap().first().cloned().unwrap();
    assert_eq!(fast_tools.last().map(String::as_str), Some("think_harder"));
    assert!(fast_tools.contains(&"github_search_issues".to_string()));
    assert_eq!(
        Some(&fast_warm[0].0),
        w.fast_offered.lock().unwrap().first()
    );

    // Turn 2: think_harder hands over without running a tool or speaking fast preamble.
    say(&w, 0.3).await;
    let recs = voice_records(&w, 2).await;
    let rec2 = &recs[1];
    assert_eq!(rec2["handover"]["n"], json!(1), "{rec2}");
    assert!(rec2["tools"].is_null(), "{rec2}");
    assert!(rec2["ack"].is_number(), "{rec2}");
    assert_eq!(
        said_by_ghost(&w),
        vec![
            "Yeah?",
            "Ash, or Pepper.",
            "By tenant first, then by region."
        ]
    );
    assert!(
        !w.spoken
            .lock()
            .unwrap()
            .iter()
            .any(|t| t.contains("hard one"))
    );
    assert_eq!(Some(&main_warm[0].0), w.offered.lock().unwrap().first());
    let context = w.session.context.lock().unwrap().messages.clone();
    let assistant_texts: Vec<String> = context
        .iter()
        .filter_map(|m| match m {
            ghost_llm::Message::Assistant { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        assistant_texts,
        vec!["Ash, or Pepper.", "By tenant first, then by region."]
    );
    finish(&w).await;
}

#[tokio::test]
async fn fast_model_reads_off_handover_followup_and_withdrawn_speculation() {
    // With GHOST_LLM_FAST_READS=false: Turn 1 drops long fast preamble, hands over to main
    // (which executes the tool and answers after the tool result); Turn 2 returns to fast.
    let preamble = "Let me have a careful look at the tracker for you, because there is a \
        lot going on in it this week and I would not want to miss anything important that \
        was filed since we last spoke, so bear with me while I go through every open item \
        one at a time and sort them.";
    assert!(preamble.len() > 240);
    let calls = Arc::new(AtomicUsize::new(0));
    let mut setup = Setup::new(
        &["any critical issues in acme", "thanks"],
        vec![
            vec![
                ScriptedModel::call("", "github_search_issues", Map::new())
                    .after(Duration::from_millis(300)),
                ScriptedModel::say("Two are critical."),
            ],
            vec![ScriptedModel::say("The main model would say more.")],
        ],
    )
    .set("GHOST_TTS_PRERENDER", "false")
    .set("GHOST_LLM_FAST_READS", "false");
    setup.fast = Some(vec![
        vec![ScriptedModel::call(
            preamble,
            "github_search_issues",
            Map::new(),
        )],
        vec![ScriptedModel::say("Any time.")],
    ]);
    setup.sources = vec![counting_app(calls.clone())];
    let w = setup.build();
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;
    say(&w, 0.3).await;
    let rec = voice_records(&w, 1).await.remove(0);
    assert_eq!(rec["handover"]["n"], json!(1), "{rec}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(
        !w.spoken
            .lock()
            .unwrap()
            .iter()
            .any(|t| t.contains("careful look"))
    );
    assert!(rec["ack"].as_f64().unwrap() < rec["reply"].as_f64().unwrap());
    assert_eq!(
        w.asked.lock().unwrap().first().cloned(),
        Some(vec!["any critical issues in acme".to_string()])
    );
    let main_tools = w.offered.lock().unwrap().first().cloned().unwrap();
    assert!(!main_tools.contains(&"think_harder".to_string()));
    let fast_tools = w.fast_offered.lock().unwrap().first().cloned().unwrap();
    assert_eq!(fast_tools[..fast_tools.len() - 1], main_tools[..]);
    assert_eq!(w.fast_asked.lock().unwrap().len(), 1);
    assert_eq!(w.asked.lock().unwrap().len(), 2);

    say(&w, 0.3).await;
    voice_records(&w, 2).await;
    assert_eq!(
        said_by_ghost(&w),
        vec!["Yeah?", "Two are critical.", "Any time."]
    );
    assert_eq!(w.fast_asked.lock().unwrap().len(), 2);
    assert_eq!(w.asked.lock().unwrap().len(), 2);
    finish(&w).await;

    // A held answer handed over inside the grace and withdrawn at main's tool call does not re-ask fast.
    let calls = Arc::new(AtomicUsize::new(0));
    let mut setup = Setup::new(
        &["any critical issues in acme"],
        vec![vec![
            ScriptedModel::call("", "github_search_issues", Map::new()),
            ScriptedModel::say("Two are critical."),
        ]],
    )
    .set("GHOST_LLM_FAST_READS", "false");
    setup.grace = 0.6;
    setup.fast = Some(vec![vec![ScriptedModel::call(
        "",
        "github_search_issues",
        Map::new(),
    )]]);
    setup.sources = vec![counting_app(calls.clone())];
    let w = setup.build();
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;
    say(&w, 0.3).await;
    let rec = voice_records(&w, 1).await.remove(0);
    assert_eq!(w.fast_asked.lock().unwrap().len(), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(rec["handover"]["n"], json!(1), "{rec}");
    assert!(rec["ack"].is_number(), "{rec}");
    assert_eq!(rec["hear"]["speculation"]["tool"], json!(1), "{rec}");
    assert_eq!(said_by_ghost(&w), vec!["Yeah?", "Two are critical."]);
    finish(&w).await;
}

// --- the fast model reads for itself ------------------------------------------------------

/// A connected app with one read (counted, its result `result_chars` long) and one change.
fn app_with_a_change(reads: Arc<AtomicUsize>, result_chars: usize) -> ToolSource {
    use ghost_core::source::Operation;
    let mut app = counting_app(reads.clone());
    app.read_tools[0].handler = Arc::new(move |_| {
        let reads = reads.clone();
        Box::pin(async move {
            reads.fetch_add(1, Ordering::SeqCst);
            let mut m = Map::new();
            m.insert("issues".into(), json!("x".repeat(result_chars)));
            Ok(m)
        })
    });
    app.operations = vec![Operation {
        tool_name: Some("github_close_issue".into()),
        ..Operation::new(
            "close_issue",
            "Close an issue.",
            Arc::new(|_| Box::pin(async { anyhow::bail!("not in this test") })),
            Arc::new(ghost_core::fakes::FakeWriter::default()),
        )
    }];
    app
}

fn fast_reads(setup: Setup, max_chars: usize) -> Setup {
    setup
        .set("GHOST_LLM_FAST_READS", "true")
        .set("GHOST_LLM_FAST_READ_MAX_CHARS", &max_chars.to_string())
}

#[tokio::test]
async fn fast_model_reads_short_long_and_change_handover() {
    // Short read: fast model runs read, speaks its own ack words, answers without main model.
    let reads = Arc::new(AtomicUsize::new(0));
    let mut setup = fast_reads(
        Setup::new(
            &["any critical issues in acme"],
            vec![vec![ScriptedModel::say("The main model was asked.")]],
        ),
        2000,
    )
    .set("GHOST_TTS_PRERENDER", "false");
    setup.fast = Some(vec![vec![
        ScriptedModel::call("Checking acme.", "github_search_issues", Map::new()),
        ScriptedModel::say("One is critical: the Redis one."),
    ]]);
    let mut app = app_with_a_change(reads.clone(), 200);
    let r = reads.clone();
    app.read_tools[0].handler = Arc::new(move |_| {
        let r = r.clone();
        Box::pin(async move {
            r.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(250)).await;
            let mut m = Map::new();
            m.insert("issues".into(), json!("x".repeat(200)));
            Ok(m)
        })
    });
    setup.sources = vec![app];
    let w = setup.build();
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;
    say(&w, 0.3).await;
    let rec = voice_records(&w, 1).await.remove(0);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert!(w.asked.lock().unwrap().is_empty());
    assert!(rec.get("handover").is_none(), "{rec}");
    assert!(rec["ack"].as_f64().unwrap() < rec["reply"].as_f64().unwrap());
    assert!(
        w.spoken
            .lock()
            .unwrap()
            .iter()
            .any(|t| t.contains("Checking acme"))
    );
    assert_eq!(
        said_by_ghost(&w),
        vec!["Yeah?", "One is critical: the Redis one."]
    );
    assert_eq!(w.fast_asked.lock().unwrap().len(), 2);
    finish(&w).await;

    // Long read result (> max_chars): main model takes over to answer after the read.
    let reads = Arc::new(AtomicUsize::new(0));
    let mut setup = fast_reads(
        Setup::new(
            &["any critical issues in acme"],
            vec![vec![ScriptedModel::say("Of the many, two are critical.")]],
        ),
        2000,
    );
    setup.fast = Some(vec![vec![ScriptedModel::call(
        "",
        "github_search_issues",
        Map::new(),
    )]]);
    setup.sources = vec![app_with_a_change(reads.clone(), 5000)];
    let w = setup.build();
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;
    say(&w, 0.3).await;
    voice_records(&w, 1).await;
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert_eq!(w.fast_asked.lock().unwrap().len(), 1);
    assert_eq!(w.asked.lock().unwrap().len(), 1);
    assert_eq!(
        said_by_ghost(&w),
        vec!["Yeah?", "Of the many, two are critical."]
    );
    finish(&w).await;

    // Change tool call still hands over to the main model.
    let reads = Arc::new(AtomicUsize::new(0));
    let mut setup = fast_reads(
        Setup::new(
            &["close the redis one"],
            vec![vec![
                ScriptedModel::call("", "github_close_issue", Map::new())
                    .after(Duration::from_millis(300)),
                ScriptedModel::say("I couldn't close it."),
            ]],
        ),
        2000,
    );
    setup.fast = Some(vec![vec![ScriptedModel::call(
        "",
        "github_close_issue",
        Map::new(),
    )]]);
    setup.sources = vec![app_with_a_change(reads.clone(), 200)];
    let w = setup.build();
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;
    say(&w, 0.3).await;
    let rec = voice_records(&w, 1).await.remove(0);
    assert_eq!(rec["handover"]["n"], json!(1), "{rec}");
    assert_eq!(w.fast_asked.lock().unwrap().len(), 1);
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    assert_eq!(said_by_ghost(&w), vec!["Yeah?", "I couldn't close it."]);
    finish(&w).await;
}

#[tokio::test]
async fn with_the_race_a_hand_over_asks_the_main_model_once_and_its_change_runs_once() {
    let reads = Arc::new(AtomicUsize::new(0));
    let mut setup = fast_reads(
        Setup::new(
            &["close the redis one", "what is a good name for a cat"],
            vec![
                vec![
                    ScriptedModel::call("", "github_close_issue", Map::new())
                        .after(Duration::from_millis(300)),
                    ScriptedModel::say("I couldn't close it."),
                ],
                vec![ScriptedModel::say("The main model's words.")],
            ],
        ),
        2000,
    )
    .set("GHOST_LLM_RACE", "true");
    setup.fast = Some(vec![
        vec![ScriptedModel::call("", "github_close_issue", Map::new())],
        vec![ScriptedModel::say("Any time.")],
    ]);
    setup.sources = vec![app_with_a_change(reads.clone(), 200)];
    let w = setup.build();
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;
    say(&w, 0.3).await;
    let rec = voice_records(&w, 1).await.remove(0);
    assert_eq!(rec["handover"]["n"], json!(1), "{rec}");
    let asked = w.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    say(&w, 0.3).await;
    voice_records(&w, 2).await;
    assert_eq!(
        said_by_ghost(&w),
        vec!["Yeah?", "I couldn't close it.", "Any time."]
    );
    finish(&w).await;
}

#[tokio::test]
async fn think_harder_and_a_read_after_its_rounds_hand_over_with_reads_on() {
    // think_harder hands over with fast reads enabled.
    let reads = Arc::new(AtomicUsize::new(0));
    let mut setup = fast_reads(
        Setup::new(
            &["how should we split the billing service"],
            vec![vec![ScriptedModel::say("By tenant first.")]],
        ),
        2000,
    )
    .set("GHOST_LLM_FAST_READ_ROUNDS", "1");
    setup.fast = Some(vec![vec![ScriptedModel::call(
        "",
        "think_harder",
        Map::new(),
    )]]);
    setup.sources = vec![app_with_a_change(reads.clone(), 200)];
    let w = setup.build();
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;
    say(&w, 0.3).await;
    let rec = voice_records(&w, 1).await.remove(0);
    assert_eq!(rec["handover"]["n"], json!(1), "{rec}");
    assert_eq!(said_by_ghost(&w), vec!["Yeah?", "By tenant first."]);
    finish(&w).await;

    // Second read past GHOST_LLM_FAST_READ_ROUNDS=1 hands over to main model.
    let reads = Arc::new(AtomicUsize::new(0));
    let mut setup = fast_reads(
        Setup::new(
            &["any critical issues in acme"],
            vec![vec![
                ScriptedModel::call("", "github_search_issues", Map::new()),
                ScriptedModel::say("Two are critical."),
            ]],
        ),
        2000,
    )
    .set("GHOST_LLM_FAST_READ_ROUNDS", "1");
    setup.fast = Some(vec![vec![
        ScriptedModel::call("", "github_search_issues", Map::new()),
        ScriptedModel::call("", "github_search_issues", Map::new()),
    ]]);
    setup.sources = vec![app_with_a_change(reads.clone(), 200)];
    let w = setup.build();
    w.session.start(true).await;
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;
    say(&w, 0.3).await;
    let rec = voice_records(&w, 1).await.remove(0);
    assert_eq!(rec["handover"]["n"], json!(1), "{rec}");
    assert_eq!(reads.load(Ordering::SeqCst), 2);
    assert_eq!(said_by_ghost(&w), vec!["Yeah?", "Two are critical."]);
    finish(&w).await;
}

// --- a voice that starts as it is made (ADR 0053) -----------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn windowed_voice_streams_early_and_barge_in_stops_render_within_100ms() {
    // First window plays while remaining windows are still rendering, plays out whole,
    // and on the reply a barge-in clears playback within 100 ms and halts further windows.
    let w = Setup {
        clause_secs: 3.0,
        render_ms: 1200,
        windows: 6,
        ..Setup::new(
            &["tell me everything", "stop that now"],
            vec![vec![ScriptedModel::say(
                "Here is everything, in great detail, for a long while.",
            )]],
        )
    }
    .build();
    w.session.start(true).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while w.ear.seconds_played() <= 0.0 {
        assert!(Instant::now() < deadline, "the greeting never played");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let (windows, finished, _) = w.rendering.get();
    assert_eq!(finished, 0);
    assert!(windows < 6, "{windows} windows made before first sound");

    let deadline = Instant::now() + Duration::from_secs(6);
    while w.ear.seconds_played() < 2.99 {
        assert!(
            Instant::now() < deadline,
            "played {}",
            w.ear.seconds_played()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(w.rendering.get().1, 1);
    wait_for(&w.records, "opening", Duration::from_secs(5)).await;

    say(&w, 0.3).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while w.ear.seconds_played() < 3.5 {
        assert!(Instant::now() < deadline, "Ghost never spoke the reply");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let at = Instant::now();
    w.session
        .inject(vec![Frame::VadStarted { start_secs: 0.2 }])
        .await;
    w.session
        .inject(vec![Frame::Interim("stop that now".into())])
        .await;
    let took = cleared_after(&w, at).await;
    assert!(
        took < Duration::from_millis(100),
        "cleared {took:?} after the barge-in"
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    while w.rendering.get().2 == 0 {
        assert!(
            Instant::now() < deadline,
            "the render went on after barge-in: {:?}",
            w.rendering.get()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    w.session.cancel().await;
}
