//! Plays a soft loop while Ghost is thinking.
//!
//! "Thinking" is any gap where the model or a tool is working and nothing is being spoken:
//! after the operator's turn ends, while a tool call runs, and during the follow-up
//! inference after a tool result. The sound comes from the playback's mixer
//! (`ghost_audio::MixerHandle`); this stage only switches it on and off with
//! `MixerEnable`. A short delay avoids a blip on fast replies.
//!
//! It sits between the LLM and TTS. From there it sees, going downstream, the user-speaking
//! frames, the LLM's response and function-call frames, and `ThinkingStart` (queued by the
//! session for turns that did not come through the microphone); going upstream, the
//! transport's bot-speaking frames.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use tokio::task::JoinHandle;

use crate::debug;
use crate::frames::{Direction, Frame, Out, Stage};

#[derive(Default)]
struct State {
    on: bool,
    busy: bool,
    bot_speaking: bool,
    calls_in_progress: usize,
}

pub type Held = Arc<dyn Fn() -> bool + Send + Sync>;

/// Sound is on when the model or a tool is busy and Ghost is not speaking.
pub struct ThinkingSoundProcessor {
    delay: Duration,
    held: Held, // on hold nothing is being waited for
    state: Arc<Mutex<State>>,
    timer: Option<JoinHandle<()>>,
}

impl ThinkingSoundProcessor {
    pub fn new(delay_secs: f64, held: Option<Held>) -> Self {
        Self {
            delay: Duration::from_secs_f64(delay_secs.max(0.0)),
            held: held.unwrap_or_else(|| Arc::new(|| false)),
            state: Arc::new(Mutex::new(State::default())),
            timer: None,
        }
    }

    pub fn playing(&self) -> bool {
        self.state.lock().unwrap().on
    }

    async fn reconcile(&mut self, out: &Out) {
        let want = {
            let s = self.state.lock().unwrap();
            s.busy && !s.bot_speaking && !(self.held)()
        };
        let on = self.state.lock().unwrap().on;
        if want && !on {
            if self.timer.as_ref().is_none_or(JoinHandle::is_finished) {
                let state = self.state.clone();
                let out = out.clone();
                let delay = self.delay;
                self.timer = Some(tokio::spawn(async move {
                    tokio::time::sleep(delay).await;
                    let turn_on = {
                        let mut s = state.lock().unwrap();
                        if s.busy && !s.bot_speaking && !s.on {
                            s.on = true;
                            true
                        } else {
                            false
                        }
                    };
                    if turn_on {
                        debug::audio(|| "thinking sound on".into());
                        out.push(Frame::MixerEnable(true)).await;
                    }
                }));
            }
        } else if !want {
            self.cancel_timer();
            let turn_off = {
                let mut s = self.state.lock().unwrap();
                if s.on {
                    s.on = false;
                    true
                } else {
                    false
                }
            };
            if turn_off {
                debug::audio(|| "thinking sound off".into());
                out.push(Frame::MixerEnable(false)).await;
            }
        }
    }

    fn cancel_timer(&mut self) {
        if let Some(t) = self.timer.take() {
            t.abort();
        }
    }
}

impl Drop for ThinkingSoundProcessor {
    fn drop(&mut self) {
        self.cancel_timer();
    }
}

#[async_trait]
impl Stage for ThinkingSoundProcessor {
    fn name(&self) -> &'static str {
        "thinking"
    }

    async fn process(&mut self, frame: Frame, direction: Direction, out: &Out) {
        {
            let mut s = self.state.lock().unwrap();
            match &frame {
                Frame::UserStopped | Frame::ThinkingStart => s.busy = true,
                Frame::ThinkingStop => s.busy = false,
                Frame::FunctionCallInProgress { name, .. } => {
                    s.calls_in_progress += 1;
                    s.busy = true;
                    debug::audio(|| format!("thinking: tool {name} started"));
                }
                Frame::FunctionCallResult { name, .. } => {
                    s.calls_in_progress = s.calls_in_progress.saturating_sub(1);
                    s.busy = true; // the model runs again on the result
                    debug::audio(|| format!("thinking: tool {name} returned"));
                }
                Frame::LlmEnd => {
                    // Text-only response finished: TTS is about to speak. If a tool is
                    // still running the model is not done.
                    if s.calls_in_progress == 0 {
                        s.busy = false;
                    }
                }
                Frame::BotStarted => s.bot_speaking = true,
                Frame::BotStopped => s.bot_speaking = false,
                Frame::UserStarted => s.busy = false, // interruption: the operator has the floor
                Frame::End | Frame::Cancel => s.busy = false,
                _ => {}
            }
        }
        self.reconcile(out).await;
        if matches!(frame, Frame::ThinkingStart | Frame::ThinkingStop) {
            return;
        }
        out.forward(frame, direction).await;
    }

    async fn stopped(&mut self) {
        self.cancel_timer();
    }
}

/// Sits directly before the output transport and switches the mixer off the moment TTS
/// starts producing speech.
///
/// The `ThinkingSoundProcessor` upstream also sends an off, but only when playback has
/// started, and that frame then queues behind whatever the TTS service is synthesising;
/// the loop used to run about half a second into Ghost's reply.
#[derive(Debug, Default)]
pub struct ThinkingSoundCut;

#[async_trait]
impl Stage for ThinkingSoundCut {
    fn name(&self) -> &'static str {
        "thinking_cut"
    }

    async fn process(&mut self, frame: Frame, direction: Direction, out: &Out) {
        if matches!(frame, Frame::TtsStarted) && direction == Direction::Down {
            debug::audio(|| "thinking sound cut: speech starting".into());
            out.push(Frame::MixerEnable(false)).await;
        }
        out.forward(frame, direction).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::drain;
    use Direction::{Down, Up};
    use tokio::time::sleep;

    fn mixer(frames: &[Frame]) -> Vec<bool> {
        frames
            .iter()
            .filter_map(|f| match f {
                Frame::MixerEnable(on) => Some(*on),
                _ => None,
            })
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn thinking_sound_waits_for_the_delay_and_yields_to_speech_or_silence() {
        for (case, start, end, direction, held, fast) in [
            (
                "spoken",
                Frame::UserStopped,
                Frame::BotStarted,
                Up,
                false,
                false,
            ),
            (
                "fast",
                Frame::UserStopped,
                Frame::BotStarted,
                Up,
                false,
                true,
            ),
            (
                "silent",
                Frame::UserStopped,
                Frame::LlmEnd,
                Down,
                false,
                false,
            ),
            (
                "injected",
                Frame::ThinkingStart,
                Frame::BotStarted,
                Up,
                false,
                false,
            ),
            (
                "held",
                Frame::UserStopped,
                Frame::BotStarted,
                Up,
                true,
                false,
            ),
        ] {
            let (out, mut rx) = Out::capture();
            let mut p = ThinkingSoundProcessor::new(0.05, Some(Arc::new(move || held)));
            p.process(start, Down, &out).await;
            let first = drain(&mut rx).await;
            assert!(mixer(&first).is_empty(), "{case}");
            assert!(
                !first.iter().any(|f| matches!(f, Frame::ThinkingStart)),
                "{case}"
            );
            if !fast {
                sleep(Duration::from_millis(100)).await;
                assert_eq!(p.playing(), !held, "{case}");
            }
            p.process(end, direction, &out).await;
            sleep(Duration::from_millis(100)).await;
            let expected: &[bool] = if held || fast { &[] } else { &[true, false] };
            assert_eq!(mixer(&drain(&mut rx).await), expected, "{case}");
        }
    }

    #[tokio::test]
    async fn cut_switches_the_mixer_off_before_forwarding_speech() {
        let (out, mut rx) = Out::capture();
        let mut cut = ThinkingSoundCut;
        cut.process(Frame::TtsStarted, Down, &out).await;
        cut.process(Frame::TtsStopped, Down, &out).await;
        let frames = drain(&mut rx).await;
        assert!(
            matches!(
                frames.as_slice(),
                [
                    Frame::MixerEnable(false),
                    Frame::TtsStarted,
                    Frame::TtsStopped
                ]
            ),
            "{frames:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_tool_keeps_the_sound_on_except_during_interim_speech_until_a_reply_or_hold() {
        for (name, interim) in [("f", false), ("f", true), ("hold", false)] {
            let (out, mut rx) = Out::capture();
            let mut p = ThinkingSoundProcessor::new(0.05, None);
            p.process(Frame::UserStopped, Down, &out).await;
            if name != "hold" {
                sleep(Duration::from_millis(100)).await;
            }
            p.process(
                Frame::FunctionCallInProgress {
                    name: name.into(),
                    id: "t1".into(),
                },
                Down,
                &out,
            )
            .await;
            if name != "hold" {
                p.process(Frame::LlmEnd, Down, &out).await;
                assert_eq!(mixer(&drain(&mut rx).await), [true], "interim={interim}");
            }
            if interim {
                p.process(Frame::BotStarted, Up, &out).await;
                assert_eq!(mixer(&drain(&mut rx).await), [false]);
                p.process(Frame::BotStopped, Up, &out).await;
                sleep(Duration::from_millis(100)).await;
                assert_eq!(mixer(&drain(&mut rx).await), [true]);
            }
            p.process(
                Frame::FunctionCallResult {
                    name: name.into(),
                    id: "t1".into(),
                },
                Down,
                &out,
            )
            .await;
            if name == "hold" {
                sleep(Duration::from_millis(80)).await;
                assert!(p.playing());
                assert_eq!(mixer(&drain(&mut rx).await), [true]);
                p.process(Frame::ThinkingStop, Down, &out).await;
            } else {
                p.process(Frame::BotStarted, Up, &out).await;
            }
            assert!(!p.playing(), "{name} interim={interim}");
            let end = drain(&mut rx).await;
            assert_eq!(mixer(&end), [false], "{name} interim={interim}");
            assert!(!end.iter().any(|f| matches!(f, Frame::ThinkingStop)));
        }
    }

    #[test]
    fn test_loop_is_quiet_and_seamless() {
        let a = ghost_audio::thinking_loop(24000, 1.6);
        assert_eq!(a.len(), (24000.0 * 1.6) as usize);
        assert!(a[0].abs() < 50 && a[a.len() - 1].abs() < 50); // starts and ends near silence
        let peak = a.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!(2000 < peak && peak < 20000);
    }
}
