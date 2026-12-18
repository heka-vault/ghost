//! Shared selection interface (`next`, `pick`, `back`, `stop`, scan pause/resume)
//! driven by voice alone: short spoken aliases, and non-speech sounds as an
//! interface for a future local detector (ADR 0082, #241). No hardware input
//! is supported.
//!
//! Every input produces the same typed [`SelectionEvent`]. Spoken matching only
//! accepts exact normalized whole utterances and honors playback and optional
//! room-level guards so shared background speech cannot trigger actions.

use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::normalize_phrase;
use super::prefs::{CommandAliases, EndpointTiming, NonSpeechPreferences};

/// Core adaptive navigation commands shared across every input modality.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectionCommand {
    Next,
    Pick,
    Back,
    Stop,
    PauseScan,
    ResumeScan,
}

/// Small closed vocabulary of reliable non-speech sounds a future local
/// acoustic detector on the existing 16 kHz audio path can emit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NonSpeechSound {
    Pop,
    Hum,
    Hiss,
    TongueClick,
}

/// Which input path originated a [`SelectionEvent`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "sound")]
pub enum InputSource {
    SpokenAlias,
    NonSpeechSound(NonSpeechSound),
}

/// One typed selection event delivered to the adaptive scanner / coordinator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionEvent {
    pub command: SelectionCommand,
    pub source: InputSource,
    /// Optional existing menu number named directly (for example a spoken
    /// number). Sequential inputs leave this `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_number: Option<u64>,
    /// Monotonic elapsed timestamp on the session clock.
    pub at: Duration,
}

impl SelectionEvent {
    pub fn sequential(command: SelectionCommand, source: InputSource, at: Duration) -> Self {
        Self {
            command,
            source,
            target_number: None,
            at,
        }
    }

    pub fn targeted(
        command: SelectionCommand,
        source: InputSource,
        target_number: u64,
        at: Duration,
    ) -> Self {
        Self {
            command,
            source,
            target_number: Some(target_number),
            at,
        }
    }
}

/// Common async input trait implemented by any independent adaptive source
/// (for example a future non-speech detector bridge).
#[async_trait]
pub trait SelectionInput: Send {
    fn name(&self) -> &'static str;
    fn source(&self) -> InputSource;

    /// Wait for the next selection event, or return `None` when closed or
    /// cancelled. Implementations must release what they hold on cancel.
    async fn next_event(&mut self, cancel: &CancellationToken) -> Option<SelectionEvent>;
}

/// Channel-backed [`SelectionInput`] for forwarding events from a local
/// producer (a non-speech detector bridge or a test) into the shared
/// selection loop.
pub struct ChannelInput {
    name: &'static str,
    source: InputSource,
    rx: mpsc::Receiver<SelectionEvent>,
}

impl ChannelInput {
    pub fn new(
        name: &'static str,
        source: InputSource,
        rx: mpsc::Receiver<SelectionEvent>,
    ) -> Self {
        Self { name, source, rx }
    }
}

#[async_trait]
impl SelectionInput for ChannelInput {
    fn name(&self) -> &'static str {
        self.name
    }

    fn source(&self) -> InputSource {
        self.source
    }

    async fn next_event(&mut self, cancel: &CancellationToken) -> Option<SelectionEvent> {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => None,
            event = self.rx.recv() => event,
        }
    }
}

/// Acoustic and timing metadata accompanying a spoken utterance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UtteranceMeta {
    /// Monotonic onset of speech (used against playback/echo guard).
    pub began: Duration,
    /// Monotonic timestamp when recognition completed.
    pub recognized: Duration,
    /// Optional RMS level of the utterance in dBFS (from `ghost_voice::room`).
    pub level_dbfs: Option<f32>,
    /// Optional tracked operator speech level in dBFS.
    pub operator_dbfs: Option<f32>,
    /// True when Ghost is currently speaking (only Stop may cut across speech).
    pub while_speaking: bool,
    /// Utterances that began before this instant are rejected as stale/echo
    /// (except Stop).
    pub accept_after: Duration,
}

impl UtteranceMeta {
    pub fn clean(at: Duration) -> Self {
        Self {
            began: at,
            recognized: at,
            level_dbfs: None,
            operator_dbfs: None,
            while_speaking: false,
            accept_after: Duration::ZERO,
        }
    }
}

/// Why a spoken utterance was ignored by [`AliasMatcher`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpokenRejection {
    Empty,
    NoAliasMatch,
    StaleOrEcho,
    WhileSpeaking,
    BackgroundSpeech,
}

/// Deterministic, exact-match spoken alias resolver with background-speech and
/// echo guards. Never matches substrings inside longer sentences.
#[derive(Clone)]
pub struct AliasMatcher {
    map: HashMap<String, SelectionCommand>,
}

impl fmt::Debug for AliasMatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AliasMatcher")
            .field("alias_count", &self.map.len())
            .finish()
    }
}

impl AliasMatcher {
    pub fn from_aliases(aliases: &CommandAliases) -> Self {
        let mut map = HashMap::new();
        for (cmd, entries) in aliases.entries() {
            for raw in entries {
                let norm = normalize_phrase(raw);
                if !norm.is_empty() {
                    map.insert(norm, cmd);
                }
            }
        }
        Self { map }
    }

    /// Match a single utterance against configured short aliases.
    ///
    /// - Strips an optional leading `"ghost"` / `"hey ghost"` / `"ok ghost"`
    ///   address and optional `"please"` wrapper, mirroring `coordinator.rs`.
    /// - Never matches command words embedded in a longer sentence.
    /// - Rejects utterances significantly quieter than the operator's level
    ///   when `endpoint.background_speech_guard` is enabled.
    /// - Only `Stop` may cut across Ghost's own speech or the post-speech guard.
    pub fn resolve(
        &self,
        words: &str,
        meta: UtteranceMeta,
        endpoint: &EndpointTiming,
    ) -> Result<SelectionEvent, SpokenRejection> {
        let core = strip_address_and_politeness(words);
        if core.is_empty() {
            return Err(SpokenRejection::Empty);
        }
        let Some(&command) = self.map.get(core.as_str()) else {
            return Err(SpokenRejection::NoAliasMatch);
        };
        if endpoint.background_speech_guard
            && let (Some(level), Some(operator)) = (meta.level_dbfs, meta.operator_dbfs)
            && level.is_finite()
            && operator.is_finite()
            && (operator - level) > endpoint.background_speech_margin_db
        {
            return Err(SpokenRejection::BackgroundSpeech);
        }
        if command != SelectionCommand::Stop {
            if meta.while_speaking {
                return Err(SpokenRejection::WhileSpeaking);
            }
            if meta.began < meta.accept_after {
                return Err(SpokenRejection::StaleOrEcho);
            }
        }
        Ok(SelectionEvent::sequential(
            command,
            InputSource::SpokenAlias,
            meta.recognized,
        ))
    }
}

/// Strip an optional leading address (`[hey|okay|ok] ghost`) and leading/trailing
/// `please` after normalization. An embedded `"ghost"` later in the utterance is
/// untouched, so `"she said ghost stop"` stays non-matching.
pub(crate) fn strip_address_and_politeness(words: &str) -> String {
    let normalized = normalize_phrase(words);
    let mut parts: Vec<&str> = normalized.split_whitespace().collect();
    match parts.as_slice() {
        ["hey" | "okay" | "ok", "ghost", ..] => {
            parts.drain(..2);
        }
        ["ghost", ..] => {
            parts.drain(..1);
        }
        _ => {}
    }
    if parts.first() == Some(&"please") {
        parts.remove(0);
    }
    if parts.last() == Some(&"please") {
        parts.pop();
    }
    parts.join(" ")
}

/// One candidate detection emitted by a local non-speech sound detector stage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoundDetection {
    pub sound: NonSpeechSound,
    pub confidence: f32,
    pub at: Duration,
    /// True when Ghost is currently playing speech/cues through the speaker.
    pub while_speaking: bool,
}

/// Deterministic gate mapping non-speech detections to [`SelectionEvent`]s with
/// confidence thresholding, refractory debounce, and playback gating.
#[derive(Clone, Debug)]
pub struct NonSpeechAdapter {
    prefs: NonSpeechPreferences,
    last_trigger: Option<Duration>,
}

impl NonSpeechAdapter {
    pub fn new(prefs: NonSpeechPreferences) -> Self {
        Self {
            prefs,
            last_trigger: None,
        }
    }

    pub fn update_prefs(&mut self, prefs: NonSpeechPreferences) {
        self.prefs = prefs;
    }

    pub fn on_detection(&mut self, detection: SoundDetection) -> Option<SelectionEvent> {
        if !self.prefs.enabled
            || !detection.confidence.is_finite()
            || detection.confidence < self.prefs.min_confidence
        {
            return None;
        }
        let &command = self.prefs.bindings.get(&detection.sound)?;
        if detection.while_speaking && command != SelectionCommand::Stop {
            return None;
        }
        let cooldown = Duration::from_millis(self.prefs.cooldown_ms);
        if let Some(last) = self.last_trigger
            && detection.at.saturating_sub(last) < cooldown
            && command != SelectionCommand::Stop
        {
            return None;
        }
        self.last_trigger = Some(detection.at);
        Some(SelectionEvent::sequential(
            command,
            InputSource::NonSpeechSound(detection.sound),
            detection.at,
        ))
    }
}
