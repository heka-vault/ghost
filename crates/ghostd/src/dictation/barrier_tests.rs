//! Dictation daemon-level barriers: live-capture registry accounting, listening-off
//! cancellation, and composer-only draft delivery.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ghost_api::Phase;
use ghost_api::dictation::{DictationOutcome, DictationReason, DictationScene, DictationState};
use ghost_audio::live::Holder;
use serde_json::Value;
use tokio::sync::broadcast;

use super::stt::{Audio, MediaIn, Recognizer};
use super::*;
use crate::daemon::{Daemon, DaemonPorts, DictationModels};

struct Echo;

impl Recognizer for Echo {
    fn transcribe(&mut self, _audio: &[f32]) -> ghost_infer::Result<String> {
        Ok("hello dictation barrier".into())
    }
}

struct ToneMedia;

#[async_trait::async_trait]
impl MediaIn for ToneMedia {
    async fn next_frame(&mut self) -> Option<Audio> {
        tokio::time::sleep(Duration::from_millis(20)).await;
        Some(Audio::new(vec![12_000; 320], RATE))
    }
}

fn daemon_with_models(tmp: &std::path::Path) -> Arc<Daemon> {
    let ports = DaemonPorts {
        sound_facts: Arc::new(|| None),
        play: Arc::new(|_, _, _| Box::pin(async { Ok(()) })),
        dictation_media: Some(Arc::new(|| Ok(Box::new(ToneMedia) as Box<dyn MediaIn>))),
        ..Default::default()
    };
    let cfg = crate::config::Config::for_dir(tmp);
    let state = Arc::new(ghost_api::state::DaemonState::new("test"));
    let d = Daemon::with_parts(cfg, state, Default::default(), Default::default(), ports);
    d.set_models(Some(DictationModels {
        stt: Arc::new(Mutex::new(Echo)),
        silero: tmp.join("no-silero.onnx"),
    }));
    d.state.set_phase(Phase::Passive);
    d
}

fn drain(rx: &mut broadcast::Receiver<String>) -> Vec<Value> {
    let mut out = Vec::new();
    while let Ok(e) = rx.try_recv() {
        out.push(serde_json::from_str(&e).unwrap());
    }
    out
}

#[tokio::test]
async fn listening_off_cancels_command_dictation_and_keeps_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let d = daemon_with_models(tmp.path());
    let mut composer = d.state.dictation_composer();

    let v = d.dictation().start().await;
    assert_eq!(v.state, DictationState::Recording, "{v:?}");
    assert_eq!(d.captures.alive_for(Holder::Dictation), 1);

    d.set_listening(false, None).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while d.dictation().state() != DictationState::Idle {
        assert!(Instant::now() < deadline, "did not cancel");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let r = d.dictation().view().result.unwrap();
    assert_eq!(r.outcome, DictationOutcome::Cancelled);
    assert_eq!(r.reason, Some(DictationReason::ListeningTurnedOff));
    assert!(
        d.captures
            .until(Duration::from_secs(3), |c| c.total() == 0)
            .await,
        "capture did not release"
    );

    let events = drain(&mut composer);
    assert!(
        !events
            .iter()
            .any(|e| e["dictation"]["scene"] == "draft" && e["dictation"]["text"].is_string()),
        "cancelled dictation must not deliver a draft: {events:?}"
    );
}

#[tokio::test]
async fn dictation_waits_for_existing_capture_to_release_then_records() {
    let tmp = tempfile::tempdir().unwrap();
    let d = daemon_with_models(tmp.path());
    let mut composer = d.state.dictation_composer();
    let mut preview = d.state.dictation_live();

    let token = d.captures.take(Holder::Dictation);
    let release = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        drop(token);
    });

    let v = d.dictation().start().await;
    release.await.unwrap();
    assert_eq!(v.state, DictationState::Recording, "{v:?}");
    assert_eq!(d.captures.alive_for(Holder::Dictation), 1);

    tokio::time::sleep(Duration::from_millis(120)).await;
    let done = d.dictation().stop().await;
    assert_eq!(done.state, DictationState::Idle);
    assert_eq!(d.captures.alive(), 0);

    let c_events = drain(&mut composer);
    let p_events = drain(&mut preview);
    let composer_drafts: Vec<&str> = c_events
        .iter()
        .filter(|e| e["dictation"]["scene"] == "draft")
        .filter_map(|e| e["dictation"]["text"].as_str())
        .collect();
    assert_eq!(composer_drafts, vec!["hello dictation barrier"]);

    // Preview subscribers must never receive finished draft text.
    let preview_draft_texts: Vec<&str> = p_events
        .iter()
        .filter(|e| e["dictation"]["scene"] == "draft")
        .filter_map(|e| e["dictation"]["text"].as_str())
        .collect();
    assert!(
        preview_draft_texts.is_empty(),
        "preview channel leaked draft text: {p_events:?}"
    );
    let _ = DictationScene::Draft;
}
