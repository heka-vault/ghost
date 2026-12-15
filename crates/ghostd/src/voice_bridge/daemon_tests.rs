//! The passive loop with and without the bridge: a spoken wake opens Ghost's own session as
//! before when the switch is off, and goes to the bridge (no session) when it is on; the manual
//! trigger never reaches the bridge. Headless daemon, scripted wake, nothing real is opened.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::commands::{AskAnswer, AskError, Kind, Outcome};
use crate::daemon::{Daemon, SessionRunner, SessionStart};
use crate::wake::{PassiveWake, WakeDetector};

/// Records the first utterance of every session the loop would have opened.
struct Sessions(Mutex<Vec<Option<String>>>);

#[async_trait]
impl SessionRunner for Sessions {
    async fn run(&self, _d: Arc<Daemon>, start: SessionStart) {
        self.0.lock().unwrap().push(start.first_utterance);
    }
}

/// One wake, then Ghost stops.
struct Once {
    wake: Mutex<Option<PassiveWake>>,
    stop: CancellationToken,
}

#[async_trait]
impl WakeDetector for Once {
    async fn wait(&self) -> Option<String> {
        unreachable!("the loop waits with wait_passive")
    }

    async fn wait_passive(&self) -> PassiveWake {
        if let Some(w) = self.wake.lock().unwrap().take() {
            return w;
        }
        self.stop.cancel();
        std::future::pending().await
    }

    async fn stop(&self) {}
    fn close(&self) {}
}

#[derive(Default)]
struct Heard(Mutex<Vec<String>>);

#[async_trait]
impl Commands for Heard {
    async fn hear(&self, words: &str, _: &CancellationToken) -> Outcome {
        self.0.lock().unwrap().push(words.to_string());
        Outcome {
            kind: Kind::Info,
            say: vec![],
        }
    }
    fn ask(
        &self,
        _: &str,
        _: &[String],
    ) -> Result<(Outcome, oneshot::Receiver<AskAnswer>), AskError> {
        Err(AskError::Busy)
    }
    fn withdraw_closed(&self) -> Option<Outcome> {
        None
    }
}

struct Quiet;

#[async_trait]
impl Mouth for Quiet {
    async fn speak(&self, _: &Block, _: &CancellationToken) -> Result<Spoke, MouthError> {
        Ok(Spoke::Whole)
    }
}

struct FreeDesk;

impl Desk for FreeDesk {
    fn floor(&self) -> Floor {
        Floor::Free
    }
    fn stop_listening(&self) -> bool {
        false
    }
}

fn daemon(tmp: &std::path::Path) -> (Arc<Daemon>, Arc<Sessions>) {
    let sessions = Arc::new(Sessions(Mutex::new(Vec::new())));
    let mut d = Arc::try_unwrap(crate::daemon::tests::daemon(tmp))
        .ok()
        .expect("one reference");
    d.ports.sessions = sessions.clone();
    (Arc::new(d), sessions)
}

async fn run_once(d: &Arc<Daemon>, wake: PassiveWake) {
    let once = Arc::new(Once {
        wake: Mutex::new(Some(wake)),
        stop: d.stop.clone(),
    });
    tokio::time::timeout(Duration::from_secs(5), d.passive(once))
        .await
        .expect("the loop ends once Ghost stops");
}

fn with_bridge(d: &Arc<Daemon>) -> Arc<Heard> {
    let heard = Arc::new(Heard::default());
    let bridge = Bridge::new(
        heard.clone(),
        Arc::new(Quiet),
        Arc::new(FreeDesk),
        BridgeConfig::default(),
        CancellationToken::new(),
    );
    d.late.voice_bridge.set(bridge).ok();
    heard
}

#[tokio::test]
async fn with_the_switch_off_a_spoken_wake_opens_ghosts_session_as_before() {
    let tmp = tempfile::tempdir().unwrap();
    let (d, sessions) = daemon(tmp.path());
    assert!(!enabled(&d.env()), "off unless set");
    assert!(live::start(&d).is_none(), "nothing is built or bound");
    assert!(!crate::mcp::voice_channel::socket_path_in(&d.rt).exists());
    run_once(&d, PassiveWake::Spoken(Some("run the tests".into()))).await;
    assert_eq!(*sessions.0.lock().unwrap(), [Some("run the tests".into())]);
}

#[tokio::test(start_paused = true)]
async fn the_bridge_receives_only_spoken_wakes_and_manual_triggers_still_open_sessions() {
    let words = "run the tests";
    for (wake, spoken) in [
        (PassiveWake::Spoken(Some(words.into())), true),
        (PassiveWake::Session(Some(words.into())), false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (d, sessions) = daemon(tmp.path());
        let heard = with_bridge(&d);
        run_once(&d, wake).await;
        // Let the command task run before checking both destinations.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let commands = heard.0.lock().unwrap();
        let sessions = sessions.0.lock().unwrap();
        if spoken {
            assert_eq!(*commands, [words]);
            assert!(sessions.is_empty());
        } else {
            assert!(commands.is_empty());
            assert_eq!(*sessions, [Some(words.into())]);
        }
    }
}
