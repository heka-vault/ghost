//! ADR 0077 end to end: `ghostd run` over a temp folder, dictations through the control
//! socket with a fake microphone that plays a marked pattern and a recognizer that reads a
//! marked sentence, then a search for both everywhere Ghost could have put them: every file
//! under the temp folder (the store, the audit, the latency log, debug mode's file, the wake
//! takes, a diagnostic report saved with every box ticked), searched for the words and for
//! the audio's bytes; every line logged at any level with debug mode on; every event on the
//! bus (which the phone's stream and the desktop read); every answer the control API gave;
//! every notification, and the desktop's own preview of a dictation (`/events`). The only
//! place the words may be is the tray's composer, as the draft (C5: Ghost never writes the
//! clipboard). The composer here is the daemon's own private channel, subscribed as the
//! tray's socket subscribes it, and read the same way.
//! Parakeet is a fake here (no model in CI); the live trial reads with the real one.
//!
//! Before the dictation that lands, the paths that must keep nothing: a read cancelled while
//! it runs, listening turned off while recording, a command with no desktop to hold its
//! draft, and a desktop that went away while recording.
//!
//! Its own test binary: the log capture is the process's global subscriber.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ghost_api::GhostClient;
use ghost_core::MemoryKeyring;
use ghost_infer::TurnVerdict;
use ghost_voice::VoiceSettings;
use ghost_voice::frames::Audio;
use ghost_voice::llm::{ModelPort, ScriptedModel};
use ghost_voice::pipeline::Models;
use ghost_voice::stt::{Recognizer, SharedRecognizer};
use ghost_voice::transport::{MediaIn, Silent, scripted_media};
use ghost_voice::tts::{NoSynth, SharedSynth};
use ghost_voice::turns::TurnModel;
use ghostd::config::GhostdSettings;
use ghostd::daemon::{Daemon, LogMirror, Ports};
use ghostd::dictation::{Note, Notifier};
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// The words Parakeet "reads", and the forms they could take on the way.
const SAID: &str = "Um, the quokka marigold password is seventeen.";
const CLEANED: &str = "The quokka marigold password is seventeen.";
const MARKS: [&str; 2] = ["quokka", "marigold"];
/// The audio: a pattern no room makes, cycled.
const PCM: [i16; 6] = [12_345, -23_456, 3_456, -4_567, 15_678, -26_789];

/// 0: reads the sentence. 1: waits for `gate`, then reads it.
struct ReadsTheMark {
    mode: Arc<AtomicU8>,
    gate: Arc<AtomicBool>,
}

impl Recognizer for ReadsTheMark {
    fn transcribe(&mut self, audio: &[f32]) -> ghost_infer::Result<String> {
        // Dictation's audio is loud; anything else Ghost reads here is silence.
        if !audio.iter().any(|x| x.abs() > 0.3) {
            return Ok(String::new());
        }
        match self.mode.load(Ordering::SeqCst) {
            1 => {
                while !self.gate.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(SAID.into())
            }
            _ => Ok(SAID.into()),
        }
    }
}

struct Complete;

impl TurnModel for Complete {
    fn predict(&mut self, _audio: &[f32]) -> ghost_infer::Result<TurnVerdict> {
        Ok(TurnVerdict {
            probability: 0.99,
            complete: true,
        })
    }
}

struct Marked;

#[async_trait::async_trait]
impl MediaIn for Marked {
    async fn next_frame(&mut self) -> Option<Audio> {
        tokio::time::sleep(Duration::from_millis(20)).await;
        Some(Audio::new(
            PCM.iter().copied().cycle().take(320).collect(),
            16_000,
        ))
    }
}

/// Every event a dictation channel has sent since the last call, as the socket reads them.
fn drain(rx: &mut broadcast::Receiver<String>) -> Vec<Value> {
    let mut out = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(e) => out.push(serde_json::from_str(&e).unwrap()),
            Err(broadcast::error::TryRecvError::Lagged(n)) => panic!("{n} events lost"),
            Err(_) => return out,
        }
    }
}

/// The drafts among `events`: the final view's text.
fn drafts(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .map(|e| &e["dictation"])
        .filter(|v| v["scene"] == "draft")
        .filter_map(|v| v["text"].as_str().map(str::to_owned))
        .collect()
}

#[derive(Default)]
struct Shown(Mutex<Vec<String>>);

impl Notifier for Shown {
    fn show(&self, note: Note) {
        let line = match note {
            Note::Recording => "Dictating".to_string(),
            Note::Ended(r) => r.sentence(),
            Note::Said(_, said) => said.to_string(),
        };
        self.0.lock().unwrap().push(line);
    }
}

/// Every log line, at every level.
#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl Write for Lines {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The audio as Ghost holds it: 16-bit and float samples, little-endian.
fn pcm_marks() -> Vec<Vec<u8>> {
    let i16s: Vec<u8> = PCM.iter().flat_map(|s| s.to_le_bytes()).collect();
    let f32s: Vec<u8> = PCM[..3]
        .iter()
        .flat_map(|&s| (f32::from(s) / 32768.0).to_le_bytes())
        .collect();
    vec![i16s, f32s]
}

/// The sound as Parakeet is given it: float, with the −72 dBFS dither added, so not to the
/// bit. Three samples of the pattern in a row, each within the dither's reach, at any byte
/// offset, little-endian.
fn has_dithered_floats(bytes: &[u8]) -> bool {
    let want: Vec<f32> = PCM.iter().map(|&s| f32::from(s) / 32768.0).collect();
    let reach = 10f32.powf(ghost_voice::stt::DITHER_DBFS / 20.0) * 2.0;
    for offset in 0..4.min(bytes.len()) {
        let floats: Vec<f32> = bytes[offset..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect();
        for w in floats.windows(3) {
            for start in 0..PCM.len() {
                if (0..3).all(|k| (w[k] - want[(start + k) % PCM.len()]).abs() <= reach) {
                    return true;
                }
            }
        }
    }
    false
}

fn has_mark(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes).to_lowercase();
    if let Some(m) = MARKS.iter().find(|m| text.contains(*m)) {
        return Some((*m).to_string());
    }
    if let Some(p) = pcm_marks()
        .iter()
        .find(|p| bytes.windows(p.len()).any(|w| w == p.as_slice()))
    {
        return Some(format!("the audio ({} bytes)", p.len()));
    }
    has_dithered_floats(bytes).then(|| "the audio, as dithered floats".to_string())
}

/// Every file under `dir`, with the mark if it holds it.
fn files_with_mark(dir: &Path, found: &mut Vec<String>, seen: &mut usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            files_with_mark(&p, found, seen);
        } else if let Ok(bytes) = std::fs::read(&p) {
            *seen += 1;
            if let Some(m) = has_mark(&bytes) {
                found.push(format!("{} holds {m}", p.display()));
            }
        }
    }
}

/// A dictation start, once the passive loop waits for the microphone again.
async fn start(client: &GhostClient, answers: &mut Vec<Value>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let v = client.dictation(Some("start")).await.unwrap();
        answers.push(v.clone());
        if v["state"] == "recording" {
            return;
        }
        assert!(Instant::now() < deadline, "dictation never started: {v}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// A dictation request that is refused for something other than the passive loop not
/// waiting yet (`busy`, which only means it hasn't got the microphone back).
async fn refused(client: &GhostClient, verb: &str, answers: &mut Vec<Value>) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let v = client.dictation(Some(verb)).await.unwrap();
        answers.push(v.clone());
        if v["result"]["reason"] != "busy" {
            return v;
        }
        assert!(Instant::now() < deadline, "still busy: {v}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dictated_words_reach_only_the_composer() {
    // The search finds the audio as a frame of it lies in memory or a file.
    let frame: Vec<u8> = PCM
        .iter()
        .copied()
        .cycle()
        .take(320)
        .flat_map(|s| s.to_le_bytes())
        .collect();
    assert!(has_mark(&frame).is_some(), "the audio search is blind");
    assert!(has_mark(b"nothing here").is_none());
    // and it finds the floats Parakeet is given, dither and all, at any byte offset
    let floats: Vec<f32> = PCM
        .iter()
        .copied()
        .cycle()
        .take(64)
        .map(|s| f32::from(s) / 32768.0)
        .collect();
    let mut shifted = vec![7u8];
    shifted.extend(
        ghost_voice::stt::dithered(&floats)
            .iter()
            .flat_map(|f| f.to_le_bytes()),
    );
    assert!(has_mark(&shifted).is_some(), "the dithered search is blind");
    let lines = Lines::default();
    let mirror = LogMirror::new();
    let capture = ghostd::debug_audio::Capture::new();
    {
        let lines = lines.clone();
        tracing_subscriber::registry()
            .with(tracing_subscriber::filter::LevelFilter::TRACE)
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .with_writer(move || lines.clone()),
            )
            .with(mirror.clone())
            .with(capture.clone())
            .init();
    }
    let tmp = tempfile::tempdir().unwrap();
    let t = |p: &str| tmp.path().join(p);
    let cfg = GhostdSettings {
        data_dir: t("data"),
        db_path: t("data/ghost.db"),
        policy_path: t("config/policy.toml"),
        config_dir: t("config"),
        catalog_path: t("cache/catalog.json"),
        skills_dir: t("config/skills"),
        home_skills_dir: t("home-skills"),
        api_socket: Some(t("dictation.sock")),
        settings_path: t("config/settings.env"),
        env_path: t("config/env"),
        vault_env_path: t("no-heka"),
        infra_dir: t("infra"),
        wake_mode: "file".into(),
        chime: false,
        mcp_listen: String::new(),
        ..GhostdSettings::default()
    };
    let cache = t("cache").to_string_lossy().into_owned();
    let voice = VoiceSettings::from_vars(|name| match name {
        "GHOST_CACHE_DIR" => Some(cache.clone()),
        "GHOST_THINKING_SOUND" => Some("false".into()),
        "GHOST_LATENCY" => Some("1".into()),
        "GHOST_SILERO_MODEL" => Some(t("nonexistent/silero.onnx").to_string_lossy().into_owned()),
        "GHOST_SMART_TURN_MODEL" => Some(t("nonexistent/turn.onnx").to_string_lossy().into_owned()),
        _ => None,
    })
    .unwrap();
    std::fs::create_dir_all(t("rt")).unwrap();
    let shown = Arc::new(Shown::default());
    let mode = Arc::new(AtomicU8::new(0));
    let gate = Arc::new(AtomicBool::new(false));
    let mut ports = Ports::headless();
    ports.keyring = Arc::new(MemoryKeyring::new());
    ports.load_models = {
        let (mode, gate) = (mode.clone(), gate.clone());
        Arc::new(move |s: &VoiceSettings| {
            let stt: SharedRecognizer = Arc::new(Mutex::new(ReadsTheMark {
                mode: mode.clone(),
                gate: gate.clone(),
            }));
            let tts: SharedSynth = Arc::new(Mutex::new(NoSynth));
            Ok(Models {
                stt,
                tts,
                turn: Arc::new(Mutex::new(Complete)),
                silero: s.silero_model.clone(),
                voices: vec!["af_heart".into()],
                acks: ghost_voice::acks::Acks::new(None),
                problem: None,
                loads: Vec::new(),
            })
        })
    };
    ports.model = Arc::new(|_: &VoiceSettings, _: &HashMap<String, String>| {
        Ok(ScriptedModel::new(vec![], Duration::from_millis(5)) as Arc<dyn ModelPort>)
    });
    ports.desk_media = Arc::new(|_req| {
        Box::pin(async move {
            let (media, _mouth, _ear) = scripted_media();
            Ok(media)
        })
    });
    ports.passive_media = Some(Arc::new(|| Ok(Box::new(Silent) as Box<dyn MediaIn>)));
    ports.dictation_media = Some(Arc::new(|| Ok(Box::new(Marked) as Box<dyn MediaIn>)));
    ports.dictation_notes = shown.clone();
    let daemon = Arc::new(
        Daemon::new(cfg.clone(), voice, ports)
            .with_runtime_dir(t("rt"))
            .with_models_retry(Duration::from_millis(200))
            .with_log_mirror(mirror.clone())
            .with_debug_capture(capture),
    );
    let client =
        GhostClient::with_timeout(cfg.api_socket.clone().unwrap(), Duration::from_secs(10));
    let run = {
        let d = daemon.clone();
        tokio::spawn(async move { d.run().await })
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(v) = client.status().await
            && v["phase"] == "passive"
            && v["models_ready"] == true
        {
            break;
        }
        assert!(Instant::now() < deadline, "the daemon never got ready");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Every event from here on, as the desktop and the phone's stream read the bus.
    let mut bus = daemon.state.bus.tap();
    let events = Arc::new(Mutex::new(Vec::<String>::new()));
    let collecting = {
        let events = events.clone();
        tokio::spawn(async move {
            while let Ok(e) = bus.recv().await {
                events.lock().unwrap().push(e);
            }
        })
    };
    // The tray's composer, connected, and the desktop's preview beside it (`/events`): every
    // dictation event either is sent, kept to be searched. Only the composer may have words.
    let mut composer = daemon.state.dictation_composer();
    let mut preview = daemon.state.dictation_live();
    let mut kept: Vec<Value> = Vec::new();
    let mut previewed: Vec<Value> = Vec::new();
    // Debug mode on: what Ghost hears is logged now, and kept in its file.
    let on = client.debug_audio(Some(true)).await.unwrap();
    assert_eq!(on["on"], true);
    let mut answers = Vec::new();

    // 1. A read cancelled while it runs: nothing reaches the composer.
    mode.store(1, Ordering::SeqCst);
    start(&client, &mut answers).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let stopping = {
        let socket = cfg.api_socket.clone().unwrap();
        tokio::spawn(async move {
            GhostClient::with_timeout(socket, Duration::from_secs(10))
                .dictation(Some("stop"))
                .await
                .unwrap()
        })
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while client.dictation(None).await.unwrap()["state"] != "reading" {
        assert!(Instant::now() < deadline, "never reading");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let cancelled = client.dictation(Some("cancel")).await.unwrap();
    assert_eq!(cancelled["result"]["outcome"], "cancelled", "{cancelled}");
    gate.store(true, Ordering::SeqCst); // the read finishes late
    let late = stopping.await.unwrap();
    assert_eq!(late["result"]["outcome"], "cancelled", "{late}");
    answers.extend([cancelled, late]);
    let got = drain(&mut composer);
    assert!(drafts(&got).is_empty(), "a cancelled read kept a draft");
    assert_eq!(
        got.last().unwrap()["dictation"]["scene"],
        "stopped",
        "{got:?}"
    );
    kept.extend(got);

    // 2. Listening turned off while recording: dropped, nothing read.
    mode.store(0, Ordering::SeqCst);
    start(&client, &mut answers).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    client.set_listening(false, None).await.unwrap();
    let v = client.dictation(None).await.unwrap();
    assert_eq!(v["result"]["reason"], "listening_turned_off", "{v}");
    answers.push(v);
    client.set_listening(true, None).await.unwrap();
    let got = drain(&mut composer);
    assert!(drafts(&got).is_empty(), "listening off kept a draft");
    kept.extend(got);

    // 3. No desktop to hold the draft: refused before the microphone opens, nothing kept.
    drop(composer);
    assert!(!daemon.state.has_dictation_composer());
    let v = refused(&client, "start", &mut answers).await;
    assert_eq!(v["state"], "idle", "{v}");
    assert_eq!(v["result"]["outcome"], "refused", "{v}");
    assert_eq!(v["result"]["reason"], "no_desktop", "{v}");
    let v = refused(&client, "toggle", &mut answers).await;
    assert_eq!(v["result"]["reason"], "no_desktop", "{v}");
    assert!(
        shown
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|s| s == "Open Ghost to take a note. No draft was kept."),
        "the refusal is said"
    );

    // 3b. The desktop went away while recording: what was read is dropped, kept nowhere.
    let mut composer = daemon.state.dictation_composer();
    start(&client, &mut answers).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    kept.extend(drain(&mut composer));
    drop(composer);
    let v = client.dictation(Some("stop")).await.unwrap();
    assert_eq!(v["result"]["outcome"], "refused", "{v}");
    assert_eq!(v["result"]["reason"], "no_desktop", "{v}");
    assert_eq!(
        v["result"]["chars"],
        CLEANED.len(),
        "it was read, then dropped"
    );
    answers.push(v);
    let mut composer = daemon.state.dictation_composer();

    // 4. The one that lands: a private draft in the composer, never typed or tidied.
    mode.store(0, Ordering::SeqCst);
    start(&client, &mut answers).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    answers.push(client.dictation(None).await.unwrap());
    let stopped = client.dictation(Some("stop")).await.unwrap();
    assert_eq!(stopped["result"]["outcome"], "draft", "{stopped}");
    assert_eq!(stopped["result"]["reason"], Value::Null, "{stopped}");
    assert_eq!(stopped["result"]["clipboard"], false, "{stopped}");
    assert_eq!(stopped["result"]["chars"], CLEANED.len());
    answers.push(stopped);
    answers.push(client.dictation(None).await.unwrap());
    answers.push(client.status().await.unwrap());
    let got = drain(&mut composer);
    assert_eq!(drafts(&got), [CLEANED], "{got:?}");
    let scenes: Vec<&Value> = got.iter().map(|e| &e["dictation"]["scene"]).collect();
    assert_eq!(
        scenes.first().copied(),
        Some(&json!("starting")),
        "{scenes:?}"
    );
    assert!(scenes.contains(&&json!("listening")), "{scenes:?}");
    assert!(
        scenes.ends_with(&[&json!("writing"), &json!("draft")]),
        "{scenes:?}"
    );
    for e in &got {
        assert_eq!(e["dictation"]["key"], false, "{e}");
        assert_eq!(e["dictation"]["into"], "ghost", "{e}");
    }
    assert!(
        shown
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|s| s == "Open Ghost to edit or copy your draft."),
        "the notification says where the draft is"
    );
    // Everything but the drafts' own text is searched like any other event.
    kept.extend(got);
    previewed.extend(drain(&mut preview));
    assert!(
        previewed
            .iter()
            .any(|e| e["dictation"]["scene"] == "draft" && e["dictation"]["text"].is_null()),
        "the preview ends with the draft's scene, without its words"
    );

    // A diagnostic report with every box ticked, saved into the temp folder.
    std::fs::create_dir_all(t("reports")).unwrap();
    let report = client
        .diagnose(&json!({
            "transcripts": true,
            "debug_log": true,
            "wake_recordings": true,
            "folder": t("reports").to_string_lossy(),
        }))
        .await
        .unwrap();
    answers.push(report);
    // Debug mode's file is still there while it is on: searched now, then turned off.
    let mut found = Vec::new();
    let mut seen = 0;
    files_with_mark(tmp.path(), &mut found, &mut seen);
    assert!(seen > 3, "the walk read the daemon's files ({seen})");
    assert!(
        t("reports").read_dir().unwrap().count() >= 1,
        "a report was saved"
    );
    client.debug_audio(Some(false)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    daemon.stop.cancel();
    let ran = tokio::time::timeout(Duration::from_secs(20), run).await;
    assert!(
        matches!(ran, Ok(Ok(Ok(())))),
        "the daemon did not wind down cleanly in time: {ran:?}"
    );
    collecting.abort();
    files_with_mark(tmp.path(), &mut found, &mut seen);
    kept.extend(drain(&mut composer));
    previewed.extend(drain(&mut preview));
    // The composer holds the words only as the one draft that landed, and only there.
    let mut drafted = 0;
    for e in &kept {
        let mut e = e.clone();
        if e["dictation"]["scene"] == "draft" && e["dictation"]["text"] == CLEANED {
            drafted += 1;
            e["dictation"]["text"] = Value::Null;
        }
        if let Some(m) = has_mark(e.to_string().as_bytes()) {
            found.push(format!("a composer event holds {m}: {e}"));
        }
    }
    assert_eq!(drafted, 1, "one draft, once");
    for e in &previewed {
        if let Some(m) = has_mark(e.to_string().as_bytes()) {
            found.push(format!("a preview event holds {m}: {e}"));
        }
    }

    for a in &answers {
        if let Some(m) = has_mark(a.to_string().as_bytes()) {
            found.push(format!("an API answer holds {m}: {a}"));
        }
    }
    for e in events.lock().unwrap().iter() {
        if let Some(m) = has_mark(e.as_bytes()) {
            found.push(format!("an event holds {m}: {e}"));
        }
    }
    let logged = lines.0.lock().unwrap().clone();
    let logged_text = String::from_utf8_lossy(&logged);
    assert!(
        logged_text.contains("dictation: Draft") && logged_text.contains("dictation: cancelled"),
        "the log capture saw the dictations' numbers"
    );
    if let Some(m) = has_mark(&logged) {
        found.push(format!("a log line holds {m}"));
    }
    for line in mirror.tail() {
        if let Some(m) = has_mark(line.as_bytes()) {
            found.push(format!("the log mirror holds {m}"));
        }
    }
    for s in shown.0.lock().unwrap().iter() {
        if let Some(m) = has_mark(s.as_bytes()) {
            found.push(format!("a notification holds {m}"));
        }
    }
    assert!(
        found.is_empty(),
        "dictated words or audio escaped: {found:#?}"
    );
}
