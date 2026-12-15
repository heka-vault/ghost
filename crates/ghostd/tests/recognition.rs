//! The speech models in two halves (docs/design/ghost-voice-refactor.md, M1): `ghostd run`
//! over a temp folder with a hearing half that loads (a fake Parakeet; Silero by path) and a
//! voice half that does not (espeak-ng's data broken, Kokoro's files missing, Smart Turn
//! broken). The wake listener runs and a dictation is read on hearing alone, into the tray's
//! composer as a draft (C5; the composer is the daemon's private channel); the waiting
//! list says what is wrong with the voice; a wake opens no session that cannot speak; and
//! once the voice loads, with no restart, sessions open.
//!
//! Nothing here touches the operator's folders, keyring, microphone, speakers, clipboard
//! or the network: every device is a fake and every path a temp dir.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ghost_api::GhostClient;
use ghost_core::MemoryKeyring;
use ghost_infer::{InferError, TurnVerdict};
use ghost_reports::SpeechPart;
use ghost_voice::VoiceSettings;
use ghost_voice::frames::Audio;
use ghost_voice::llm::{ModelPort, ScriptedModel};
use ghost_voice::pipeline::{LoadError, Models, Recognition, Speech};
use ghost_voice::stt::{Recognizer, SharedRecognizer};
use ghost_voice::transport::{MediaIn, Silent, scripted_media};
use ghost_voice::tts::{SharedSynth, Synth};
use ghost_voice::turns::TurnModel;
use ghostd::config::GhostdSettings;
use ghostd::daemon::{Daemon, Ports, SplitModels};
use ghostd::dictation::{Note, Notifier};
use serde_json::Value;

const SAID: &str = "Write the release notes after lunch.";

/// Reads the sentence from loud audio (the dictation's), nothing from silence (the wake's).
struct Reads;

impl Recognizer for Reads {
    fn transcribe(&mut self, audio: &[f32]) -> ghost_infer::Result<String> {
        if audio.iter().any(|x| x.abs() > 0.3) {
            Ok(SAID.into())
        } else {
            Ok(String::new())
        }
    }
}

struct Voice;

impl Synth for Voice {
    fn voices(&self) -> Vec<String> {
        vec!["af_heart".into()]
    }
    fn synthesize(&mut self, _: &str, _: &str, _: f32) -> ghost_infer::Result<Vec<i16>> {
        Ok(vec![1000; 2_400])
    }
}

struct Complete;

impl TurnModel for Complete {
    fn predict(&mut self, _: &[f32]) -> ghost_infer::Result<TurnVerdict> {
        Ok(TurnVerdict {
            probability: 0.99,
            complete: true,
        })
    }
}

/// A loud microphone for dictation.
struct Loud;

#[async_trait::async_trait]
impl MediaIn for Loud {
    async fn next_frame(&mut self) -> Option<Audio> {
        tokio::time::sleep(Duration::from_millis(20)).await;
        Some(Audio::new(vec![20_000; 320], 16_000))
    }
}

/// The drafts the tray's composer was handed so far: each final view's text.
fn drafts(composer: &mut tokio::sync::broadcast::Receiver<String>) -> Vec<String> {
    use tokio::sync::broadcast::error::TryRecvError;
    let mut out = Vec::new();
    loop {
        match composer.try_recv() {
            Ok(e) => {
                let e: Value = serde_json::from_str(&e).unwrap();
                if e["dictation"]["scene"] == "draft"
                    && let Some(text) = e["dictation"]["text"].as_str()
                {
                    out.push(text.to_owned());
                }
            }
            Err(TryRecvError::Lagged(n)) => panic!("{n} events lost"),
            Err(_) => return out,
        }
    }
}

struct Quiet;

impl Notifier for Quiet {
    fn show(&self, _: Note) {}
}

/// How the voice half fails until `fixed`.
#[derive(Clone, Copy)]
enum Broken {
    /// espeak-ng's data is not usable; every file is here.
    Espeak,
    /// Kokoro's files are not downloaded.
    KokoroMissing,
    /// Smart Turn's file does not load; every file is here.
    SmartTurn,
}

fn settings(tmp: &Path) -> (GhostdSettings, VoiceSettings) {
    let t = |p: &str| tmp.join(p);
    let cfg = GhostdSettings {
        data_dir: t("data"),
        db_path: t("data/ghost.db"),
        policy_path: t("config/policy.toml"),
        config_dir: t("config"),
        catalog_path: t("cache/catalog.json"),
        skills_dir: t("config/skills"),
        home_skills_dir: t("home-skills"),
        api_socket: Some(t("recognition.sock")),
        settings_path: t("config/settings.env"),
        env_path: t("config/env"),
        vault_env_path: t("no-heka"),
        infra_dir: t("infra"),
        // The spoken wake's listener, built over hearing alone; its microphone is silent.
        wake_mode: "transcript".into(),
        chime: false,
        mcp_listen: String::new(),
        ..GhostdSettings::default()
    };
    let cache = t("cache").to_string_lossy().into_owned();
    let voice = VoiceSettings::from_vars(|name| match name {
        "GHOST_CACHE_DIR" => Some(cache.clone()),
        "GHOST_THINKING_SOUND" => Some("false".into()),
        // Parakeet's files are not looked for (the fake is the hearing half), Kokoro's are.
        "GHOST_STT_QUANTIZATION" => Some("int8".into()),
        "GHOST_STT_DIR" => Some(t("stt").to_string_lossy().into_owned()),
        "GHOST_SILERO_MODEL" => Some(t("nonexistent/silero.onnx").to_string_lossy().into_owned()),
        "GHOST_SMART_TURN_MODEL" => Some(t("nonexistent/turn.onnx").to_string_lossy().into_owned()),
        "GHOST_TURN_GRACE_SECS" => Some("0.1".into()),
        _ => None,
    })
    .unwrap();
    (cfg, voice)
}

struct World {
    daemon: Arc<Daemon>,
    client: GhostClient,
    fixed: Arc<AtomicBool>,
    voice_tries: Arc<AtomicUsize>,
    sessions: Arc<AtomicUsize>,
}

fn world(tmp: &Path, broken: Broken, hearing_loads: bool) -> World {
    let (cfg, voice) = settings(tmp);
    std::fs::create_dir_all(tmp.join("rt")).unwrap();
    // Kokoro's files in place unless the case is that they are not.
    if !matches!(broken, Broken::KokoroMissing) {
        let k = voice.kokoro_paths();
        for f in [k.model, k.voices] {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, b"not a model").unwrap();
        }
    }
    let fixed = Arc::new(AtomicBool::new(false));
    let voice_tries = Arc::new(AtomicUsize::new(0));
    let sessions = Arc::new(AtomicUsize::new(0));
    let mut ports = Ports::headless();
    ports.keyring = Arc::new(MemoryKeyring::new());
    // The whole load is never used when the halves are given.
    ports.load_models = Arc::new(|_| panic!("the whole load ran beside the split"));
    ports.split_models = Some(SplitModels {
        recognition: Arc::new(move |s: &VoiceSettings| {
            if !hearing_loads {
                return Err(LoadError::new(
                    SpeechPart::Parakeet,
                    InferError::Model("encoder-model.onnx: not a Parakeet graph".into()),
                )
                .into());
            }
            let stt: SharedRecognizer = Arc::new(Mutex::new(Reads));
            Ok(Recognition {
                stt,
                silero: s.silero_model.clone(),
                loads: Vec::new(),
            })
        }),
        speech: {
            let (fixed, tries) = (fixed.clone(), voice_tries.clone());
            Arc::new(move |s: &VoiceSettings| {
                tries.fetch_add(1, Ordering::SeqCst);
                if !fixed.load(Ordering::SeqCst) {
                    return Err(match broken {
                        Broken::Espeak => LoadError::new(
                            SpeechPart::Kokoro,
                            InferError::EspeakData {
                                kind: ghost_infer::espeak::DataProblem::Missing,
                                message: "no espeak-ng-data folder".into(),
                            },
                        ),
                        Broken::KokoroMissing => LoadError::new(
                            SpeechPart::Kokoro,
                            InferError::Io(std::io::Error::new(
                                std::io::ErrorKind::NotFound,
                                format!("{} is not here", s.kokoro_paths().model.display()),
                            )),
                        ),
                        Broken::SmartTurn => LoadError::new(
                            SpeechPart::SmartTurn,
                            InferError::Model("smart-turn: not a turn graph".into()),
                        ),
                    }
                    .into());
                }
                let tts: SharedSynth = Arc::new(Mutex::new(Voice));
                Ok(Speech {
                    tts,
                    turn: Arc::new(Mutex::new(Complete)),
                    voices: vec!["af_heart".into()],
                    problem: None,
                    loads: Vec::new(),
                })
            })
        },
    });
    ports.model = Arc::new(|_: &VoiceSettings, _: &HashMap<String, String>| {
        let lines = vec![vec![ScriptedModel::say("Here.")]];
        Ok(ScriptedModel::new(lines, Duration::from_millis(5)) as Arc<dyn ModelPort>)
    });
    ports.desk_media = {
        let sessions = sessions.clone();
        Arc::new(move |_req| {
            sessions.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                let (media, _mouth, _ear) = scripted_media();
                Ok(media)
            })
        })
    };
    ports.passive_media = Some(Arc::new(|| Ok(Box::new(Silent) as Box<dyn MediaIn>)));
    ports.dictation_media = Some(Arc::new(|| Ok(Box::new(Loud) as Box<dyn MediaIn>)));
    ports.dictation_notes = Arc::new(Quiet);
    let daemon = Arc::new(
        Daemon::new(cfg.clone(), voice, ports)
            .with_runtime_dir(tmp.join("rt"))
            .with_models_retry(Duration::from_millis(150)),
    );
    let client =
        GhostClient::with_timeout(cfg.api_socket.clone().unwrap(), Duration::from_secs(10));
    World {
        daemon,
        client,
        fixed,
        voice_tries,
        sessions,
    }
}

async fn until<F: Fn(&Value) -> bool>(client: &GhostClient, what: &str, ok: F) -> Value {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(v) = client.status().await
            && ok(&v)
        {
            return v;
        }
        assert!(
            Instant::now() < deadline,
            "the daemon never reached: {what}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn waiting(client: &GhostClient) -> String {
    client
        .request(hyper::Method::GET, "/waiting", None)
        .await
        .map(|r| r.body.to_string())
        .unwrap_or_default()
}

async fn waiting_until(client: &GhostClient, what: &str, ok: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let text = waiting(client).await;
        if ok(&text) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "the waiting list never said {what}: {text}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A dictation by command, read on hearing alone.
async fn dictate(client: &GhostClient) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let v = client.dictation(Some("start")).await.unwrap();
        if v["state"] == "recording" {
            break;
        }
        assert_ne!(v["result"]["reason"], "no_speech_model", "{v}");
        assert!(Instant::now() < deadline, "dictation never started: {v}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tokio::time::sleep(Duration::from_millis(400)).await;
    client.dictation(Some("stop")).await.unwrap()
}

async fn hearing_without_the_voice(broken: Broken, says: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let w = world(tmp.path(), broken, true);
    let run = {
        let d = w.daemon.clone();
        tokio::spawn(async move { d.run().await })
    };
    let client = &w.client;

    // Hearing loaded, the voice not: the wake listener runs, no session may open.
    let st = until(client, "passive on hearing alone", |v| {
        v["phase"] == "passive"
    })
    .await;
    assert_eq!(
        st["models_ready"], false,
        "a voice that did not load is not ready"
    );
    assert_eq!(st["wake_mode"], "transcript");
    assert!(w.daemon.models().is_some(), "hearing is the daemon's");
    assert!(!w.daemon.speaks());
    let text = waiting_until(client, says, |t| t.contains(says)).await;
    assert!(
        !text.contains("Ghost's ears"),
        "hearing is said as missing: {text}"
    );

    // A dictation is read with no voice, no network and no key, into the tray's composer.
    let mut composer = w.daemon.state.dictation_composer();
    let stopped = dictate(client).await;
    let result = &stopped["result"];
    assert_eq!(result["outcome"], "draft", "{stopped}");
    assert_eq!(result["chars"], SAID.len(), "{stopped}");
    assert_eq!(drafts(&mut composer), [SAID]);
    drop(composer);

    // A wake opens no session that cannot speak, and says nothing.
    let st = until(client, "passive again", |v| v["phase"] == "passive").await;
    assert_eq!(st["session_id"], Value::Null);
    let _ = client.wake(None).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let st = until(client, "passive after the refused wake", |v| {
        v["phase"] == "passive"
    })
    .await;
    assert_eq!(
        st["session_id"],
        Value::Null,
        "a session opened with no voice"
    );

    // The voice is tried again behind hearing, and loads with no restart.
    assert!(w.voice_tries.load(Ordering::SeqCst) >= 1);
    w.fixed.store(true, Ordering::SeqCst);
    until(client, "the voice ready", |v| v["models_ready"] == true).await;
    assert!(w.daemon.speaks());
    let models = w.daemon.models().unwrap();
    assert_eq!(models.voices, vec!["af_heart".to_string()]);
    waiting_until(client, "the voice's note resolved", |t| !t.contains(says)).await;

    // And a wake now opens a session.
    let sessions = w.sessions.load(Ordering::SeqCst);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let st = client.status().await.unwrap();
        if st["session_id"] != Value::Null {
            break;
        }
        if st["phase"] == "passive" {
            let _ = client.wake(None).await;
        }
        assert!(
            Instant::now() < deadline,
            "no session opened once the voice loaded: {st}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(w.sessions.load(Ordering::SeqCst) > sessions);

    w.daemon.stop.cancel();
    let ran = tokio::time::timeout(Duration::from_secs(20), run).await;
    assert!(matches!(ran, Ok(Ok(Ok(())))), "did not wind down: {ran:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_broken_espeak_kokoro_or_smart_turn_leaves_the_wake_and_dictation() {
    for (broken, said) in [
        (Broken::Espeak, "Ghost can't speak"),
        (Broken::KokoroMissing, "Ghost's voice is"),
        (Broken::SmartTurn, "smart_turn"),
    ] {
        hearing_without_the_voice(broken, said).await;
    }
}

/// Hearing that does not load is waited for as before: no passive listener, no dictation,
/// the voice never asked for, and the waiting list says which part.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hearing_that_does_not_load_is_waited_for() {
    let tmp = tempfile::tempdir().unwrap();
    let w = world(tmp.path(), Broken::Espeak, false);
    w.fixed.store(true, Ordering::SeqCst);
    let run = {
        let d = w.daemon.clone();
        tokio::spawn(async move { d.run().await })
    };
    let client = &w.client;
    waiting_until(client, "parakeet", |t| t.contains("parakeet")).await;
    let st = client.status().await.unwrap();
    assert_ne!(st["phase"], "passive");
    assert_eq!(st["models_ready"], false);
    assert!(w.daemon.models().is_none());
    let v = client.dictation(Some("start")).await.unwrap();
    assert_ne!(v["state"], "recording", "{v}");
    assert_eq!(w.voice_tries.load(Ordering::SeqCst), 0);
    w.daemon.stop.cancel();
    let ran = tokio::time::timeout(Duration::from_secs(20), run).await;
    assert!(matches!(ran, Ok(Ok(Ok(())))), "did not wind down: {ran:?}");
}

/// Hearing alone never pretends to speak or to judge a turn: every call fails, saying why.
#[test]
fn hearing_only_models_fail_every_voice_call() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, voice) = settings(tmp.path());
    let stt: SharedRecognizer = Arc::new(Mutex::new(Reads));
    let hearing = Recognition {
        stt,
        silero: voice.silero_model.clone(),
        loads: Vec::new(),
    };
    let m = Models::hearing_only(hearing, &voice, "espeak-ng is not usable");
    assert!(m.voices.is_empty());
    assert_eq!(m.problem.as_deref(), Some("espeak-ng is not usable"));
    let said = m.tts.lock().unwrap().synthesize("Hello.", "af_heart", 1.0);
    let e = said.expect_err("no voice renders silence");
    assert!(e.to_string().contains("not loaded"), "{e}");
    assert!(e.to_string().contains("espeak-ng is not usable"), "{e}");
    let mut emitted = false;
    let rendered = m
        .tts
        .lock()
        .unwrap()
        .render("Hello.", "af_heart", 1.0, &mut |_| {
            emitted = true;
            true
        });
    assert!(rendered.is_err() && !emitted);
    assert!(m.turn.lock().unwrap().predict(&[0.0; 160]).is_err());
    // hearing is the real thing
    let read = ghost_voice::stt::recognize(&m.stt, &[0.5; 1600], true);
    assert_eq!(read.as_deref(), Some(SAID));
}
