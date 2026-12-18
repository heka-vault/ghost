//! Words before silence: an open segment read again on a cadence, and the words two
//! successive reads agree on published as stable while the person is still talking.
//!
//! Parakeet has no streaming encoder here: each snapshot reads the audio heard so far (from
//! the trim point on) whole. Two successive snapshots are compared word by word, leaving
//! out the newer one's last word (it may be half said); the prefix they agree on, ignoring
//! case and punctuation and keeping the newer spelling, becomes stable. Stable words are
//! never taken back mid-segment: a later snapshot that reads them differently only adds
//! revisions after them. The segment's final read is the authority: its event (`is_final`)
//! carries the final words and, when they contradict stable words already published,
//! the index of the first one (`retracted_from`), so a consumer that acted on them is told.
//!
//! The final read always goes first ([`FinalTurn`]): a waited read on the model (a
//! segment's final, the wake's check, a dictation piece) preempts a snapshot in flight,
//! the encoder through ONNX Runtime's terminate flag and the decode at its next step, and a
//! snapshot never starts while a final waits. There is one snapshot in flight at most and
//! no queue: a snapshot due while the model is busy is taken at the next frame with the
//! newest audio. A generation counter drops a snapshot's words when the segment has ended,
//! the stage was cancelled or stopped, or the session ended.
//!
//! The same rules as the segment's final words hold for these (CLAUDE.md): they are made
//! only where the stage was asked for them (desktop command mode, dictation's live view),
//! never for the passive wake; logged only under `GHOST_DEBUG_AUDIO`; their `Debug` holds
//! counts, never words; the hold gate and the wake match drop them; they are never stored.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;

use futures::future::BoxFuture;
use ghost_infer::parakeet::Preempt;
use tokio::task::JoinHandle;
use zeroize::Zeroize;

use super::stt::{Recognizer, SAMPLE_RATE, SharedRecognizer, TRAILING_SECS, dithered};

/// One revision of an open segment's words.
#[derive(Clone, Default, PartialEq)]
pub struct PartialWords {
    /// Which segment, increasing per stage.
    pub utterance: u64,
    /// Increasing within the segment; a consumer drops anything not newer than it has.
    pub revision: u32,
    /// Agreed by two successive reads (or the final's): only ever extended mid-segment.
    pub stable: Vec<String>,
    /// The newest read's words after the stable ones; may change at the next revision.
    pub uncertain: Vec<String>,
    /// Seconds of the segment heard when the read was taken (the pre-roll included).
    pub heard_secs: f64,
    /// The segment's final read: `stable` is its words, `uncertain` is empty.
    pub is_final: bool,
    /// On the final event: the first stable word already published that the final read
    /// contradicts (or no longer has). Whatever was prepared from it on must be checked again.
    pub retracted_from: Option<usize>,
    /// What the read took on the model, in seconds (0 for the final event).
    pub read_secs: f64,
}

impl PartialWords {
    /// Stable then uncertain words, as one string.
    pub fn text(&self) -> String {
        self.stable
            .iter()
            .chain(&self.uncertain)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The stable words as one string.
    pub fn stable_text(&self) -> String {
        self.stable.join(" ")
    }
}

impl std::fmt::Debug for PartialWords {
    // What someone said: counts only, never the words.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PartialWords")
            .field("utterance", &self.utterance)
            .field("revision", &self.revision)
            .field("stable", &self.stable.len())
            .field("uncertain", &self.uncertain.len())
            .field("heard_secs", &self.heard_secs)
            .field("is_final", &self.is_final)
            .field("retracted_from", &self.retracted_from)
            .finish()
    }
}

impl Drop for PartialWords {
    fn drop(&mut self) {
        self.stable.zeroize();
        self.uncertain.zeroize();
    }
}

/// A word a snapshot read, with when it was heard when the model says (Parakeet does).
#[derive(Clone, PartialEq)]
pub struct HeardWord {
    pub text: String,
    /// Seconds from the start of the audio read.
    pub span: Option<(f64, f64)>,
}

impl std::fmt::Debug for HeardWord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "HeardWord({} chars, {:?})",
            self.text.chars().count(),
            self.span
        )
    }
}

impl Drop for HeardWord {
    fn drop(&mut self) {
        self.text.zeroize();
    }
}

/// Words compared as the person would hear them: case and punctuation left out.
fn norm(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn same(a: &str, b: &str) -> bool {
    let (a, b) = (norm(a), norm(b));
    if a.is_empty() && b.is_empty() {
        return true;
    }
    a == b
}

/// Seconds before the last stable word's end that a fresh word may start and still be new
/// (one encoder frame and a little).
const SLACK_SECS: f64 = 0.1;
/// At a trim boundary, up to this many leading words that repeat the stable tail are the
/// same words read twice, when they start within `REPEAT_WITHIN_SECS` of its end.
const REPEAT_MOST: usize = 5;
const REPEAT_WITHIN_SECS: f64 = 1.0;

/// Two-pass agreement over one segment's snapshots.
#[derive(Default)]
pub struct Agreement {
    stable: Vec<HeardWord>,
    uncertain: Vec<HeardWord>,
    revision: u32,
}

impl Agreement {
    pub fn revision(&self) -> u32 {
        self.revision
    }

    pub fn stable(&self) -> &[HeardWord] {
        &self.stable
    }

    /// Where a snapshot may start reading: the end of the last stable word, when its time
    /// is known.
    pub fn trim_secs(&self) -> Option<f64> {
        self.stable.last().and_then(|w| w.span).map(|(_, end)| end)
    }

    /// What of a snapshot's words follows the stable ones. `offset` is where the read
    /// audio starts in the segment (its words' spans are shifted by it).
    fn fresh(&self, mut words: Vec<HeardWord>, offset: f64) -> Vec<HeardWord> {
        for w in &mut words {
            if let Some((s, e)) = w.span {
                w.span = Some((s + offset, e + offset));
            }
        }
        if self.stable.is_empty() {
            return words;
        }
        // Untrimmed, and the read still begins with the stable words: what follows them.
        if offset <= 0.0
            && words.len() >= self.stable.len()
            && self
                .stable
                .iter()
                .zip(&words)
                .all(|(s, w)| same(&s.text, &w.text))
        {
            return words.split_off(self.stable.len());
        }
        // By time: what starts after the last stable word ended.
        let timed = words.iter().all(|w| w.span.is_some());
        if let (Some(end), true) = (self.trim_secs(), timed && !words.is_empty()) {
            let mut fresh: Vec<HeardWord> = words
                .into_iter()
                .filter(|w| w.span.is_some_and(|(s, _)| s >= end - SLACK_SECS))
                .collect();
            // The same words read twice across the boundary.
            let most = REPEAT_MOST.min(fresh.len()).min(self.stable.len());
            for k in (1..=most).rev() {
                let tail = &self.stable[self.stable.len() - k..];
                let close = fresh[k - 1]
                    .span
                    .is_some_and(|(s, _)| s < end + REPEAT_WITHIN_SECS);
                if close
                    && tail
                        .iter()
                        .zip(&fresh[..k])
                        .all(|(a, b)| same(&a.text, &b.text))
                {
                    fresh.drain(..k);
                    break;
                }
            }
            return fresh;
        }
        // No times: by count, the read's words past as many as are stable.
        let n = self.stable.len().min(words.len());
        words.split_off(n)
    }

    /// A snapshot's words: true when stable or uncertain changed (a new revision).
    pub fn update(&mut self, words: Vec<HeardWord>, offset: f64) -> bool {
        let fresh = self.fresh(words, offset);
        // The newest last word may be half said: never agreed on.
        let candidates = fresh.len().saturating_sub(1);
        let agreed = self
            .uncertain
            .iter()
            .zip(&fresh[..candidates])
            .take_while(|(a, b)| same(&a.text, &b.text))
            .count();
        let mut fresh = fresh;
        let rest = fresh.split_off(agreed);
        let committed = !fresh.is_empty();
        self.stable.extend(fresh);
        let changed = committed
            || rest.len() != self.uncertain.len()
            || rest
                .iter()
                .zip(&self.uncertain)
                .any(|(a, b)| a.text != b.text);
        self.uncertain = rest;
        if changed {
            self.revision += 1;
        }
        changed
    }

    /// The segment's final words: the index of the first published stable word they
    /// contradict, if any. Stable becomes the final's words.
    pub fn finish(&mut self, words: &[&str]) -> Option<usize> {
        let retracted = self
            .stable
            .iter()
            .enumerate()
            .find(|(i, s)| words.get(*i).is_none_or(|w| !same(&s.text, w)))
            .map(|(i, _)| i);
        self.stable = words
            .iter()
            .map(|w| HeardWord {
                text: (*w).to_string(),
                span: None,
            })
            .collect();
        self.uncertain.clear();
        self.revision += 1;
        retracted
    }

    fn event(&self, utterance: u64, heard_secs: f64, read_secs: f64) -> PartialWords {
        PartialWords {
            utterance,
            revision: self.revision,
            stable: self.stable.iter().map(|w| w.text.clone()).collect(),
            uncertain: self.uncertain.iter().map(|w| w.text.clone()).collect(),
            heard_secs,
            is_final: false,
            retracted_from: None,
            read_secs,
        }
    }
}

// --- the final goes first ----------------------------------------------------------------

/// One model's snapshots in flight and finals waiting.
#[derive(Default)]
pub struct Lane {
    finals: std::sync::atomic::AtomicUsize,
    inflight: Mutex<Vec<Arc<Preempt>>>,
    preempted: AtomicU64,
}

impl Lane {
    /// How many snapshots a final has stopped part-way.
    pub fn preempted(&self) -> u64 {
        self.preempted.load(Ordering::Relaxed)
    }
}

type Lanes = Vec<(Weak<Mutex<dyn Recognizer>>, Arc<Lane>)>;
static LANES: Mutex<Lanes> = Mutex::new(Vec::new());

/// The lane of `model`, one per loaded model.
pub fn lane(model: &SharedRecognizer) -> Arc<Lane> {
    let mut lanes = LANES.lock().unwrap_or_else(|e| e.into_inner());
    lanes.retain(|(w, _)| w.strong_count() > 0);
    let key = Arc::as_ptr(model) as *const ();
    if let Some((_, l)) = lanes.iter().find(|(w, _)| w.as_ptr() as *const () == key) {
        return l.clone();
    }
    let l = Arc::new(Lane::default());
    lanes.push((Arc::downgrade(model), l.clone()));
    l
}

/// A waited read on the model: snapshots in flight are stopped and none starts until it
/// is dropped. Take it before locking the model and hold it through the read.
pub struct FinalTurn(Arc<Lane>);

impl FinalTurn {
    pub fn begin(model: &SharedRecognizer) -> Self {
        let lane = lane(model);
        lane.finals.fetch_add(1, Ordering::SeqCst);
        for p in lane
            .inflight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
        {
            if !p.is_set() {
                lane.preempted.fetch_add(1, Ordering::Relaxed);
            }
            p.preempt();
        }
        Self(lane)
    }
}

impl Drop for FinalTurn {
    fn drop(&mut self) {
        self.0.finals.fetch_sub(1, Ordering::SeqCst);
    }
}

/// One snapshot's read, in the calling (blocking) thread: None when the model is busy, a
/// final waits or arrives, or the read failed. Never waits for the model.
pub fn snapshot_read(
    model: &SharedRecognizer,
    audio: &[f32],
    preempt: &Arc<Preempt>,
) -> Option<Vec<HeardWord>> {
    let lane = lane(model);
    lane.inflight
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(preempt.clone());
    let read = (|| {
        if lane.finals.load(Ordering::SeqCst) > 0 || preempt.is_set() {
            return None;
        }
        let mut guard = match model.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        };
        // A final that arrived between the check and the lock goes first.
        if lane.finals.load(Ordering::SeqCst) > 0 || preempt.is_set() {
            return None;
        }
        let audio = zeroize::Zeroizing::new(dithered(audio));
        guard.transcribe_words(&audio, preempt).ok().flatten()
    })();
    lane.inflight
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|p| !Arc::ptr_eq(p, preempt));
    read
}

// --- the snapshots of one stage ----------------------------------------------------------

/// How often and how much a stage reads an open segment again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartialConfig {
    /// Seconds of the segment heard between snapshots.
    pub every_secs: f64,
    /// The first snapshot once this much of the segment is heard (pre-roll included).
    pub first_secs: f64,
    /// Read from the trim point on once the audio after it is longer than this.
    pub trim_after_secs: f64,
    /// How much before the trim point a trimmed read starts, for the model's context.
    pub lead_secs: f64,
}

impl Default for PartialConfig {
    /// Chosen on the workstation's CPU (docs/benchmarks/2026-12-15-partial-words.md).
    fn default() -> Self {
        Self {
            every_secs: 0.4,
            first_secs: 1.4,
            trim_after_secs: 3.0,
            lead_secs: 0.5,
        }
    }
}

/// Where a stage's partial words go. Called in order, with the stage's lock held, so a
/// final event is never overtaken by a snapshot's.
pub type PartialSink = Arc<dyn Fn(PartialWords) -> BoxFuture<'static, ()> + Send + Sync>;

struct Shared {
    agreement: Agreement,
    utterance: u64,
    /// Seconds of the segment where the next read starts (0 untrimmed).
    trim_secs: f64,
}

/// A stage's snapshots of its open segment.
pub struct Snapshots {
    model: SharedRecognizer,
    config: PartialConfig,
    sink: PartialSink,
    shared: Arc<tokio::sync::Mutex<Shared>>,
    generation: Arc<AtomicU64>,
    task: Option<JoinHandle<()>>,
    preempt: Option<Arc<Preempt>>,
    /// The last snapshot found the model busy: take the next frame.
    retry: Arc<AtomicBool>,
    next_secs: f64,
    open: bool,
    utterance: u64,
    /// Snapshots run and skipped, for the measurements.
    pub stats: Arc<SnapshotStats>,
}

#[derive(Default, Debug)]
pub struct SnapshotStats {
    pub launched: AtomicU64,
    pub read: AtomicU64,
    pub empty: AtomicU64,
    pub stale: AtomicU64,
    pub published: AtomicU64,
    /// Model seconds spent on snapshots, in microseconds.
    pub model_us: AtomicU64,
    /// Audio seconds read by snapshots, in milliseconds.
    pub audio_ms: AtomicU64,
    /// Snapshots still in flight when their segment ended or was cancelled: stopped.
    pub stopped: AtomicU64,
}

impl Snapshots {
    pub fn new(model: SharedRecognizer, config: PartialConfig, sink: PartialSink) -> Self {
        Self {
            model,
            config,
            sink,
            shared: Arc::new(tokio::sync::Mutex::new(Shared {
                agreement: Agreement::default(),
                utterance: 0,
                trim_secs: 0.0,
            })),
            generation: Arc::new(AtomicU64::new(0)),
            task: None,
            preempt: None,
            retry: Arc::new(AtomicBool::new(false)),
            next_secs: 0.0,
            open: false,
            utterance: 0,
            stats: Arc::new(SnapshotStats::default()),
        }
    }

    pub fn config(&self) -> PartialConfig {
        self.config
    }

    /// A segment opened.
    pub async fn begin(&mut self) {
        self.stop_inflight();
        let mut s = self.shared.lock().await;
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.utterance += 1;
        s.utterance = self.utterance;
        s.agreement = Agreement::default();
        s.trim_secs = 0.0;
        drop(s);
        self.open = true;
        self.next_secs = self.config.first_secs;
        self.retry.store(false, Ordering::SeqCst);
    }

    /// The open segment so far (`segment`, 16 kHz from its first sample): a snapshot when
    /// one is due and none is in flight.
    pub fn tick(&mut self, segment: &[i16]) {
        if !self.open {
            return;
        }
        let heard = segment.len() as f64 / f64::from(SAMPLE_RATE);
        let retry = self.retry.load(Ordering::SeqCst);
        if heard < self.next_secs && !retry {
            return;
        }
        if self.task.as_ref().is_some_and(|t| !t.is_finished()) {
            return; // newest wins: taken at the next frame once this one is back
        }
        let Ok(mut shared) = self.shared.try_lock() else {
            return;
        };
        // Long speech: read from the end of the last stable word on (less `lead_secs`),
        // so a snapshot costs what the words since cost, not the whole segment.
        if heard - shared.trim_secs > self.config.trim_after_secs
            && let Some(t) = shared.agreement.trim_secs()
            && t > shared.trim_secs
        {
            shared.trim_secs = t;
        }
        let trim = shared.trim_secs;
        drop(shared);
        let start_secs = (trim - self.config.lead_secs).max(0.0);
        let start = ((start_secs * f64::from(SAMPLE_RATE)) as usize).min(segment.len());
        let offset = start as f64 / f64::from(SAMPLE_RATE);
        // A copy of what was said (a dictation's too): wiped when the read is done.
        let mut audio = zeroize::Zeroizing::new(ghost_infer::audio::to_f32(&segment[start..]));
        audio.extend(std::iter::repeat_n(
            0.0f32,
            (TRAILING_SECS * f64::from(SAMPLE_RATE)) as usize,
        ));
        self.next_secs = heard + self.config.every_secs;
        self.retry.store(false, Ordering::SeqCst);
        let preempt = Arc::new(Preempt::new());
        self.preempt = Some(preempt.clone());
        let generation = self.generation.load(Ordering::SeqCst);
        let (model, gen_now, shared, sink, retry, stats) = (
            self.model.clone(),
            self.generation.clone(),
            self.shared.clone(),
            self.sink.clone(),
            self.retry.clone(),
            self.stats.clone(),
        );
        stats.launched.fetch_add(1, Ordering::Relaxed);
        let audio_ms = (audio.len() as u64 * 1000) / u64::from(SAMPLE_RATE);
        self.task = Some(tokio::spawn(async move {
            let read = tokio::task::spawn_blocking(move || {
                let began = Instant::now();
                let words = snapshot_read(&model, &audio, &preempt);
                (words, began.elapsed().as_secs_f64())
            })
            .await;
            let Ok((words, took)) = read else { return };
            let Some(words) = words else {
                if gen_now.load(Ordering::SeqCst) == generation {
                    retry.store(true, Ordering::SeqCst);
                }
                stats.empty.fetch_add(1, Ordering::Relaxed);
                return;
            };
            stats.read.fetch_add(1, Ordering::Relaxed);
            stats
                .model_us
                .fetch_add((took * 1e6) as u64, Ordering::Relaxed);
            stats.audio_ms.fetch_add(audio_ms, Ordering::Relaxed);
            let mut s = shared.lock().await;
            if gen_now.load(Ordering::SeqCst) != generation {
                stats.stale.fetch_add(1, Ordering::Relaxed);
                return;
            }
            if s.agreement.update(words, offset) {
                let event = s.agreement.event(s.utterance, heard, took);
                // Counts only: a dictation's words never reach even the debug log.
                super::stt::debug_audio(|| {
                    format!(
                        "partial r{}: {} stable, {} uncertain ({took:.2}s)",
                        event.revision,
                        event.stable.len(),
                        event.uncertain.len()
                    )
                });
                stats.published.fetch_add(1, Ordering::Relaxed);
                sink(event).await;
            }
        }));
    }

    fn stop_inflight(&mut self) {
        let running = self.task.as_ref().is_some_and(|t| !t.is_finished());
        if let Some(p) = self.preempt.take() {
            if running && !p.is_set() {
                self.stats.stopped.fetch_add(1, Ordering::Relaxed);
            }
            p.preempt();
        }
        if let Some(t) = self.task.take() {
            t.abort();
        }
    }

    /// The segment ended: a snapshot in flight is stopped and its words dropped. Before the
    /// final read, so the final takes the model at once.
    pub async fn end(&mut self) {
        let s = self.shared.lock().await;
        self.generation.fetch_add(1, Ordering::SeqCst);
        drop(s);
        self.stop_inflight();
    }

    /// The final event of the segment that ended, with its final words: None when no
    /// snapshot was published for it (nothing to close for a consumer).
    pub async fn finish(&mut self, words: &str, heard_secs: f64) -> Option<PartialWords> {
        if !std::mem::take(&mut self.open) {
            return None;
        }
        let mut s = self.shared.lock().await;
        if s.agreement.revision() == 0 {
            return None;
        }
        let words: Vec<&str> = words.split_whitespace().collect();
        let retracted = s.agreement.finish(&words);
        let mut event = s.agreement.event(s.utterance, heard_secs, 0.0);
        event.is_final = true;
        event.retracted_from = retracted;
        Some(event)
    }

    /// Cancelled, stopped, the session over: nothing in flight publishes.
    pub fn cancel(&mut self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.open = false;
        self.stop_inflight();
    }

    /// The final event goes out through the sink (in order behind any snapshot's).
    pub async fn publish(&self, event: PartialWords) {
        let _s = self.shared.lock().await;
        (self.sink)(event).await;
    }
}

impl Drop for Snapshots {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<HeardWord> {
        text.split_whitespace()
            .map(|w| HeardWord {
                text: w.into(),
                span: None,
            })
            .collect()
    }

    fn timed(spec: &[(&str, f64, f64)]) -> Vec<HeardWord> {
        spec.iter()
            .map(|(w, s, e)| HeardWord {
                text: (*w).into(),
                span: Some((*s, *e)),
            })
            .collect()
    }

    fn texts(w: &[HeardWord]) -> String {
        w.iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn stable_words_are_what_two_successive_reads_agree_on_less_the_newest_last_word() {
        // Successive snapshot texts -> (stable, uncertain) after each.
        type Case<'a> = (&'a str, &'a [&'a str], &'a [(&'a str, &'a str)]);
        let cases: &[Case] = &[
            (
                "growing speech",
                &["open", "open the", "open the fi", "open the file menu"],
                &[
                    ("", "open"),
                    ("open", "the"),
                    ("open the", "fi"),
                    ("open the", "file menu"),
                ],
            ),
            (
                "case and punctuation are the same word; the newer spelling is kept",
                &["click save", "Click Save,", "click save as"],
                &[("", "click save"), ("Click", "Save,"), ("Click save", "as")],
            ),
            (
                "a lone last word waits for speech after it",
                &["stop", "stop"],
                &[("", "stop"), ("", "stop")],
            ),
            (
                "a disagreement after stable words only adds revisions",
                &[
                    "send it to bob",
                    "send it to rob now",
                    "send it to rob now please",
                ],
                &[
                    ("", "send it to bob"),
                    ("send it to", "rob now"),
                    ("send it to rob now", "please"),
                ],
            ),
            (
                "a read that drops a stable word cannot take it back",
                &["go back two", "go back two pages", "go back pages"],
                &[
                    ("", "go back two"),
                    ("go back two", "pages"),
                    ("go back two", ""),
                ],
            ),
        ];
        for (name, reads, want) in cases {
            let mut a = Agreement::default();
            for (i, (read, (stable, uncertain))) in reads.iter().zip(want.iter()).enumerate() {
                a.update(words(read), 0.0);
                assert_eq!(
                    (texts(&a.stable), texts(&a.uncertain)),
                    (stable.to_string(), uncertain.to_string()),
                    "{name}: after read {i} {read:?}"
                );
            }
        }
    }

    #[test]
    fn revisions_increase_only_on_change_and_the_final_says_what_it_contradicts() {
        let mut a = Agreement::default();
        assert!(a.update(words("open the"), 0.0));
        assert_eq!(a.revision(), 1);
        assert!(
            a.update(words("open the"), 0.0),
            "agreeing on \"open\" is a revision"
        );
        assert!(
            !a.update(words("open the"), 0.0),
            "the same read again is none"
        );
        assert_eq!(a.revision(), 2);
        // final -> retracted_from
        let cases: &[(&str, Option<usize>)] = &[
            ("open the file", None),
            ("Open the.", None),
            ("open a file", Some(1)),
            ("open", Some(1)),
            ("", Some(0)),
        ];
        for (final_, want) in cases {
            let mut b = Agreement::default();
            b.update(words("open the"), 0.0);
            b.update(words("open the file"), 0.0);
            assert_eq!(texts(&b.stable), "open the");
            let r = b.revision();
            let fw: Vec<&str> = final_.split_whitespace().collect();
            assert_eq!(b.finish(&fw), *want, "final {final_:?}");
            assert_eq!(texts(&b.stable), fw.join(" "), "final {final_:?}");
            assert!(b.uncertain.is_empty());
            assert_eq!(b.revision(), r + 1, "final {final_:?}");
        }
    }

    #[test]
    fn a_trimmed_read_is_placed_by_time_and_repeats_at_the_boundary_are_dropped() {
        let mut a = Agreement::default();
        a.update(
            timed(&[("open", 0.2, 0.5), ("the", 0.6, 0.7), ("file", 0.8, 1.1)]),
            0.0,
        );
        a.update(
            timed(&[
                ("open", 0.2, 0.5),
                ("the", 0.6, 0.7),
                ("file", 0.8, 1.1),
                ("menu", 1.2, 1.5),
            ]),
            0.0,
        );
        assert_eq!(texts(&a.stable), "open the file");
        assert_eq!(a.trim_secs(), Some(1.1));
        // (read from offset 0.6, in its own time) -> (stable, uncertain)
        type Case<'a> = (&'a str, &'a [(&'a str, f64, f64)], &'a str, &'a str);
        let cases: &[Case] = &[
            (
                "the boundary's word read again is not new",
                &[("file", 0.2, 0.5), ("menu", 0.6, 0.9), ("now", 1.0, 1.2)],
                "open the file menu",
                "now",
            ),
            (
                "a word before the trim point is left out",
                &[("the", 0.0, 0.1), ("menu", 0.6, 0.9), ("bar", 1.0, 1.2)],
                "open the file menu",
                "bar",
            ),
        ];
        for (name, read, stable, uncertain) in cases {
            let mut b = Agreement {
                stable: a.stable.clone(),
                uncertain: a.uncertain.clone(),
                revision: a.revision,
            };
            b.update(timed(read), 0.6);
            assert_eq!(
                (texts(&b.stable), texts(&b.uncertain)),
                (stable.to_string(), uncertain.to_string()),
                "{name}"
            );
        }
    }

    #[test]
    // PartialWords wipes its words on drop, so it has no struct-update syntax.
    #[allow(clippy::field_reassign_with_default)]
    fn partial_words_never_show_their_words_in_debug() {
        let mut p = PartialWords::default();
        p.stable = vec!["my".into(), "password".into()];
        p.uncertain = vec!["hunter2".into()];
        let d = format!("{p:?}");
        for w in ["my", "password", "hunter2"] {
            assert!(!d.contains(w), "{d}");
        }
        assert_eq!(p.text(), "my password hunter2");
        let h = HeardWord {
            text: "hunter2".into(),
            span: None,
        };
        assert!(!format!("{h:?}").contains("hunter2"));
    }
}
