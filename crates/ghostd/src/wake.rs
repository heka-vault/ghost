//! Wake detection (`ghostd.wake` and `ghost_voice.wake`'s listener).
//!
//! Passive state: microphone frames stay on this machine. [`SpokenWakeDetector`] runs the
//! passive listener: by transcript (the default, ADR 0010: local VAD and Parakeet, every
//! transcript without a wake phrase dropped), or by the trained "hey ghost" detector with
//! Parakeet checking its hits (`GHOST_WAKE_MODE=onnx`, ADR 0025). [`FileWakeDetector`] is
//! the development trigger: `ghostd wake` (or SIGUSR1); every mode honours it.
//!
//! [`WakeListener`] runs a fresh passive pipeline each time `wait()` is called, until a
//! phrase matches: the capture, the VAD, then Parakeet and the phrase matcher, or the
//! detector. Everything is rebuilt per wait, and the microphone is released before the
//! session opens it. Passive transcripts end at the matcher. After explicit desktop
//! entry the same listener feeds final local utterances to the coordinator instead,
//! with no detector, wake takes or conversation forwarding.
//!
//! `wait()` returns what the operator said after the wake phrase, or `None`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use ghost_infer::wake::{ADDRESS_MODEL_GLOB, DEFAULT_MODEL_NAME, WakeMatch, match_wake};
use ghost_infer::{VadAnalyzer, VadParams, VadState};
use ghost_voice::VoiceSettings;
use ghost_voice::debug;
use ghost_voice::frames::{Audio, Direction, Frame, Out, Stage};
pub use ghost_voice::partial::{PartialConfig, PartialWords};
use ghost_voice::pipeline::Pipeline;
use ghost_voice::transport::MediaIn;
use ghost_voice::wakeword::{
    DETECTOR_PHRASE, Detector, DetectorWakeProcessor, OnCheck, OnHeard, OnMatch, OnWakeTiming,
    Recognize, Scorer, WakeTiming,
};
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{error, info};

use crate::config::GhostdSettings;

/// The manual trigger's file in the runtime dir.
pub const WAKE_FILE: &str = "wake";
/// How often the file trigger looks for its file.
pub const FILE_POLL: Duration = Duration::from_millis(200);
/// A pipeline that ended on its own is rebuilt after this, doubling up to `BACKOFF_MAX`.
pub const BACKOFF: Duration = Duration::from_secs(1);
pub const BACKOFF_MAX: Duration = Duration::from_secs(30);
/// How long `stop` waits for the passive pipeline's stages to finish; past it the
/// pipeline's run is aborted (#195).
pub const STOP_WAIT: Duration = Duration::from_secs(5);

fn lock<T: ?Sized>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// --- an asyncio.Event -------------------------------------------------------------------

/// `asyncio.Event`: set, cleared, waited on by any number of tasks; a wait after a set
/// returns at once.
#[derive(Default)]
pub struct Event {
    set: AtomicBool,
    notify: Notify,
}

impl Event {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&self) {
        self.set.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn clear(&self) {
        self.set.store(false, Ordering::SeqCst);
    }

    pub fn is_set(&self) -> bool {
        self.set.load(Ordering::SeqCst)
    }

    pub async fn wait(&self) {
        loop {
            if self.is_set() {
                return;
            }
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.is_set() {
                return;
            }
            notified.await;
        }
    }
}

// --- the detectors ---------------------------------------------------------------------

/// Only the local speech detector can turn a wake into a note. A manual trigger
/// may supply identical words, but those are always a conversation.
#[derive(Debug, PartialEq, Eq)]
pub enum PassiveWake {
    /// The manual trigger (the wake file, SIGUSR1, the tray's Wake, `/wake`, a typed turn),
    /// with any words it carried. Never a spoken command and never an answer (ADR 0081).
    Session(Option<String>),
    /// The local speech detector heard Ghost's name, with the words said after it, and they
    /// are not a dictation opening. A session as before unless spoken commands go to T3 Code
    /// (`voice_bridge`).
    Spoken(Option<String>),
    /// A spoken dictation: a note ("write this down for me") or dictation into the field
    /// that has the keyboard ("dictate this for me"), with the words said after it.
    Note(ghost_voice::wakeword::Spoken, zeroize::Zeroizing<String>),
}

impl PassiveWake {
    fn spoken(words: String) -> Self {
        if let Some((kind, first)) = ghost_voice::wakeword::dictation_opening(&words) {
            Self::Note(kind, zeroize::Zeroizing::new(first.to_owned()))
        } else {
            Self::Spoken((!words.is_empty()).then_some(words))
        }
    }
}

/// What the passive loop waits on: the wake, with any words spoken after it.
#[async_trait]
pub trait WakeDetector: Send + Sync {
    /// Before a wait: forget a trigger from before (a file touched during a session),
    /// so what arrives from now on counts. The loop arms before it says it is passive.
    fn arm(&self) {}
    /// Return when the wake word fires, with any words spoken after it.
    async fn wait(&self) -> Option<String>;
    async fn wait_passive(&self) -> PassiveWake {
        PassiveWake::Session(self.wait().await)
    }
    /// Release the microphone: after a `wait` that was dropped (the loop chose something
    /// else) the pipeline may still be running.
    async fn stop(&self);
    fn close(&self);
}

/// The manual trigger: the wake file, SIGUSR1, or `trigger()` from the control API
/// (optionally with words to treat as the first turn).
pub struct FileWakeDetector {
    path: PathBuf,
    event: Event,
    text: Mutex<Option<String>>,
}

impl FileWakeDetector {
    /// `path` is the wake file; SIGUSR1 is watched by a task of its own (a runtime is
    /// needed) and ignored where the signal can't be registered.
    pub fn new(path: impl Into<PathBuf>) -> Arc<Self> {
        let this = Arc::new(Self {
            path: path.into(),
            event: Event::new(),
            text: Mutex::new(None),
        });
        if let Ok(mut usr1) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined1())
        {
            let weak = Arc::downgrade(&this);
            tokio::spawn(async move {
                while usr1.recv().await.is_some() {
                    let Some(d) = weak.upgrade() else { break };
                    d.event.set();
                }
            });
        }
        this
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn trigger(&self, text: Option<String>) {
        *lock(&self.text) = text;
        self.event.set();
    }

    /// Forget a trigger from before: the file, the event and its words.
    pub fn arm(&self) {
        let _ = std::fs::remove_file(&self.path);
        self.event.clear();
        *lock(&self.text) = None;
    }

    /// Until the file appears, the signal arrives or `trigger` is called (since `arm`).
    pub async fn wait(&self) -> Option<String> {
        while !self.event.is_set() {
            if self.path.exists() {
                let _ = std::fs::remove_file(&self.path);
                return None;
            }
            let _ = tokio::time::timeout(FILE_POLL, self.event.wait()).await;
        }
        lock(&self.text).take()
    }

    pub fn close(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[async_trait]
impl WakeDetector for FileWakeDetector {
    fn arm(&self) {
        FileWakeDetector::arm(self);
    }

    async fn wait(&self) -> Option<String> {
        FileWakeDetector::wait(self).await
    }

    async fn stop(&self) {}

    fn close(&self) {
        FileWakeDetector::close(self);
    }
}

/// The passive listener hears the wake phrase; the file/SIGUSR1 trigger still works
/// alongside. `on_heard` runs when the trained detector has decided, before the operator
/// finishes speaking (the early chime); transcript wake never calls it.
pub struct SpokenWakeDetector {
    listener: Arc<WakeListener>,
    manual: Arc<FileWakeDetector>,
    on_heard: Option<OnHeard>,
}

impl SpokenWakeDetector {
    pub fn new(
        listener: Arc<WakeListener>,
        manual: Arc<FileWakeDetector>,
        on_heard: Option<OnHeard>,
    ) -> Self {
        Self {
            listener,
            manual,
            on_heard,
        }
    }
}

#[async_trait]
impl WakeDetector for SpokenWakeDetector {
    fn arm(&self) {
        self.manual.arm();
    }

    async fn wait(&self) -> Option<String> {
        self.next().await.1
    }

    async fn wait_passive(&self) -> PassiveWake {
        match self.next().await {
            (true, Some(words)) => PassiveWake::spoken(words),
            (true, None) => PassiveWake::Spoken(None),
            (false, words) => PassiveWake::Session(words),
        }
    }

    async fn stop(&self) {
        self.listener.stop().await;
    }

    fn close(&self) {
        self.manual.close();
    }
}

impl SpokenWakeDetector {
    async fn next(&self) -> (bool, Option<String>) {
        let spoken = self.listener.wait(self.on_heard.clone());
        let manual = self.manual.wait();
        tokio::pin!(spoken);
        tokio::pin!(manual);
        let out = tokio::select! {
            m = &mut spoken => (true, (!m.remainder.is_empty()).then_some(m.remainder)),
            t = &mut manual => (false, t),
        };
        // Whether a phrase matched or the file fired: release the microphone before
        // anything else runs.
        self.listener.stop().await;
        out
    }
}

// --- the passive pipeline's stages ------------------------------------------------------

/// The passive pipeline's source: the microphone's frames go in; when the source closes
/// (the device vanished) the pipeline ends, so the listener rebuilds it.
struct PassiveInput {
    media: Option<Box<dyn MediaIn>>,
    token: CancellationToken,
    task: Option<JoinHandle<()>>,
    /// Heard after the wake's own words, before this capture opened: played
    /// first, so the first words in desktop mode are not lost (`Handover`).
    replay: Vec<Audio>,
}

#[async_trait]
impl Stage for PassiveInput {
    fn name(&self) -> &'static str {
        "audio_in"
    }

    async fn started(&mut self, out: &Out) {
        let Some(mut media) = self.media.take() else {
            return;
        };
        let out = out.clone();
        let token = self.token.clone();
        let replay = std::mem::take(&mut self.replay);
        self.task = Some(tokio::spawn(async move {
            for frame in replay {
                if token.is_cancelled() {
                    break;
                }
                out.push(Frame::AudioIn(frame)).await;
            }
            loop {
                let frame = tokio::select! {
                    biased;
                    _ = token.cancelled() => break,
                    f = media.next_frame() => f,
                };
                match frame {
                    Some(frame) => out.push(Frame::AudioIn(frame)).await,
                    None => {
                        out.push(Frame::End).await;
                        break;
                    }
                }
            }
            media.close();
        }));
    }

    async fn process(&mut self, frame: Frame, direction: Direction, out: &Out) {
        if direction == Direction::Up {
            return;
        }
        if matches!(frame, Frame::End | Frame::Cancel)
            && let Some(t) = self.task.take()
        {
            // Awaited, so the capture is closed (dropped with the task) before the
            // pipeline says it is done and a session opens its own input (ADR 0064).
            t.abort();
            let _ = t.await;
        }
        out.forward(frame, direction).await;
    }

    async fn stopped(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
            let _ = t.await;
        }
    }
}

/// What the wake's pipeline heard after the wake's own words: the audio since
/// the speech detector last heard speech end, at most `HANDOVER_MOST` frames,
/// in memory only. When the wake was the entry to desktop mode it is handed to
/// the desktop's first capture, which plays it before the live microphone, so
/// words said while the wake was read and the capture changed are heard (ADR
/// 0082 as amended: every word in Ghost Desktop is for Ghost). Otherwise it is
/// dropped when the wake's pipeline stops. Never written anywhere.
#[derive(Default)]
struct Handover {
    recording: Option<std::collections::VecDeque<Audio>>,
    taken: Option<(tokio::time::Instant, Vec<Audio>)>,
}

/// Five seconds of 20 ms frames.
const HANDOVER_MOST: usize = 250;
/// A hand-over older than this is never played.
const HANDOVER_FOR: Duration = Duration::from_secs(3);

/// Records the audio after each end of speech into the hand-over.
struct Tail(Arc<Mutex<Handover>>);

#[async_trait]
impl Stage for Tail {
    fn name(&self) -> &'static str {
        "tail"
    }

    async fn process(&mut self, frame: Frame, direction: Direction, out: &Out) {
        if direction == Direction::Down {
            let mut h = lock(&self.0);
            match &frame {
                Frame::VadStopped { .. } => h.recording = Some(Default::default()),
                Frame::AudioIn(a) => {
                    if let Some(r) = h.recording.as_mut() {
                        if r.len() == HANDOVER_MOST {
                            r.pop_front();
                        }
                        r.push_back(a.clone());
                    }
                }
                _ => {}
            }
        }
        out.forward(frame, direction).await;
    }
}

/// A stage dropped without `stopped` (its task aborted) still closes the capture: the
/// reader would otherwise read the microphone into a dead pipeline for good, its
/// live-capture token held (#195, ADR 0077).
impl Drop for PassiveInput {
    fn drop(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
    }
}

fn epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Silero on the passive audio: `VadStarted` before the frame that began the speech,
/// `VadStopped` after the one that ended it, the same order as a session's STT stage.
/// Without a model (none loaded) nothing is said and the audio passes through.
pub struct VadStage {
    vad: Option<VadAnalyzer>,
    params: VadParams,
    speaking: bool,
}

impl VadStage {
    pub fn new(vad: Option<VadAnalyzer>, params: VadParams) -> Self {
        Self {
            vad,
            params,
            speaking: false,
        }
    }
}

#[async_trait]
impl Stage for VadStage {
    fn name(&self) -> &'static str {
        "vad"
    }

    async fn process(&mut self, frame: Frame, direction: Direction, out: &Out) {
        if direction == Direction::Down
            && let Frame::AudioIn(audio) = &frame
            && let Some(vad) = &mut self.vad
        {
            let after = vad.analyze(&audio.samples, epoch()).unwrap_or(vad.state());
            if ghost_voice::meter::is_open() {
                ghost_voice::meter::frame(
                    ghost_voice::meter::Source::Passive,
                    &audio.samples,
                    after == VadState::Speaking || (self.speaking && after != VadState::Quiet),
                    None,
                );
            }
            if !self.speaking && after == VadState::Speaking {
                self.speaking = true;
                debug::audio(|| "passive: speech started".to_string());
                out.push(Frame::VadStarted {
                    start_secs: self.params.start_secs,
                })
                .await;
            }
            let stopped = self.speaking && after == VadState::Quiet;
            out.forward(frame, direction).await;
            if stopped {
                self.speaking = false;
                debug::audio(|| "passive: speech stopped, transcribing".to_string());
                out.push(Frame::VadStopped {
                    stop_secs: self.params.stop_secs,
                })
                .await;
            }
            return;
        }
        out.forward(frame, direction).await;
    }
}

/// Last stage of the passive pipeline in transcript mode. Transcripts end here.
pub struct WakeMatchStage {
    phrases: Vec<String>,
    on_match: OnMatch,
    fuzzy: f64,
}

impl WakeMatchStage {
    pub fn new(phrases: Vec<String>, on_match: OnMatch, fuzzy: f64) -> Self {
        Self {
            phrases,
            on_match,
            fuzzy,
        }
    }
}

#[async_trait]
impl Stage for WakeMatchStage {
    fn name(&self) -> &'static str {
        "wake_match"
    }

    async fn process(&mut self, frame: Frame, direction: Direction, out: &Out) {
        match &frame {
            Frame::Transcript(text) | Frame::Interim(text) if direction == Direction::Down => {
                if let Some(m) = match_wake(text, &self.phrases, self.fuzzy) {
                    (self.on_match)(m).await;
                } else {
                    debug::audio(|| "passive: no wake phrase".into());
                }
                // transcripts are never forwarded or kept
            }
            Frame::AudioIn(_) => {} // passive audio ends here too
            // The passive pipeline makes none; were one to come, it ends here unread.
            Frame::Partial(_) => {}
            _ => out.forward(frame, direction).await,
        }
    }
}

/// One completed local segment. Keep the onset so an echo or an answer
/// started before a menu was offered cannot become a command after a slow read.
pub(crate) struct Utterance {
    pub words: zeroize::Zeroizing<String>,
    pub began: tokio::time::Instant,
    pub endpoint: tokio::time::Instant,
    pub recognized: tokio::time::Instant,
}

/// The open segment's words while the person talks (`ghost_voice::partial`), newest
/// only: each revision carries every stable word, so one missed is no loss. `None` until
/// the first. The final event (`is_final`) follows the segment's [`Utterance`].
pub(crate) type PartialWatch = watch::Receiver<Option<PartialWords>>;

enum ListenFor {
    Wake(OnMatch),
    Commands(
        mpsc::Sender<Utterance>,
        Option<(watch::Sender<Option<PartialWords>>, PartialConfig)>,
    ),
}

struct Commands {
    tx: mpsc::Sender<Utterance>,
    /// Partial words go here and nowhere else: never forwarded, logged or kept.
    partials: Option<watch::Sender<Option<PartialWords>>>,
    began: Option<tokio::time::Instant>,
    endpoint: Option<tokio::time::Instant>,
}

#[async_trait]
impl Stage for Commands {
    fn name(&self) -> &'static str {
        "desktop_commands"
    }

    async fn process(&mut self, frame: Frame, direction: Direction, out: &Out) {
        if direction != Direction::Down {
            return;
        }
        let now = tokio::time::Instant::now();
        match frame {
            Frame::VadStarted { .. } => {
                self.began = Some(now);
                self.endpoint = None;
                // An onset: an empty revision, so the desktop can refresh what
                // it sees while the person is still speaking. No words.
                if let Some(w) = &self.partials {
                    w.send_replace(Some(PartialWords {
                        utterance: 0,
                        revision: 0,
                        stable: Vec::new(),
                        uncertain: Vec::new(),
                        heard_secs: 0.0,
                        is_final: false,
                        retracted_from: None,
                        read_secs: 0.0,
                    }));
                }
            }
            Frame::VadStopped { .. } => self.endpoint = Some(now),
            Frame::Transcript(words) => {
                let _ = self
                    .tx
                    .send(Utterance {
                        words: zeroize::Zeroizing::new(words),
                        began: self.began.take().unwrap_or(now),
                        endpoint: self.endpoint.take().unwrap_or(now),
                        recognized: now,
                    })
                    .await;
            }
            Frame::Partial(p) => {
                if let Some(w) = &self.partials {
                    w.send_replace(Some(p));
                }
            }
            Frame::AudioIn(_) | Frame::Interim(_) | Frame::EarlyTranscript(_) => {}
            _ => out.forward(frame, direction).await,
        }
    }
}

// --- the listener -----------------------------------------------------------------------

/// Where the passive pipeline's audio comes from: `ghost.mic` through `ghost_audio`, or a
/// test's device. Built per pipeline, so the microphone is released between waits.
pub type MediaFactory = Arc<dyn Fn() -> Result<Box<dyn MediaIn>, String> + Send + Sync>;
/// The speech-to-text stage for transcript mode, over the VAD's parameters: Parakeet on the
/// models the daemon loaded, or a fake.
pub type SttFactory = Arc<dyn Fn(VadParams) -> Box<dyn Stage> + Send + Sync>;
/// The same over a snapshot cadence: a stage that also sends the open segment's words as
/// `Frame::Partial` (desktop command mode only, never the wake).
pub type PartialSttFactory = Arc<dyn Fn(VadParams, PartialConfig) -> Box<dyn Stage> + Send + Sync>;
/// Silero for one pipeline, or None (no file: the tests that don't feed audio).
pub type VadFactory = Arc<dyn Fn(VadParams) -> Option<VadAnalyzer> + Send + Sync>;

/// The trained detectors' parts, shared across every pipeline the listener builds (the
/// scorer's sessions are loaded once).
#[derive(Clone)]
pub struct DetectorSpec {
    pub scorer: Arc<Mutex<dyn Scorer>>,
    pub recognize: Recognize,
    pub models: Vec<ghost_infer::WakeModel>,
    pub verify: bool,
    pub cooldown_secs: f64,
    /// Kept wake takes (ADR 0065): each decided hit's audio, when the operator keeps them.
    pub keeper: Option<Arc<dyn ghost_voice::wakeword::TakeKeeper>>,
}

/// The listener's view of a shared scorer.
struct SharedScorer(Arc<Mutex<dyn Scorer>>);

impl Scorer for SharedScorer {
    fn score(&mut self, window: &[i16]) -> ghost_infer::Result<Vec<(String, f32)>> {
        lock(&self.0).score(window)
    }
}

impl DetectorSpec {
    fn detector(&self) -> Detector {
        Detector {
            scorer: Box::new(SharedScorer(self.scorer.clone())),
            recognize: self.recognize.clone(),
            models: self.models.clone(),
            verify: self.verify,
            cooldown_secs: self.cooldown_secs,
            keeper: self.keeper.clone(),
        }
    }
}

/// One passive pipeline, built and not yet run: what the tests look at.
pub struct Built {
    pub pipeline: Pipeline,
    pub token: CancellationToken,
    /// The VAD's parameters: the listener's own stop, longer than a session's.
    pub vad_params: VadParams,
    pub stage_names: Vec<&'static str>,
}

struct Running {
    token: CancellationToken,
    done: watch::Receiver<bool>,
    /// The pipeline's run, kept so a run that misses its stop is aborted, not left behind.
    task: JoinHandle<()>,
}

/// The passive listener: a fresh pipeline each `wait`, until a phrase matches.
pub struct WakeListener {
    settings: Arc<VoiceSettings>,
    stt_factory: SttFactory,
    /// For command mode's partial words; without it command mode has finals only.
    partial_stt: Mutex<Option<PartialSttFactory>>,
    vad_factory: VadFactory,
    media_factory: MediaFactory,
    phrases: Mutex<Vec<String>>,
    fuzzy: Mutex<f64>,
    detector: Option<DetectorSpec>,
    on_heard: Mutex<Option<OnHeard>>,
    /// Each check of a hit, as numbers (the microphone's health, ADR 0064).
    on_check: Mutex<Option<OnCheck>>,
    /// Each wake's timing, woken or refused (#197).
    on_timing: Mutex<Option<OnWakeTiming>>,
    /// Run once, the first time a pipeline runs: the daemon's start is listening (#197).
    on_running: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    running: Mutex<Option<Running>>,
    builds: AtomicUsize,
    backoff: Duration,
    stop_wait: Duration,
    /// Set by `reopen`: the pipeline that ends next was stopped on purpose; rebuild it at
    /// once (a fresh capture) rather than after a failure's backoff.
    reopening: AtomicBool,
    /// Audio after the wake's words, for desktop mode's first capture.
    handover: Arc<Mutex<Handover>>,
    #[cfg(test)]
    handover_off: AtomicBool,
}

impl WakeListener {
    pub fn new(
        settings: Arc<VoiceSettings>,
        stt_factory: SttFactory,
        phrases: Vec<String>,
        media_factory: MediaFactory,
        fuzzy: f64,
        detector: Option<DetectorSpec>,
    ) -> Self {
        let silero = settings.silero_model.clone();
        let vad_factory: VadFactory =
            Arc::new(move |params| match ghost_infer::Silero::load(&silero) {
                Ok(m) => Some(VadAnalyzer::new(m, params)),
                Err(e) => {
                    tracing::warn!("Silero: {e}; the passive listener hears no speech");
                    None
                }
            });
        Self {
            settings,
            stt_factory,
            partial_stt: Mutex::new(None),
            vad_factory,
            media_factory,
            phrases: Mutex::new(phrases),
            fuzzy: Mutex::new(fuzzy),
            detector,
            on_heard: Mutex::new(None),
            on_check: Mutex::new(None),
            on_timing: Mutex::new(None),
            on_running: Mutex::new(None),
            running: Mutex::new(None),
            builds: AtomicUsize::new(0),
            backoff: BACKOFF,
            stop_wait: STOP_WAIT,
            reopening: AtomicBool::new(false),
            handover: Default::default(),
            #[cfg(test)]
            handover_off: AtomicBool::new(false),
        }
    }

    /// The stage command mode reads with when partial words are asked for.
    pub fn set_partial_stt(&self, factory: Option<PartialSttFactory>) {
        *lock(&self.partial_stt) = factory;
    }

    /// Report each check of a detector hit (level, words, final) to `on_check`.
    pub fn set_on_check(&self, on_check: Option<OnCheck>) {
        *lock(&self.on_check) = on_check;
    }

    /// Report each wake's timing to `on_timing` (#197): the detector's hits, woken or
    /// refused, and a transcript's match.
    pub fn set_on_timing(&self, on_timing: Option<OnWakeTiming>) {
        *lock(&self.on_timing) = on_timing;
    }

    /// Run `f` once, the first time a passive pipeline runs (#197).
    pub fn when_running(&self, f: impl FnOnce() + Send + 'static) {
        *lock(&self.on_running) = Some(Box::new(f));
    }

    /// Close the microphone and open it again (the Repair, ADR 0064): the running
    /// pipeline is stopped and `wait` builds a fresh one at once, with a new capture.
    pub fn reopen(&self) {
        let running = lock(&self.running).as_ref().map(|r| r.token.clone());
        if let Some(token) = running {
            self.reopening.store(true, Ordering::SeqCst);
            token.cancel();
        }
    }

    /// The VAD's model, for a test that feeds its own frames.
    pub fn with_vad_factory(mut self, vad_factory: VadFactory) -> Self {
        self.vad_factory = vad_factory;
        self
    }

    /// The first retry's wait after a pipeline ended on its own.
    pub fn with_backoff(mut self, backoff: Duration) -> Self {
        self.backoff = backoff;
        self
    }

    /// How long `stop` waits before it aborts the pipeline's run.
    pub fn with_stop_wait(mut self, stop_wait: Duration) -> Self {
        self.stop_wait = stop_wait;
        self
    }

    /// Change what the next passive pipeline listens for. Takes effect when the listener
    /// is next (re)built, so the daemon re-arms it after a settings change.
    pub fn set_phrases(&self, phrases: Vec<String>, fuzzy: Option<f64>) {
        *lock(&self.phrases) = phrases;
        if let Some(f) = fuzzy {
            *lock(&self.fuzzy) = f;
        }
    }

    pub fn phrases(&self) -> Vec<String> {
        lock(&self.phrases).clone()
    }

    pub fn fuzzy(&self) -> f64 {
        *lock(&self.fuzzy)
    }

    /// How many pipelines have been built.
    pub fn builds(&self) -> usize {
        self.builds.load(Ordering::SeqCst)
    }

    /// A pipeline is running now.
    pub fn is_running(&self) -> bool {
        lock(&self.running).is_some()
    }

    /// The passive pipeline: the capture, the VAD, then Parakeet and the phrase matcher,
    /// or the detector. The detector decides on sound, so the VAD only says when the
    /// operator paused: the session's short stop lets the check run at once, and the
    /// processor waits out the rest of `wake_vad_stop_secs` before it ends their
    /// utterance.
    pub fn build(&self, on_match: OnMatch) -> Result<Built, String> {
        self.build_with(ListenFor::Wake(on_match))
    }

    /// The same passive capture and Parakeet, even with trained wake.
    /// Bypass the detector and its tape. The caller still owns stop().
    pub(crate) fn commands(&self) -> Result<mpsc::Receiver<Utterance>, String> {
        let (tx, rx) = mpsc::channel(1);
        let built = self.build_with(ListenFor::Commands(tx, None))?;
        self.start(built);
        Ok(rx)
    }

    /// [`Self::commands`] with the open segment's words as they are agreed
    /// (`ghost_voice::partial`), on `config`'s cadence. Without a partial stage
    /// (`set_partial_stt`) the watch stays `None` and the utterances come as before.
    // Called by the desktop coordinator's listen loop (see docs/benchmarks/2026-12-15-partial-words.md).
    pub(crate) fn commands_with_partials(
        &self,
        config: PartialConfig,
    ) -> Result<(mpsc::Receiver<Utterance>, PartialWatch), String> {
        let (tx, rx) = mpsc::channel(1);
        let (wtx, wrx) = watch::channel(None);
        let built = self.build_with(ListenFor::Commands(tx, Some((wtx, config))))?;
        self.start(built);
        Ok((rx, wrx))
    }

    fn build_with(&self, listen: ListenFor) -> Result<Built, String> {
        let s = &self.settings;
        let stop = if self.detector.is_some() || matches!(listen, ListenFor::Commands(..)) {
            s.vad_stop_secs
        } else {
            s.wake_vad_stop_secs
        };
        let vad_params = VadParams {
            confidence: s.vad_confidence,
            start_secs: s.vad_start_secs,
            stop_secs: stop,
            min_volume: s.vad_min_volume,
        };
        let media = (self.media_factory)()?;
        let token = CancellationToken::new();
        // Only desktop mode's first capture plays what the wake's pipeline
        // heard after the wake; every other build forgets it.
        let replay = {
            let mut h = lock(&self.handover);
            h.recording = None;
            let taken = h.taken.take();
            match (&listen, taken) {
                (ListenFor::Commands(..), Some((at, frames))) if at.elapsed() < HANDOVER_FOR => {
                    frames
                }
                _ => Vec::new(),
            }
        };
        let mut stages: Vec<Box<dyn Stage>> = vec![
            Box::new(PassiveInput {
                media: Some(media),
                token: token.clone(),
                task: None,
                replay,
            }),
            Box::new(VadStage::new((self.vad_factory)(vad_params), vad_params)),
        ];
        if matches!(listen, ListenFor::Wake(_)) {
            stages.push(Box::new(Tail(self.handover.clone())));
        }
        match (&self.detector, listen) {
            (_, ListenFor::Commands(tx, partials)) => {
                let partial_stt = lock(&self.partial_stt).clone();
                let (stt, partials) = match (partials, partial_stt) {
                    (Some((w, config)), Some(f)) => (f(vad_params, config), Some(w)),
                    _ => ((self.stt_factory)(vad_params), None),
                };
                stages.push(stt);
                stages.push(Box::new(Commands {
                    tx,
                    partials,
                    began: None,
                    endpoint: None,
                }));
            }
            (Some(spec), ListenFor::Wake(on_match)) => stages.push(Box::new(
                DetectorWakeProcessor::new(
                    spec.detector(),
                    on_match,
                    lock(&self.on_heard).clone(),
                    self.fuzzy(),
                    (f64::from(s.wake_vad_stop_secs) - f64::from(stop)).max(0.0),
                )
                .with_on_check(lock(&self.on_check).clone())
                .with_on_timing(lock(&self.on_timing).clone()),
            )),
            (None, ListenFor::Wake(on_match)) => {
                stages.push((self.stt_factory)(vad_params));
                stages.push(Box::new(WakeMatchStage::new(
                    self.phrases(),
                    on_match,
                    self.fuzzy(),
                )));
            }
        }
        let stage_names = stages.iter().map(|s| s.name()).collect();
        self.builds.fetch_add(1, Ordering::SeqCst);
        Ok(Built {
            pipeline: Pipeline::new(stages, None),
            token,
            vad_params,
            stage_names,
        })
    }

    fn start(&self, built: Built) -> watch::Receiver<bool> {
        let (done_tx, done_rx) = watch::channel(false);
        let token = built.token.clone();
        let run = built.pipeline.run(token.clone());
        let task = tokio::spawn(async move {
            run.await;
            let _ = done_tx.send(true);
        });
        *lock(&self.running) = Some(Running {
            token,
            done: done_rx.clone(),
            task,
        });
        let first = lock(&self.on_running).take();
        if let Some(f) = first {
            f();
        }
        done_rx
    }

    /// Until a phrase matches. `on_heard` runs when the detector has decided, before the
    /// operator finishes speaking (detector mode only; transcript wake decides at the end
    /// of the utterance, so it never calls it).
    pub async fn wait(&self, on_heard: Option<OnHeard>) -> WakeMatch {
        *lock(&self.on_heard) = on_heard;
        let (tx, mut rx) = mpsc::channel::<WakeMatch>(1);
        let mut backoff = self.backoff;
        // A transcript's match is the whole of its wake path here; the detector times its own.
        let transcript_timing = self
            .detector
            .is_none()
            .then(|| lock(&self.on_timing).clone())
            .flatten();
        loop {
            let on_match: OnMatch = {
                let tx = tx.clone();
                let timing = transcript_timing.clone();
                Arc::new(move |m: WakeMatch| {
                    let tx = tx.clone();
                    let timing = timing.clone();
                    Box::pin(async move {
                        if tx.try_send(m.clone()).is_ok() {
                            info!("wake phrase: {:?}", m.phrase);
                            if let Some(t) = timing {
                                t(WakeTiming::transcript(std::time::Instant::now()));
                            }
                        }
                    })
                })
            };
            let built = match self.build(on_match) {
                Ok(b) => b,
                Err(e) => {
                    error!("passive listener could not start: {e}; retry in {backoff:?}");
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(BACKOFF_MAX);
                    continue;
                }
            };
            let mut done = self.start(built);
            let matched = tokio::select! {
                m = rx.recv() => m,
                _ = done.wait_for(|d| *d) => None,
            };
            self.stop().await;
            if let Some(m) = matched {
                self.hand_over(&m);
                return m;
            }
            if self.reopening.swap(false, Ordering::SeqCst) {
                info!("passive listener: reopening the microphone");
                backoff = self.backoff;
                continue;
            }
            // The pipeline ended on its own (device gone, stage failure). Rebuild it
            // rather than sit in "passive" with nobody reading the microphone.
            error!(
                "passive listener stopped without a wake phrase; retry in {}s",
                backoff.as_secs_f64()
            );
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(BACKOFF_MAX);
        }
    }

    /// Keep what was heard after the wake's words only when the wake enters
    /// desktop mode (`Coordinator::enter` decides the same words); else drop it.
    fn hand_over(&self, m: &WakeMatch) {
        let mut h = lock(&self.handover);
        let recording = h.recording.take();
        #[cfg(test)]
        if self.handover_off.load(Ordering::SeqCst) {
            return;
        }
        if crate::desktop::coordinator::desktop_entry(&m.remainder).is_some() {
            h.taken = recording.map(|r| (tokio::time::Instant::now(), r.into()));
        }
    }

    /// Without the hand-over, as before it existed: for measuring what it changes.
    #[cfg(test)]
    pub(crate) fn without_handover(&self) {
        self.handover_off.store(true, Ordering::SeqCst);
    }

    /// Cancel the running pipeline and wait for its stages, so the microphone is free.
    /// A run that misses the wait is aborted rather than left running beside the next
    /// one (#195). The capture is the first stage's, closed by its own stop or drop
    /// (`PassiveInput`), so the live-capture token goes with it either way.
    pub async fn stop(&self) {
        let running = lock(&self.running).take();
        let Some(Running {
            token,
            mut done,
            mut task,
        }) = running
        else {
            return;
        };
        token.cancel();
        let wait = self.stop_wait;
        if tokio::time::timeout(wait, done.wait_for(|d| *d))
            .await
            .is_err()
        {
            error!("passive listener did not stop in {wait:?}; stopping it");
            task.abort();
            let _ = (&mut task).await;
        }
    }
}

// --- what the daemon builds the listener from --------------------------------------------

/// The "hey ghost" model and the "Ghost, …" ones there are, as set or in the voice cache.
pub fn wake_model_paths(cfg: &GhostdSettings, voice: &VoiceSettings) -> (PathBuf, Vec<PathBuf>) {
    let wake_dir = voice.cache_dir.join("wake");
    // The operator's setting; else a detector of their own in the cache's wake folder (one
    // trained before ADR 0065's cards, or copied there by hand); else the shipped one (#190):
    // the bundle's beside this program, else the cache's models folder, whose path names
    // what is missing. Over the voice settings' cache, not the process's environment.
    let own = wake_dir.join(DEFAULT_MODEL_NAME);
    let hey = cfg.wake_model_path.clone().unwrap_or_else(|| {
        if own.is_file() {
            return own.clone();
        }
        let bundled = std::env::current_exe()
            .ok()
            .and_then(|exe| ghost_infer::models::bundle_dir(&exe))
            .map(|d| d.join(ghost_infer::models::HEY_GHOST))
            .filter(|p| p.is_file());
        bundled.unwrap_or_else(|| {
            voice
                .cache_dir
                .join(ghost_infer::models::FOLDER)
                .join(ghost_infer::models::HEY_GHOST)
        })
    });
    let address: Vec<PathBuf> = match &cfg.wake_address_model_path {
        Some(p) => vec![p.clone()],
        None => {
            let mut found: Vec<PathBuf> = std::fs::read_dir(&wake_dir)
                .map(|rd| {
                    rd.filter_map(|e| e.ok().map(|e| e.path()))
                        .filter(|p| matches_glob(p, ADDRESS_MODEL_GLOB))
                        .collect()
                })
                .unwrap_or_default();
            found.sort();
            // None of the operator's own: the shipped openers (#190), the bundle's or the
            // cache's models folder, each found on its own.
            if found.is_empty() {
                let bundle = std::env::current_exe()
                    .ok()
                    .and_then(|exe| ghost_infer::models::bundle_dir(&exe));
                let cache = voice.cache_dir.join(ghost_infer::models::FOLDER);
                for name in ghost_infer::models::OPENER_MODELS {
                    let in_bundle = bundle
                        .as_ref()
                        .map(|d| d.join(name))
                        .filter(|p| p.is_file());
                    found.push(in_bundle.unwrap_or_else(|| cache.join(name)));
                }
            }
            found
        }
    };
    let address = address
        .into_iter()
        .filter(|p| p.exists() && *p != hey)
        .collect();
    (hey, address)
}

/// `ghost_*.onnx` and the like: a prefix, a `*`, a suffix.
fn matches_glob(path: &Path, glob: &str) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    match glob.split_once('*') {
        Some((prefix, suffix)) => {
            name.starts_with(prefix)
                && name.ends_with(suffix)
                && name.len() >= prefix.len() + suffix.len()
        }
        None => name == glob,
    }
}

/// The wake front end's graphs (`melspectrogram.onnx`, then `embedding_model.onnx`), where
/// `ghost_infer::models` finds them: `GHOST_MODELS_DIR`, the bundle's resources, Ghost's
/// cache. The error names `scripts/models.sh`.
pub fn wake_resources() -> Result<(PathBuf, PathBuf), String> {
    use ghost_infer::models::{EMBEDDING, MELSPECTROGRAM, resolve_for_process};
    let mel = resolve_for_process(MELSPECTROGRAM).map_err(|e| e.to_string())?;
    let embedding = resolve_for_process(EMBEDDING).map_err(|e| e.to_string())?;
    Ok((mel, embedding))
}

/// The capture from the desk's microphone, as the passive pipeline takes it.
pub struct CaptureIn(pub ghost_audio::Capture);

#[async_trait]
impl MediaIn for CaptureIn {
    async fn next_frame(&mut self) -> Option<ghost_voice::frames::Audio> {
        let f = self.0.next_frame().await?;
        Some(ghost_voice::frames::Audio::new(f.samples, f.rate))
    }
}

/// A capture counted in the live-capture registry (ADR 0077): the token is taken before
/// the open starts and dropped after the capture, which is declared first so it is dropped
/// first (for `ghost_audio`'s capture, after its thread is joined).
pub struct CountedIn {
    inner: Box<dyn MediaIn>,
    _token: ghost_audio::live::CaptureToken,
}

impl CountedIn {
    pub fn new(inner: Box<dyn MediaIn>, token: ghost_audio::live::CaptureToken) -> Self {
        Self {
            inner,
            _token: token,
        }
    }
}

#[async_trait]
impl MediaIn for CountedIn {
    async fn next_frame(&mut self) -> Option<ghost_voice::frames::Audio> {
        self.inner.next_frame().await
    }

    fn close(&mut self) {
        self.inner.close();
    }
}

/// Wrap a media factory so each input it opens is counted for `holder` from before its
/// open until after it is gone.
pub fn counted(
    inner: MediaFactory,
    registry: Arc<ghost_audio::live::Registry>,
    holder: ghost_audio::live::Holder,
) -> MediaFactory {
    Arc::new(move || {
        let token = registry.take(holder);
        let media = inner()?; // a failed open drops the token here
        Ok(Box::new(CountedIn::new(media, token)) as Box<dyn MediaIn>)
    })
}

/// The wake's input through `ghost_audio`, opened per pipeline (ADR 0064): `input()` is
/// asked each time, so a changed device or a repair is picked up at the next build. One
/// channel of the device is taken alone when the input names one (`node#N`); nothing named,
/// `ghost.mic` when it is there, else the default source.
pub fn desk_capture(input: Arc<dyn Fn() -> ghost_audio::InputSpec + Send + Sync>) -> MediaFactory {
    Arc::new(move || {
        let spec = input();
        let capture = ghost_audio::Capture::open(ghost_audio::CaptureConfig {
            name: "ghost-wake-capture".into(),
            description: "Ghost (listening for the wake)".into(),
            ..ghost_audio::CaptureConfig::for_spec(&spec)
        })
        .map_err(|e| e.to_string())?;
        Ok(Box::new(CaptureIn(capture)) as Box<dyn MediaIn>)
    })
}

/// A passive input whose frames are counted as they pass (ADR 0064): every window's
/// numbers go to `on_window`; the audio goes on untouched and nothing of it is kept.
pub struct MeteredIn {
    pub inner: Box<dyn MediaIn>,
    pub meter: crate::microphone::Meter,
    pub on_window: Arc<dyn Fn(crate::microphone::Window) + Send + Sync>,
}

#[async_trait]
impl MediaIn for MeteredIn {
    async fn next_frame(&mut self) -> Option<ghost_voice::frames::Audio> {
        let f = self.inner.next_frame().await?;
        if let Some(w) = self.meter.push(&f.samples) {
            (self.on_window)(w);
        }
        Some(f)
    }

    fn close(&mut self) {
        self.inner.close();
    }
}

/// Wrap a media factory so each input it opens is metered.
pub fn metered(
    inner: MediaFactory,
    on_window: Arc<dyn Fn(crate::microphone::Window) + Send + Sync>,
) -> MediaFactory {
    Arc::new(move || {
        let media = inner()?;
        Ok(Box::new(MeteredIn {
            inner: media,
            meter: crate::microphone::Meter::new(ghost_audio::CAPTURE_RATE),
            on_window: on_window.clone(),
        }) as Box<dyn MediaIn>)
    })
}

/// The wake file under the runtime dir (`ghostd wake` without a daemon touches it).
pub fn wake_file_in(rt: &Path) -> PathBuf {
    rt.join(WAKE_FILE)
}

/// The detector phrase, for the listener in detector mode.
pub fn detector_phrases() -> Vec<String> {
    vec![DETECTOR_PHRASE.to_string()]
}

#[cfg(test)]
#[path = "wake_handover_tests.rs"]
mod handover_tests;

#[cfg(test)]
mod tests {
    //! `packages/voice/tests/test_wake.py` (the listener lifecycle) and
    //! `test_wakeword.py` (the detector pipeline), by name.

    use std::sync::atomic::AtomicUsize;

    use ghost_voice::frames::Audio;

    use super::*;

    const PHRASES: [&str; 4] = [
        "hey ghost",
        "ghost you there",
        "ghost are you there",
        "okay ghost",
    ];

    /// A microphone that never says anything: nothing touches a sound device.
    struct Inert;

    #[async_trait]
    impl MediaIn for Inert {
        async fn next_frame(&mut self) -> Option<Audio> {
            std::future::pending().await
        }
    }

    /// A stage that stands in for Parakeet and does nothing.
    struct Nothing;

    #[async_trait]
    impl Stage for Nothing {
        fn name(&self) -> &'static str {
            "stt"
        }
        async fn process(&mut self, frame: Frame, direction: Direction, out: &Out) {
            out.forward(frame, direction).await;
        }
    }

    fn settings(get: impl Fn(&str) -> Option<String>) -> Arc<VoiceSettings> {
        Arc::new(VoiceSettings::from_vars(get).unwrap())
    }

    fn phrases() -> Vec<String> {
        PHRASES.iter().map(|p| p.to_string()).collect()
    }

    fn no_vad() -> VadFactory {
        Arc::new(|_| None)
    }

    fn listener(media: MediaFactory, stt: SttFactory) -> WakeListener {
        WakeListener::new(settings(|_| None), stt, phrases(), media, 0.0, None)
            .with_vad_factory(no_vad())
            .with_backoff(Duration::ZERO)
    }

    fn inert_media() -> MediaFactory {
        Arc::new(|| Ok(Box::new(Inert) as Box<dyn MediaIn>))
    }

    fn nothing_stt() -> SttFactory {
        Arc::new(|_| Box::new(Nothing) as Box<dyn Stage>)
    }

    #[tokio::test(start_paused = true)]
    async fn test_passive_worker_has_no_idle_timeout() {
        // Pipecat cancelled an idle worker after five minutes by default; a wake listener
        // is idle by definition and must sit for hours: one pipeline, never rebuilt, and
        // nothing in it that times a silent operator out.
        let l = Arc::new(listener(inert_media(), nothing_stt()));
        let built = l.build(Arc::new(|_| Box::pin(async {}))).unwrap();
        assert_eq!(
            built.stage_names,
            vec!["audio_in", "vad", "tail", "stt", "wake_match"]
        );
        let waiting = {
            let l = l.clone();
            tokio::spawn(async move { l.wait(None).await })
        };
        tokio::time::advance(Duration::from_secs(6 * 3600)).await;
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());
        assert_eq!(l.builds(), 2); // the one above, and the one waiting
        assert!(l.is_running());
        waiting.abort();
        l.stop().await;
        assert!(!l.is_running());
    }

    /// A stage that never finishes stopping.
    struct NeverStops;

    #[async_trait]
    impl Stage for NeverStops {
        fn name(&self) -> &'static str {
            "stt"
        }
        async fn process(&mut self, frame: Frame, direction: Direction, out: &Out) {
            out.forward(frame, direction).await;
        }
        async fn stopped(&mut self) {
            std::future::pending::<()>().await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_pipeline_that_misses_its_stop_is_aborted() {
        let l = Arc::new(
            listener(
                inert_media(),
                Arc::new(|_| Box::new(NeverStops) as Box<dyn Stage>),
            )
            .with_stop_wait(Duration::from_secs(1)),
        );
        let waiting = {
            let l = l.clone();
            tokio::spawn(async move { l.wait(None).await })
        };
        while !l.is_running() {
            tokio::task::yield_now().await;
        }
        let done = lock(&l.running).as_ref().unwrap().done.clone();
        waiting.abort();
        l.stop().await;
        // The pipeline's own joins would take longer than the stop waited: its run was
        // aborted, so the sender it held is gone, not still waiting to say it is done.
        assert!(done.has_changed().is_err(), "the run was left running");
        assert!(!l.is_running());
    }

    /// A microphone that says when it is dropped.
    struct Dropped(Arc<AtomicBool>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[async_trait]
    impl MediaIn for Dropped {
        async fn next_frame(&mut self) -> Option<Audio> {
            std::future::pending().await
        }
    }

    #[tokio::test]
    async fn a_passive_input_dropped_without_its_stop_closes_the_capture() {
        let closed = Arc::new(AtomicBool::new(false));
        let mut input = PassiveInput {
            media: Some(Box::new(Dropped(closed.clone()))),
            token: CancellationToken::new(),
            task: None,
            replay: Vec::new(),
        };
        let (out, _rx) = Out::capture();
        input.started(&out).await;
        drop(input);
        tokio::time::timeout(Duration::from_secs(1), async {
            while !closed.load(Ordering::SeqCst) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the capture closed with its stage");
    }

    #[tokio::test]
    async fn test_passive_vad_has_its_own_stop() {
        // The listener waits longer for the end of speech than a turn does, so a comma
        // after "hey ghost" doesn't split the phrase from what follows; the session's VAD
        // keeps its own.
        let seen = Arc::new(Mutex::new(Vec::new()));
        let vad: VadFactory = {
            let seen = seen.clone();
            Arc::new(move |p| {
                seen.lock().unwrap().push(p);
                None
            })
        };
        let l = WakeListener::new(
            settings(|name| (name == "GHOST_WAKE_VAD_STOP_SECS").then(|| "0.7".to_string())),
            nothing_stt(),
            phrases(),
            inert_media(),
            0.0,
            None,
        )
        .with_vad_factory(vad);
        let built = l.build(Arc::new(|_| Box::pin(async {}))).unwrap();
        assert_eq!(built.vad_params.stop_secs, 0.7);
        assert_eq!(seen.lock().unwrap()[0].stop_secs, 0.7);
        assert_eq!(VoiceSettings::default().vad_stop_secs, 0.2);
    }

    /// Yields `frames` once, then waits forever.
    struct Frames(Vec<Vec<i16>>);

    #[async_trait]
    impl MediaIn for Frames {
        async fn next_frame(&mut self) -> Option<Audio> {
            if self.0.is_empty() {
                std::future::pending::<()>().await;
            }
            Some(Audio::new(self.0.remove(0), 16_000))
        }
    }

    /// A source that closed at once: the device vanished.
    struct Gone;

    #[async_trait]
    impl MediaIn for Gone {
        async fn next_frame(&mut self) -> Option<Audio> {
            None
        }
    }

    /// Hears "hey ghost hi" in any audio.
    struct HearsHi;

    #[async_trait]
    impl Stage for HearsHi {
        fn name(&self) -> &'static str {
            "stt"
        }
        async fn process(&mut self, frame: Frame, direction: Direction, out: &Out) {
            if matches!(frame, Frame::AudioIn(_)) {
                out.push(Frame::Transcript("hey ghost hi".into())).await;
                return;
            }
            out.forward(frame, direction).await;
        }
    }

    #[tokio::test]
    async fn test_listener_rebuilds_when_pipeline_ends_without_match() {
        // A pipeline that exits on its own (device vanished, stage failure) is replaced,
        // so the daemon never reports "passive" with nobody reading the microphone.
        let runs = Arc::new(AtomicUsize::new(0));
        let media: MediaFactory = {
            let runs = runs.clone();
            Arc::new(move || {
                let n = runs.fetch_add(1, Ordering::SeqCst);
                Ok(if n == 0 {
                    Box::new(Gone) as Box<dyn MediaIn> // the first pipeline dies quietly
                } else {
                    Box::new(Frames(vec![vec![0; 320]]))
                })
            })
        };
        let l = listener(media, Arc::new(|_| Box::new(HearsHi) as Box<dyn Stage>));
        let m = tokio::time::timeout(Duration::from_secs(5), l.wait(None))
            .await
            .unwrap();
        assert_eq!(m.remainder, "hi");
        assert_eq!(runs.load(Ordering::SeqCst), 2);
        assert_eq!(l.builds(), 2);
        assert!(!l.is_running());
    }

    #[tokio::test]
    async fn a_transcript_wake_is_timed_and_the_first_run_is_said_once() {
        // #197: the startup record waits for the first pipeline to run, once; a transcript
        // wake's timing is its match, with no words.
        let runs = Arc::new(AtomicUsize::new(0));
        let media: MediaFactory = {
            let runs = runs.clone();
            Arc::new(move || {
                let n = runs.fetch_add(1, Ordering::SeqCst);
                Ok(if n == 0 {
                    Box::new(Gone) as Box<dyn MediaIn>
                } else {
                    Box::new(Frames(vec![vec![0; 320]]))
                })
            })
        };
        let l = listener(media, Arc::new(|_| Box::new(HearsHi) as Box<dyn Stage>));
        let first = Arc::new(AtomicUsize::new(0));
        l.when_running({
            let first = first.clone();
            move || {
                first.fetch_add(1, Ordering::SeqCst);
            }
        });
        let timed = Arc::new(std::sync::Mutex::new(Vec::new()));
        l.set_on_timing(Some({
            let timed = timed.clone();
            Arc::new(move |t: WakeTiming| timed.lock().unwrap().push(t))
        }));
        tokio::time::timeout(Duration::from_secs(5), l.wait(None))
            .await
            .unwrap();
        assert_eq!(l.builds(), 2);
        assert_eq!(
            first.load(Ordering::SeqCst),
            1,
            "once, for the first pipeline"
        );
        let timed = timed.lock().unwrap();
        assert_eq!(timed.len(), 1);
        assert!(timed[0].woke && timed[0].via == ghost_voice::wakeword::WakeVia::Transcript);
        assert!(timed[0].checks.is_empty() && timed[0].matched.is_some());
    }

    struct NoScore;

    impl Scorer for NoScore {
        fn score(&mut self, _window: &[i16]) -> ghost_infer::Result<Vec<(String, f32)>> {
            Ok(vec![("hey_ghost".into(), 0.0)])
        }
    }

    #[tokio::test]
    async fn test_the_listener_builds_the_detector_pipeline() {
        // Detector mode replaces the transcript of every utterance: no STT in the
        // pipeline, and the session's short VAD stop so the check can run at the first
        // pause.
        let built_stt = Arc::new(AtomicUsize::new(0));
        let stt: SttFactory = {
            let built = built_stt.clone();
            Arc::new(move |_| {
                built.fetch_add(1, Ordering::SeqCst);
                Box::new(Nothing) as Box<dyn Stage>
            })
        };
        let spec = DetectorSpec {
            scorer: Arc::new(Mutex::new(NoScore)),
            recognize: Arc::new(|_| String::new()),
            models: vec![ghost_infer::WakeModel::known(
                Path::new("hey_ghost.onnx"),
                0.5,
                None,
            )],
            verify: true,
            cooldown_secs: 2.0,
            keeper: None,
        };
        let l = WakeListener::new(
            settings(|_| None),
            stt,
            detector_phrases(),
            inert_media(),
            0.9,
            Some(spec),
        )
        .with_vad_factory(no_vad());
        let built = l.build(Arc::new(|_| Box::pin(async {}))).unwrap();
        assert!(built.stage_names.contains(&"wake"));
        assert!(!built.stage_names.contains(&"stt"));
        assert_eq!(built_stt.load(Ordering::SeqCst), 0);
        assert_eq!(
            built.vad_params.stop_secs,
            VoiceSettings::default().vad_stop_secs
        );
        drop(built);
        let (tx, _rx) = mpsc::channel(1);
        let commands = l.build_with(ListenFor::Commands(tx, None)).unwrap();
        assert_eq!(
            commands.stage_names,
            ["audio_in", "vad", "stt", "desktop_commands"]
        );
        assert_eq!(built_stt.load(Ordering::SeqCst), 1);
        // Partial words asked for with no partial stage set: the plain stage, as before.
        let (tx, _rx) = mpsc::channel(1);
        let (w, _) = watch::channel(None);
        drop(
            l.build_with(ListenFor::Commands(tx, Some((w, PartialConfig::default()))))
                .unwrap(),
        );
        assert_eq!(built_stt.load(Ordering::SeqCst), 2);
        // With one, command mode reads with it, at the cadence asked for; the wake never.
        let configs = Arc::new(Mutex::new(Vec::new()));
        let c = configs.clone();
        l.set_partial_stt(Some(Arc::new(move |_, config| {
            c.lock().unwrap().push(config);
            Box::new(Nothing) as Box<dyn Stage>
        })));
        let (tx, _rx) = mpsc::channel(1);
        let (w, _) = watch::channel(None);
        let config = PartialConfig {
            every_secs: 0.5,
            ..PartialConfig::default()
        };
        drop(
            l.build_with(ListenFor::Commands(tx, Some((w, config))))
                .unwrap(),
        );
        drop(l.build(Arc::new(|_| Box::pin(async {}))).unwrap());
        let (tx, _rx) = mpsc::channel(1);
        drop(l.build_with(ListenFor::Commands(tx, None)).unwrap());
        assert_eq!(*configs.lock().unwrap(), [config]);
    }

    // PartialWords wipes its words on drop, so it has no struct-update syntax.
    #[allow(clippy::field_reassign_with_default)]
    fn partial(stable: &str, is_final: bool) -> PartialWords {
        let mut p = PartialWords::default();
        p.stable = stable.split_whitespace().map(String::from).collect();
        p.is_final = is_final;
        p
    }

    #[tokio::test]
    async fn partial_words_reach_only_command_modes_watch_and_the_wake_drops_them() {
        // Command mode: partials go to the watch, newest only, and are never forwarded.
        let (tx, mut utterances) = mpsc::channel(4);
        let (w, mut partials) = watch::channel(None);
        let mut c = Commands {
            tx,
            partials: Some(w),
            began: None,
            endpoint: None,
        };
        let (out, mut rx) = Out::capture();
        for f in [
            Frame::VadStarted { start_secs: 0.2 },
            Frame::Partial(partial("open the", false)),
            Frame::Partial(partial("open the file", false)),
            Frame::VadStopped { stop_secs: 0.2 },
            Frame::Transcript("open the file menu".into()),
            Frame::Partial(partial("open the file menu", true)),
        ] {
            c.process(f, Direction::Down, &out).await;
        }
        let forwarded = ghost_voice::frames::drain(&mut rx).await;
        assert!(
            !forwarded
                .iter()
                .any(|f| matches!(f, Frame::Partial(_) | Frame::Transcript(_))),
            "{forwarded:?}"
        );
        assert!(partials.has_changed().unwrap());
        let last = partials.borrow_and_update().clone().unwrap();
        assert!(last.is_final && last.stable_text() == "open the file menu");
        assert_eq!(
            &*utterances.recv().await.unwrap().words,
            "open the file menu"
        );
        // Without a watch (finals only, as before) they end here too.
        let (tx, _u) = mpsc::channel(1);
        let mut c = Commands {
            tx,
            partials: None,
            began: None,
            endpoint: None,
        };
        c.process(
            Frame::Partial(partial("open", false)),
            Direction::Down,
            &out,
        )
        .await;
        assert!(ghost_voice::frames::drain(&mut rx).await.is_empty());
        // The passive wake: a partial, even one with the wake phrase, matches nothing and
        // goes nowhere.
        let matched = Arc::new(AtomicUsize::new(0));
        let m = matched.clone();
        let mut wake = WakeMatchStage::new(
            vec!["hey ghost".into()],
            Arc::new(move |_| {
                m.fetch_add(1, Ordering::SeqCst);
                Box::pin(async {})
            }),
            0.9,
        );
        for is_final in [false, true] {
            wake.process(
                Frame::Partial(partial("hey ghost open the file", is_final)),
                Direction::Down,
                &out,
            )
            .await;
        }
        assert!(ghost_voice::frames::drain(&mut rx).await.is_empty());
        assert_eq!(matched.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn the_file_trigger_fires_on_the_file_or_a_call_with_words_and_stops_the_listener() {
        let dir = tempfile::tempdir().unwrap();
        let d = FileWakeDetector::new(dir.path().join(WAKE_FILE));
        d.arm();
        let waiting = {
            let d = d.clone();
            tokio::spawn(async move { d.wait().await })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        std::fs::write(d.path(), "").unwrap();
        assert_eq!(waiting.await.unwrap(), None);
        assert!(!d.path().exists());
        d.arm();
        let waiting = {
            let d = d.clone();
            tokio::spawn(async move { d.wait().await })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        d.trigger(Some("what needs me".into()));
        assert_eq!(waiting.await.unwrap(), Some("what needs me".into()));
        // The spoken detector takes the file trigger too, and stops the listener.
        let dir = tempfile::tempdir().unwrap();
        let manual = FileWakeDetector::new(dir.path().join(WAKE_FILE));
        let l = Arc::new(listener(inert_media(), nothing_stt()));
        let d = SpokenWakeDetector::new(l.clone(), manual.clone(), None);
        d.arm();
        let waiting = tokio::spawn(async move { WakeDetector::wait(&d).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(l.is_running());
        manual.trigger(Some("hi".into()));
        assert_eq!(waiting.await.unwrap(), Some("hi".into()));
        assert!(!l.is_running()); // the microphone was released
    }

    #[tokio::test]
    async fn a_manual_trigger_with_the_same_words_never_starts_a_voice_note() {
        use ghost_voice::wakeword::Spoken;
        let text = "Write this down for me.";
        assert_eq!(
            PassiveWake::spoken(text.into()),
            PassiveWake::Note(Spoken::Note, Default::default())
        );
        assert_eq!(
            PassiveWake::spoken("Write this down for me, cancel the meeting.".into()),
            PassiveWake::Note(
                Spoken::Note,
                zeroize::Zeroizing::new("cancel the meeting.".into())
            )
        );
        assert_eq!(
            PassiveWake::spoken("Dictate this for me, run the tests.".into()),
            PassiveWake::Note(
                Spoken::Dictate,
                zeroize::Zeroizing::new("run the tests.".into())
            )
        );
        // Any other words after the name are the spoken wake's, kept apart from the manual
        // trigger's (ADR 0081: only these may become a command for T3 Code).
        assert_eq!(
            PassiveWake::spoken("run the tests".into()),
            PassiveWake::Spoken(Some("run the tests".into()))
        );
        assert_eq!(
            PassiveWake::spoken(String::new()),
            PassiveWake::Spoken(None)
        );
        for text in [text, "Dictate this for me."] {
            let dir = tempfile::tempdir().unwrap();
            let manual = FileWakeDetector::new(dir.path().join(WAKE_FILE));
            let l = Arc::new(listener(inert_media(), nothing_stt()));
            let d = SpokenWakeDetector::new(l, manual.clone(), None);
            d.arm();
            manual.trigger(Some(text.into()));
            assert_eq!(
                d.wait_passive().await,
                PassiveWake::Session(Some(text.into()))
            );
        }
    }

    #[test]
    fn wake_model_paths_find_the_openers_beside_hey_ghost() {
        let dir = tempfile::tempdir().unwrap();
        let wake = dir.path().join("wake");
        std::fs::create_dir_all(&wake).unwrap();
        for n in [
            "hey_ghost.onnx",
            "ghost_need.onnx",
            "ghost_address.onnx",
            "other.onnx",
        ] {
            std::fs::write(wake.join(n), "").unwrap();
        }
        let voice = VoiceSettings::from_vars(|name| {
            (name == "GHOST_CACHE_DIR").then(|| dir.path().to_string_lossy().into_owned())
        })
        .unwrap();
        let cfg = GhostdSettings::default();
        let (hey, address) = wake_model_paths(&cfg, &voice);
        assert_eq!(hey, wake.join("hey_ghost.onnx"));
        assert_eq!(
            address,
            vec![
                wake.join("ghost_address.onnx"),
                wake.join("ghost_need.onnx")
            ]
        );
    }

    #[tokio::test]
    async fn an_event_set_before_the_wait_returns_at_once() {
        let e = Event::new();
        e.set();
        tokio::time::timeout(Duration::from_millis(100), e.wait())
            .await
            .unwrap();
        e.clear();
        assert!(
            tokio::time::timeout(Duration::from_millis(50), e.wait())
                .await
                .is_err()
        );
    }
}
