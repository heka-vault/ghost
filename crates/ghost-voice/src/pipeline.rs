//! Build one conversation session: the stages in the Python order, one task each, over
//! bounded inboxes, with the session's token and the turn's.
//!
//! [`Models`] is loaded once by the daemon and shared across sessions (about 3 GB):
//! Parakeet, Kokoro and Smart Turn behind mutexes, each session's stage over them.
//! [`build_session`] assembles a [`GhostSession`]; [`GhostSession::start`] runs it,
//! [`GhostSession::open`] greets or runs the first turn, [`GhostSession::end`] queues the
//! end behind whatever is being said, [`GhostSession::cancel`] stops now.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ghost_core::conversations::{Conversations, GHOST};
use ghost_core::memory::{self, Load};
use ghost_core::source::Slot;
use ghost_core::{Events, ToolSource, WriteGate};
use ghost_infer::wake::DEFAULT_WAKE_PHRASES;
use ghost_infer::{Kokoro, Parakeet, Silero, SmartTurn, VadAnalyzer};
use ghost_llm::{Context, Options};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tokio_util::task::AbortOnDropHandle;
use tracing::{info, warn};

use crate::acks::{AckStage, Acks, Outside};
use crate::config::VoiceSettings;
use crate::confirmation::{ConfirmationProcessor, last_assistant_text};
use crate::conversation::{ConversationRuntime, OnSwitch, Reach};
use crate::echo::EchoFilter;
use crate::elevenlabs::{VoiceHooks, session_tts};
use crate::frames::{Clock, Direction, Frame, INBOX, Observer, Out, Pushed, Stage, assemble};
use crate::hold::{HoldGate, HoldState, OnResume};
use crate::intents::{QuickIntents, pick};
use crate::intercept::{InterceptorProcessor, SessionAction};
use crate::latency::LatencyObserver;
use crate::llm::{Compaction, LlmStage, ModelPort, SharedContext};
use crate::narration::NarrationCut;
use crate::prompt::{Persona, build_system_prompt};
use crate::speaking::Speaking;
use crate::stt::{ParakeetStt, SharedRecognizer};
use crate::tap::{
    AssistantTap, OnPhase, OnTurn, OnTurnRecord, SessionPhase, TurnRecord, UserTap, no_phase,
    no_turn,
};
use crate::thinking::{ThinkingSoundCut, ThinkingSoundProcessor};
use crate::tools::{ToolDispatcher, ToolsParams};
use crate::transport::{AudioInput, AudioOutput, Media};
use crate::tts::{SharedSynth, TtsSettings};
use crate::turns::{SmartTurnAnalyzer, SmartTurnParams, TurnControl, TurnModel, UserAggregator};

pub const TTS_SAMPLE_RATE: u32 = 24_000;
pub const GREETING_VARIED: &str = "<varied>";

/// An agent called directly (ADR 0014; the phone can start in one) answers as itself.
pub const THREAD_GREETINGS: &[&str] = &[
    "{name} here.",
    "{name}. Go ahead.",
    "{name}, what do you need?",
];
pub const GREETINGS: &[&str] = &[
    "Ghost. What do you need?",
    "Yeah?",
    "I'm here.",
    "What's up?",
    "Go ahead.",
    "Listening.",
    "Hey. What can I do?",
    "Ghost here.",
];
/// Spoken when the operator comes back from hold with only Ghost's name ("Ghost?").
pub const BACK_LINES: &[&str] = &["I'm here.", "Go ahead.", "Yes?"];

// --- the models ------------------------------------------------------------------------

/// Loaded once by the daemon and shared across sessions. Each session builds its own
/// stages over them; the mutexes serialize inference.
pub struct Models {
    pub stt: SharedRecognizer,
    pub tts: SharedSynth,
    pub turn: Arc<Mutex<dyn TurnModel>>,
    /// Silero is small: loaded per session from here.
    pub silero: PathBuf,
    pub voices: Vec<String>,
    /// The acknowledgments, rendered per voice from `tts` (`crate::acks`).
    pub acks: Arc<Acks>,
    /// What the load could not do as asked but worked around, for the waiting list: the
    /// windowed voice's files missing, so Kokoro renders whole (ADR 0053).
    pub problem: Option<String>,
    /// What each model cost to load, in the order loaded (#196, #197).
    pub loads: Vec<Load>,
}

/// A speech model that did not load, with the part it is (#168): the daemon says it in plain
/// words and reports the part and the error's kind, never the loader's text (ADR 0067).
#[derive(Debug, thiserror::Error)]
#[error("{source}")]
pub struct LoadError {
    pub part: ghost_reports::SpeechPart,
    #[source]
    pub source: ghost_infer::InferError,
}

impl LoadError {
    /// The part, as the loader of `part` failed with `source`: ONNX Runtime's library and
    /// espeak-ng are their own parts whichever model asked for them.
    pub fn new(part: ghost_reports::SpeechPart, source: ghost_infer::InferError) -> Self {
        use ghost_infer::InferError;
        use ghost_reports::SpeechPart;
        let part = match &source {
            InferError::Runtime(_) => SpeechPart::Onnxruntime,
            InferError::Espeak(_) | InferError::EspeakData { .. } => SpeechPart::Espeak,
            _ => part,
        };
        Self { part, source }
    }

    /// What was wrong with espeak-ng, when it was its data.
    pub fn espeak(&self) -> Option<ghost_reports::EspeakKind> {
        use ghost_infer::espeak::DataProblem;
        use ghost_reports::EspeakKind;
        match &self.source {
            ghost_infer::InferError::EspeakData { kind, .. } => Some(match kind {
                DataProblem::Missing => EspeakKind::DataMissing,
                DataProblem::VersionMismatch => EspeakKind::DataVersionMismatch,
                DataProblem::Unreadable => EspeakKind::DataUnreadable,
            }),
            _ => None,
        }
    }

    /// The report: the part, Ghost's own variant name, and espeak's kind. Nothing else.
    pub fn failure(&self) -> ghost_reports::Failure {
        let f = ghost_reports::Failure::new(ghost_reports::FailureKind::SpeechModelsLoad)
            .error(self.source.variant())
            .speech_part(self.part);
        match self.espeak() {
            Some(k) => f.espeak(k),
            None => f,
        }
    }

    /// For the person: what does not work, in plain words, and what to do, first; the
    /// loader's detail after it.
    pub fn plain(&self) -> String {
        let detail = match &self.source {
            ghost_infer::InferError::EspeakData { message, .. } => message.clone(),
            other => other.to_string(),
        };
        if self.part == ghost_reports::SpeechPart::Espeak
            && detail.starts_with(ghost_infer::espeak::ENV_VAR)
        {
            return format!(
                "Ghost can't speak: {} in ~/.config/ghost/settings.env does not name a usable \
                 espeak-ng-data folder. Fix it or remove it, then restart Ghost. Detail: \
                 {detail}.",
                ghost_infer::espeak::ENV_VAR
            );
        }
        if self.part == ghost_reports::SpeechPart::Espeak {
            return format!(
                "Ghost can't speak: the pronunciation data its voice needs (espeak-ng) is not \
                 usable on this computer. Install Ghost again, or set {} in \
                 ~/.config/ghost/settings.env to an espeak-ng-data folder, then restart Ghost. \
                 Detail: {detail}.",
                ghost_infer::espeak::ENV_VAR
            );
        }
        format!(
            "Ghost's speech models are not loaded ({}): {detail}",
            self.part.as_str()
        )
    }
}

/// Start espeak-ng with the data these settings choose (#168): a few milliseconds, and the
/// same instance Kokoro uses later. Run at the daemon's start and by `ghostd check`, so a
/// voice that cannot start is said before 2.9 GB of models are downloaded for it.
pub fn espeak_ready(
    s: &VoiceSettings,
) -> std::result::Result<&'static ghost_infer::espeak::Espeak, LoadError> {
    ghost_infer::espeak::Espeak::init(s.espeak_data.as_deref())
        .map_err(|e| LoadError::new(ghost_reports::SpeechPart::Espeak, e))
}

/// What hearing needs (docs/design/ghost-voice-refactor.md, M1): Parakeet, shared, and
/// Silero, checked to load. The wake, dictation and a session's transcript run on these
/// alone; nothing here asks for espeak-ng, Kokoro or Smart Turn.
#[derive(Clone)]
pub struct Recognition {
    pub stt: SharedRecognizer,
    /// Loaded per session and per dictation from here; checked once at the load.
    pub silero: PathBuf,
    /// What each model cost to load, in the order loaded (#196, #197).
    pub loads: Vec<Load>,
}

impl Recognition {
    /// ONNX Runtime's library, Parakeet and Silero. A part that does not load is a
    /// [`LoadError`] naming it.
    pub fn load(s: &VoiceSettings) -> anyhow::Result<Self> {
        use ghost_reports::SpeechPart;
        let paths = s.parakeet_paths();
        info!(
            "Loading {} ({})",
            s.stt_model,
            s.stt_quantization.as_deref().unwrap_or("fp32")
        );
        let mut loads = Vec::new();
        // ONNX Runtime's library, loaded once for every model: on its own line (#197), not
        // in Parakeet's, which asks for it first. Its failure is the runtime's, said by the
        // model that needs it below.
        let (runtime, load) = memory::measure_load("onnxruntime", ghost_infer::environment);
        if runtime.is_ok() {
            kept(&mut loads, ((), load));
        }
        let parakeet = kept(
            &mut loads,
            memory::measure_load("parakeet", || Parakeet::load(&paths, s.stt_threads)),
        )
        .map_err(|e| LoadError::new(SpeechPart::Parakeet, e))?
        .english_only(s.stt_english_only);
        // Silero is loaded per session and per dictation; a file that does not load is said
        // now, as a part that does not work, not found later as a session with no VAD.
        kept(
            &mut loads,
            memory::measure_load("silero", || Silero::load(&s.silero_model).map(drop)),
        )
        .map_err(|e| LoadError::new(SpeechPart::Silero, e))?;
        Ok(Self {
            stt: Arc::new(Mutex::new(parakeet)),
            silero: s.silero_model.clone(),
            loads,
        })
    }
}

/// What a spoken session needs beyond hearing: Kokoro (with espeak-ng and, when asked, its
/// windowed halves) and Smart Turn.
pub struct Speech {
    pub tts: SharedSynth,
    pub turn: Arc<Mutex<dyn TurnModel>>,
    pub voices: Vec<String>,
    /// The windowed voice's files missing or broken, so Kokoro renders whole (ADR 0053).
    pub problem: Option<String>,
    pub loads: Vec<Load>,
}

impl Speech {
    /// Kokoro, its halves when asked for, and Smart Turn. A part that does not load is a
    /// [`LoadError`] naming it (espeak-ng's own when it was its data).
    pub fn load(s: &VoiceSettings) -> anyhow::Result<Self> {
        use ghost_reports::SpeechPart;
        let mut loads = Vec::new();
        let mut kokoro = kept(
            &mut loads,
            memory::measure_load("kokoro", || Kokoro::load(&s.kokoro_paths())),
        )
        .map_err(|e| LoadError::new(SpeechPart::Kokoro, e))?;
        let ((halves, problem), windowed) =
            memory::measure_load("kokoro_windowed", || windowed_halves(s));
        if halves.is_some() {
            kept(&mut loads, ((), windowed));
        }
        if let Some((halves, plan)) = halves {
            info!(
                "Kokoro renders a window at a time (first {} frames, context {})",
                plan.first, plan.context
            );
            kokoro = kokoro.with_windows(halves, plan);
        }
        let voices: Vec<String> = kokoro.voices().into_iter().map(String::from).collect();
        let turn = kept(
            &mut loads,
            memory::measure_load("smart_turn", || {
                SmartTurn::load(&s.smart_turn_model, s.smart_turn_threads)
            }),
        )
        .map_err(|e| LoadError::new(SpeechPart::SmartTurn, e))?;
        Ok(Self {
            tts: Arc::new(Mutex::new(kokoro)),
            turn: Arc::new(Mutex::new(turn)),
            voices,
            problem,
            loads,
        })
    }
}

impl Models {
    /// Hearing, then the voice: every model, or the first part that did not load.
    pub fn load(s: &VoiceSettings) -> anyhow::Result<Self> {
        let hearing = Recognition::load(s)?;
        Ok(Self::from_parts(hearing, Speech::load(s)?, s))
    }

    /// Both halves, loaded.
    pub fn from_parts(hearing: Recognition, speech: Speech, s: &VoiceSettings) -> Self {
        let mut loads = hearing.loads;
        loads.extend(speech.loads);
        Self {
            stt: hearing.stt,
            tts: speech.tts,
            turn: speech.turn,
            silero: hearing.silero,
            voices: speech.voices,
            acks: Acks::new(Some(&s.cache_dir)),
            problem: speech.problem,
            loads,
        }
    }

    /// Hearing with no voice: the wake and dictation run on `hearing`, and the voice and
    /// the turn model are [`Unvoiced`], which fail every call with `why` rather than render
    /// silence or guess a turn's end. No session may be built over these (the daemon holds
    /// that); `voices` is empty, and `problem` is `why`.
    pub fn hearing_only(hearing: Recognition, s: &VoiceSettings, why: &str) -> Self {
        let unvoiced = Unvoiced::new(why);
        Self {
            stt: hearing.stt,
            tts: Arc::new(Mutex::new(unvoiced.clone())),
            turn: Arc::new(Mutex::new(unvoiced)),
            silero: hearing.silero,
            voices: Vec::new(),
            acks: Acks::new(Some(&s.cache_dir)),
            problem: Some(why.to_string()),
            loads: hearing.loads,
        }
    }

    /// A session's VAD over Silero, or None when the file isn't there (the harness's
    /// tests feed VAD frames themselves).
    pub fn vad(&self, s: &VoiceSettings) -> Option<VadAnalyzer> {
        match Silero::load(&self.silero) {
            Ok(m) => Some(VadAnalyzer::new(m, s.vad_params())),
            Err(e) => {
                warn!("Silero: {e}; no VAD in this session");
                None
            }
        }
    }
}

/// The voice and the turn model of [`Models::hearing_only`]: every call fails, saying why.
/// Never silence for a voice, never a verdict for a turn.
#[derive(Debug, Clone)]
pub struct Unvoiced {
    why: Arc<str>,
}

impl Unvoiced {
    pub fn new(why: &str) -> Self {
        Self { why: why.into() }
    }

    fn error(&self) -> ghost_infer::InferError {
        ghost_infer::InferError::Model(format!("Ghost's voice is not loaded: {}", self.why))
    }
}

impl crate::tts::Synth for Unvoiced {
    fn voices(&self) -> Vec<String> {
        Vec::new()
    }

    fn synthesize(&mut self, _: &str, _: &str, _: f32) -> ghost_infer::Result<Vec<i16>> {
        Err(self.error())
    }
}

impl TurnModel for Unvoiced {
    fn predict(&mut self, _: &[f32]) -> ghost_infer::Result<ghost_infer::TurnVerdict> {
        Err(self.error())
    }
}

/// A model's load as measured: logged, and kept in `loads` (#196, #197).
fn kept<T>(loads: &mut Vec<Load>, (out, load): (T, Load)) -> T {
    info!(
        "{} loaded in {} ms, {} more memory",
        load.model,
        load.ms,
        memory::human(load.bytes)
    );
    loads.push(load);
    out
}

/// Kokoro's two halves and its window plan, when loaded.
pub type WindowedHalves = (
    ghost_infer::kokoro_windowed::Halves,
    ghost_infer::kokoro_windowed::WindowPlan,
);

/// Kokoro's two halves when the settings ask for the windowed voice (ADR 0053), else none.
/// Asked for and missing or broken, none and the problem: Kokoro renders whole, as it did,
/// and the waiting list says why (a trial model never stops Ghost speaking).
pub fn windowed_halves(s: &VoiceSettings) -> (Option<WindowedHalves>, Option<String>) {
    if s.tts_stream != crate::config::TtsStream::Windowed {
        return (None, None);
    }
    let paths = s.kokoro_halves_paths();
    if !paths.exist() {
        let problem = format!(
            "GHOST_TTS_STREAM=windowed, but Kokoro's halves are not there ({}, {}); Ghost \
             speaks with the whole render. scripts/models.sh kokoro-windowed makes them \
             (docs/releasing.md, \"The speech models\")",
            paths.encoder.display(),
            paths.decoder.display()
        );
        warn!("{problem}");
        return (None, Some(problem));
    }
    match ghost_infer::kokoro_windowed::Halves::load(&paths) {
        Ok(h) => (Some((h, s.window_plan())), None),
        Err(e) => {
            let problem = format!(
                "GHOST_TTS_STREAM=windowed, but Kokoro's halves did not load ({e}); Ghost \
                 speaks with the whole render"
            );
            warn!("{problem}");
            (None, Some(problem))
        }
    }
}

// --- the session's control ---------------------------------------------------------------

/// What the stages and the daemon do to a running session: inject frames at the source,
/// hang up, hold and resume.
pub struct SessionControl {
    pub session_id: String,
    source: mpsc::Sender<Pushed>,
    pub token: CancellationToken,
    pub turns: Arc<TurnControl>,
    pub hold: Arc<HoldState>,
    hold_timer: Mutex<Option<JoinHandle<()>>>,
    hold_timeout: Duration,
    on_phase: OnPhase,
    on_turn: OnTurn,
    on_hang_up: Option<SessionAction>,
    ended: AtomicBool,
}

impl SessionControl {
    pub async fn inject(&self, frames: Vec<Frame>) {
        for frame in frames {
            let _ = self
                .source
                .send(Pushed {
                    frame,
                    direction: Direction::Down,
                })
                .await;
        }
    }

    /// Queue the end behind whatever is queued; the session ends once that has played.
    pub async fn end(&self) {
        if !self.ended.swap(true, Ordering::SeqCst) {
            self.stop_hold_timer();
            self.inject(vec![Frame::End]).await;
        }
    }

    /// Stop now, whatever is queued.
    pub fn cancel(&self) {
        self.ended.store(true, Ordering::SeqCst);
        self.stop_hold_timer();
        self.token.cancel();
    }

    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    /// The model called hang_up: its goodbye in this response is spoken, then the session
    /// ends. The shortcut (`hang_up_now`) has queued its own goodbye already; a hold that
    /// ran out or the idle timeout hangs up with nothing said.
    pub async fn hang_up(&self, keep_current: bool) {
        info!("hang_up");
        self.stop_hold_timer();
        if !keep_current {
            // Nobody will hear what a call still in flight returns: stop it, so the end
            // is not queued behind an app that may take minutes (ADR 0046). The model's
            // own hang_up keeps its reply, and the calls made with it.
            self.turns.stop_calls();
        }
        self.inject(vec![Frame::HangUp { keep_current }]).await;
        if let Some(h) = &self.on_hang_up {
            h().await;
        }
        self.end().await;
    }

    pub async fn hang_up_now(&self) {
        self.hang_up(false).await;
    }

    fn stop_hold_timer(&self) {
        if let Some(t) = self.hold_timer.lock().unwrap().take() {
            t.abort();
        }
    }

    /// Ghost stops listening until addressed by name; the context, the thread and a
    /// pending question keep. Hangs up by itself after `hold_timeout`.
    pub async fn hold(self: &Arc<Self>) {
        if self.hold.on_hold() {
            return;
        }
        info!("hold");
        self.hold.hold();
        self.inject(vec![Frame::ThinkingStop]).await; // no loop while waiting
        self.stop_hold_timer();
        let me = self.clone();
        let timeout = self.hold_timeout;
        *self.hold_timer.lock().unwrap() = Some(tokio::spawn(async move {
            tokio::time::sleep(timeout).await;
            info!(
                "hold: nothing for {:.0}s; hanging up quietly",
                timeout.as_secs_f64()
            );
            me.hang_up(false).await;
        }));
        (self.on_phase)(SessionPhase::Hold).await;
    }

    /// Back to listening; nothing said yet.
    pub async fn unhold(&self) {
        self.stop_hold_timer();
        if !self.hold.on_hold() {
            return;
        }
        self.hold.release();
        info!("hold: resumed");
        (self.on_phase)(SessionPhase::Listening).await;
    }

    /// Addressed by name again: back to listening, with the rest of what was said as the
    /// next turn, or a word that Ghost is here when the name was all.
    pub async fn resume(&self, remainder: String) {
        self.hold.hold(); // the gate cleared itself; unhold expects to do it
        self.unhold().await;
        if !remainder.trim().is_empty() {
            (self.on_turn)("user", remainder.clone()).await;
            self.inject(vec![
                Frame::ThinkingStart,
                Frame::user_text(remainder, true),
            ])
            .await;
        } else {
            self.inject(vec![Frame::Speak(pick(BACK_LINES))]).await;
        }
    }
}

// --- the runner ------------------------------------------------------------------------

/// The stages, their inboxes, and the tasks that run them.
pub struct Pipeline {
    stages: Vec<Box<dyn Stage>>,
    inboxes: Vec<mpsc::Receiver<Pushed>>,
    senders: Vec<mpsc::Sender<Pushed>>,
    end_tx: mpsc::Sender<Pushed>,
    end_rx: mpsc::Receiver<Pushed>,
    clock: Clock,
    observer: Option<Arc<dyn Observer>>,
}

impl Pipeline {
    pub fn new(stages: Vec<Box<dyn Stage>>, observer: Option<Arc<dyn Observer>>) -> Self {
        let mut inboxes = Vec::new();
        let mut senders = Vec::new();
        for _ in &stages {
            let (tx, rx) = mpsc::channel(INBOX);
            senders.push(tx);
            inboxes.push(rx);
        }
        let (end_tx, end_rx) = mpsc::channel(INBOX);
        Self {
            stages,
            inboxes,
            senders,
            end_tx,
            end_rx,
            clock: Clock::new(),
            observer,
        }
    }

    pub fn source(&self) -> mpsc::Sender<Pushed> {
        self.senders[0].clone()
    }

    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    /// Run every stage until the end reaches the last one, or the token is cancelled.
    pub async fn run(self, token: CancellationToken) {
        let n = self.stages.len();
        let mut tasks = Vec::new();
        let (drop_tx, mut drop_rx) = mpsc::channel::<Pushed>(INBOX);
        let drain_up = tokio::spawn(async move { while drop_rx.recv().await.is_some() {} });
        let senders = self.senders;
        let mut inboxes = self.inboxes;
        for (i, mut stage) in self.stages.into_iter().enumerate() {
            let down = if i + 1 < n {
                senders[i + 1].clone()
            } else {
                self.end_tx.clone()
            };
            let up = if i > 0 {
                senders[i - 1].clone()
            } else {
                drop_tx.clone()
            };
            let out = Out::new(
                down,
                up,
                stage.name(),
                self.clock.clone(),
                self.observer.clone(),
            );
            let mut rx = std::mem::replace(&mut inboxes[i], mpsc::channel(1).1);
            let token = token.clone();
            let name = stage.name();
            tasks.push((
                name,
                tokio::spawn(async move {
                    stage.started(&out).await;
                    loop {
                        let next = tokio::select! {
                            biased;
                            _ = token.cancelled() => None,
                            p = rx.recv() => p,
                        };
                        let Some(p) = next else { break };
                        let ends = matches!(p.frame, Frame::End) && p.direction == Direction::Down;
                        stage.process(p.frame, p.direction, &out).await;
                        if ends {
                            break;
                        }
                    }
                    stage.stopped().await;
                }),
            ));
        }
        drop(senders);
        drop(drop_tx);
        let mut end_rx = self.end_rx;
        tokio::select! {
            _ = token.cancelled() => {}
            _ = async {
                while let Some(p) = end_rx.recv().await {
                    if matches!(p.frame, Frame::End) {
                        break;
                    }
                }
            } => {}
        }
        for (name, mut t) in tasks {
            if tokio::time::timeout(Duration::from_secs(5), &mut t)
                .await
                .is_err()
            {
                // A stage that did not finish in its time is stopped, not left running
                // with what it holds for the rest of the daemon's life (#195).
                warn!("pipeline: the {name} stage did not finish in 5 s; stopping it");
                t.abort();
            }
        }
        drain_up.abort();
    }
}

// --- the session -------------------------------------------------------------------------

/// What the daemon gives a session besides the models and the transport.
#[derive(Default)]
pub struct SessionHooks {
    pub on_turn: Option<OnTurn>,
    pub on_phase: Option<OnPhase>,
    pub on_hang_up: Option<SessionAction>,
    pub on_conversation: Option<OnSwitch>,
    pub on_latency: Option<crate::latency::Sink>,
    /// The loudness of Ghost's own voice as it plays (`crate::level`); never the microphone.
    pub on_level: Option<crate::level::OnLevel>,
    /// What the session is doing, by name and never in words (`crate::activity`, ADR 0055).
    pub on_activity: Option<crate::activity::OnActivity>,
    /// The operator's turn as it closed, with the words the model was given, or taken
    /// back (`TurnRecord`, ADR 0058): the screen's and the phone's final words for it.
    pub on_heard: Option<OnTurnRecord>,
    /// Which words of Ghost's reply are heard now (`crate::level::OnSaid`, ADR 0058).
    pub on_said: Option<crate::level::OnSaid>,
    /// Each call and what it returned (`crate::tools::OnResult`, ADR 0058).
    pub on_result: Option<crate::tools::OnResult>,
    /// Each segment's read as numbers, level and word count (`crate::stt::OnRead`): the
    /// microphone's health (ADR 0064). Never the words or the audio.
    pub on_read: Option<crate::stt::OnRead>,
    /// Told once a session that the room is too loud to tell the person from it
    /// (`crate::stt::OnTooLoud`, ADR 0072): the microphone's health note says so.
    pub on_too_loud: Option<crate::stt::OnTooLoud>,
}

/// How a session opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Greeting {
    /// One of `GREETINGS` (or `THREAD_GREETINGS` for an agent).
    Varied,
    Text(String),
    /// No greeting: the model runs on the context (a context note, a phone that connects).
    None,
    /// The first meeting (ADR 0059 as amended 2026-11-14): Ghost's own words, said first in
    /// every case, before a first utterance's turn too, so the first thing a newcomer hears
    /// never waits on the model.
    Intro(String),
}

/// What a session says before anything else, whatever opens it: the first meeting's line.
/// Never the model's: it is the greeting's own text.
pub fn intro_frame(greeting: &Greeting) -> Option<Frame> {
    match greeting {
        Greeting::Intro(t) => Some(Frame::Speak(t.clone())),
        _ => None,
    }
}

pub struct SessionParams {
    pub settings: Arc<VoiceSettings>,
    pub models: Arc<Models>,
    pub model: Arc<dyn ModelPort>,
    /// The model a turn's first call goes to, when the connection names one (ADR 0050).
    pub fast_model: Option<Arc<dyn ModelPort>>,
    pub sources: Vec<ToolSource>,
    pub gate: Arc<WriteGate>,
    pub events: Option<Arc<Events>>,
    pub media: Media,
    pub greeting: Greeting,
    /// What the operator said right after the wake phrase: the first user turn, no greeting.
    pub first_utterance: Option<String>,
    /// The first utterance was typed in the desktop app, not spoken (ADR 0052): it gets the
    /// written style's note.
    pub first_typed: bool,
    pub hooks: SessionHooks,
    /// What brings a session back from hold (ADR 0021); the desk's wake phrases by default.
    pub wake_phrases: Option<Vec<String>>,
    pub wake_fuzzy: f64,
    pub conversations: Option<Arc<Conversations>>,
    pub start_in: String,
    pub latency_log: Option<PathBuf>,
    /// What an agent's session reaches: every connected app and Ghost's own sources (ADR 0035).
    pub reach: Option<Reach>,
    /// Into the model's context before the greeting, without running it: why Ghost
    /// started this session itself (ADR 0032).
    pub context_note: Option<String>,
    /// The realtime voice in front (ADR 0063): only when the operator chose it, for the
    /// desk with its microphone open. `None` builds exactly the local pipeline.
    pub realtime: Option<crate::realtime::stage::RealtimeParams>,
}

pub struct GhostSession {
    pub session_id: String,
    pub control: Arc<SessionControl>,
    pub conversation: Option<Arc<ConversationRuntime>>,
    pub latency: Option<Arc<LatencyObserver>>,
    pub context: SharedContext,
    pipeline: Mutex<Option<Pipeline>>,
    task: Mutex<Option<JoinHandle<()>>>,
    opening: Mutex<Option<Vec<Frame>>>,
    media_out: Mutex<Option<Arc<dyn crate::rtvi::RtviSink>>>,
}

impl GhostSession {
    /// Spawn the stages; with `open`, greet or run the first turn now.
    pub async fn start(&self, open: bool) {
        let pipeline = self.pipeline.lock().unwrap().take();
        let Some(pipeline) = pipeline else { return };
        if let Some(l) = &self.latency {
            l.set_clock(pipeline.clock());
        }
        let token = self.control.token.clone();
        *self.task.lock().unwrap() = Some(tokio::spawn(pipeline.run(token)));
        if open {
            self.open().await;
        }
    }

    /// The greeting or the first turn, for a transport whose far end connects after the
    /// pipeline starts.
    pub async fn open(&self) {
        let frames = self.opening.lock().unwrap().take();
        if let Some(frames) = frames {
            self.control.inject(frames).await;
        }
    }

    /// Wait until the pipeline has ended. Whoever awaits this owns the pipeline: stopped
    /// while it waits (the daemon aborts a phone call that won't wind down), it takes the
    /// pipeline and the session's token down with it rather than leaving them running with
    /// nobody waiting (#195).
    pub async fn run(&self) {
        let cancel_on_exit = self.control.token.clone().drop_guard();
        let task = self.task.lock().unwrap().take();
        if let Some(t) = task {
            let _ = AbortOnDropHandle::new(t).await;
        }
        self.control.stop_hold_timer();
        // The pipeline has ended however it ended: anything still holding the session's
        // token (a turn's calls, a stage's own task) stops with it (#195).
        drop(cancel_on_exit);
        if let Some(c) = &self.conversation {
            c.flush_user(); // the session's last turn
        }
        if let Some(l) = &self.latency {
            l.flush(); // the turn that was open when the session ended
        }
    }

    pub async fn end(&self) {
        // The operator ended it: a call still in flight stops, and the end is not queued
        // behind it.
        self.control.turns.stop_calls();
        self.control.end().await;
    }

    pub async fn cancel(&self) {
        self.control.cancel();
    }

    pub fn ended(&self) -> bool {
        self.control.ended()
    }

    pub async fn inject(&self, frames: Vec<Frame>) {
        self.control.inject(frames).await;
    }

    /// A typed user turn: goes through the LLM, the tools and the gate like speech. A
    /// typed turn during a hold ends the hold first (ADR 0021).
    pub async fn say_text(&self, text: &str) {
        self.control.unhold().await;
        if let Some(c) = &self.conversation {
            // a transfer in flight: let its context land first
            c.wait_settled(Duration::from_secs(8)).await;
            c.record("user", text);
        }
        self.control
            .inject(vec![Frame::ThinkingStart, Frame::typed_text(text)])
            .await;
    }

    /// Tell the model something happened outside the conversation and have it respond.
    pub async fn system_note(&self, note: &str) {
        self.control
            .inject(vec![Frame::user_text(note, true)])
            .await;
    }

    /// Transfer the session to an agent by slug (the desktop's Agents screen).
    pub async fn switch(&self, slug: &str) -> bool {
        let Some(c) = &self.conversation else {
            return false;
        };
        let Ok(Some(target)) = c.conversations().get(slug) else {
            return false;
        };
        let frames = c.switch(&target, "", "").await;
        if frames.is_empty() {
            return false;
        }
        self.control.inject(frames).await;
        true
    }

    /// Send `data` to a connected client as an RTVI `server-message`.
    pub async fn send_server_message(&self, data: serde_json::Value) {
        let sink = self.media_out.lock().unwrap().clone();
        if let Some(s) = sink {
            s.send(crate::rtvi::server_message(data)).await;
        }
    }

    pub fn set_rtvi(&self, sink: Arc<dyn crate::rtvi::RtviSink>) {
        *self.media_out.lock().unwrap() = Some(sink);
    }
}

/// Build one session. `first_utterance` is what the operator said right after the wake
/// phrase; when given it is the first user turn and there is no greeting. With
/// `conversations` the session opens in `start_in` (normally `ghost`), seeded from its
/// memory, in its voice, and can be transferred (ADR 0014).
///
/// Every turn's timeline (`latency`) is logged and, with `latency_log`, appended there;
/// `on_latency` gets each record too. The media's origin (desk, phone) is only a label
/// on those records.
pub fn build_session(p: SessionParams) -> GhostSession {
    let settings = p.settings;
    let session_id = uuid::Uuid::new_v4().simple().to_string();
    let origin = p.media.origin;
    let realtime = p.realtime;
    let latency = settings.latency.then(|| {
        let mut obs = LatencyObserver::new(&session_id, origin, Some(&p.model.model_name()))
            .with_log(
                p.latency_log.clone(),
                (settings.latency_max_mb * 1024.0 * 1024.0) as u64,
            );
        if realtime.is_some() {
            obs = obs.with_voice("realtime");
        }
        if let Some(sink) = p.hooks.on_latency.clone() {
            obs = obs.with_sink(sink);
        }
        Arc::new(obs)
    });
    let probe: Arc<dyn crate::latency::LatencyProbe> = match &latency {
        Some(l) => l.clone(),
        None => crate::latency::null_probe(),
    };
    let observer: Option<Arc<dyn Observer>> = {
        let mut all: Vec<Arc<dyn Observer>> = Vec::new();
        if let Some(l) = latency.clone() {
            all.push(l as Arc<dyn Observer>);
        }
        if let Some(on) = p.hooks.on_activity.clone() {
            all.push(Arc::new(crate::activity::ActivityObserver::new(on)));
        }
        match all.len() {
            0 => None,
            1 => all.pop(),
            _ => Some(Arc::new(crate::activity::Observers(all))),
        }
    };
    let events = p.events.unwrap_or_default();

    let session_token = CancellationToken::new();
    let turns = TurnControl::new(session_token.clone());
    let mut sources = p.sources;
    let fragments: Vec<String> = sources
        .iter()
        .map(|a| a.prompt.clone())
        .filter(|f| !f.is_empty())
        .collect();
    let on_turn_outer = p.hooks.on_turn.unwrap_or_else(no_turn);
    let on_phase = p.hooks.on_phase.unwrap_or_else(no_phase);
    let on_level = p.hooks.on_level;
    let on_said = p.hooks.on_said;
    let on_result = p.hooks.on_result;
    let on_read = p.hooks.on_read;
    let on_too_loud = p.hooks.on_too_loud;

    let runtime = p.conversations.map(|convs| {
        sources.push(ghost_core::conversations::conversations_source(&convs));
        ConversationRuntime::new(
            convs,
            p.gate.clone(),
            &session_id,
            fragments.clone(),
            TTS_SAMPLE_RATE,
            settings.compact_keep_messages,
            &p.start_in,
            p.hooks.on_conversation.clone(),
            p.reach.clone(),
        )
        .with_turns(turns.clone())
    });

    // The pipeline's inboxes exist before the stages, so the control can inject at the source.
    let mut stages: Vec<(Option<Slot>, Box<dyn Stage>)> = Vec::new();

    let (source_tx, source_rx) = mpsc::channel::<Pushed>(INBOX);

    // The operator's words since Ghost last spoke, and that reply: what a change was asked
    // for in, read by the gate as a possible yes (ghost_core.request).
    let heard: Arc<Mutex<(Vec<String>, String)>> =
        Arc::new(Mutex::new((Vec::new(), String::new())));
    // Whether Ghost's voice is at the speaker, by handle: the output stage sets it, and
    // the stages that must not take Ghost's voice for the operator's read it before the
    // BotStarted frame has made its way up behind a TTS stage still rendering the reply.
    let speaking = Speaking::new();
    let echo = Arc::new(Mutex::new(
        EchoFilter::new(settings.echo_window_secs)
            .with_speaking(speaking.clone())
            .with_warmup(settings.echo_warmup.unwrap_or(true)),
    ));
    // Each clause as it is rendered, a clause ahead of the speaker: what a leak of
    // Ghost's own voice would read as.
    let on_say: crate::tts::OnSay = {
        let echo = echo.clone();
        Arc::new(move |text: &str| echo.lock().unwrap().saying(text))
    };
    let last_request: crate::tools::LastRequest = {
        let heard = heard.clone();
        Arc::new(move || {
            let h = heard.lock().unwrap();
            (h.0.join(" "), h.1.clone())
        })
    };
    let on_turn: OnTurn = {
        let heard = heard.clone();
        let runtime = runtime.clone();
        let outer = on_turn_outer.clone();
        let echo = echo.clone();
        Arc::new(move |role, text| {
            let heard = heard.clone();
            let runtime = runtime.clone();
            let outer = outer.clone();
            let echo = echo.clone();
            Box::pin(async move {
                {
                    let mut h = heard.lock().unwrap();
                    if role == "assistant" {
                        echo.lock().unwrap().spoke(&text);
                        h.1 = text.clone();
                        h.0.clear();
                    } else if role == "user" {
                        h.0.push(text.clone());
                    }
                }
                if let Some(rt) = &runtime
                    && (role == "user" || role == "assistant")
                {
                    rt.record(role, &text);
                }
                outer(role, text).await;
            })
        })
    };
    // A spoken turn, once, with its final words: the store and the gate's request keep
    // that, not the pieces it was heard in (`crate::tap::TurnRecord`). The pieces still go
    // out as they come, to whatever shows them (`UserTap`).
    let on_heard = p.hooks.on_heard.clone();
    // The realtime voice's shared state (ADR 0063): its gate learns each spoken turn here.
    let rt_shared = realtime
        .as_ref()
        .map(|_| Arc::new(crate::realtime::stage::Shared::default()));
    let on_record: OnTurnRecord = {
        let heard = heard.clone();
        let runtime = runtime.clone();
        let rt_shared = rt_shared.clone();
        Arc::new(move |record| {
            if let Some(sh) = &rt_shared {
                match &record {
                    TurnRecord::Closed(text) => sh.closed(text),
                    TurnRecord::Reopened => sh.reopened(),
                }
            }
            let told = on_heard.as_ref().map(|on| on(record.clone()));
            {
                let mut h = heard.lock().unwrap();
                match &record {
                    TurnRecord::Closed(text) => h.0.push(text.clone()),
                    TurnRecord::Reopened => {
                        h.0.pop();
                    }
                }
            }
            if let Some(rt) = &runtime {
                match &record {
                    TurnRecord::Closed(text) => rt.hold_user(text),
                    TurnRecord::Reopened => rt.withdraw_user(),
                }
            }
            Box::pin(async move {
                if let Some(t) = told {
                    t.await;
                }
            })
        })
    };
    let on_caption: OnTurn = {
        let outer = on_turn_outer.clone();
        Arc::new(move |role, text| outer(role, text))
    };
    let control = Arc::new(SessionControl {
        session_id: session_id.clone(),
        source: source_tx,
        token: session_token.clone(),
        turns: turns.clone(),
        hold: Arc::new(HoldState::default()),
        hold_timer: Mutex::new(None),
        hold_timeout: Duration::from_secs_f64(settings.hold_timeout_secs.max(0.0)),
        on_phase: on_phase.clone(),
        on_turn: on_turn.clone(),
        on_hang_up: p.hooks.on_hang_up.clone(),
        ended: AtomicBool::new(false),
    });
    let hold_state = control.hold.clone();
    let held: Arc<dyn Fn() -> bool + Send + Sync> = {
        let h = hold_state.clone();
        Arc::new(move || h.on_hold())
    };

    let hang_up: SessionAction = {
        let c = control.clone();
        Arc::new(move || {
            let c = c.clone();
            Box::pin(async move { c.hang_up(true).await })
        })
    };
    let hang_up_now: SessionAction = {
        let c = control.clone();
        Arc::new(move || {
            let c = c.clone();
            Box::pin(async move { c.hang_up_now().await })
        })
    };
    let hold_action: SessionAction = {
        let c = control.clone();
        Arc::new(move || {
            let c = c.clone();
            Box::pin(async move { c.hold().await })
        })
    };
    let on_resume: OnResume = {
        let c = control.clone();
        Arc::new(move |remainder| {
            let c = c.clone();
            Box::pin(async move { c.resume(remainder).await })
        })
    };

    // The model's context, the tools, the dispatcher.
    let system = match &runtime {
        Some(rt) => rt.system_prompt(None),
        None => build_system_prompt(&fragments, &Persona::ghost()),
    };
    let mut context = Context::new(system);
    if let Some(rt) = &runtime {
        context.messages = rt.initial_messages(None);
    }
    let context: SharedContext = Arc::new(Mutex::new(context));
    let last_assistant: crate::confirmation::LastAssistant = {
        let ctx = context.clone();
        Arc::new(move || last_assistant_text(&ctx.lock().unwrap()))
    };
    let record: Option<crate::tools::OnCall> = runtime.clone().map(|rt| {
        let rt = rt.clone();
        Arc::new(
            move |name: &str, args: &serde_json::Map<String, serde_json::Value>| {
                rt.record_call(name, args)
            },
        ) as crate::tools::OnCall
    });
    let dispatcher = ToolDispatcher::new(ToolsParams {
        sources: sources.clone(),
        gate: p.gate.clone(),
        session_id: session_id.clone(),
        on_hang_up: hang_up.clone(),
        on_hold: Some(hold_action.clone()),
        turns: Some(turns.clone()),
        events: Some(events.clone()),
        conversations: runtime.clone(),
        on_call: record,
        last_request: Some(last_request),
        probe: Some(probe.clone()),
    });
    if let Some(on) = on_result {
        dispatcher.set_on_result(on);
    }
    let tools = dispatcher.schemas();
    let options = Options {
        max_tokens: settings.llm_max_tokens,
        thinking: (!settings.llm_thinking.is_empty()).then(|| settings.llm_thinking.clone()),
        cache_system: true,
        effort: None,
    };
    let inject: crate::llm::Inject = {
        let c = control.clone();
        Arc::new(move |frames| {
            let c = c.clone();
            Box::pin(async move { c.inject(frames).await })
        })
    };
    let inject_rt = inject.clone();
    let hold_rt = hold_action.clone();

    // Interceptors: Ghost's fixed intents, then the sources'.
    let mut interceptors: Vec<Arc<dyn ghost_core::TurnInterceptor>> = Vec::new();
    if settings.quick_intents {
        interceptors.push(Arc::new(QuickIntents));
    }
    for a in &sources {
        interceptors.extend(a.interceptors.iter().cloned());
    }

    // The stages, in the Python's order.
    let Media {
        input,
        output,
        origin: media_origin,
        ..
    } = p.media;
    stages.push((
        Some(Slot::AudioIn),
        Box::new(AudioInput::new(input, session_token.clone())),
    ));
    if let Some(sh) = &rt_shared {
        stages.push((
            None,
            Box::new(crate::realtime::stage::Uplink::new(
                sh.clone(),
                hold_state.clone(),
                speaking.clone(),
            )),
        ));
    }
    let wake_phrases: Vec<String> = p
        .wake_phrases
        .unwrap_or_else(|| DEFAULT_WAKE_PHRASES.iter().map(|s| s.to_string()).collect());
    // The person or the room (ADR 0072): where the daemon turned it on for this microphone.
    let room = (settings.room_gate == Some(true)).then(|| {
        crate::stt::RoomGuard::new(
            settings.room(),
            wake_phrases.clone(),
            p.wake_fuzzy,
            on_too_loud,
        )
        .with_person(settings.room_person_db)
    });
    let interim = if settings.barge_in_min_words > 0 {
        settings.barge_in_interim_secs
    } else {
        0.0
    };
    stages.push((
        None,
        Box::new(
            ParakeetStt::new(
                p.models.stt.clone(),
                p.models.vad(&settings),
                settings.vad_params(),
                interim,
            )
            .with_params_over_ghost(settings.vad_params_over_ghost())
            .with_closing_start_secs(settings.vad_closing_start_secs)
            .with_speaking(speaking.clone())
            .with_early_read(settings.stt_early_read)
            .with_early_read_after(settings.stt_early_read_after_secs)
            .with_on_read(on_read)
            .with_room(room)
            .with_meter_if(media_origin == "desk", crate::meter::Source::Session),
        ),
    ));
    let hold_gate =
        HoldGate::new(on_resume, Some(wake_phrases), p.wake_fuzzy).with_state(hold_state.clone());
    stages.push((None, Box::new(hold_gate))); // on hold, nothing below hears the room (ADR 0021)
    stages.push((None, Box::new(SharedEcho(echo.clone()))));
    stages.push((
        None,
        Box::new(UserTap::new(
            on_caption,
            on_phase.clone(),
            Some(held.clone()),
        )),
    ));
    stages.push((
        None,
        Box::new(
            InterceptorProcessor::new(interceptors, p.gate.clone(), &session_id, hang_up_now)
                .with_hold(hold_action)
                .with_last_assistant(last_assistant.clone())
                .with_probe(probe.clone())
                .with_events(events.clone())
                .with_speaking(speaking.clone())
                .with_barge_in_min_words(settings.barge_in_min_words)
                .with_turns(turns.clone())
                .with_record(on_record.clone()),
        ),
    ));
    if let Some(sh) = &rt_shared {
        stages.push((
            None,
            Box::new(crate::realtime::stage::ConfirmWatch::new(
                sh.clone(),
                p.gate.clone(),
                &session_id,
                speaking.clone(),
            )),
        ));
    }
    stages.push((
        Some(Slot::AfterStt),
        Box::new(
            ConfirmationProcessor::new(p.gate.clone(), &session_id, last_assistant)
                .with_events(events.clone())
                .with_probe(probe.clone())
                .with_speaking(speaking.clone()),
        ),
    ));
    let analyzer = SmartTurnAnalyzer::new(
        p.models.turn.clone(),
        SmartTurnParams {
            stop_secs: settings.turn_stop_secs,
            unfinished_secs: settings.turn_unfinished_secs,
            sentence_min_prob: settings.turn_sentence_min_prob,
            number_secs: settings.turn_number_secs,
            pre_speech_secs: settings.turn_pre_speech_secs,
            ..SmartTurnParams::default()
        },
    );
    let on_idle: crate::turns::OnIdle = {
        let c = control.clone();
        let secs = settings.idle_timeout_secs;
        Arc::new(move || {
            let c = c.clone();
            Box::pin(async move {
                info!("idle for {secs}s");
                c.hang_up(true).await;
            })
        })
    };
    stages.push((
        Some(Slot::BeforeLlm),
        Box::new(
            UserAggregator::new(
                settings.barge_in_min_words,
                Some(analyzer),
                settings.turn_grace_secs,
                // With the realtime voice in front the agent never answers early (ADR 0063),
                // nor on a model that keeps its own history (ADR 0069: Claude Code), which
                // can't take back an answer to words the operator went on from.
                settings.turn_speculate && rt_shared.is_none() && p.model.speculates(),
                turns.clone(),
            )
            .with_confident_close(
                settings.turn_confident_grace_secs,
                settings.turn_confident_prob,
            )
            .with_reopen_started(settings.turn_reopen_started_secs)
            .with_probe(probe.clone())
            .with_idle(settings.idle_timeout_secs, on_idle, held.clone())
            .with_reader(settings.turn_reread.then(|| p.models.stt.clone()))
            .with_record(on_record)
            .with_speaking(speaking.clone()),
        ),
    ));
    if let Some(sh) = &rt_shared {
        stages.push((
            None,
            Box::new(crate::realtime::stage::Gate::new(sh.clone())),
        ));
    }
    let compaction = runtime.as_ref().map(|_| Compaction {
        trigger_tokens: settings.compact_trigger_tokens,
        keep_messages: settings.compact_keep_messages,
        summary_tokens: settings.compact_summary_tokens,
    });
    let tts_settings = match &runtime {
        Some(rt) => match rt.conversations().voice_for(&rt.active()) {
            Ok((voice, speed)) => TtsSettings { voice, speed },
            Err(_) => TtsSettings {
                voice: settings.tts_voice.clone(),
                speed: settings.tts_speed,
            },
        },
        None => TtsSettings {
            voice: settings.tts_voice.clone(),
            speed: settings.tts_speed,
        },
    };
    // The reply's first clause is rendered while the reply is held (ADR 0049): with the
    // local voice unless set otherwise, never behind a paid one.
    // Not behind the realtime voice, which says the reply itself (ADR 0063).
    let prerender = (settings.prerender()
        && settings.tts_engine != "elevenlabs"
        && rt_shared.is_none())
    .then(|| {
        crate::tts::Prerender::new(
            p.models.tts.clone(),
            tts_settings.clone(),
            settings.clause_min_words(),
            Some(probe.clone()),
        )
        .with_first_clause(settings.tts_first_clause_words)
    });
    if settings.tts_prerender == Some(true) && settings.tts_engine == "elevenlabs" {
        warn!(
            "tts: GHOST_TTS_PRERENDER is on, but rendering ahead is Kokoro's only; the cloud voice renders as it speaks"
        );
    }
    stages.push((
        Some(Slot::AfterLlm),
        Box::new(
            LlmStage::new(
                p.model.clone(),
                context.clone(),
                tools,
                options,
                dispatcher.clone(),
                turns.clone(),
                inject,
                runtime.clone(),
            )
            .with_fast(p.fast_model.clone())
            .with_fast_ask(settings.fast_ask())
            .with_race(settings.llm_race)
            .with_fast_reads(
                (settings.llm_fast_reads && p.fast_model.is_some()).then(|| {
                    let d = dispatcher.clone();
                    crate::llm::FastReads {
                        is_read: Arc::new(move |name: &str| d.is_read(name)),
                        max_chars: settings.llm_fast_read_max_chars,
                        rounds: settings.llm_fast_read_rounds.max(1),
                    }
                }),
            )
            .with_prerender(prerender.clone())
            .with_compaction(compaction),
        ),
    ));
    stages.push((
        None,
        Box::new(NarrationCut::default().with_turns(turns.clone())),
    ));
    if let (Some(sh), Some(params)) = (&rt_shared, realtime) {
        stages.push((
            None,
            Box::new(crate::realtime::stage::Voice::new(
                crate::realtime::stage::VoiceParts {
                    shared: sh.clone(),
                    params,
                    gate: p.gate.clone(),
                    session_id: session_id.clone(),
                    on_turn: on_turn.clone(),
                    inject: inject_rt.clone(),
                    hang_up: hang_up.clone(),
                    hold: hold_rt.clone(),
                    probe: probe.clone(),
                    session: session_token.clone(),
                },
            )),
        ));
    }
    // At the turn's first call to an app, a word or two before the tools run (#43). Kokoro
    // only: an ElevenLabs reply would answer in another voice than the acknowledgment. Not
    // behind the realtime voice, which says its own few words.
    if settings.ack && settings.tts_engine != "elevenlabs" && rt_shared.is_none() {
        let outside: Outside = {
            let d = dispatcher.clone();
            Arc::new(move |name: &str| d.outside(name))
        };
        let on_ack: crate::tts::OnSay = {
            let echo = echo.clone();
            Arc::new(move |text: &str| echo.lock().unwrap().acked(text))
        };
        stages.push((
            None,
            Box::new(
                AckStage::new(
                    p.models.acks.clone(),
                    p.models.tts.clone(),
                    outside,
                    &tts_settings.voice,
                    tts_settings.speed,
                    turns.clone(),
                )
                .with_settle(settings.turn_grace_secs)
                .with_first_sound(settings.first_sound())
                .with_on_ack(on_ack),
            ),
        ));
    }
    stages.push((
        None,
        Box::new(ThinkingSoundProcessor::new(
            settings.thinking_delay_secs,
            Some(held.clone()),
        )),
    ));
    let on_marker: Option<crate::tap::OnMarker> = runtime
        .clone()
        .map(|rt| Arc::new(move |slug: &str| rt.on_marker(slug)) as crate::tap::OnMarker);
    stages.push((
        Some(Slot::BeforeTts),
        Box::new(AssistantTap::new(on_turn.clone(), on_marker)),
    ));
    let line: Option<Arc<dyn Fn() -> Option<String> + Send + Sync>> = runtime.clone().map(|rt| {
        Arc::new(move || Some(rt.active().slug)) as Arc<dyn Fn() -> Option<String> + Send + Sync>
    });
    let tts = session_tts(
        &settings,
        p.models.tts.clone(),
        tts_settings,
        settings.clause_min_words(),
        line,
        VoiceHooks {
            turns: turns.clone(),
            on_say: Some(on_say),
            prerender,
        },
    );
    stages.push((Some(Slot::AudioOut), tts));
    stages.push((None, Box::new(ThinkingSoundCut)));
    let mut audio_out = AudioOutput::new(output)
        .with_speaking(speaking)
        .with_turns(turns.clone());
    if let Some(on) = on_level {
        audio_out = audio_out.with_level(on);
        if let Some(said) = on_said {
            audio_out = audio_out.with_said(said);
        }
    }
    stages.push((None, Box::new(audio_out)));

    let stages = assemble(stages, Vec::new());
    let mut pipeline = Pipeline::new(stages, observer);
    // The source inbox is the control's: swap the pipeline's first inbox for it.
    pipeline.senders[0] = control.source.clone();
    pipeline.inboxes[0] = source_rx;

    // What opens the session.
    let mut opening: Vec<Frame> = Vec::new();
    if let Some(rt) = &runtime {
        opening.extend(rt.start_frames());
    }
    if let Some(note) = &p.context_note {
        opening.push(Frame::user_text(note, false));
    }
    if let Some(intro) = intro_frame(&p.greeting) {
        opening.push(intro);
    }
    if let Some(first) = &p.first_utterance {
        if let Some(rt) = &runtime {
            rt.record("user", first);
        }
        opening.push(Frame::ThinkingStart);
        opening.push(if p.first_typed {
            Frame::typed_text(first)
        } else {
            Frame::user_text(first, true)
        });
    } else {
        if settings.llm_warm && !matches!(p.greeting, Greeting::None) {
            // The first turn is a few seconds off: its prompt is cached meanwhile.
            opening.push(Frame::WarmCache);
        }
        match &p.greeting {
            Greeting::Varied => {
                let text = match &runtime {
                    Some(rt) if !rt.active().is_ghost() => {
                        pick(THREAD_GREETINGS).replace("{name}", &rt.active().name)
                    }
                    _ => pick(GREETINGS),
                };
                opening.push(Frame::Speak(text));
            }
            Greeting::Text(t) => opening.push(Frame::Speak(t.clone())),
            Greeting::None => opening.push(Frame::RunLlm),
            // Said above, before everything.
            Greeting::Intro(_) => {}
        }
    }

    GhostSession {
        session_id,
        control,
        conversation: runtime,
        latency,
        context,
        pipeline: Mutex::new(Some(pipeline)),
        task: Mutex::new(None),
        opening: Mutex::new(Some(opening)),
        media_out: Mutex::new(None),
    }
}

/// The echo filter shared with the taps: `spoke` is fed by the assistant's turns.
struct SharedEcho(Arc<Mutex<EchoFilter>>);

#[async_trait::async_trait]
impl Stage for SharedEcho {
    fn name(&self) -> &'static str {
        "echo"
    }

    async fn process(&mut self, frame: Frame, direction: Direction, out: &Out) {
        // The filter's own rule, under the lock and without an await: the lock is a
        // std mutex the taps also take.
        let drop = self.0.lock().unwrap().drops(&frame);
        if drop {
            return;
        }
        out.forward(frame, direction).await;
    }
}

/// The slug a session starts in when none is named.
pub fn default_start_in() -> String {
    GHOST.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intro_greeting_and_windowed_voice_fallback() {
        let line = "Hi, I'm Ghost.";
        match intro_frame(&Greeting::Intro(line.into())) {
            Some(Frame::Speak(t)) => assert_eq!(t, line),
            other => panic!("expected the line itself, got {other:?}"),
        }
        assert!(intro_frame(&Greeting::Varied).is_none());
        assert!(intro_frame(&Greeting::Text(line.into())).is_none());
        assert!(intro_frame(&Greeting::None).is_none());

        let dir = tempfile::tempdir().unwrap();
        let settings = |stream: &str| {
            let d = dir.path().to_string_lossy().to_string();
            let stream = stream.to_string();
            VoiceSettings::from_vars(move |name| match name {
                "GHOST_TTS_STREAM" => Some(stream.clone()),
                "GHOST_TTS_STREAM_DIR" => Some(d.clone()),
                _ => None,
            })
            .unwrap()
        };
        let (halves, problem) = windowed_halves(&settings("whole"));
        assert!(halves.is_none() && problem.is_none());
        let (halves, problem) = windowed_halves(&settings("windowed"));
        assert!(halves.is_none());
        let problem = problem.expect("a problem for the waiting list");
        assert!(problem.contains("kokoro-encoder.onnx"), "{problem}");
        assert!(
            problem.contains("scripts/models.sh kokoro-windowed"),
            "{problem}"
        );
        assert!(problem.contains("whole render"), "{problem}");
        std::fs::write(dir.path().join("kokoro-encoder.onnx"), b"not a model").unwrap();
        std::fs::write(dir.path().join("kokoro-decoder.onnx"), b"not a model").unwrap();
        let (halves, problem) = windowed_halves(&settings("windowed"));
        assert!(halves.is_none());
        assert!(problem.unwrap().contains("did not load"));
        assert!(
            VoiceSettings::from_vars(|n| (n == "GHOST_TTS_STREAM").then(|| "fast".into())).is_err()
        );
    }

    #[tokio::test]
    async fn session_teardown_cleans_up_on_end_cancel_and_aborted_waiter() {
        // Both normal end and cancel clear the hold timer and cancel the session token (#195).
        for cancel in [false, true] {
            let (tx, mut rx) = mpsc::channel::<Pushed>(8);
            let token = CancellationToken::new();
            let control = Arc::new(SessionControl {
                session_id: "s".into(),
                source: tx,
                token: token.clone(),
                turns: TurnControl::new(token.clone()),
                hold: Arc::new(HoldState::default()),
                hold_timer: Mutex::new(Some(tokio::spawn(async {
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                }))),
                hold_timeout: Duration::from_secs(1),
                on_phase: no_phase(),
                on_turn: no_turn(),
                on_hang_up: None,
                ended: AtomicBool::new(false),
            });
            let session = GhostSession {
                session_id: "s".into(),
                control: control.clone(),
                conversation: None,
                latency: None,
                context: Arc::new(Mutex::new(Context::new(""))),
                pipeline: Mutex::new(None),
                task: Mutex::new(Some(tokio::spawn(async move {
                    while let Some(p) = rx.recv().await {
                        if matches!(p.frame, Frame::End) {
                            break;
                        }
                    }
                }))),
                opening: Mutex::new(None),
                media_out: Mutex::new(None),
            };
            if cancel {
                session.cancel().await;
                drop(session.control.source.clone());
                control.inject(vec![Frame::End]).await;
            } else {
                session.end().await;
            }
            session.run().await;
            assert!(
                control.hold_timer.lock().unwrap().is_none(),
                "cancel={cancel}"
            );
            assert!(token.is_cancelled(), "cancel={cancel}");
        }

        // Aborting the task awaiting run() stops the pipeline and cancels the session token (#195).
        let (tx, _rx) = mpsc::channel::<Pushed>(8);
        let token = CancellationToken::new();
        let control = Arc::new(SessionControl {
            session_id: "s".into(),
            source: tx,
            token: token.clone(),
            turns: TurnControl::new(token.clone()),
            hold: Arc::new(HoldState::default()),
            hold_timer: Mutex::new(None),
            hold_timeout: Duration::from_secs(1),
            on_phase: no_phase(),
            on_turn: no_turn(),
            on_hang_up: None,
            ended: AtomicBool::new(false),
        });
        let dropped = Arc::new(AtomicBool::new(false));
        let held = Stuck(dropped.clone());
        let session = Arc::new(GhostSession {
            session_id: "s".into(),
            control,
            conversation: None,
            latency: None,
            context: Arc::new(Mutex::new(Context::new(""))),
            pipeline: Mutex::new(None),
            task: Mutex::new(Some(tokio::spawn(async move {
                let _held = held;
                std::future::pending::<()>().await;
            }))),
            opening: Mutex::new(None),
            media_out: Mutex::new(None),
        });
        let waiter = tokio::spawn({
            let session = session.clone();
            async move { session.run().await }
        });
        tokio::task::yield_now().await;
        waiter.abort();
        let _ = waiter.await;
        for _ in 0..100 {
            if dropped.load(Ordering::SeqCst) {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(
            dropped.load(Ordering::SeqCst),
            "the pipeline was left running"
        );
        assert!(token.is_cancelled(), "the session's token was left alive");
    }

    /// Passes the end on, then never returns from it; tells when it is dropped.
    struct Stuck(Arc<AtomicBool>);

    impl Drop for Stuck {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[async_trait::async_trait]
    impl Stage for Stuck {
        fn name(&self) -> &'static str {
            "stuck"
        }

        async fn process(&mut self, frame: Frame, direction: Direction, out: &Out) {
            let end = matches!(frame, Frame::End);
            out.forward(frame, direction).await;
            if end {
                std::future::pending::<()>().await;
            }
        }
    }

    // #195: a stage that did not finish in its time was detached and lived on for good.
    #[tokio::test(start_paused = true)]
    async fn a_stage_that_does_not_finish_in_time_is_stopped_not_left_running() {
        let dropped = Arc::new(AtomicBool::new(false));
        let pipeline = Pipeline::new(vec![Box::new(Stuck(dropped.clone()))], None);
        let source = pipeline.source();
        let run = tokio::spawn(pipeline.run(CancellationToken::new()));
        source
            .send(Pushed {
                frame: Frame::End,
                direction: Direction::Down,
            })
            .await
            .unwrap();
        run.await.unwrap();
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        assert!(dropped.load(Ordering::SeqCst), "the stuck stage lives on");
    }
}

#[cfg(test)]
mod load_error_tests {
    use super::LoadError;
    use ghost_infer::{InferError, espeak::DataProblem};
    use ghost_reports::{EspeakKind, SpeechPart};

    fn espeak(message: &str) -> InferError {
        InferError::EspeakData {
            kind: DataProblem::VersionMismatch,
            message: message.into(),
        }
    }

    #[test]
    fn load_error_identifies_failing_part_and_operator_guidance() {
        let e = LoadError::new(SpeechPart::Kokoro, espeak("x"));
        assert_eq!(e.part, SpeechPart::Espeak);
        assert_eq!(e.espeak(), Some(EspeakKind::DataVersionMismatch));
        let e = LoadError::new(SpeechPart::Parakeet, InferError::Runtime("gone".into()));
        assert_eq!(e.part, SpeechPart::Onnxruntime);
        assert_eq!(e.espeak(), None);
        let e = LoadError::new(SpeechPart::Kokoro, InferError::Model("shape".into()));
        assert_eq!(e.part, SpeechPart::Kokoro);
        let f = e.failure();
        assert_eq!(f.facts.get("part").map(String::as_str), Some("kokoro"));
        assert_eq!(f.error, Some("Model"));
        assert!(!f.facts.contains_key("espeak"));

        let plain = LoadError::new(
            SpeechPart::Kokoro,
            espeak("the data at /usr/share/espeak-ng-data is for espeak-ng 1.52"),
        )
        .plain();
        assert!(plain.starts_with("Ghost can't speak:"), "{plain}");
        assert!(plain.contains("Install Ghost again"), "{plain}");
        assert!(plain.contains("GHOST_ESPEAK_DATA"), "{plain}");
        assert!(plain.contains("1.52"), "{plain}");

        let plain =
            LoadError::new(SpeechPart::Kokoro, espeak("GHOST_ESPEAK_DATA names /x")).plain();
        assert!(plain.contains("Fix it or remove it"), "{plain}");
        assert!(!plain.contains("Install Ghost again"), "{plain}");
    }
}
