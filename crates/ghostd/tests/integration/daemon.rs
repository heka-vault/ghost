//! Integration tests for the dictation daemon lifecycle and control socket.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ghost_api::GhostClient;
use ghost_core::MemoryKeyring;
use ghostd::config::Config;
use ghostd::daemon::{Daemon, DaemonPorts, DictationModels};
use ghostd::dictation::stt::{Audio, MediaIn, Recognizer, SharedRecognizer};

struct FixedRecognizer(&'static str);

impl Recognizer for FixedRecognizer {
    fn transcribe(&mut self, _audio: &[f32]) -> ghost_infer::Result<String> {
        Ok(self.0.into())
    }
}

struct SteadyTone;

#[async_trait::async_trait]
impl MediaIn for SteadyTone {
    async fn next_frame(&mut self) -> Option<Audio> {
        tokio::time::sleep(Duration::from_millis(20)).await;
        Some(Audio::new(vec![10_000; 320], 16_000))
    }
}

#[tokio::test]
async fn daemon_starts_serves_status_and_dictates_cleanly() {
    let tmp = tempfile::tempdir().unwrap();
    let mut cfg = Config::for_dir(tmp.path());
    cfg.api_socket = tmp.path().join("rt/api.sock");
    std::fs::create_dir_all(tmp.path().join("rt")).unwrap();

    let silero = tmp.path().join("no-silero.onnx");
    let ports = DaemonPorts {
        sound_facts: Arc::new(|| None),
        play: Arc::new(|_, _, _| Box::pin(async { Ok(()) })),
        dictation_media: Some(Arc::new(|| Ok(Box::new(SteadyTone) as Box<dyn MediaIn>))),
        dictation_shell: Some(Arc::new(ghostd::dictation::shell::NoShellInput)),
        load_models: Arc::new(move |_| {
            let stt: SharedRecognizer = Arc::new(Mutex::new(FixedRecognizer("hello world")));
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
    daemon.attach_passwords(Arc::new(ghost_core::Passwords::new(
        cfg.vault_path(),
        Arc::new(MemoryKeyring::new()),
    )));

    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let run = {
        let d = daemon.clone();
        tokio::spawn(async move {
            d.run(async {
                let _ = stop_rx.await;
            })
            .await
        })
    };

    let client = GhostClient::new(&cfg.api_socket);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(st) = client.status().await
            && st["phase"] == "passive"
            && st["models_ready"] == true
        {
            break;
        }
        assert!(Instant::now() < deadline, "daemon never became ready");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let _composer = daemon.state.dictation_composer();
    let started = client.dictation(Some("start")).await.unwrap();
    assert_eq!(started["state"], "recording", "{started}");
    tokio::time::sleep(Duration::from_millis(120)).await;
    let stopped = client.dictation(Some("stop")).await.unwrap();
    assert_eq!(stopped["state"], "idle", "{stopped}");
    assert_eq!(stopped["result"]["outcome"], "draft", "{stopped}");

    let _ = stop_tx.send(());
    run.await.unwrap().unwrap();
    assert!(!cfg.api_socket.exists());
}
