//! The daemon's side of the bridge: the switch, the real [`Mouth`] and [`Desk`], and the start.
//!
//! # The contract with the desktop
//!
//! While the bridge speaks a block outside any session, [`DaemonMouth`] publishes what a real
//! spoken reply publishes, so the floating reply bubble draws it: the status with phase
//! `speaking` and a session id of its own (`voice-<12 hex>`, origin `desk`), one assistant turn
//! with the block's words (`TurnVia::Voice`), `saying` as each line plays and `voice` levels,
//! both only once the sound output has taken the line's first samples.
//! When it ends the phase goes back to `passive`, which clears the turn. All of it is the
//! event bus and the in-memory status only: nothing is written to the transcript, the store,
//! the audit or a log. The phone forwards events only during its own call, when the bridge
//! doesn't speak.
//!
//! Spoken dictation interrupts playback in the passive loop. The dictation key asks
//! the bridge to yield while it takes the microphone, after the key press is recorded.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use async_trait::async_trait;
use ghost_api::DaemonState;
use ghost_api::models::{Phase, SessionOrigin, TurnRole, TurnVia};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use super::{Block, Bridge, BridgeConfig, BridgeVoice, Desk, Floor, Mouth, MouthError, Spoke};
use crate::commands::{Router, RouterConfig};
use crate::daemon::{Daemon, lock};
use crate::mcp::voice_channel::{self, VoiceSocket};
use crate::t3::{CliConfig, LinkStore, T3Transport};

/// The developer switch (`ghost_api::developer::SWITCHES`): `t3` sends spoken commands to the
/// linked T3 Code thread and serves the voice channel; anything else, or unset, is Ghost's own
/// session as before.
pub const COMMANDS_SWITCH: &str = "GHOST_COMMANDS";
/// Workspace folders to find T3 Code threads in, `:`-separated (the installed `t3` has no
/// `project list`). Read with the switch; optional.
pub const ROOTS_VAR: &str = "GHOST_T3_ROOTS";

/// The switch is set to `t3`, exactly (case and spaces aside). Nothing else turns it on.
pub fn enabled(env: &std::collections::HashMap<String, String>) -> bool {
    env.get(COMMANDS_SWITCH)
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("t3"))
}

fn roots(env: &std::collections::HashMap<String, String>) -> Vec<PathBuf> {
    env.get(ROOTS_VAR)
        .map(|v| {
            v.split(':')
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .collect()
        })
        .unwrap_or_default()
}

/// Build the router, the bridge and the voice socket when the switch is on; `None` (and
/// nothing bound) otherwise. The socket's failure to bind is a warning: spoken commands still
/// work, the harness channel doesn't.
pub fn start(d: &Arc<Daemon>) -> Option<Arc<Bridge>> {
    let env = d.env();
    if !enabled(&env) {
        return None;
    }
    let cfg = d.cfg();
    let transport = T3Transport::new(CliConfig::default(), LinkStore::in_dir(&cfg.data_dir));
    let bridge_cell: Arc<OnceLock<Weak<Bridge>>> = Arc::default();
    let notices = {
        let cell = bridge_cell.clone();
        Arc::new(move |line| {
            if let Some(b) = cell.get().and_then(Weak::upgrade) {
                b.notice(line);
            }
        }) as crate::commands::Notices
    };
    let router = Router::new(
        transport,
        RouterConfig {
            roots: roots(&env),
            ..RouterConfig::default()
        },
    )
    .with_notices(notices);
    let bridge = Bridge::new(
        Arc::new(router),
        Arc::new(DaemonMouth {
            d: Arc::downgrade(d),
        }),
        Arc::new(DaemonDesk {
            d: Arc::downgrade(d),
        }),
        BridgeConfig::default(),
        d.stop.child_token(),
    );
    let _ = bridge_cell.set(Arc::downgrade(&bridge));
    let path = voice_channel::socket_path_in(&d.rt);
    match VoiceSocket::bind(&path, Arc::new(BridgeVoice(bridge.clone()))) {
        Ok(socket) => {
            info!("voice bridge: on; the voice channel is served");
            tokio::spawn(socket.serve(d.stop.clone()));
        }
        Err(e) => warn!("voice bridge: on, but the voice channel is not served: {e}"),
    }
    Some(bridge)
}

/// The desk as the daemon has it.
pub struct DaemonDesk {
    pub d: Weak<Daemon>,
}

impl Desk for DaemonDesk {
    fn floor(&self) -> Floor {
        let Some(d) = self.d.upgrade() else {
            return Floor::Gone;
        };
        if d.stop.is_cancelled() {
            return Floor::Gone;
        }
        let dictating = d
            .late
            .dictation
            .get()
            .is_some_and(|x| x.state() != ghost_api::dictation::DictationState::Idle);
        if dictating {
            return Floor::Dictating;
        }
        let phase = d.state.phase();
        if d.session().is_some()
            || d.on_the_phone()
            || matches!(phase, Phase::Recording | Phase::Starting)
        {
            return Floor::Busy;
        }
        if d.mic.is_off() {
            return Floor::NotListening;
        }
        Floor::Free
    }

    fn stop_listening(&self) -> bool {
        let Some(d) = self.d.upgrade() else {
            return false;
        };
        match d.mic.off(None) {
            Ok(_) => {
                info!("listening: off, as the operator said");
                true
            }
            Err(e) => {
                warn!("listening: could not keep the switch: {e}");
                false
            }
        }
    }
}

/// Kokoro, through the sound output every other sound of Ghost's goes to
/// (`Ports::play_accepted`, the same output as `Ports::play`).
pub struct DaemonMouth {
    pub d: Weak<Daemon>,
}

/// How often a level of Ghost's voice is published while it plays (the session's rate).
const LEVEL_EVERY: Duration = Duration::from_millis(50);

/// Levels of 50 ms of samples each, -50 dBFS to 0 dBFS as 0.0 to 1.0 (`Event::Voice`).
fn levels(samples: &[i16], rate: u32) -> Vec<f32> {
    let n = (rate as usize / 20).max(1);
    samples
        .chunks(n)
        .map(|c| {
            let sum: f64 = c.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
            let rms = (sum / c.len() as f64).sqrt();
            if rms <= 0.0 {
                return 0.0;
            }
            let db = 20.0 * (rms / 32768.0).log10();
            ((db + 50.0) / 50.0).clamp(0.0, 1.0) as f32
        })
        .collect()
}

#[async_trait]
impl Mouth for DaemonMouth {
    async fn speak(&self, block: &Block, cancel: &CancellationToken) -> Result<Spoke, MouthError> {
        self.render(block, cancel, false).await
    }
}

/// Desktop labels stay off the conversation, captions and shared event bus.
pub(crate) struct DesktopMouth(pub DaemonMouth);

#[async_trait]
impl Mouth for DesktopMouth {
    async fn speak(&self, block: &Block, cancel: &CancellationToken) -> Result<Spoke, MouthError> {
        self.0.render(block, cancel, true).await
    }
}

impl DaemonMouth {
    async fn render(
        &self,
        block: &Block,
        cancel: &CancellationToken,
        private: bool,
    ) -> Result<Spoke, MouthError> {
        let Some(d) = self.d.upgrade() else {
            return Err(MouthError::Unavailable);
        };
        if !d.speaks() {
            return Err(MouthError::Unavailable);
        }
        let Some(models) = d.models() else {
            return Err(MouthError::Unavailable);
        };
        let voice = d.voice();
        let (voice_id, speed, device) = (
            voice.tts_voice.clone(),
            voice.tts_speed as f32,
            voice.output_device.clone(),
        );
        let lines: Vec<String> = block
            .lines
            .iter()
            .map(|l| ghost_voice::spoken::spoken(&l.text))
            .filter(|t| !t.trim().is_empty())
            .collect();
        if lines.is_empty() {
            return Ok(Spoke::Whole);
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        let sid = format!("voice-{}", &id[..12]);
        if !private {
            d.state
                .set_phase(Phase::Speaking, Some(&sid), Some(SessionOrigin::Desk));
            d.state
                .add_turn(TurnRole::Assistant, &lines.join(" "), TurnVia::Voice);
        }
        let mut ended = Ended {
            d: &d,
            sid: &sid,
            complete: false,
        };
        let mut from = 0u32;
        for line in &lines {
            if cancel.is_cancelled() {
                return Ok(Spoke::Cut);
            }
            let synth = models.tts.clone();
            let (text, vid) = (line.clone(), voice_id.clone());
            let rendered =
                tokio::task::spawn_blocking(move || lock(&synth).synthesize(&text, &vid, speed))
                    .await;
            let samples = match rendered {
                Ok(Ok(s)) => s,
                Ok(Err(_)) | Err(_) => {
                    warn!("voice bridge: a line could not be rendered");
                    return Err(MouthError::Unavailable);
                }
            };
            if cancel.is_cancelled() {
                return Ok(Spoke::Cut);
            }
            if samples.is_empty() {
                warn!("voice bridge: a line rendered to no sound");
                return Err(MouthError::Unavailable);
            }
            if private {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Ok(Spoke::Cut),
                    result = (d.ports.play)(samples, ghost_voice::pipeline::TTS_SAMPLE_RATE, device.clone()) => {
                        result.map_err(|_| MouthError::Unavailable)?;
                    }
                }
                continue;
            }
            let to = from + ghost_voice::spoken::word_count(line);
            let played = play_line(
                &d.ports.play_accepted,
                &d.state,
                samples,
                ghost_voice::pipeline::TTS_SAMPLE_RATE,
                device.clone(),
                (from, to),
                cancel,
            )
            .await;
            from = to;
            match played {
                Line::Played => {}
                Line::Cut => return Ok(Spoke::Cut),
                Line::Failed => {
                    warn!("voice bridge: the sound output took nothing");
                    return Err(MouthError::Unavailable);
                }
            }
        }
        ended.complete = true;
        drop(ended);
        Ok(Spoke::Whole)
    }
}

/// How one line's playback ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    /// The output took it and played it out.
    Played,
    /// Cancelled, whether or not the output had taken any of it.
    Cut,
    /// The output took none of it (it did not open, the first write failed, nothing to
    /// play), or failed after taking some.
    Failed,
}

/// Play one line. Its words (`saying`) and levels (`voice`) are published only once the
/// output has taken its first samples (`PlayAccepted`), never before the output opened
/// and never by waiting for the drain: a line the output never took is never shown as
/// said. Cancellation wins over an acceptance that arrives with it. The levels stop and a
/// zero level follows on every way out once they started, the future dropped included.
async fn play_line(
    play: &crate::daemon::PlayAccepted,
    state: &Arc<DaemonState>,
    samples: Vec<i16>,
    rate: u32,
    device: Option<String>,
    (from, to): (u32, u32),
    cancel: &CancellationToken,
) -> Line {
    if cancel.is_cancelled() {
        return Line::Cut;
    }
    if samples.is_empty() {
        return Line::Failed;
    }
    let lv = levels(&samples, rate);
    let (tx, mut accepted) = tokio::sync::oneshot::channel();
    let mut playing = play(samples, rate, device, tx);
    // A short output can accept and finish in one poll, before select polls
    // the receiver again. In that case there is no remaining sound to meter.
    let finished = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Line::Cut,
        took = &mut accepted => {
            if took.is_err() {
                return Line::Failed;
            }
            false
        }
        played = &mut playing => {
            if cancel.is_cancelled() {
                return Line::Cut;
            }
            if played.is_err() || accepted.try_recv().is_err() {
                return Line::Failed;
            }
            true
        }
    };
    state.publish_saying(0, from, to);
    if finished {
        return Line::Played;
    }
    let _meter = Meter::start(state.clone(), lv);
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Line::Cut,
        played = playing => if played.is_ok() { Line::Played } else { Line::Failed },
    }
}

/// A line's levels as it plays; dropping it stops them and publishes a zero level.
struct Meter {
    state: Arc<DaemonState>,
    task: tokio::task::JoinHandle<()>,
}

impl Meter {
    fn start(state: Arc<DaemonState>, levels: Vec<f32>) -> Self {
        let task = {
            let state = state.clone();
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(LEVEL_EVERY);
                for l in levels {
                    tick.tick().await;
                    state.publish_voice(l);
                }
            })
        };
        Self { state, task }
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        self.task.abort();
        self.state.publish_voice(0.0);
    }
}

/// Puts the phase back once the block is over, however it ended, only if it is still this
/// block's (a session or the Hearing test that took the desk since keeps its own).
struct Ended<'a> {
    d: &'a Arc<Daemon>,
    sid: &'a str,
    complete: bool,
}

impl Drop for Ended<'_> {
    fn drop(&mut self) {
        *lock(&self.d.spoke_at) = Some(std::time::Instant::now());
        let ours = self.d.state.phase() == Phase::Speaking
            && self.d.state.session_id().as_deref() == Some(self.sid)
            && self.d.session().is_none();
        if ours {
            // Only a natural end lets the bubble show the whole reply. Cancellation,
            // failed synthesis or a lost audio device can leave words unspoken.
            if !self.complete {
                self.d.state.publish_activity(crate::session::activity_view(
                    ghost_voice::activity::Activity::Cut,
                ));
            }
            self.d.state.set_phase(Phase::Passive, None, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[tokio::test]
    async fn only_incomplete_playback_publishes_a_cut_before_leaving_the_session() {
        let tmp = tempfile::tempdir().unwrap();
        let d = crate::daemon::tests::daemon(tmp.path());
        for complete in [true, false] {
            let sid = "voice-test";
            d.state
                .set_phase(Phase::Speaking, Some(sid), Some(SessionOrigin::Desk));
            let mut events = d.state.bus.subscribe();
            drop(Ended {
                d: &d,
                sid,
                complete,
            });
            let mut cuts = 0;
            while let Ok(raw) = events.try_recv() {
                let e: serde_json::Value = serde_json::from_str(&raw).unwrap();
                if e["type"] == "activity" {
                    assert_eq!(e["activity"]["kind"], "cut");
                    assert_eq!(e["activity"]["session_id"], sid);
                    cuts += 1;
                }
            }
            assert_eq!(cuts, usize::from(!complete));
            assert_eq!(d.state.phase(), Phase::Passive);
        }
    }

    #[test]
    fn only_t3_turns_it_on() {
        let env = |v: &str| HashMap::from([(COMMANDS_SWITCH.to_string(), v.to_string())]);
        assert!(!enabled(&HashMap::new()));
        assert!(!enabled(&env("")));
        assert!(!enabled(&env("ghost")));
        assert!(!enabled(&env("on")));
        assert!(!enabled(&env("1")));
        assert!(enabled(&env("t3")));
        assert!(enabled(&env(" T3 ")));
    }

    #[test]
    fn roots_are_absolute_folders_only() {
        let env = HashMap::from([(ROOTS_VAR.to_string(), "/a/b: relative ::/c".to_string())]);
        assert_eq!(
            roots(&env),
            vec![PathBuf::from("/a/b"), PathBuf::from("/c")]
        );
    }

    // --- a line's words and levels wait for the output ------------------------------------

    use crate::daemon::PlayAccepted;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const RATE: u32 = 24_000;

    /// A second of loud sound: twenty levels, more than any test waits for.
    fn sound() -> Vec<i16> {
        vec![i16::MAX / 2; RATE as usize]
    }

    /// A play port from `f`, counting its calls.
    fn port<F>(calls: &Arc<AtomicUsize>, f: F) -> PlayAccepted
    where
        F: Fn(
                tokio::sync::oneshot::Sender<()>,
            ) -> futures::future::BoxFuture<'static, Result<(), String>>
            + Send
            + Sync
            + 'static,
    {
        let calls = calls.clone();
        Arc::new(move |_, _, _, accepted| {
            calls.fetch_add(1, Ordering::SeqCst);
            f(accepted)
        })
    }

    /// A daemon whose status is a bridge block's, so `saying` is published.
    fn speaking(tmp: &std::path::Path) -> Arc<Daemon> {
        let d = crate::daemon::tests::daemon(tmp);
        d.state.set_phase(
            Phase::Speaking,
            Some("voice-test"),
            Some(SessionOrigin::Desk),
        );
        d
    }

    /// The `saying` and `voice` events so far, in order.
    fn heard(events: &mut tokio::sync::broadcast::Receiver<String>) -> Vec<serde_json::Value> {
        let mut out = Vec::new();
        while let Ok(raw) = events.try_recv() {
            let e: serde_json::Value = serde_json::from_str(&raw).unwrap();
            if e["type"] == "saying" || e["type"] == "voice" {
                out.push(e);
            }
        }
        out
    }

    async fn line(d: &Arc<Daemon>, play: &PlayAccepted, cancel: &CancellationToken) -> Line {
        play_line(play, &d.state, sound(), RATE, None, (3, 7), cancel).await
    }

    #[tokio::test(start_paused = true)]
    async fn a_line_the_output_took_says_its_words_then_its_levels_stop() {
        let tmp = tempfile::tempdir().unwrap();
        let d = speaking(tmp.path());
        let mut events = d.state.bus.subscribe();
        let calls = Arc::default();
        let play = port(&calls, |accepted| {
            Box::pin(async move {
                let _ = accepted.send(());
                tokio::time::sleep(Duration::from_millis(120)).await;
                Ok(())
            })
        });
        assert_eq!(
            line(&d, &play, &CancellationToken::new()).await,
            Line::Played
        );
        let seen = heard(&mut events);
        assert_eq!(seen[0]["type"], "saying");
        assert_eq!(seen[0]["saying"]["from"], 3);
        assert_eq!(seen[0]["saying"]["to"], 7);
        assert_eq!(seen[0]["saying"]["session_id"], "voice-test");
        assert!(seen.iter().filter(|e| e["type"] == "saying").count() == 1);
        assert!(
            seen[1..]
                .iter()
                .any(|e| e["type"] == "voice" && e["level"] != 0.0),
            "levels while it played: {seen:?}"
        );
        assert_eq!(seen.last().unwrap()["level"], 0.0);
        // The meter stopped with the line: nothing more arrives.
        tokio::time::sleep(LEVEL_EVERY * 3).await;
        assert!(heard(&mut events).is_empty());

        let instant = port(&calls, |accepted| {
            Box::pin(async move {
                accepted.send(()).unwrap();
                Ok(())
            })
        });
        assert_eq!(
            line(&d, &instant, &CancellationToken::new()).await,
            Line::Played
        );
        let seen = heard(&mut events);
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0]["type"], "saying");
    }

    #[tokio::test]
    async fn an_output_that_took_nothing_shows_no_words_and_no_levels() {
        let tmp = tempfile::tempdir().unwrap();
        let d = speaking(tmp.path());
        let mut events = d.state.bus.subscribe();
        let calls = Arc::new(AtomicUsize::new(0));
        let cancel = CancellationToken::new();
        // It did not open, or its first write failed: the sender dropped unsent.
        let failed = port(&calls, |accepted| {
            Box::pin(async move {
                drop(accepted);
                Err("no output".to_string())
            })
        });
        assert_eq!(line(&d, &failed, &cancel).await, Line::Failed);
        // Finished without ever taking any: still not said.
        let took_none = port(&calls, |accepted| {
            Box::pin(async move {
                drop(accepted);
                Ok(())
            })
        });
        assert_eq!(line(&d, &took_none, &cancel).await, Line::Failed);
        // Nothing to play: the output is not even asked.
        let before = calls.load(Ordering::SeqCst);
        let r = play_line(
            &took_none,
            &d.state,
            Vec::new(),
            RATE,
            None,
            (0, 2),
            &cancel,
        )
        .await;
        assert_eq!(r, Line::Failed);
        assert_eq!(calls.load(Ordering::SeqCst), before);
        assert!(heard(&mut events).is_empty());
    }

    #[tokio::test]
    async fn cancelled_before_the_output_took_it_shows_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let d = speaking(tmp.path());
        let mut events = d.state.bus.subscribe();
        let calls = Arc::new(AtomicUsize::new(0));
        // Still opening when the cut comes.
        let cancel = CancellationToken::new();
        let opening = {
            let cancel = cancel.clone();
            port(&calls, move |accepted| {
                let cancel = cancel.clone();
                Box::pin(async move {
                    cancel.cancel();
                    std::future::pending::<()>().await;
                    drop(accepted);
                    Ok(())
                })
            })
        };
        assert_eq!(line(&d, &opening, &cancel).await, Line::Cut);
        // The cut and the acceptance arrive together: the cut wins.
        let cancel = CancellationToken::new();
        let together = {
            let cancel = cancel.clone();
            port(&calls, move |accepted| {
                let cancel = cancel.clone();
                Box::pin(async move {
                    let _ = accepted.send(());
                    cancel.cancel();
                    std::future::pending::<()>().await;
                    Ok(())
                })
            })
        };
        assert_eq!(line(&d, &together, &cancel).await, Line::Cut);
        // Already cut: the output is not asked.
        let before = calls.load(Ordering::SeqCst);
        assert_eq!(line(&d, &together, &cancel).await, Line::Cut);
        assert_eq!(calls.load(Ordering::SeqCst), before);
        assert!(heard(&mut events).is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn cancelled_while_it_plays_stops_the_levels() {
        let tmp = tempfile::tempdir().unwrap();
        let d = speaking(tmp.path());
        let mut events = d.state.bus.subscribe();
        let calls = Arc::default();
        let cancel = CancellationToken::new();
        let play = {
            let cancel = cancel.clone();
            port(&calls, move |accepted| {
                let cancel = cancel.clone();
                Box::pin(async move {
                    let _ = accepted.send(());
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    cancel.cancel();
                    std::future::pending::<()>().await;
                    Ok(())
                })
            })
        };
        assert_eq!(line(&d, &play, &cancel).await, Line::Cut);
        let seen = heard(&mut events);
        assert_eq!(seen[0]["type"], "saying");
        assert_eq!(seen.last().unwrap()["level"], 0.0);
        tokio::time::sleep(LEVEL_EVERY * 3).await;
        assert!(heard(&mut events).is_empty(), "the meter outlived the cut");
    }

    #[tokio::test]
    async fn the_headless_output_takes_sound_and_refuses_silence() {
        let ports = crate::daemon::Ports::headless();
        let (tx, rx) = tokio::sync::oneshot::channel();
        (ports.play_accepted)(vec![1; 10], RATE, None, tx)
            .await
            .unwrap();
        assert!(rx.await.is_ok());
        let (tx, rx) = tokio::sync::oneshot::channel();
        (ports.play_accepted)(Vec::new(), RATE, None, tx)
            .await
            .unwrap();
        assert!(rx.await.is_err());
    }

    #[test]
    fn levels_are_bounded() {
        assert!(levels(&[], 24_000).is_empty());
        let loud = vec![i16::MAX; 2_400];
        let quiet = vec![0i16; 1_200];
        let l = levels(&[loud, quiet].concat(), 24_000);
        assert_eq!(l.len(), 3);
        assert!(l[0] > 0.9 && l[0] <= 1.0);
        assert_eq!(l[2], 0.0);
    }
}
