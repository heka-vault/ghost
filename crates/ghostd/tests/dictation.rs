//! ADR 0077 end to end: `ghostd run` over a temp folder, dictations through the control
//! socket with a fake microphone that plays a marked pattern and a recognizer that reads a
//! marked sentence, then a search for both everywhere Ghost could have put them: every file
//! under the temp folder, every logged line, every event on the bus, every answer the
//! control API gave, every notification, and the preview channel (`/events`). The ONLY place
//! the dictated words may appear is the composer channel (`X-Ghost-Composer: 1`) as the
//! private draft.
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
use ghostd::config::Config;
use ghostd::daemon::{Daemon, DaemonPorts, DictationModels};
use ghostd::dictation::stt::{Audio, MediaIn, Recognizer, SharedRecognizer};
use ghostd::dictation::{Note, Notifier};
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

const SAID: &str = "Um, the quokka marigold password is seventeen.";
const CLEANED: &str = "The quokka marigold password is seventeen.";
const MARKS: [&str; 2] = ["quokka", "marigold"];
const PCM: [i16; 6] = [12_345, -23_456, 3_456, -4_567, 15_678, -26_789];

struct ReadsTheMark {
    mode: Arc<AtomicU8>,
    gate: Arc<AtomicBool>,
}

impl Recognizer for ReadsTheMark {
    fn transcribe(&mut self, audio: &[f32]) -> ghost_infer::Result<String> {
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
        let body = match note {
            Note::Recording => "Dictating".to_string(),
            Note::Ended(r) => r.sentence(),
            Note::Said(_, s) => s.to_owned(),
        };
        self.0.lock().unwrap().push(body);
    }
}

#[derive(Clone, Default)]
struct LogLines(Arc<Mutex<Vec<u8>>>);

impl Write for LogLines {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn has_words(text: &str) -> bool {
    let lower = text.to_lowercase();
    MARKS.iter().any(|m| lower.contains(m))
}

fn has_audio(bytes: &[u8]) -> bool {
    let pcm_le: Vec<u8> = PCM.iter().flat_map(|s| s.to_le_bytes()).collect();
    let pcm_be: Vec<u8> = PCM.iter().flat_map(|s| s.to_be_bytes()).collect();
    bytes
        .windows(pcm_le.len())
        .any(|w| w == pcm_le || w == pcm_be)
}

fn scan_dir(dir: &Path) -> Vec<String> {
    let mut hits = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = entry.path();
        if p.is_dir() {
            hits.extend(scan_dir(&p));
        } else if p.is_file()
            && let Ok(bytes) = std::fs::read(&p)
        {
            if has_audio(&bytes) {
                hits.push(format!("audio bytes in {}", p.display()));
            }
            if has_words(&String::from_utf8_lossy(&bytes)) {
                hits.push(format!("words in {}", p.display()));
            }
        }
    }
    hits
}

async fn start(client: &GhostClient, answers: &mut Vec<Value>) {
    let v = client.dictation(Some("start")).await.unwrap();
    assert_eq!(v["state"], "recording", "{v}");
    answers.push(v);
}

async fn refused(client: &GhostClient, verb: &str, answers: &mut Vec<Value>) -> Value {
    let v = client.dictation(Some(verb)).await.unwrap();
    answers.push(v.clone());
    v
}

#[tokio::test]
async fn dictated_words_reach_only_the_composer() {
    let logs = LogLines::default();
    {
        let lines = logs.clone();
        let _ = tracing_subscriber::registry()
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .with_writer(move || lines.clone()),
            )
            .try_init();
    }

    let tmp = tempfile::tempdir().unwrap();
    let t = |p: &str| tmp.path().join(p);
    let mut cfg = Config::for_dir(tmp.path());
    cfg.api_socket = t("dictation.sock");
    cfg.chime = false;
    cfg.pause_players = false;
    std::fs::create_dir_all(t("rt")).unwrap();

    let shown = Arc::new(Shown::default());
    let mode = Arc::new(AtomicU8::new(0));
    let gate = Arc::new(AtomicBool::new(false));
    let (m, g, silero) = (mode.clone(), gate.clone(), t("no-silero.onnx"));
    let ports = DaemonPorts {
        sound_facts: Arc::new(|| None),
        play: Arc::new(|_, _, _| Box::pin(async { Ok(()) })),
        dictation_media: Some(Arc::new(|| Ok(Box::new(Marked) as Box<dyn MediaIn>))),
        dictation_notes: Some(shown.clone()),
        dictation_shell: Some(Arc::new(ghostd::dictation::shell::NoShellInput)),
        load_models: Arc::new(move |_| {
            let stt: SharedRecognizer = Arc::new(Mutex::new(ReadsTheMark {
                mode: m.clone(),
                gate: g.clone(),
            }));
            Ok(DictationModels {
                stt,
                silero: silero.clone(),
            })
        }),
        ..Default::default()
    };

    let state = Arc::new(ghost_api::state::DaemonState::new("test"));
    let daemon = Daemon::with_parts(
        cfg.clone(),
        state,
        HashMap::new(),
        Default::default(),
        ports,
    );
    let vault = Arc::new(ghost_core::Passwords::new(
        cfg.vault_path(),
        Arc::new(MemoryKeyring::new()),
    ));
    daemon.attach_passwords(vault);

    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let client = GhostClient::with_timeout(cfg.api_socket.clone(), Duration::from_secs(10));
    let run = {
        let d = daemon.clone();
        tokio::spawn(async move {
            d.run(async {
                let _ = stop_rx.await;
            })
            .await
        })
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
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    // Disable disk history so this zero-leak test proves no words hit disk when retention=off.
    daemon
        .dictation_key()
        .set(ghost_api::dictation::DictationKeyBody {
            history_retention: Some(ghost_api::dictation::HistoryRetention::Off),
            ..Default::default()
        })
        .await;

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

    let mut composer = daemon.state.dictation_composer();
    let mut preview = daemon.state.dictation_live();
    let mut previewed: Vec<Value> = Vec::new();
    let mut answers = Vec::new();

    // 1. A read cancelled while running: nothing reaches the composer.
    mode.store(1, Ordering::SeqCst);
    start(&client, &mut answers).await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    let stopping = {
        let socket = cfg.api_socket.clone();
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
    gate.store(true, Ordering::SeqCst);
    let late = stopping.await.unwrap();
    assert_eq!(late["result"]["outcome"], "cancelled", "{late}");
    answers.extend([cancelled, late]);
    let got = drain(&mut composer);
    assert!(drafts(&got).is_empty(), "a cancelled read kept a draft");

    // 2. Listening turned off while recording: dropped, nothing read.
    mode.store(0, Ordering::SeqCst);
    start(&client, &mut answers).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    client.set_listening(false, None).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while client.dictation(None).await.unwrap()["state"] != "idle" {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let v = client.dictation(None).await.unwrap();
    assert_eq!(v["result"]["reason"], "listening_turned_off", "{v}");
    answers.push(v);
    client.set_listening(true, None).await.unwrap();
    assert!(drafts(&drain(&mut composer)).is_empty());

    // 3. No desktop to hold the draft: refused before microphone opens.
    drop(composer);
    assert!(!daemon.state.has_dictation_composer());
    let v = refused(&client, "start", &mut answers).await;
    assert_eq!(v["state"], "idle", "{v}");
    assert_eq!(v["result"]["outcome"], "refused", "{v}");
    assert_eq!(v["result"]["reason"], "no_desktop", "{v}");
    assert!(
        shown
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|s| s == "Open Ghost to take a note. No draft was kept."),
        "refusal notification missing"
    );

    // 4. The dictation that lands: private draft in composer only.
    let mut composer = daemon.state.dictation_composer();
    mode.store(0, Ordering::SeqCst);
    start(&client, &mut answers).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let stopped = client.dictation(Some("stop")).await.unwrap();
    assert_eq!(stopped["result"]["outcome"], "draft", "{stopped}");
    assert_eq!(
        stopped["result"]["chars"],
        json!(CLEANED.len()),
        "{stopped}"
    );
    answers.push(stopped);

    let got = drain(&mut composer);
    assert_eq!(drafts(&got), vec![CLEANED.to_string()]);
    previewed.extend(drain(&mut preview));

    let _ = stop_tx.send(());
    run.await.unwrap().unwrap();
    collecting.abort();

    // Verify ZERO leaks in disk files, logs, bus, API responses, notifications, or preview drafts.
    let disk_hits = scan_dir(tmp.path());
    assert!(disk_hits.is_empty(), "leaked on disk: {disk_hits:?}");

    let log_text = String::from_utf8_lossy(&logs.0.lock().unwrap()).into_owned();
    assert!(!has_words(&log_text), "leaked in logs: {log_text}");

    for e in events.lock().unwrap().iter() {
        assert!(!has_words(e), "leaked on event bus: {e}");
    }
    for a in &answers {
        assert!(!has_words(&a.to_string()), "leaked in API response: {a}");
    }
    for n in shown.0.lock().unwrap().iter() {
        assert!(!has_words(n), "leaked in notification: {n}");
    }
    for p in &previewed {
        if p["dictation"]["scene"] == "draft" {
            assert!(
                p["dictation"]["text"].is_null(),
                "leaked final draft to preview subscriber: {p}"
            );
        }
    }
}
