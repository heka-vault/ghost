//! The trained wake detectors, with Parakeet as their check (ADR 0025).
//!
//! While passive in `GHOST_WAKE_MODE=onnx` the microphone goes to small acoustic models
//! (`ghost_infer::wake`, ONNX) instead of to a transcript of every utterance. Every 80 ms
//! they score the last 2 s, sharing one pass of the audio features. Each model listens for
//! one thing (`model_meaning`):
//!
//! - `hey_ghost`: "hey ghost". The words after it are the first turn.
//! - `ghost_*` (`ghost_address`, or one model per opener): the operator addressing Ghost
//!   by name with a request, trained on openers such as "Ghost, I need you", "Ghost, let's
//!   work on", "Ghost, what is the status of" and "Ghost, where did we leave off".
//!   Everything after "Ghost" is the first turn, so the request arrives whole.
//!
//! A model's score at or above its threshold is a hit, decided the moment its phrase ends:
//!
//! - a weak hit, a score under the threshold but at the model's `checked_from` (the
//!   operator's "Hey Ghost" under music), is checked by Parakeet whatever the rule below,
//!   and Parakeet's usual spelling of the operator's "hey" passes it ("A ghost.",
//!   `match_heys_spelling`). The first frame at the floor decides, so a score that rises
//!   through the band to the threshold is checked too;
//! - with the check on (`GHOST_WAKE_VERIFY`, the default), Parakeet transcribes from where
//!   the operator started talking (at least from just before the phrase) to their first
//!   pause, or 1 s after the hit if they keep talking, and the model's phrase must be in it:
//!   `match_wake` for "hey ghost", `match_opening` for "Ghost, …", which must open a
//!   sentence. A hit it doesn't confirm is read once more, whole, when they finish, and
//!   dropped only if that fails too;
//! - with the check off the hit alone wakes Ghost.
//!
//! Either way `on_heard` runs as soon as it is decided, so the chime can play while the
//! operator is still talking, and listening goes on until they finish. Only what the
//! models were trained on wakes Ghost in this mode.
//!
//! Nothing leaves the machine, and as with transcript wake the transcripts are dropped
//! here: logged only under `GHOST_DEBUG_AUDIO` (`debug`). The INFO log gets scores and
//! decisions, never words. Passive audio ends at this stage: it is never forwarded.

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use ghost_core::source::BoxFuture;
use ghost_infer::wake::detector::{
    ADDRESS_PHRASE, CHECK_SECS, MAX_LISTEN_SECS, MAX_PRE_SECS, OPENERS, OPENING_PRE_SECS,
    REMAINDER_FUZZY, RUN_GAP_SECS, SAMPLE_RATE, SPEECH_PAD_SECS, STEP, WINDOW, heard_from,
    pick_hit,
};
use ghost_infer::wake::{WakeMatch, WakeModel, WakeScorer, match_opening};
use tracing::info;

use crate::debug;
use crate::frames::{Direction, Frame, Out, Stage};

pub use ghost_infer::wake::detector::{DETECTOR_PHRASE, model_meaning};

/// The models' scores for the last 2 s: the loaded detectors, or a fake in tests.
pub trait Scorer: Send {
    fn score(&mut self, window: &[i16]) -> ghost_infer::Result<Vec<(String, f32)>>;
}

impl Scorer for WakeScorer {
    fn score(&mut self, window: &[i16]) -> ghost_infer::Result<Vec<(String, f32)>> {
        WakeScorer::score(self, window)
    }
}

/// float32 16 kHz -> text; Parakeet, off the async runtime.
pub type Recognize = Arc<dyn Fn(Vec<f32>) -> String + Send + Sync>;
pub type OnMatch = Arc<dyn Fn(WakeMatch) -> BoxFuture<'static, ()> + Send + Sync>;
pub type OnHeard = Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>;
/// A check of a hit, as numbers (ADR 0064): the reading's level in dBFS, how many words
/// Parakeet read, and whether it was the final read. Never the words.
pub type OnCheck = Arc<dyn Fn(f32, usize, bool) + Send + Sync>;

/// One wake's timing as the passive pipeline saw it (#197), for the daemon's record of the
/// wake path: when the detector hit (or the transcript matched), Parakeet's checks and the
/// match. Numbers, Ghost's own fixed kinds and whether it woke; never what was read.
#[derive(Debug, Clone)]
pub struct WakeTiming {
    pub via: WakeVia,
    /// The detector's hit, or the transcript's match.
    pub at: Instant,
    pub woke: bool,
    /// The hit's model listens for "Ghost, …" (`address`) rather than "hey ghost".
    pub address: bool,
    pub score: f32,
    pub threshold: f32,
    /// Under its threshold, at the model's check floor.
    pub weak: bool,
    /// Each of Parakeet's checks, in order.
    pub checks: Vec<CheckTiming>,
    /// When it woke or was refused.
    pub decided: Option<Instant>,
    /// The read of the first turn once the operator finished, when it took one of its own.
    pub read: Option<Duration>,
    /// When the session was asked for (`on_match`).
    pub matched: Option<Instant>,
}

/// How a wake was heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeVia {
    Detector,
    Transcript,
}

impl WakeVia {
    pub fn as_str(self) -> &'static str {
        match self {
            WakeVia::Detector => "detector",
            WakeVia::Transcript => "transcript",
        }
    }
}

/// One of Parakeet's checks of a hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckTiming {
    pub took: Duration,
    /// The read once the operator finished, after a first check missed.
    pub final_: bool,
    pub confirmed: bool,
}

impl WakeTiming {
    /// A transcript wake's: matched at `at`, with nothing before it to time.
    pub fn transcript(at: Instant) -> Self {
        Self {
            via: WakeVia::Transcript,
            at,
            woke: true,
            address: false,
            score: 0.0,
            threshold: 0.0,
            weak: false,
            checks: Vec::new(),
            decided: Some(at),
            read: None,
            matched: Some(at),
        }
    }
}

/// Where each wake's timing goes: the daemon's record of it (#197).
pub type OnWakeTiming = Arc<dyn Fn(WakeTiming) + Send + Sync>;

/// Where a decided hit's audio goes when the operator keeps wake takes (ADR 0065,
/// `ghost_core::wake_takes`). The processor asks `wants` before it copies any audio, so
/// with keeping off nothing is copied, let alone written.
pub trait TakeKeeper: Send + Sync {
    fn wants(&self) -> bool;
    /// `tail_secs`: how long before the newest sample heard the take's last sample is.
    fn keep(&self, take: ghost_core::wake_takes::NewTake, tail_secs: f64);
}

/// What the passive listener needs to wake on the trained models.
pub struct Detector {
    pub scorer: Box<dyn Scorer>,
    pub recognize: Recognize,
    pub models: Vec<WakeModel>,
    pub verify: bool,
    pub cooldown_secs: f64,
    /// Keeps each decided hit's audio, when the operator keeps wake takes.
    pub keeper: Option<Arc<dyn TakeKeeper>>,
}

/// Last stage of the passive pipeline in detector mode, after the VAD.
///
/// `end_secs` is the silence, beyond the VAD's own `stop_secs`, that ends the operator's
/// utterance once Ghost is woken: short pauses (a comma after "hey ghost") don't end it.
/// Positions are counted in samples received, not wall time, so a slow check never
/// shortens what is heard.
/// How loosely Parakeet's reading of a weak hit must spell the phrase: the detector has
/// already voted for it, and under music Parakeet writes "Hey Ghost" as "Hey guys" or "He
/// goes" (2026-10-30 19:56: 0.45 read back as "Hey guys." and was turned down; the 0.9
/// match that keeps room talk out of transcript wake takes neither).
pub const WEAK_FUZZY: f64 = 0.8;

/// The RMS level of float audio in dBFS.
fn level_of(audio: &[f32]) -> f32 {
    if audio.is_empty() {
        return -180.0;
    }
    let rms = (audio.iter().map(|x| x * x).sum::<f32>() / audio.len() as f32).sqrt();
    20.0 * rms.max(1e-9).log10()
}

pub struct DetectorWakeProcessor {
    d: Detector,
    on_match: OnMatch,
    on_heard: Option<OnHeard>,
    fuzzy: f64,
    end: usize,
    keep: usize,
    buf: Vec<i16>,
    base: usize,
    n: usize,
    scored: usize,
    speaking: bool,
    stopped_at: Option<usize>,
    run_start: Option<usize>,
    heard_from_at: usize,
    checked: bool,
    hit: Option<usize>,
    /// The hit was under its model's threshold: Parakeet's reading is matched looser.
    weak: bool,
    model: usize,
    last_hit: i64,
    /// Where the last "best score under its threshold" was logged (GHOST_DEBUG_AUDIO).
    last_best_log: usize,
    woken: bool,
    done: bool,
    on_check: Option<OnCheck>,
    /// The hit model's score at each 80 ms step: (where its window ended, the score), the
    /// last `SCORES_KEPT`; only while a keeper wants takes.
    scores: std::collections::VecDeque<(usize, f32)>,
    /// What Parakeet last read for the hit.
    reading: Option<String>,
    /// The hit's timing so far, and where it goes once decided (#197).
    timing: Option<WakeTiming>,
    on_timing: Option<OnWakeTiming>,
}

/// About 14 s of scores: a kept take's whole window.
const SCORES_KEPT: usize = 180;

impl DetectorWakeProcessor {
    pub fn new(
        detector: Detector,
        on_match: OnMatch,
        on_heard: Option<OnHeard>,
        fuzzy: f64,
        end_secs: f64,
    ) -> Self {
        Self {
            d: detector,
            on_match,
            on_heard,
            fuzzy,
            end: (end_secs * SAMPLE_RATE as f64) as usize,
            keep: ((OPENING_PRE_SECS.max(ghost_core::wake_takes::PRE_ACCEPTED_SECS)
                + MAX_LISTEN_SECS
                + 1.0)
                * SAMPLE_RATE as f64) as usize,
            buf: Vec::new(),
            base: 0,
            n: 0,
            scored: 0,
            speaking: false,
            stopped_at: None,
            run_start: None,
            heard_from_at: 0,
            checked: false,
            hit: None,
            weak: false,
            model: 0,
            last_hit: -(1i64 << 40),
            last_best_log: 0,
            woken: false,
            done: false,
            on_check: None,
            scores: std::collections::VecDeque::new(),
            reading: None,
            timing: None,
            on_timing: None,
        }
    }

    /// Each hit's timing, once it woke or was refused (#197).
    pub fn with_on_timing(mut self, on_timing: Option<OnWakeTiming>) -> Self {
        self.on_timing = on_timing;
        self
    }

    /// The hit's timing to its listener, once.
    fn timed(&mut self) {
        if let (Some(t), Some(on)) = (self.timing.take(), &self.on_timing) {
            on(t);
        }
    }

    /// Report each check's numbers (the daemon's microphone health, ADR 0064).
    pub fn with_on_check(mut self, on_check: Option<OnCheck>) -> Self {
        self.on_check = on_check;
        self
    }

    /// Hand the hit's audio to the keeper: from `PRE_*_SECS` before the frame that scored
    /// to `POST_SECS` after it (or as far as has been heard), with the scores over it and
    /// what Parakeet read.
    fn keep_take(&mut self, accepted: bool) {
        let Some(keeper) = self.d.keeper.clone() else {
            return;
        };
        let Some(hit) = self.hit else { return };
        if !keeper.wants() {
            return;
        }
        use ghost_core::wake_takes::{NewTake, POST_SECS, PRE_ACCEPTED_SECS, PRE_REFUSED_SECS};
        let rate = SAMPLE_RATE as f64;
        let pre = if accepted {
            PRE_ACCEPTED_SECS
        } else {
            PRE_REFUSED_SECS
        };
        let pre = (pre * rate) as usize;
        let from = hit.saturating_sub(pre).max(self.base);
        // The buffer holds an accepted take's 12 s and the longest request after it, so
        // a take is short only where this listener began: after a session, a restart or
        // listening turned on. What came before was not passive (a session's own audio is
        // not a wake attempt), so it is not here to keep; the take says it was cut there.
        let cut_at_start = hit - from < pre && self.base == 0;
        let to = (hit + (POST_SECS * rate) as usize).min(self.base + self.buf.len());
        if to <= from {
            return;
        }
        let audio = self.buf[from - self.base..to - self.base].to_vec();
        let m = &self.d.models[self.model];
        let model = m.name.clone();
        let threshold = m.threshold;
        let (mut scores, mut scores_end) = (Vec::new(), 0);
        for (end, score) in &self.scores {
            if *end > from && *end <= to {
                scores.push(*score);
                scores_end = end - from;
            }
        }
        let score = self
            .scores
            .iter()
            .find(|(end, _)| *end == hit)
            .map_or(0.0, |(_, s)| *s);
        let tail_secs = (self.n - to) as f64 / rate;
        keeper.keep(
            NewTake {
                audio,
                hit: hit - from,
                accepted,
                model,
                score,
                threshold,
                input: String::new(),
                reading: self.reading.clone(),
                scores,
                scores_end,
                array: None,
                cut_at_start,
            },
            tail_secs,
        );
    }

    pub fn done(&self) -> bool {
        self.done
    }

    // --- audio ----------------------------------------------------------------------

    async fn audio(&mut self, pcm: &[i16]) {
        if self.done {
            return;
        }
        self.buf.extend_from_slice(pcm);
        self.n += pcm.len();
        if self.buf.len() > self.keep {
            let drop = self.buf.len() - self.keep;
            self.buf.drain(..drop);
            self.base += drop;
        }
        while self.n - self.scored >= STEP && !self.done {
            self.scored += STEP;
            if self.hit.is_none() && self.scored >= WINDOW {
                self.score(self.scored).await;
            }
        }
        let Some(hit) = self.hit else { return };
        if self.done {
            return;
        }
        let ended =
            self.finished() || self.n - hit >= (MAX_LISTEN_SECS * SAMPLE_RATE as f64) as usize;
        if !self.woken && !self.checked {
            if self.n - hit >= (CHECK_SECS * SAMPLE_RATE as f64) as usize {
                self.check(false).await; // still talking a second after "ghost"
            }
        } else if !self.woken {
            if ended {
                self.check(true).await;
            }
        } else if ended {
            self.finish(None).await;
        }
    }

    fn finished(&self) -> bool {
        !self.speaking && self.stopped_at.is_some_and(|s| self.n - s >= self.end)
    }

    /// From where the operator started talking, or just before the hit's phrase if that
    /// is earlier, to now, as float32 for Parakeet.
    fn heard(&mut self) -> Vec<f32> {
        let hit = self.hit.expect("a hit");
        let opening = self.d.models[self.model].opening;
        let start = heard_from(hit, self.run_start, opening);
        let start = start.max(hit.saturating_sub((MAX_PRE_SECS * SAMPLE_RATE as f64) as usize));
        let start = start.saturating_sub(self.base).min(self.buf.len());
        self.heard_from_at = start + self.base;
        ghost_infer::audio::to_f32(&self.buf[start..])
    }

    /// What a reading covered, for the debug log: numbers only.
    fn describe(&self, audio: &[f32]) -> String {
        let hit = self.hit.unwrap_or(0);
        let rms = if audio.is_empty() {
            0.0
        } else {
            (audio.iter().map(|x| x * x).sum::<f32>() / audio.len() as f32).sqrt()
        };
        let level = 20.0 * rms.max(1e-9).log10();
        let before = hit.saturating_sub(self.heard_from_at) as f64 / SAMPLE_RATE as f64;
        let secs = audio.len() as f64 / SAMPLE_RATE as f64;
        // A sum of the samples' magnitudes, so two readings of "the same" stretch can be
        // told apart (2026-10-30 19:51: a 7.0 s check read a sentence, the final check of
        // 7.0 s at the same level read nothing).
        let sum: f64 = audio.iter().map(|x| f64::from(x.abs())).sum();
        format!(
            "{secs:.1}s from {before:.1}s before the hit, {level:.0} dBFS, {} samples, sum {sum:.0}",
            audio.len()
        )
    }

    // --- decisions ------------------------------------------------------------------

    async fn score(&mut self, end: usize) {
        if end < WINDOW + self.base {
            return;
        }
        let window = &self.buf[end - WINDOW - self.base..end - self.base];
        if window.len() < WINDOW {
            return;
        }
        let Ok(scores) = self.d.scorer.score(window) else {
            return;
        };
        let hit = pick_hit(&scores, &self.d.models);
        if self.d.keeper.as_ref().is_some_and(|k| k.wants()) {
            // the "hey ghost" model's score (the first), or the hit's
            let s = hit
                .map(|(s, _)| s)
                .or_else(|| scores.first().map(|(_, s)| *s))
                .unwrap_or(0.0);
            self.scores.push_back((end, s));
            while self.scores.len() > SCORES_KEPT {
                self.scores.pop_front();
            }
        }
        // The first score at a model's floor decides, though it may still be rising: one
        // that enters the checked band first is a weak hit, read by Parakeet. Waiting a few
        // frames for the peak heard one more of the operator's takes in 21 but let the
        // near-misses that climb past the threshold wake unchecked: 13 false wakes for 10 on
        // the replay's voices, 15 for 9 in the room (2026-11-12,
        // docs/benchmarks/2026-11-12-wake-check.md).
        let Some((score, model)) = hit else {
            // A near miss, for the operator tuning the detector against the room: the best
            // score of this stretch, at most twice a second.
            if let Some((name, best)) = scores.iter().max_by(|a, b| a.1.total_cmp(&b.1))
                && *best >= 0.2
                && end.saturating_sub(self.last_best_log) >= SAMPLE_RATE / 2
            {
                self.last_best_log = end;
                crate::meter::decided(crate::meter::Decision::NearMiss { score: *best });
                debug::audio(|| format!("wake: best {name} {best:.2}, under its threshold"));
            }
            return;
        };
        if (end as i64 - self.last_hit) < (self.d.cooldown_secs * SAMPLE_RATE as f64) as i64 {
            return;
        }
        self.hit = Some(end);
        self.weak = score < self.d.models[model].threshold;
        self.last_hit = end as i64;
        self.model = model;
        let m = &self.d.models[model];
        self.timing = Some(WakeTiming {
            via: WakeVia::Detector,
            at: Instant::now(),
            woke: false,
            address: m.opening,
            score,
            threshold: m.threshold,
            weak: self.weak,
            checks: Vec::new(),
            decided: None,
            read: None,
            matched: None,
        });
        crate::meter::decided(crate::meter::Decision::Wake { score, woke: None });
        if score < m.threshold {
            info!(
                "wake: detector heard {} ({score:.2}), under {:.2}: Parakeet checks it",
                m.name, m.threshold
            );
        } else {
            info!("wake: detector heard {} ({score:.2})", m.name);
        }
        if !m.needs_check(score, self.d.verify) {
            self.wake().await;
        }
    }

    /// Parakeet's reading of the hit. The first reading is of the stretch around it, so
    /// the chime can play while the operator is still talking; live, Parakeet often wrote
    /// nothing for that stretch while their whole sentence read fine, so a miss is read
    /// again, whole, once they finish (`final_`), and only that drops the hit.
    async fn check(&mut self, final_: bool) {
        let audio = self.heard();
        let described = self.describe(&audio);
        let level = level_of(&audio);
        let recognize = self.d.recognize.clone();
        let began = Instant::now();
        let text = tokio::task::spawn_blocking(move || recognize(audio))
            .await
            .unwrap_or_default();
        let took = began.elapsed();
        if let Some(on_check) = &self.on_check {
            on_check(level, text.split_whitespace().count(), final_);
        }
        self.reading = Some(text.clone());
        debug::audio(|| {
            format!(
                "passive: check{} read {described}",
                if final_ { " (final)" } else { "" }
            )
        });
        let fuzzy = if self.weak {
            self.fuzzy.min(WEAK_FUZZY)
        } else {
            self.fuzzy
        };
        let confirmed = self.d.models[self.model]
            .confirms(&text, fuzzy, self.weak)
            .is_some();
        if let Some(t) = &mut self.timing {
            t.checks.push(CheckTiming {
                took,
                final_,
                confirmed,
            });
        }
        if confirmed {
            info!(
                "wake: confirmed{}",
                if final_ { " once they finished" } else { "" }
            );
            self.wake().await;
            if final_ {
                self.finish(Some(text)).await;
            } else if self.finished() {
                self.finish(None).await;
            }
            return;
        }
        // Transcripts are logged only under GHOST_DEBUG_AUDIO (debug).
        debug::audio(|| format!("passive: detector hit not confirmed: {text:?}"));
        if !final_ {
            info!("wake: not confirmed yet; reading it all when they finish");
            self.checked = true;
            return;
        }
        info!("wake: not confirmed");
        crate::meter::decided(crate::meter::Decision::Wake {
            score: self.scores.back().map_or(0.0, |(_, s)| *s),
            woke: Some(false),
        });
        // A near miss costs a check or two: its record says so (#197).
        if let Some(t) = &mut self.timing {
            t.decided = Some(Instant::now());
        }
        self.timed();
        self.keep_take(false);
        self.reading = None;
        self.hit = None;
        self.checked = false;
    }

    async fn wake(&mut self) {
        self.woken = true;
        if let Some(t) = &mut self.timing {
            t.woke = true;
            t.decided = Some(Instant::now());
        }
        crate::meter::decided(crate::meter::Decision::Wake {
            score: self.scores.back().map_or(0.0, |(_, s)| *s),
            woke: Some(true),
        });
        if let Some(on_heard) = &self.on_heard {
            on_heard().await;
        }
    }

    async fn finish(&mut self, text: Option<String>) {
        self.done = true;
        let text = match text {
            Some(t) => t,
            None => {
                let audio = self.heard();
                let described = self.describe(&audio);
                let recognize = self.d.recognize.clone();
                let began = Instant::now();
                let t = tokio::task::spawn_blocking(move || recognize(audio))
                    .await
                    .unwrap_or_default();
                if let Some(timing) = &mut self.timing {
                    timing.read = Some(began.elapsed());
                }
                debug::audio(|| format!("passive: first turn read {described}"));
                t
            }
        };
        let model = &self.d.models[self.model];
        let fuzzy = self.fuzzy.min(REMAINDER_FUZZY);
        // hey_ghost also fires on the bare name ("Ghost, let's work on …" scored 0.74 on
        // the replay, ahead of the opener's own model): what follows the name is the
        // request.
        let m = model
            .request(&text, fuzzy)
            .or_else(|| match_opening(&text, ADDRESS_PHRASE, fuzzy, OPENERS));
        let name = model.name.clone();
        debug::audio(|| format!("passive: woken by {name}, heard {text:?}"));
        if self.reading.is_none() {
            self.reading = Some(text.clone());
        }
        let remainder = match m {
            Some(m) => m.remainder,
            // The model heard "Ghost, <opener>" but the transcript lost the name ("Coast,
            // what is…"): the request is still all of it, which beats dropping it.
            None if model.opening => text.trim().to_string(),
            None => String::new(),
        };
        let phrase = model.phrase.clone();
        self.keep_take(true);
        if let Some(t) = &mut self.timing {
            t.matched = Some(Instant::now());
        }
        self.timed();
        (self.on_match)(WakeMatch::new(&phrase, &remainder)).await;
    }
}

#[async_trait]
impl Stage for DetectorWakeProcessor {
    fn name(&self) -> &'static str {
        "wake"
    }

    async fn process(&mut self, frame: Frame, direction: Direction, out: &Out) {
        match &frame {
            Frame::AudioIn(audio) => {
                self.audio(&audio.samples).await;
                return; // passive audio ends here
            }
            Frame::VadStarted { .. } => {
                let gap = (RUN_GAP_SECS * SAMPLE_RATE as f64) as usize;
                if self.stopped_at.is_none_or(|s| self.n - s >= gap) {
                    self.run_start = Some(
                        self.n
                            .saturating_sub((SPEECH_PAD_SECS * SAMPLE_RATE as f64) as usize),
                    );
                }
                self.speaking = true;
                self.stopped_at = None;
            }
            Frame::VadStopped { .. } => {
                self.speaking = false;
                self.stopped_at = Some(self.n);
                if self.hit.is_some() && !self.woken && !self.checked {
                    self.check(false).await;
                }
            }
            _ => {}
        }
        out.forward(frame, direction).await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::frames::Audio;

    const RATE: usize = 16000;
    const FIRST_SCORE: usize = WINDOW / STEP; // the frame whose end completes the first 2 s window

    fn hey() -> WakeModel {
        WakeModel {
            name: "hey_ghost".into(),
            phrase: "hey ghost".into(),
            threshold: 0.5,
            opening: false,
            verify: None,
            checked_from: None,
        }
    }

    fn address() -> WakeModel {
        WakeModel {
            name: "ghost_address".into(),
            phrase: "ghost".into(),
            threshold: 0.5,
            opening: true,
            verify: None,
            checked_from: None,
        }
    }

    /// `model` scores as given on the given 1-based score calls, 0 otherwise.
    struct FakeScorer {
        hits: Vec<(usize, f32)>,
        model: String,
        calls: usize,
    }

    impl FakeScorer {
        fn new(hits: &[usize]) -> Self {
            Self::with(hits, 0.9, "hey_ghost")
        }
        fn with(hits: &[usize], score: f32, model: &str) -> Self {
            Self::rising(&hits.iter().map(|&h| (h, score)).collect::<Vec<_>>(), model)
        }
        /// A score that changes from call to call, as a real one rises over "ghost".
        fn rising(hits: &[(usize, f32)], model: &str) -> Self {
            Self {
                hits: hits.to_vec(),
                model: model.into(),
                calls: 0,
            }
        }
    }

    impl Scorer for FakeScorer {
        fn score(&mut self, _window: &[i16]) -> ghost_infer::Result<Vec<(String, f32)>> {
            self.calls += 1;
            let s = self
                .hits
                .iter()
                .find(|(c, _)| *c == self.calls)
                .map_or(0.0, |(_, s)| *s);
            Ok(vec![(self.model.clone(), s)])
        }
    }

    #[derive(Default)]
    struct RecognizerState {
        calls: usize,
        secs: Vec<f64>, // how much audio each call got
    }

    struct Recognizer {
        texts: Vec<String>,
        state: Arc<Mutex<RecognizerState>>,
    }

    impl Recognizer {
        fn new(texts: &[&str]) -> Self {
            Self {
                texts: texts.iter().map(|s| s.to_string()).collect(),
                state: Arc::new(Mutex::new(RecognizerState::default())),
            }
        }

        fn recognize(&self) -> Recognize {
            let texts = self.texts.clone();
            let state = self.state.clone();
            Arc::new(move |pcm: Vec<f32>| {
                let mut s = state.lock().unwrap();
                s.calls += 1;
                s.secs.push(pcm.len() as f64 / RATE as f64);
                texts[(s.calls.min(texts.len())) - 1].clone()
            })
        }

        fn calls(&self) -> usize {
            self.state.lock().unwrap().calls
        }

        fn secs(&self) -> Vec<f64> {
            self.state.lock().unwrap().secs.clone()
        }
    }

    fn audio(secs: f64) -> Vec<Frame> {
        (0..((secs * RATE as f64 / STEP as f64).round() as usize))
            .map(|_| Frame::AudioIn(Audio::new(vec![0; STEP], RATE as u32)))
            .collect()
    }

    fn started() -> Frame {
        Frame::VadStarted { start_secs: 0.2 }
    }

    fn stopped() -> Frame {
        Frame::VadStopped { stop_secs: 0.2 }
    }

    fn detector(scorer: FakeScorer, recognize: &Recognizer, verify: bool) -> Detector {
        Detector {
            scorer: Box::new(scorer),
            recognize: recognize.recognize(),
            models: vec![hey(), address()],
            verify,
            cooldown_secs: 2.0,
            keeper: None,
        }
    }

    /// What happened, in order: "heard", then "match:<phrase>|<remainder>".
    async fn run_with(
        detector: Detector,
        frames: Vec<Frame>,
        heard_hook: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Vec<String> {
        let events = Arc::new(Mutex::new(Vec::new()));
        let e = events.clone();
        let on_heard: OnHeard = Arc::new(move || {
            let e = e.clone();
            let hook = heard_hook.clone();
            Box::pin(async move {
                if let Some(h) = hook {
                    h();
                }
                e.lock().unwrap().push("heard".to_string());
            })
        });
        let e = events.clone();
        let on_match: OnMatch = Arc::new(move |m| {
            let e = e.clone();
            Box::pin(async move {
                e.lock()
                    .unwrap()
                    .push(format!("match:{}|{}", m.phrase, m.remainder));
            })
        });
        let mut proc_ = DetectorWakeProcessor::new(detector, on_match, Some(on_heard), 0.9, 0.3);
        let (out, _rx) = Out::capture();
        for f in frames {
            proc_.process(f, Direction::Down, &out).await;
        }
        let seen: Vec<String> = events.lock().unwrap().clone();
        seen
    }

    async fn run(detector: Detector, frames: Vec<Frame>) -> Vec<String> {
        run_with(detector, frames, None).await
    }

    fn frames(parts: Vec<Vec<Frame>>) -> Vec<Frame> {
        parts.into_iter().flatten().collect()
    }

    /// A keeper that records what it is handed (ADR 0065).
    struct FakeKeeper {
        on: bool,
        asked: Mutex<usize>,
        kept: Mutex<Vec<ghost_core::wake_takes::NewTake>>,
    }

    impl FakeKeeper {
        fn new(on: bool) -> Arc<Self> {
            Arc::new(Self {
                on,
                asked: Mutex::new(0),
                kept: Mutex::new(Vec::new()),
            })
        }
    }

    impl TakeKeeper for FakeKeeper {
        fn wants(&self) -> bool {
            *self.asked.lock().unwrap() += 1;
            self.on
        }
        fn keep(&self, take: ghost_core::wake_takes::NewTake, _tail_secs: f64) {
            self.kept.lock().unwrap().push(take);
        }
    }

    #[tokio::test]
    async fn test_an_accepted_wake_is_handed_to_the_keeper_with_its_score_and_reading() {
        let recognize = Recognizer::new(&["Hey Ghost, what needs my sign-off?"]);
        let keeper = FakeKeeper::new(true);
        let mut d = detector(FakeScorer::with(&[3], 0.8, "hey_ghost"), &recognize, true);
        d.keeper = Some(keeper.clone());
        let events = run(
            d,
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert_eq!(events.len(), 2);
        let kept = keeper.kept.lock().unwrap();
        assert_eq!(kept.len(), 1);
        let t = &kept[0];
        assert!(t.accepted);
        assert_eq!(t.score, 0.8);
        assert_eq!(t.model, "hey_ghost");
        assert_eq!(
            t.reading.as_deref(),
            Some("Hey Ghost, what needs my sign-off?")
        );
        // the hit is the third score, its window ending 2.24 s in; everything heard before
        // it is kept (less than the 12 s of an accepted take), and up to 1.5 s after
        assert_eq!(t.hit, 3 * STEP + WINDOW - STEP);
        assert!(t.audio.len() > t.hit);
        assert!(t.scores.contains(&0.8));
    }

    #[tokio::test]
    async fn test_a_take_right_after_the_listener_starts_is_marked_cut() {
        // After a session the passive listener starts afresh: what came before it was the
        // session, not a wake attempt, so the take begins at the listener's start and says so.
        let recognize = Recognizer::new(&["Hey Ghost, what needs my sign-off?"]);
        let keeper = FakeKeeper::new(true);
        let mut d = detector(FakeScorer::with(&[3], 0.8, "hey_ghost"), &recognize, true);
        d.keeper = Some(keeper.clone());
        run(
            d,
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        let kept = keeper.kept.lock().unwrap();
        assert!(kept[0].cut_at_start);
    }

    #[tokio::test]
    async fn test_a_long_request_keeps_the_whole_twelve_seconds_before_the_hit() {
        // Found live: the passive buffer held 17.5 s, so 8 s of request after the name
        // pushed most of the 12 s before it out, and the take came back short.
        let recognize = Recognizer::new(&["Hey Ghost, a long request that goes on."]);
        let keeper = FakeKeeper::new(true);
        // the hit's window ends 20.0 s in
        let call = 1 + (20 * RATE - WINDOW) / STEP;
        let mut d = detector(
            FakeScorer::with(&[call], 0.8, "hey_ghost"),
            &recognize,
            true,
        );
        d.keeper = Some(keeper.clone());
        let events = run(
            d,
            frames(vec![
                audio(19.0),
                vec![started()],
                audio(9.0),
                vec![stopped()],
                audio(0.5),
            ]),
        )
        .await;
        assert_eq!(events.len(), 2, "{events:?}");
        let kept = keeper.kept.lock().unwrap();
        let t = &kept[0];
        let pre = (ghost_core::wake_takes::PRE_ACCEPTED_SECS * RATE as f64) as usize;
        assert_eq!(t.hit, pre);
        assert!(!t.cut_at_start);
    }

    #[tokio::test]
    async fn test_a_refused_hit_is_kept_as_refused() {
        let recognize = Recognizer::new(&["There you go."]);
        let keeper = FakeKeeper::new(true);
        let mut d = detector(FakeScorer::with(&[3], 0.4, "hey_ghost"), &recognize, false);
        d.models[0].checked_from = Some(0.3);
        d.keeper = Some(keeper.clone());
        let events = run(
            d,
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(1.0),
            ]),
        )
        .await;
        assert!(events.is_empty());
        let kept = keeper.kept.lock().unwrap();
        assert_eq!(kept.len(), 1);
        assert!(!kept[0].accepted);
        assert_eq!(kept[0].score, 0.4);
        assert_eq!(kept[0].reading.as_deref(), Some("There you go."));
    }

    #[tokio::test]
    async fn test_with_keeping_off_nothing_is_handed_over() {
        let recognize = Recognizer::new(&["Hey Ghost, what needs my sign-off?"]);
        let keeper = FakeKeeper::new(false);
        let mut d = detector(FakeScorer::with(&[3], 0.8, "hey_ghost"), &recognize, true);
        d.keeper = Some(keeper.clone());
        let mut p = DetectorWakeProcessor::new(d, Arc::new(|_| Box::pin(async {})), None, 0.9, 0.3);
        let (out, _rx) = Out::capture();
        for f in frames(vec![
            vec![started()],
            audio(2.6),
            vec![stopped()],
            audio(0.4),
        ]) {
            p.process(f, Direction::Down, &out).await;
        }
        assert!(keeper.kept.lock().unwrap().is_empty());
        assert!(*keeper.asked.lock().unwrap() > 0);
        assert!(p.scores.is_empty(), "no scores are kept either");
    }

    #[tokio::test]
    async fn test_a_confirmed_hit_wakes_with_what_followed() {
        let recognize = Recognizer::new(&["Hey Ghost, what needs my sign-off?"]);
        let events = run(
            detector(FakeScorer::new(&[3]), &recognize, true), // "ghost" ends about 2.2 s in
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert_eq!(
            events,
            vec!["heard", "match:hey ghost|what needs my sign-off?"]
        );
    }

    /// The processor's timings for `frames`, and what it matched.
    async fn timed(detector: Detector, frames: Vec<Frame>) -> (Vec<WakeTiming>, usize) {
        let timings = Arc::new(Mutex::new(Vec::new()));
        let matched = Arc::new(Mutex::new(0usize));
        let on_timing: OnWakeTiming = {
            let t = timings.clone();
            Arc::new(move |w| t.lock().unwrap().push(w))
        };
        let on_match: OnMatch = {
            let m = matched.clone();
            Arc::new(move |_| {
                *m.lock().unwrap() += 1;
                Box::pin(async {})
            })
        };
        let mut proc_ = DetectorWakeProcessor::new(detector, on_match, None, 0.9, 0.3)
            .with_on_timing(Some(on_timing));
        let (out, _rx) = Out::capture();
        for f in frames {
            proc_.process(f, Direction::Down, &out).await;
        }
        let t = timings.lock().unwrap().clone();
        let n = *matched.lock().unwrap();
        (t, n)
    }

    #[tokio::test]
    async fn each_decided_hit_is_timed_woken_or_refused() {
        // #197: a wake's hit, its checks and its match; a refused hit's checks too.
        let recognize = Recognizer::new(&["Hey Ghost, what needs my sign-off?"]);
        let (woke, matched) = timed(
            detector(FakeScorer::new(&[3]), &recognize, true),
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert_eq!((woke.len(), matched), (1, 1));
        let w = &woke[0];
        assert!(w.woke && w.via == WakeVia::Detector && !w.address);
        assert_eq!(w.checks.len(), 1);
        assert!(w.checks[0].confirmed && !w.checks[0].final_);
        let (decided, at_match) = (w.decided.unwrap(), w.matched.unwrap());
        assert!(w.at <= decided && decided <= at_match);

        let recognize = Recognizer::new(&["He goes to the gym every morning."]);
        let (refused, matched) = timed(
            detector(FakeScorer::new(&[3]), &recognize, true),
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(1.0),
            ]),
        )
        .await;
        assert_eq!((refused.len(), matched), (1, 0));
        let r = &refused[0];
        assert!(!r.woke && r.decided.is_some() && r.matched.is_none());
        assert_eq!(
            r.checks
                .iter()
                .map(|c| (c.final_, c.confirmed))
                .collect::<Vec<_>>(),
            vec![(false, false), (true, false)]
        );
    }

    #[tokio::test]
    async fn test_an_unconfirmed_hit_is_dropped() {
        let recognize = Recognizer::new(&["He goes to the gym every morning."]);
        let events = run(
            detector(FakeScorer::new(&[3]), &recognize, true),
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(1.0),
            ]),
        )
        .await;
        assert!(events.is_empty());
        assert_eq!(recognize.calls(), 2); // at the pause, then the whole utterance once it ended
    }

    #[tokio::test]
    async fn each_check_reports_its_level_and_word_count_never_its_words() {
        // ADR 0064: the daemon's microphone health counts loud reads of nothing.
        let recognize = Recognizer::new(&["", ""]);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let on_check: OnCheck = {
            let seen = seen.clone();
            Arc::new(move |level, words, final_| seen.lock().unwrap().push((level, words, final_)))
        };
        let on_match: OnMatch = Arc::new(|_| Box::pin(async {}));
        let mut p = DetectorWakeProcessor::new(
            detector(FakeScorer::new(&[3]), &recognize, true),
            on_match,
            None,
            0.9,
            0.3,
        )
        .with_on_check(Some(on_check));
        let (out, _rx) = Out::capture();
        for f in frames(vec![
            vec![started()],
            audio(2.6),
            vec![stopped()],
            audio(1.0),
        ]) {
            p.process(f, Direction::Down, &out).await;
        }
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert!(
            !seen[0].2 && seen[1].2,
            "the first read, then the final one"
        );
        assert!(
            seen.iter()
                .all(|(level, words, _)| *words == 0 && *level < -100.0)
        );
    }

    #[tokio::test]
    async fn test_a_hit_the_first_check_missed_is_checked_again_when_they_finish() {
        let recognize = Recognizer::new(&["", "Ghost, I need you to make wake words work."]);
        let events = run(
            detector(
                FakeScorer::with(&[3], 0.9, "ghost_address"),
                &recognize,
                true,
            ),
            frames(vec![
                vec![started()],
                audio(3.4),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert_eq!(
            events,
            vec!["heard", "match:ghost|I need you to make wake words work."]
        );
        assert_eq!(recognize.calls(), 2); // the first turn reuses the second reading
    }

    #[tokio::test]
    async fn test_a_pause_after_the_name_keeps_it_in_the_check() {
        let recognize = Recognizer::new(&["Ghost. I need you to look at the build."]);
        let events = run(
            detector(
                FakeScorer::with(&[14], 0.9, "ghost_address"),
                &recognize,
                true,
            ), // the hit at 3.04 s
            frames(vec![
                audio(0.5),
                vec![started()], // "Ghost." from about 0.3 s
                audio(0.4),
                vec![stopped()],
                audio(1.5),
                vec![started()], // "I need you to look at the build"
                audio(1.0),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert_eq!(
            events,
            vec!["heard", "match:ghost|I need you to look at the build."]
        );
        assert!(recognize.secs()[0] >= 3.3); // from before the name, not from the request
    }

    #[tokio::test]
    async fn test_a_misspelled_name_passes_when_the_opener_follows() {
        let recognize = Recognizer::new(&[
            "Coach, can you work on",
            "can you work on some of the things.",
        ]);
        let events = run(
            detector(
                FakeScorer::with(&[3], 0.9, "ghost_address"),
                &recognize,
                true,
            ),
            frames(vec![
                vec![started()],
                audio(3.4),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert_eq!(
            events,
            vec!["heard", "match:ghost|can you work on some of the things."]
        );
    }

    #[tokio::test]
    async fn test_the_check_reads_from_where_the_operator_started_talking() {
        let recognize = Recognizer::new(&["Ghost, I need you to look at the build."]);
        let events = run(
            detector(
                FakeScorer::with(&[26], 0.9, "ghost_address"),
                &recognize,
                true,
            ), // the hit at 4.0 s
            frames(vec![
                audio(0.5),
                vec![started()], // "Ghost," from about 0.3 s
                audio(0.4),
                vec![stopped()],
                audio(0.24),
                vec![started()], // "I need you to look at the build"
                audio(3.5),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert_eq!(
            events,
            vec!["heard", "match:ghost|I need you to look at the build."]
        );
        assert!(recognize.secs()[0] >= 4.4); // from the start of the speech, not 2.5 s before the hit
    }

    #[tokio::test]
    async fn test_without_the_check_the_hit_alone_wakes_at_once() {
        // The chime can play the moment the detector fires; the first turn still comes
        // from the whole utterance, where a looser spelling finds the phrase's end.
        let recognize = Recognizer::new(&["He goes, what needs my sign-off?"]);
        let heard_before_stop = Arc::new(Mutex::new(Vec::new()));
        let h = heard_before_stop.clone();
        let state = recognize.state.clone();
        let hook: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            h.lock().unwrap().push(state.lock().unwrap().calls == 0);
        });
        let events = run_with(
            detector(FakeScorer::new(&[3]), &recognize, false),
            frames(vec![
                vec![started()],
                audio(3.0),
                vec![stopped()],
                audio(0.4),
            ]),
            Some(hook),
        )
        .await;
        assert_eq!(
            events,
            vec!["heard", "match:hey ghost|what needs my sign-off?"]
        );
        assert_eq!(*heard_before_stop.lock().unwrap(), vec![true]);
        assert_eq!(recognize.calls(), 1); // only to split off the first turn
    }

    #[tokio::test]
    async fn test_a_pause_after_the_phrase_doesnt_end_the_utterance() {
        let recognize = Recognizer::new(&["Hey Ghost.", "Hey Ghost, any new issues today?"]);
        let events = run(
            detector(FakeScorer::new(&[3]), &recognize, true),
            frames(vec![
                vec![started()],
                audio(2.4),
                vec![stopped()], // the comma: checked here, and confirmed
                audio(0.16),
                vec![started()], // ... and they go on
                audio(1.0),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert_eq!(
            events,
            vec!["heard", "match:hey ghost|any new issues today?"]
        );
        assert_eq!(recognize.calls(), 2);
    }

    #[tokio::test]
    async fn test_talking_on_is_checked_a_second_after_the_hit() {
        let recognize =
            Recognizer::new(&["Hey Ghost, read me", "Hey Ghost, read me the latest bug."]);
        let events = run(
            detector(FakeScorer::new(&[3]), &recognize, true),
            frames(vec![vec![started()], audio(3.4)]), // no pause yet
        )
        .await;
        assert_eq!(events, vec!["heard"]);
        assert_eq!(recognize.calls(), 1);
    }

    #[tokio::test]
    async fn test_a_weak_hit_wakes_only_when_parakeet_reads_the_phrase() {
        // 2026-10-30: "Hey Ghost" over Spotify scored 0.25-0.62 against 0.7. A score at
        // the checked floor is read back, with the check off for the model.
        let recognize = Recognizer::new(&["Hey Ghost, what needs my sign-off?"]);
        let mut d = detector(FakeScorer::with(&[3], 0.4, "hey_ghost"), &recognize, false);
        d.models[0].checked_from = Some(0.3);
        let events = run(
            d,
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert_eq!(
            events,
            vec!["heard", "match:hey ghost|what needs my sign-off?"]
        );
        // the music alone at the same score: read, not confirmed, dropped ("There you
        // go." is what tonight's first drowned call read as; "He goes" would pass at 0.8)
        let recognize = Recognizer::new(&["There you go, to the gym every morning."]);
        let mut d = detector(FakeScorer::with(&[3], 0.4, "hey_ghost"), &recognize, false);
        d.models[0].checked_from = Some(0.3);
        let events = run(
            d,
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(1.0),
            ]),
        )
        .await;
        assert!(events.is_empty());
        assert_eq!(recognize.calls(), 2);
        // under music Parakeet writes "Hey guys": a weak hit takes that spelling ...
        let recognize = Recognizer::new(&["Hey guys.", "Hey guys, what needs my sign-off?"]);
        let mut d = detector(FakeScorer::with(&[3], 0.4, "hey_ghost"), &recognize, false);
        d.models[0].checked_from = Some(0.3);
        let events = run(
            d,
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert_eq!(
            events,
            vec!["heard", "match:hey ghost|what needs my sign-off?"]
        );
        // ... a checked strong hit does not (the 0.9 match keeps room talk out)
        let recognize = Recognizer::new(&["Hey guys.", "Hey guys."]);
        let events = run(
            detector(FakeScorer::with(&[3], 0.9, "hey_ghost"), &recognize, true),
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(1.0),
            ]),
        )
        .await;
        assert!(events.is_empty());
        // without the floor the same score is no hit at all
        let recognize = Recognizer::new(&["Hey Ghost, what needs my sign-off?"]);
        let events = run(
            detector(FakeScorer::with(&[3], 0.4, "hey_ghost"), &recognize, false),
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(1.0),
            ]),
        )
        .await;
        assert!(events.is_empty());
        assert_eq!(recognize.calls(), 0);
    }

    #[tokio::test]
    async fn test_a_score_that_rises_through_the_band_is_checked() {
        // The first frame at the floor decides, though the next may pass the threshold:
        // a near miss climbing past it ("Hey coach") is read and turned down. A
        // hold for the peak let those wake unchecked on the replay (2026-11-12).
        let rising = |texts: &[&str]| {
            let recognize = Recognizer::new(texts);
            let mut d = detector(
                FakeScorer::rising(&[(3, 0.33), (4, 0.92), (5, 0.95)], "hey_ghost"),
                &recognize,
                false,
            );
            d.models[0].checked_from = Some(0.3);
            (d, recognize)
        };
        let said = || {
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(1.0),
            ])
        };
        let (d, r) = rising(&["Hey coach.", "Hey coach, what time is practice?"]);
        assert!(run(d, said()).await.is_empty());
        assert_eq!(r.calls(), 2);
        // the operator's take climbing the same way, as Parakeet reads it, wakes
        let (d, _r) = rising(&["A ghost."]);
        assert_eq!(run(d, said()).await, vec!["heard", "match:hey ghost|"]);
    }

    #[tokio::test]
    async fn test_a_weak_hit_read_as_a_ghost_wakes() {
        // 2026-11-12: the operator's "Hey Ghost" scored 0.32-0.59, Parakeet read it "A
        // ghost." five times in a row and every one was turned down.
        let weak = |texts: &[&str]| {
            let recognize = Recognizer::new(texts);
            let mut d = detector(FakeScorer::with(&[3], 0.4, "hey_ghost"), &recognize, false);
            d.models[0].checked_from = Some(0.3);
            (d, recognize)
        };
        let said = || {
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(1.0),
            ])
        };
        let (d, _r) = weak(&["A ghost."]);
        assert_eq!(run(d, said()).await, vec!["heard", "match:hey ghost|"]);
        let (d, _r) = weak(&["A ghost. A ghost."]);
        assert_eq!(run(d, said()).await, vec!["heard", "match:hey ghost|"]);
        let (d, _r) = weak(&["A ghost, list the open pull requests."]);
        assert_eq!(
            run(d, said()).await,
            vec!["heard", "match:hey ghost|list the open pull requests."]
        );
        // room talk the detector half liked is still turned down
        for talk in ["I saw a ghost.", "It goes.", "The ghost story was long."] {
            let (d, r) = weak(&[talk]);
            assert!(run(d, said()).await.is_empty(), "{talk}");
            assert_eq!(r.calls(), 2, "{talk}");
        }
    }

    #[tokio::test]
    async fn test_a_hit_read_as_a_ghost_keeps_the_request() {
        // A strong hit wakes with the check off; the request after "A ghost," is the
        // first turn, not dropped for want of a "hey".
        let recognize = Recognizer::new(&["A ghost, what needs my sign-off?"]);
        let events = run(
            detector(FakeScorer::new(&[3]), &recognize, false),
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert_eq!(
            events,
            vec!["heard", "match:hey ghost|what needs my sign-off?"]
        );
        // the phrase said twice is not a request
        let recognize = Recognizer::new(&["A ghost a ghost"]);
        let events = run(
            detector(FakeScorer::new(&[3]), &recognize, false),
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert_eq!(events, vec!["heard", "match:hey ghost|"]);
    }

    #[tokio::test]
    async fn test_a_low_score_is_not_a_hit() {
        let recognize = Recognizer::new(&["Hey Ghost."]);
        let events = run(
            Detector {
                scorer: Box::new(FakeScorer::with(&[3], 0.2, "hey_ghost")),
                recognize: recognize.recognize(),
                models: vec![hey()],
                verify: true,
                cooldown_secs: 2.0,
                keeper: None,
            },
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert!(events.is_empty());
        assert_eq!(recognize.calls(), 0); // Parakeet never ran
    }

    #[tokio::test]
    async fn test_addressing_ghost_by_name_wakes_with_the_whole_request() {
        // "Ghost, what is the status of …": the model fires as the opener ends, and the
        // request starts after the name, not after the opener.
        let recognize = Recognizer::new(&["Ghost, what is the status of the infra repo?"]);
        let events = run(
            detector(
                FakeScorer::with(&[3], 0.9, "ghost_address"),
                &recognize,
                true,
            ),
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert_eq!(
            events,
            vec!["heard", "match:ghost|what is the status of the infra repo?"]
        );
    }

    #[tokio::test]
    async fn test_the_name_inside_a_sentence_is_not_addressing_ghost() {
        let recognize = Recognizer::new(&["The ghost story we read last night was great."]);
        let events = run(
            detector(
                FakeScorer::with(&[3], 0.9, "ghost_address"),
                &recognize,
                true,
            ),
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(1.0),
            ]),
        )
        .await;
        assert!(events.is_empty());
    }

    #[tokio::test]
    async fn test_hey_ghost_firing_on_the_name_keeps_the_request() {
        // hey_ghost also fires on the name ("Ghost, let's work on …" scored 0.74 on the
        // replay), before an opener model gets there; with no "hey ghost" in the
        // transcript the request is still what follows the name, not a greeting that
        // drops it.
        let recognize = Recognizer::new(&["Ghost, let's work on the wake word."]);
        let events = run(
            detector(FakeScorer::new(&[3]), &recognize, false),
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert_eq!(
            events,
            vec!["heard", "match:hey ghost|let's work on the wake word."]
        );
    }

    #[tokio::test]
    async fn test_without_the_check_a_misheard_name_keeps_the_request() {
        // The model heard "Ghost, …" but Parakeet wrote something else: shaped like the
        // name with an opener after it, the request is what follows; otherwise it is all
        // of it, rather than a greeting that drops what the operator asked.
        let recognize = Recognizer::new(&["Coast, what is the wake word?"]);
        let events = run(
            detector(
                FakeScorer::with(&[3], 0.9, "ghost_address"),
                &recognize,
                false,
            ),
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert_eq!(events, vec!["heard", "match:ghost|what is the wake word?"]);
        let recognize = Recognizer::new(&["Toast, check the build."]);
        let events = run(
            detector(
                FakeScorer::with(&[3], 0.9, "ghost_address"),
                &recognize,
                false,
            ),
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert_eq!(events, vec!["heard", "match:ghost|Toast, check the build."]);
    }

    #[tokio::test]
    async fn test_each_model_answers_to_its_own_threshold() {
        let recognize = Recognizer::new(&["Ghost, I need you to look at the build."]);
        let events = run(
            Detector {
                scorer: Box::new(FakeScorer::with(&[3], 0.6, "ghost_address")),
                recognize: recognize.recognize(),
                models: vec![
                    hey(),
                    WakeModel {
                        threshold: 0.7,
                        ..address()
                    },
                ],
                verify: true,
                cooldown_secs: 2.0,
                keeper: None,
            },
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(0.4),
            ]),
        )
        .await;
        assert!(events.is_empty());
        assert_eq!(recognize.calls(), 0);
    }

    #[tokio::test]
    async fn test_a_model_can_be_checked_while_the_others_are_not() {
        // "hey ghost" wakes at once; a "Ghost, …" hit waits for Parakeet.
        let recognize = Recognizer::new(&["He goes to the gym every morning."]);
        let events = run(
            Detector {
                scorer: Box::new(FakeScorer::with(&[3], 0.9, "ghost_address")),
                recognize: recognize.recognize(),
                models: vec![
                    hey(),
                    WakeModel {
                        verify: Some(true),
                        ..address()
                    },
                ],
                verify: false,
                cooldown_secs: 2.0,
                keeper: None,
            },
            frames(vec![
                vec![started()],
                audio(2.6),
                vec![stopped()],
                audio(1.0),
            ]),
        )
        .await;
        assert!(events.is_empty()); // checked, and turned down
        assert_eq!(recognize.calls(), 2); // at the pause, then whole
    }

    #[test]
    fn the_first_score_completes_the_window() {
        assert_eq!(FIRST_SCORE, 25);
    }
}
