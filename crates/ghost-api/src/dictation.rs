//! Dictation (ADRs 0077 and 0081). Ghost transcribes locally. Recordings started
//! through this API go to the tray's private draft.
//!
//! These routes never carry the words. Every answer is a state, an outcome and its reason,
//! each from a closed list, and numbers (seconds, characters, milliseconds): the types here
//! have no string field, so that holds by construction, and `dictation_carries_no_words`
//! holds it by test. The sentence the CLI prints for an outcome is Ghost's own, chosen by
//! [`DictationResult::sentence`] from the kinds.
//!
//! The operator's routes only (ADR 0013): the phone listener, the listener for outside tools
//! and Ghost's own app serve none of this, and no event carries it.

use async_trait::async_trait;
use axum::Json;
use axum::extract::{Path, Query, State};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::deps::SharedDeps;
use crate::error::{ApiError, ApiResult};
use crate::models::Ack;

/// Where a dictation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DictationState {
    /// Nothing is recording or being read.
    Idle,
    /// Taking the microphone from the passive listener and opening it; the wake is paused.
    Starting,
    /// The microphone is open for dictation; the wake is paused.
    Recording,
    /// The microphone is closed; Parakeet is reading what was said.
    Reading,
}

/// How a dictation, or a request about one, ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DictationOutcome {
    /// Typed into the focused app by a spoken or key dictation.
    Typed,
    /// Delivered to the desktop as an unsent draft.
    Draft,
    /// Legacy outcome from a daemon that wrote the clipboard.
    OnClipboard,
    /// Parakeet read nothing, or nothing was left after the fillers.
    NothingHeard,
    /// Legacy outcome from a daemon that failed to write the clipboard.
    NotOnClipboard,
    /// Cancelled before delivery. Nothing was kept.
    Cancelled,
    /// Not started, or the request did not apply.
    Refused,
}

/// Why, when the outcome needs one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DictationReason {
    /// Not listening is on (ADR 0057): no capture is opened.
    NotListening,
    /// A session (or a phone call) has the microphone, or the passive loop is not waiting.
    Busy,
    /// The Hearing test has the microphone.
    HearingTest,
    /// Parakeet is not loaded yet, or not downloaded.
    NoSpeechModel,
    /// PipeWire shows no microphone at all.
    NoMicrophone,
    /// The microphone could not be opened, or gave no sound.
    MicrophoneFailed,
    /// A dictation is already recording.
    AlreadyDictating,
    /// A dictation is being read; wait for it.
    StillReading,
    /// `stop` or `cancel` with nothing to stop.
    NotDictating,
    /// It reached the length limit and stopped by itself; what was said is read.
    Limit,
    /// The microphone went away while recording; what was said is read.
    MicrophoneEnded,
    /// The operator cancelled it.
    Operator,
    /// Not listening was turned on while it ran.
    ListeningTurnedOff,
    /// A session opened while it ran.
    SessionOpened,
    /// Ghost is stopping.
    Stopping,
    /// No X display to own the clipboard on (no `DISPLAY`, or no libX11).
    NoDisplay,
    /// Nobody is connected to receive a message box draft.
    NoDesktop,
    /// The display would not let Ghost own the clipboard.
    ClipboardFailed,
    /// More text than Ghost puts on the clipboard at once.
    TooLong,
    /// Something in Ghost failed while dictating (a fault in the recording or the read).
    Failed,
    /// The text has a character the keyboard cannot type (an accent, another script, an
    /// emoji): it went to the message box instead, whole.
    NoKeys,
    /// Typing into the window failed (no typing permission, or the desktop refused): it went
    /// to the message box instead.
    TypingFailed,
    /// A protected password or PIN field is focused: nothing was typed, copied, or saved.
    ProtectedField,
}

/// What a dictation, or a request, ended with: kinds and numbers, never words.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct DictationResult {
    pub outcome: DictationOutcome,
    #[schema(required)]
    pub reason: Option<DictationReason>,
    /// Seconds of audio recorded.
    pub seconds: f64,
    /// Characters written down after cleanup, typed or sent to the draft.
    pub chars: usize,
    /// Always false for new recordings. Kept for compatibility with older daemons.
    #[serde(default)]
    pub clipboard: bool,
    /// From the start request to the first frame captured, in milliseconds: how much of a
    /// first word could be lost.
    #[schema(required)]
    pub first_frame_ms: Option<u64>,
    /// Waiting for the shared recognizer behind a read in flight, in milliseconds.
    #[schema(required)]
    pub queue_ms: Option<u64>,
    /// Parakeet's read itself, in milliseconds.
    #[schema(required)]
    pub read_ms: Option<u64>,
}

impl DictationResult {
    pub fn of(outcome: DictationOutcome, reason: Option<DictationReason>) -> Self {
        Self {
            outcome,
            reason,
            seconds: 0.0,
            chars: 0,
            clipboard: false,
            first_frame_ms: None,
            queue_ms: None,
            read_ms: None,
        }
    }

    pub fn refused(reason: DictationReason) -> Self {
        Self::of(DictationOutcome::Refused, Some(reason))
    }

    pub fn cancelled(reason: DictationReason) -> Self {
        Self::of(DictationOutcome::Cancelled, Some(reason))
    }

    /// Ghost's one plain sentence for it: the CLI prints it and the notification shows it.
    /// Fixed words and the character count, never the dictated text.
    pub fn sentence(&self) -> String {
        use DictationOutcome as O;
        use DictationReason as R;
        match (self.outcome, self.reason) {
            (O::Draft, Some(R::TypingFailed | R::NoKeys)) if self.clipboard => {
                "Ghost couldn't type it. Copied to your clipboard; press Ctrl+V.".into()
            }
            (O::Draft, Some(R::Limit)) if self.clipboard => {
                "Stopped at the limit. Copied to your clipboard; press Ctrl+V.".into()
            }
            (O::Draft, _) if self.clipboard => "Copied to your clipboard; press Ctrl+V.".into(),
            (O::Draft, Some(R::TypingFailed | R::NoKeys)) => {
                "Ghost couldn't type it. Open Ghost to edit or copy your draft.".into()
            }
            (O::Draft, Some(R::Limit)) => {
                "Stopped at the limit. Open Ghost to edit or copy your draft.".into()
            }
            (O::Draft, _) => "Open Ghost to edit or copy your draft.".into(),
            (O::Typed, Some(R::Limit)) if self.clipboard => format!(
                "Stopped at the limit. Typed {} characters, and they're on your clipboard.",
                self.chars
            ),
            (O::Typed, Some(R::Limit)) => {
                format!("Stopped at the limit. Typed {} characters.", self.chars)
            }
            (O::Typed, _) if self.clipboard => format!(
                "Typed {} characters, and they're on your clipboard.",
                self.chars
            ),
            (O::Typed, _) => format!("Typed {} characters.", self.chars),
            (O::OnClipboard, Some(R::NoKeys)) => format!(
                "Some characters can't be typed here. On your clipboard: {} characters. Press \
                 Ctrl+V.",
                self.chars
            ),
            (O::OnClipboard, Some(R::TypingFailed)) => format!(
                "Ghost couldn't type it. On your clipboard: {} characters. Press Ctrl+V.",
                self.chars
            ),
            (O::OnClipboard, Some(R::Limit)) => format!(
                "Stopped at the limit. On your clipboard: {} characters. Press Ctrl+V.",
                self.chars
            ),
            (O::OnClipboard, _) => format!(
                "On your clipboard: {} characters. Press Ctrl+V.",
                self.chars
            ),
            (O::NothingHeard, _) => "Didn't catch anything.".into(),
            (O::NotOnClipboard, Some(R::NoDisplay)) => {
                "Ghost couldn't reach the clipboard: there is no display. Nothing was kept.".into()
            }
            (O::NotOnClipboard, Some(R::TooLong)) => {
                "Too long for the clipboard in one go. Nothing was kept.".into()
            }
            (O::NotOnClipboard, _) => {
                "Ghost couldn't put it on the clipboard. Nothing was kept.".into()
            }
            (O::Cancelled, Some(R::ListeningTurnedOff)) => {
                "Dictation stopped: Ghost isn't listening now. Nothing was kept.".into()
            }
            (O::Cancelled, Some(R::SessionOpened)) => {
                "Dictation stopped for the conversation. Nothing was kept.".into()
            }
            (O::Cancelled, Some(R::Stopping)) => {
                "Dictation stopped: Ghost is stopping. Nothing was kept.".into()
            }
            (O::Cancelled, Some(R::Failed)) => {
                "Dictation stopped: something went wrong in Ghost. Nothing was kept.".into()
            }
            (O::Cancelled, _) => "Dictation cancelled. Nothing was kept.".into(),
            (O::Refused, Some(r)) => refusal_sentence(r).into(),
            (O::Refused, None) => "Dictation didn't start.".into(),
        }
    }
}

fn refusal_sentence(r: DictationReason) -> &'static str {
    use DictationReason as R;
    match r {
        R::NotListening => "Ghost isn't listening. Turn listening on to dictate.",
        R::NoDesktop => "Open Ghost to take a note. No draft was kept.",
        R::Busy => "Ghost is in a conversation. Dictate when it ends.",
        R::HearingTest => "The Hearing test has the microphone. Finish it first.",
        R::NoSpeechModel => "Dictation needs Ghost's speech model, which isn't ready yet.",
        R::NoMicrophone => "Ghost can't find a microphone.",
        R::MicrophoneFailed => "Ghost couldn't open the microphone.",
        R::AlreadyDictating => "Already dictating. Stop it first.",
        R::StillReading => "Still writing the last one down. Try again in a moment.",
        R::NotDictating => "Not dictating.",
        R::ProtectedField => "Protected password or PIN field focused. Nothing was inserted.",
        _ => "Dictation didn't start.",
    }
}

/// The state now, and a result: what this request ended with, or for `GET` the last one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct DictationView {
    pub state: DictationState,
    /// The hard limit on one dictation's recording, in seconds.
    pub limit_secs: f64,
    /// Seconds since recording started, while it records.
    #[schema(required)]
    pub recording_secs: Option<f64>,
    /// While recording: from the start request to the first frame, in milliseconds.
    #[schema(required)]
    pub first_frame_ms: Option<u64>,
    #[schema(required)]
    pub result: Option<DictationResult>,
}

/// Where a dictation is, for the scene the operator watches (ADR 0077 as amended
/// 2026-11-25). Finer than [`DictationState`]: it also says how it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DictationScene {
    /// The microphone is opening.
    Starting,
    /// Recording: the words so far and the level.
    Listening,
    /// The last piece is being read, tidied and typed.
    Writing,
    /// Typed into the window that has the keyboard.
    Typed,
    /// Ready to edit or copy in Ghost.
    Draft,
    /// On the clipboard: "Press Ctrl+V".
    Clipboard,
    /// Nothing was heard.
    NothingHeard,
    /// It did not start, or stopped without a result: `sentence` says why.
    Stopped,
}

/// The live view of a dictation, for the operator's own desktop only: the one view of
/// dictation that carries the words, shown as they are read and never kept. It travels on
/// its own channel, merged into the `/events` WebSocket the desktop opens, never on the event
/// bus, so the phone, an outside client and the daemon's own taps never see it. About fifteen
/// a second while recording (the level), and one at each change.
/// Where a dictation from the key puts its words (ADR 0077 as amended 2026-12-01).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DictationInto {
    /// Typed where the cursor is, in whatever window has the keyboard.
    #[default]
    Cursor,
    /// The words fill the message box in Ghost's own window as they are read, and show
    /// floating beside the work. Copy is explicit. Nothing is typed
    /// into another app, and the window is not brought forward.
    Ghost,
}

/// A word the operator uses that the speech model may mishear, for the tidy: the term as it
/// should be written, and up to five ways it may have been heard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DictationTerm {
    #[schema(max_length = 50)]
    pub term: String,
    #[serde(default)]
    #[schema(max_items = 5)]
    pub sounds_like: Vec<String>,
}

/// The most terms a dictionary keeps, and the longest a term or a sounds-like may be.
pub const DICTIONARY_MAX: usize = 200;
pub const TERM_MAX: usize = 50;
pub const SOUNDS_LIKE_MAX: usize = 5;

/// Bounds for deterministic voice snippets.
pub const SNIPPETS_MAX: usize = 200;
pub const SNIPPET_TRIGGER_MAX: usize = 120;
pub const SNIPPET_EXPANSION_MAX: usize = 4_000;

/// Bounds for per-app style overrides.
pub const STYLE_OVERRIDES_MAX: usize = 200;

/// When Ghost copies finished dictation text to the desktop clipboard.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardMode {
    /// Automatically copy to clipboard when cursor typing could not run.
    #[default]
    OnFallback,
    /// Always copy to clipboard after dictation finishes (including after typing).
    Always,
    /// Never auto-copy to clipboard; manual copy only from tray or History.
    Never,
}

/// How long text-only dictation history is retained on disk (0600 JSON, never audio).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum HistoryRetention {
    Off,
    #[default]
    Days7,
    Days30,
    Forever,
}

/// How a dictation was delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryKind {
    InputMethod,
    Typed,
    Clipboard,
    Draft,
}

/// Automatic per-app style bucket controlling effective tidy level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StyleBucket {
    #[default]
    Default,
    Code,
    Chat,
    Writing,
}

/// One text-only dictation history entry (no audio is ever stored).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct HistoryEntry {
    pub id: String,
    pub created_at: DateTime<Utc>,
    #[schema(required)]
    pub app_id: Option<String>,
    pub style_bucket: StyleBucket,
    pub raw_text: String,
    pub text: String,
    pub tidy_level: u8,
    pub tidy_source: TidySource,
    #[serde(default)]
    pub snippets_applied: Vec<String>,
    pub delivered_via: DeliveryKind,
}

/// `GET /dictation/history` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct HistoryView {
    pub retention: HistoryRetention,
    pub entries: Vec<HistoryEntry>,
}

/// `GET /dictation/history` query parameters.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
pub struct HistoryQuery {
    /// Case-insensitive substring filter over text, raw_text, and app_id.
    #[serde(default)]
    pub q: Option<String>,
    /// Maximum number of entries to return.
    #[serde(default)]
    pub limit: Option<usize>,
}

/// `POST /dictation/history/{id}/retidy` request body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct HistoryRetidyBody {
    #[schema(maximum = 100)]
    pub level: u8,
}

fn default_true() -> bool {
    true
}

/// A deterministic voice snippet trigger and expansion (zero LLM latency).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DictationSnippet {
    #[serde(default)]
    pub id: String,
    #[schema(max_length = 120)]
    pub trigger: String,
    #[schema(max_length = 4000)]
    pub expansion: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// `GET /dictation/snippets` and `PUT /dictation/snippets` payload.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SnippetsView {
    #[serde(default)]
    pub snippets: Vec<DictationSnippet>,
}

/// Explicit per-app style bucket override.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AppStyleOverride {
    pub app_id: String,
    pub bucket: StyleBucket,
}

/// Per-app style buckets configuration (`GET /dictation/styles`, `PUT /dictation/styles`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct PerAppStyles {
    pub enabled: bool,
    #[schema(maximum = 100)]
    pub code_level: u8,
    #[schema(maximum = 100)]
    pub chat_level: u8,
    #[schema(maximum = 100)]
    pub writing_level: u8,
    pub overrides: Vec<AppStyleOverride>,
}

impl Default for PerAppStyles {
    fn default() -> Self {
        Self {
            enabled: true,
            code_level: 15,
            chat_level: 45,
            writing_level: 75,
            overrides: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct DictationLiveView {
    pub scene: DictationScene,
    /// True for a recording started with the dictation key. False for voice or a command.
    pub key: bool,
    /// The microphone's level, 0.0 to 1.0 (the RMS of the last 50 ms, -50 dBFS to 0 dBFS),
    /// while listening.
    #[schema(required)]
    pub level: Option<f32>,
    /// The words so far, as each piece is read; in Ghost's window (`into: ghost`), with the
    /// `draft` scene, the final draft.
    #[schema(required)]
    pub text: Option<String>,
    /// Where this dictation's words go: typed where the cursor is (`cursor`), or into the
    /// message box of Ghost's own window (`ghost`). The desktop draws
    /// either floating beside the work.
    #[serde(default)]
    pub into: DictationInto,
    /// Seconds recorded so far, and the limit.
    pub seconds: f64,
    pub limit_secs: f64,
    /// Ghost's own sentence for how it ended (`DictationResult::sentence`), at the end.
    #[schema(required)]
    pub sentence: Option<String>,
    /// True when the desktop shell should copy this finished dictation's text to the clipboard.
    /// Stripped for non-composer preview subscribers.
    #[serde(default)]
    pub copy_to_clipboard: bool,
    /// Detected focused application ID at dictation start (when Shell helper is reachable).
    #[serde(default)]
    #[schema(required)]
    pub app_id: Option<String>,
    /// Resolved style bucket for the focused app, for the floating bubble pill.
    #[serde(default)]
    #[schema(required)]
    pub style_bucket: Option<StyleBucket>,
}

/// What the daemon does for dictation (`ghostd::dictation`).
#[async_trait]
pub trait DictationPort: Send + Sync {
    fn view(&self) -> DictationView;
    /// Open the microphone and record, or refuse with a reason.
    async fn start(&self) -> DictationView;
    /// Stop recording and return the delivery outcome. A
    /// stop while the microphone is still opening cancels the start.
    async fn stop(&self) -> DictationView;
    /// Start when idle, stop when recording, refuse while reading.
    async fn toggle(&self) -> DictationView;
    /// Cancel a recording or a read before delivery.
    async fn cancel(&self) -> DictationView;
}

/// Where the dictation key stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DictationKeyState {
    /// The switch is off.
    Off,
    /// Asking the desktop for the key (GNOME's dialog may be open).
    Binding,
    /// The key is bound: hold or tap it to dictate.
    Ready,
    /// This desktop has no shortcut portal (X11, Hyprland, Sway, no portal backend): use a
    /// shortcut of the desktop's own that runs `ghostd dictate toggle`.
    Unavailable,
    /// The operator said no at GNOME's dialog.
    Refused,
    /// Something went wrong asking for it.
    Failed,
}

/// Whether Ghost may type into the window that has the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DictationTyping {
    /// Not asked yet, or no saved typing permission is held.
    Unknown,
    /// Allowed: Ghost holds a saved typing permission and can type into apps.
    Allowed,
    /// The operator said no at GNOME's dialog: dictation keeps a draft instead.
    Refused,
    /// This desktop does not offer remote keyboard typing: dictation keeps a draft instead.
    Unavailable,
}

/// Whether Escape may stop a dictation (2026-12-09): GNOME's dialog, asked once. Escape is
/// held only while a dictation can still be dropped, and is every app's own otherwise.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DictationEscape {
    /// Not asked yet: Settings › Sound offers Allow.
    #[default]
    Unknown,
    /// Allowed: Escape stops a dictation and nothing is kept.
    Allowed,
    /// The operator said no at GNOME's dialog.
    Refused,
    /// This desktop can't give it (no shortcut portal).
    Unavailable,
}

/// Where the dictation key's tidy sends the words (Settings › Sound › Dictation, "Tidy with").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TidySource {
    /// No tidy: the text is typed as Parakeet read it and the cleanup left it.
    Off,
    /// The operator's own subscription (Claude Code, ADR 0069) with the model they chose, or
    /// Ghost's own model when none is chosen.
    Subscription,
    /// OpenRouter, with `OPENROUTER_API_KEY` from Ghost's vault (ADR 0078).
    Openrouter,
}

/// The dictation key in Settings › Sound.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DictationKeyView {
    /// The operator's switch, "Hold a key to dictate".
    pub on: bool,
    pub state: DictationKeyState,
    /// The desktop's own words for the key ("Press F9"), once bound.
    #[schema(required)]
    pub key: Option<String>,
    pub typing: DictationTyping,
    /// The tidy is on: `tidy_source` is not `off`.
    pub tidy: bool,
    /// Where the words go for the tidy: the provider's name ("Claude Code", "Anthropic",
    /// "OpenRouter"), or None when the tidy is off or has nothing to go to (no model set up,
    /// OpenRouter chosen without its key): the text is typed as read.
    #[schema(required)]
    pub tidy_with: Option<String>,
    /// "Tidy with": off, the subscription, or OpenRouter. A choice made before there was one is
    /// read as it behaved: OpenRouter when its key is set, else the subscription.
    #[serde(default = "tidy_source_default")]
    #[schema(required)]
    pub tidy_source: TidySource,
    /// The model the tidy asks for its source: OpenRouter's model id, or Claude Code's alias
    /// (`opus`, `sonnet`, `haiku`); "" when the subscription's tidy uses Ghost's own model.
    #[serde(default)]
    pub tidy_model: String,
    /// OpenRouter's model when none is chosen.
    #[serde(default)]
    pub tidy_model_default: String,
    /// `OPENROUTER_API_KEY` is set, so OpenRouter can tidy. The name, never a value.
    #[serde(default)]
    pub openrouter: bool,
    /// Claude Code can tidy: it is Ghost's model, or it is on this computer.
    #[serde(default)]
    #[schema(required)]
    pub subscription: bool,
    /// How much the tidy may change: 0 is pure dictation (no model, fillers kept), then
    /// fixing mistakes (1-39), cleaning (40-69), polishing (70-89) and rewriting freely
    /// (90-100).
    #[serde(default = "tidy_level_default")]
    #[schema(required, maximum = 100)]
    pub tidy_level: u8,
    /// Where the key's words go: typed where the cursor is, or into Ghost's message box.
    #[serde(default)]
    pub into: DictationInto,
    /// The words Ghost should know, for the tidy.
    #[serde(default)]
    pub dictionary: Vec<DictationTerm>,
    /// Whether Escape stops a dictation.
    #[serde(default)]
    #[schema(required)]
    pub escape: DictationEscape,
    /// Clipboard copy policy (`on_fallback`, `always`, `never`).
    #[serde(default)]
    pub clipboard_mode: ClipboardMode,
    /// Text-only history retention (`off`, `days7`, `days30`, `forever`).
    #[serde(default)]
    pub history_retention: HistoryRetention,
    /// Deterministic voice snippets.
    #[serde(default)]
    pub snippets: Vec<DictationSnippet>,
    /// Per-app tidy style buckets and overrides.
    #[serde(default)]
    pub styles: PerAppStyles,
}

fn tidy_level_default() -> u8 {
    80
}

fn tidy_source_default() -> TidySource {
    TidySource::Subscription
}

/// A change to the dictation key's switches; absent fields stay as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DictationKeyBody {
    #[serde(default)]
    pub on: Option<bool>,
    /// The older switch: false is `tidy_source: off`; true turns an off tidy back on as it
    /// was before there was a choice.
    #[serde(default)]
    pub tidy: Option<bool>,
    /// "Tidy with". With it, `tidy_model` names that source's model (absent or empty: its
    /// default).
    #[serde(default)]
    pub tidy_source: Option<TidySource>,
    /// The tidy's model for its source: an OpenRouter id (`anthropic/claude-haiku-5.5`) or
    /// Claude Code's alias (`haiku`); empty is the default.
    #[serde(default)]
    pub tidy_model: Option<String>,
    /// How much the tidy may change, 0 to 100 (more is taken as 100).
    #[serde(default)]
    #[schema(maximum = 100)]
    pub tidy_level: Option<u8>,
    /// Where the key's words go.
    #[serde(default)]
    pub into: Option<DictationInto>,
    /// The whole dictionary, replacing the one kept: at most 200 terms of 50 characters, five
    /// sounds-likes each; anything past that, empty or with a control character is left out.
    #[serde(default)]
    pub dictionary: Option<Vec<DictationTerm>>,
    /// Clipboard copy policy (`on_fallback`, `always`, `never`).
    #[serde(default)]
    pub clipboard_mode: Option<ClipboardMode>,
    /// History retention (`off`, `days7`, `days30`, `forever`).
    #[serde(default)]
    pub history_retention: Option<HistoryRetention>,
    /// Deterministic voice snippets, replacing the current list.
    #[serde(default)]
    pub snippets: Option<Vec<DictationSnippet>>,
    /// Per-app tidy style buckets and overrides.
    #[serde(default)]
    pub styles: Option<PerAppStyles>,
}

/// What the daemon does for the dictation key (`ghostd::dictation::desk`).
#[async_trait]
pub trait DictationKeyPort: Send + Sync {
    fn view(&self) -> DictationKeyView;
    /// Turn the key on (GNOME's dialogs, the key then typing) or off, and the tidy.
    async fn set(&self, body: DictationKeyBody) -> DictationKeyView;
    /// GNOME's own place to change the key.
    async fn change(&self) -> DictationKeyView;
    /// Ask GNOME to let Escape stop a dictation (its dialog).
    async fn escape(&self) -> DictationKeyView;
    /// Ask GNOME to let Ghost type into apps (keyboard-only RemoteDesktop grant), without
    /// enabling the dictation key or starting dictation.
    async fn typing(&self) -> DictationKeyView;
    /// Read configured voice snippets.
    fn snippets(&self) -> Vec<DictationSnippet> {
        self.view().snippets
    }
    /// Replace configured voice snippets and return the normalized list.
    async fn set_snippets(&self, snippets: Vec<DictationSnippet>) -> Vec<DictationSnippet> {
        self.set(DictationKeyBody {
            snippets: Some(snippets),
            ..DictationKeyBody::default()
        })
        .await
        .snippets
    }
    /// Read per-app style configuration.
    fn styles(&self) -> PerAppStyles {
        self.view().styles
    }
    /// Replace per-app style configuration and return the normalized value.
    async fn set_styles(&self, styles: PerAppStyles) -> PerAppStyles {
        self.set(DictationKeyBody {
            styles: Some(styles),
            ..DictationKeyBody::default()
        })
        .await
        .styles
    }
}

/// Text-only dictation history operations (`ghostd::dictation::history`).
#[async_trait]
pub trait DictationHistoryPort: Send + Sync {
    fn list(&self, q: Option<&str>, limit: Option<usize>) -> HistoryView;
    fn delete(&self, id: &str) -> bool;
    fn clear(&self);
    async fn retidy(&self, id: &str, level: u8) -> Result<HistoryEntry, ApiError>;
}

fn key_port(deps: &SharedDeps) -> ApiResult<&dyn DictationKeyPort> {
    deps.dictation_key
        .as_deref()
        .ok_or_else(|| ApiError::unavailable("the dictation key is not available in this daemon"))
}

/// The dictation key: the switch, the key, typing and the tidy.
#[utoipa::path(get, path = "/dictation/key", operation_id = "dictation_key_get",
    tag = "dictation", summary = "The dictation key",
    responses((status = 200, description = "Successful Response", body = DictationKeyView)))]
async fn dictation_key_get(State(deps): State<SharedDeps>) -> ApiResult<Json<DictationKeyView>> {
    Ok(Json(key_port(&deps)?.view()))
}

/// Turn the dictation key on or off, or the tidy. Turning it on asks the desktop for the key
/// and for typing (GNOME's dialogs) and answers once they are settled.
#[utoipa::path(put, path = "/dictation/key", operation_id = "dictation_key_set",
    tag = "dictation", summary = "Set the dictation key",
    request_body = DictationKeyBody,
    responses((status = 200, description = "Successful Response", body = DictationKeyView)))]
async fn dictation_key_set(
    State(deps): State<SharedDeps>,
    Json(body): Json<DictationKeyBody>,
) -> ApiResult<Json<DictationKeyView>> {
    Ok(Json(key_port(&deps)?.set(body).await))
}

/// Open the desktop's own place to change the dictation key.
#[utoipa::path(post, path = "/dictation/key/change", operation_id = "dictation_key_change",
    tag = "dictation", summary = "Change the dictation key",
    responses((status = 200, description = "Successful Response", body = DictationKeyView)))]
async fn dictation_key_change(State(deps): State<SharedDeps>) -> ApiResult<Json<DictationKeyView>> {
    Ok(Json(key_port(&deps)?.change().await))
}

/// Ask the desktop to let Escape stop a dictation (GNOME's dialog the first time), and answer
/// once it is settled. Escape is held only while a dictation can still be dropped.
#[utoipa::path(post, path = "/dictation/key/escape", operation_id = "dictation_key_escape",
    tag = "dictation", summary = "Let Escape stop a dictation",
    responses((status = 200, description = "Successful Response", body = DictationKeyView)))]
async fn dictation_key_escape(State(deps): State<SharedDeps>) -> ApiResult<Json<DictationKeyView>> {
    Ok(Json(key_port(&deps)?.escape().await))
}

/// Ask the desktop to let Ghost type into apps (GNOME's keyboard-only RemoteDesktop dialog
/// the first time), and answer once it is settled. Independent of the dictation key: does not
/// enable F9 and does not start dictation.
#[utoipa::path(post, path = "/dictation/key/typing", operation_id = "dictation_key_typing",
    tag = "dictation", summary = "Allow Ghost to type into apps",
    responses((status = 200, description = "Successful Response", body = DictationKeyView)))]
async fn dictation_key_typing(State(deps): State<SharedDeps>) -> ApiResult<Json<DictationKeyView>> {
    Ok(Json(key_port(&deps)?.typing().await))
}

fn port(deps: &SharedDeps) -> ApiResult<&dyn DictationPort> {
    deps.dictation
        .as_deref()
        .ok_or_else(|| ApiError::unavailable("dictation is not available in this daemon"))
}

/// The state and the last result. Never the words.
#[utoipa::path(get, path = "/dictation", operation_id = "dictation_get",
    tag = "dictation", summary = "Dictation's state",
    responses((status = 200, description = "Successful Response", body = DictationView)))]
async fn dictation_get(State(deps): State<SharedDeps>) -> ApiResult<Json<DictationView>> {
    Ok(Json(port(&deps)?.view()))
}

/// Record a private draft. Requires a connected tray, listening enabled, an idle
/// microphone and a speech recognition model.
#[utoipa::path(post, path = "/dictation/start", operation_id = "dictation_start",
    tag = "dictation", summary = "Start dictating",
    responses((status = 200, description = "Successful Response", body = DictationView)))]
async fn dictation_start(State(deps): State<SharedDeps>) -> ApiResult<Json<DictationView>> {
    Ok(Json(port(&deps)?.start().await))
}

/// Finish the active dictation and return the outcome and character count.
#[utoipa::path(post, path = "/dictation/stop", operation_id = "dictation_stop",
    tag = "dictation", summary = "Stop dictating",
    responses((status = 200, description = "Successful Response", body = DictationView)))]
async fn dictation_stop(State(deps): State<SharedDeps>) -> ApiResult<Json<DictationView>> {
    Ok(Json(port(&deps)?.stop().await))
}

/// Start when idle, stop when recording: for one keyboard shortcut.
#[utoipa::path(post, path = "/dictation/toggle", operation_id = "dictation_toggle",
    tag = "dictation", summary = "Start or stop dictating",
    responses((status = 200, description = "Successful Response", body = DictationView)))]
async fn dictation_toggle(State(deps): State<SharedDeps>) -> ApiResult<Json<DictationView>> {
    Ok(Json(port(&deps)?.toggle().await))
}

/// Cancel the current dictation without changing an earlier draft.
#[utoipa::path(post, path = "/dictation/cancel", operation_id = "dictation_cancel",
    tag = "dictation", summary = "Cancel dictating",
    responses((status = 200, description = "Successful Response", body = DictationView)))]
async fn dictation_cancel(State(deps): State<SharedDeps>) -> ApiResult<Json<DictationView>> {
    Ok(Json(port(&deps)?.cancel().await))
}

fn history_port(deps: &SharedDeps) -> ApiResult<&dyn DictationHistoryPort> {
    deps.dictation_history
        .as_deref()
        .ok_or_else(|| ApiError::unavailable("dictation history is not available in this daemon"))
}

/// List saved text-only dictation history (optional search `?q=` and `?limit=`).
#[utoipa::path(get, path = "/dictation/history", operation_id = "dictation_history_list",
    tag = "dictation", summary = "List dictation history",
    params(HistoryQuery),
    responses((status = 200, description = "Successful Response", body = HistoryView)))]
async fn dictation_history_list(
    State(deps): State<SharedDeps>,
    Query(query): Query<HistoryQuery>,
) -> ApiResult<Json<HistoryView>> {
    Ok(Json(
        history_port(&deps)?.list(query.q.as_deref(), query.limit),
    ))
}

/// Delete a single dictation history entry by id.
#[utoipa::path(delete, path = "/dictation/history/{id}", operation_id = "dictation_history_delete",
    tag = "dictation", summary = "Delete one dictation history entry",
    params(("id" = String, Path, description = "History entry id")),
    responses(
        (status = 200, description = "Successful Response", body = Ack),
        (status = 404, description = "Not Found"),
    ))]
async fn dictation_history_delete(
    State(deps): State<SharedDeps>,
    Path(id): Path<String>,
) -> ApiResult<Json<Ack>> {
    if history_port(&deps)?.delete(&id) {
        Ok(Json(Ack { ok: true }))
    } else {
        Err(ApiError::not_found("history entry not found"))
    }
}

/// Clear all dictation history entries.
#[utoipa::path(delete, path = "/dictation/history", operation_id = "dictation_history_clear",
    tag = "dictation", summary = "Clear all dictation history",
    responses((status = 200, description = "Successful Response", body = Ack)))]
async fn dictation_history_clear(State(deps): State<SharedDeps>) -> ApiResult<Json<Ack>> {
    history_port(&deps)?.clear();
    Ok(Json(Ack { ok: true }))
}

/// Re-run the tidy reviewer on an entry's raw text at a new level and persist the updated entry.
#[utoipa::path(post, path = "/dictation/history/{id}/retidy", operation_id = "dictation_history_retidy",
    tag = "dictation", summary = "Re-tidy a dictation history entry",
    params(("id" = String, Path, description = "History entry id")),
    request_body = HistoryRetidyBody,
    responses(
        (status = 200, description = "Successful Response", body = HistoryEntry),
        (status = 404, description = "Not Found"),
    ))]
async fn dictation_history_retidy(
    State(deps): State<SharedDeps>,
    Path(id): Path<String>,
    Json(body): Json<HistoryRetidyBody>,
) -> ApiResult<Json<HistoryEntry>> {
    let entry = history_port(&deps)?.retidy(&id, body.level).await?;
    Ok(Json(entry))
}

/// List deterministic voice snippets.
#[utoipa::path(get, path = "/dictation/snippets", operation_id = "dictation_snippets_get",
    tag = "dictation", summary = "List voice snippets",
    responses((status = 200, description = "Successful Response", body = SnippetsView)))]
async fn dictation_snippets_get(State(deps): State<SharedDeps>) -> ApiResult<Json<SnippetsView>> {
    Ok(Json(SnippetsView {
        snippets: key_port(&deps)?.snippets(),
    }))
}

/// Replace deterministic voice snippets.
#[utoipa::path(put, path = "/dictation/snippets", operation_id = "dictation_snippets_set",
    tag = "dictation", summary = "Update voice snippets",
    request_body = SnippetsView,
    responses((status = 200, description = "Successful Response", body = SnippetsView)))]
async fn dictation_snippets_set(
    State(deps): State<SharedDeps>,
    Json(body): Json<SnippetsView>,
) -> ApiResult<Json<SnippetsView>> {
    let snippets = key_port(&deps)?.set_snippets(body.snippets).await;
    Ok(Json(SnippetsView { snippets }))
}

/// Read per-app tidy style buckets and overrides.
#[utoipa::path(get, path = "/dictation/styles", operation_id = "dictation_styles_get",
    tag = "dictation", summary = "Read per-app styles",
    responses((status = 200, description = "Successful Response", body = PerAppStyles)))]
async fn dictation_styles_get(State(deps): State<SharedDeps>) -> ApiResult<Json<PerAppStyles>> {
    Ok(Json(key_port(&deps)?.styles()))
}

/// Update per-app tidy style buckets and overrides.
#[utoipa::path(put, path = "/dictation/styles", operation_id = "dictation_styles_set",
    tag = "dictation", summary = "Update per-app styles",
    request_body = PerAppStyles,
    responses((status = 200, description = "Successful Response", body = PerAppStyles)))]
async fn dictation_styles_set(
    State(deps): State<SharedDeps>,
    Json(body): Json<PerAppStyles>,
) -> ApiResult<Json<PerAppStyles>> {
    Ok(Json(key_port(&deps)?.set_styles(body).await))
}

pub fn router() -> OpenApiRouter<SharedDeps> {
    OpenApiRouter::new()
        .routes(routes!(dictation_get))
        .routes(routes!(dictation_start))
        .routes(routes!(dictation_stop))
        .routes(routes!(dictation_toggle))
        .routes(routes!(dictation_cancel))
        .routes(routes!(dictation_key_get, dictation_key_set))
        .routes(routes!(dictation_key_change))
        .routes(routes!(dictation_key_escape))
        .routes(routes!(dictation_key_typing))
        .routes(routes!(dictation_history_list, dictation_history_clear))
        .routes(routes!(dictation_history_delete))
        .routes(routes!(dictation_history_retidy))
        .routes(routes!(dictation_snippets_get, dictation_snippets_set))
        .routes(routes!(dictation_styles_get, dictation_styles_set))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const OUTCOMES: [DictationOutcome; 7] = [
        DictationOutcome::Draft,
        DictationOutcome::Typed,
        DictationOutcome::OnClipboard,
        DictationOutcome::NothingHeard,
        DictationOutcome::NotOnClipboard,
        DictationOutcome::Cancelled,
        DictationOutcome::Refused,
    ];
    const REASONS: [DictationReason; 23] = [
        DictationReason::NoDesktop,
        DictationReason::NotListening,
        DictationReason::Busy,
        DictationReason::HearingTest,
        DictationReason::NoSpeechModel,
        DictationReason::NoMicrophone,
        DictationReason::MicrophoneFailed,
        DictationReason::AlreadyDictating,
        DictationReason::StillReading,
        DictationReason::NotDictating,
        DictationReason::Limit,
        DictationReason::MicrophoneEnded,
        DictationReason::Operator,
        DictationReason::ListeningTurnedOff,
        DictationReason::SessionOpened,
        DictationReason::Stopping,
        DictationReason::NoDisplay,
        DictationReason::ClipboardFailed,
        DictationReason::TooLong,
        DictationReason::Failed,
        DictationReason::NoKeys,
        DictationReason::TypingFailed,
        DictationReason::ProtectedField,
    ];

    fn kinds() -> Vec<String> {
        let mut out = Vec::new();
        for o in OUTCOMES {
            out.push(
                serde_json::to_value(o)
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_string(),
            );
        }
        for r in REASONS {
            out.push(
                serde_json::to_value(r)
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_string(),
            );
        }
        for s in [
            DictationState::Idle,
            DictationState::Starting,
            DictationState::Recording,
            DictationState::Reading,
        ] {
            out.push(
                serde_json::to_value(s)
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_string(),
            );
        }
        out
    }

    /// Every string anywhere in `v`.
    fn strings(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => out.push(s.clone()),
            Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
            Value::Object(m) => m.values().for_each(|x| strings(x, out)),
            _ => {}
        }
    }

    #[test]
    fn dictation_carries_no_words() {
        // ADR 0077: what crosses the control API is kinds and numbers. Every view these types
        // can make serialises to strings from the closed lists alone, and the document's
        // schemas for them have no free string: an enum, a number or a boolean.
        let kinds = kinds();
        for o in OUTCOMES {
            for r in REASONS.iter().copied().map(Some).chain([None]) {
                let view = DictationView {
                    state: DictationState::Reading,
                    limit_secs: 30.0,
                    recording_secs: Some(1.0),
                    first_frame_ms: Some(40),
                    result: Some(DictationResult {
                        seconds: 3.0,
                        chars: 12,
                        first_frame_ms: Some(1),
                        queue_ms: Some(2),
                        read_ms: Some(3),
                        ..DictationResult::of(o, r)
                    }),
                };
                let mut found = Vec::new();
                strings(&serde_json::to_value(view).unwrap(), &mut found);
                for s in found {
                    assert!(kinds.contains(&s), "a free string in a dictation view: {s}");
                }
            }
        }
        let doc = serde_json::to_value(crate::openapi::document()).unwrap();
        let schemas = &doc["components"]["schemas"];
        for name in [
            "DictationView",
            "DictationResult",
            "DictationState",
            "DictationOutcome",
            "DictationReason",
        ] {
            let schema = &schemas[name];
            assert!(!schema.is_null(), "{name} is in the document");
            free_strings(name, schema);
        }
    }

    /// A `"type": "string"` without an `enum` anywhere in the schema is a free string.
    fn free_strings(name: &str, v: &Value) {
        match v {
            Value::Object(m) => {
                let is_string = match m.get("type") {
                    Some(Value::String(t)) => t == "string",
                    Some(Value::Array(a)) => a.iter().any(|t| t == "string"),
                    _ => false,
                };
                assert!(
                    !is_string || m.contains_key("enum"),
                    "{name} has a free string: {v}"
                );
                m.values().for_each(|x| free_strings(name, x));
            }
            Value::Array(a) => a.iter().for_each(|x| free_strings(name, x)),
            _ => {}
        }
    }

    #[test]
    fn every_result_has_a_sentence_and_none_is_empty() {
        for o in OUTCOMES {
            for r in REASONS.iter().copied().map(Some).chain([None]) {
                let s = DictationResult::of(o, r).sentence();
                assert!(!s.is_empty() && s.ends_with('.'), "{o:?} {r:?}: {s}");
            }
        }
        let on = DictationResult {
            chars: 42,
            ..DictationResult::of(DictationOutcome::OnClipboard, None)
        };
        assert_eq!(
            on.sentence(),
            "On your clipboard: 42 characters. Press Ctrl+V."
        );
    }

    #[tokio::test]
    async fn typing_permission_route_contract_and_port_dispatch() {
        let doc = serde_json::to_value(crate::openapi::document()).unwrap();
        let route = &doc["paths"]["/dictation/key/typing"]["post"];
        assert_eq!(route["operationId"], "dictation_key_typing");
        let schema = &doc["components"]["schemas"]["DictationTyping"];
        assert_eq!(
            schema["enum"],
            serde_json::json!(["unknown", "allowed", "refused", "unavailable"])
        );
        free_strings("DictationTyping", schema);

        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use tower::ServiceExt;

        use crate::controller::Unavailable;
        use crate::deps::Deps;
        use crate::state::DaemonState;

        struct FakeKey {
            typing_calls: AtomicUsize,
        }

        #[async_trait]
        impl DictationKeyPort for FakeKey {
            fn view(&self) -> DictationKeyView {
                DictationKeyView {
                    on: false,
                    state: DictationKeyState::Off,
                    key: None,
                    typing: if self.typing_calls.load(Ordering::SeqCst) > 0 {
                        DictationTyping::Allowed
                    } else {
                        DictationTyping::Unknown
                    },
                    tidy: true,
                    tidy_with: None,
                    tidy_source: TidySource::Subscription,
                    tidy_model: String::new(),
                    tidy_model_default: String::new(),
                    openrouter: false,
                    subscription: false,
                    tidy_level: 80,
                    into: DictationInto::Cursor,
                    dictionary: Vec::new(),
                    escape: DictationEscape::Unknown,
                    clipboard_mode: ClipboardMode::default(),
                    history_retention: HistoryRetention::default(),
                    snippets: Vec::new(),
                    styles: PerAppStyles::default(),
                }
            }
            async fn set(&self, _body: DictationKeyBody) -> DictationKeyView {
                panic!("set must not be called")
            }
            async fn change(&self) -> DictationKeyView {
                panic!("change must not be called")
            }
            async fn escape(&self) -> DictationKeyView {
                panic!("escape must not be called")
            }
            async fn typing(&self) -> DictationKeyView {
                self.typing_calls.fetch_add(1, Ordering::SeqCst);
                self.view()
            }
        }

        let port = Arc::new(FakeKey {
            typing_calls: AtomicUsize::new(0),
        });
        let state = Arc::new(DaemonState::new("test"));
        let mut deps = Deps::minimal(state, Arc::new(Unavailable));
        deps.dictation_key = Some(port.clone());
        let (app, _) = crate::app::create_app(Arc::new(deps));

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/dictation/key/typing")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(res.into_body(), 16 * 1024)
            .await
            .unwrap();
        let view: DictationKeyView = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(port.typing_calls.load(Ordering::SeqCst), 1);
        assert!(!view.on);
        assert_eq!(view.state, DictationKeyState::Off);
        assert_eq!(view.key, None);
        assert_eq!(view.typing, DictationTyping::Allowed);
    }

    #[tokio::test]
    async fn phase2_history_snippets_styles_and_audio_routes_dispatch() {
        use std::sync::{Arc, Mutex};

        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use tower::ServiceExt;

        use crate::controller::Unavailable;
        use crate::deps::{Deps, DevicesPort};
        use crate::models::DeviceInfo;
        use crate::state::DaemonState;

        struct FakeHistory(Mutex<Vec<HistoryEntry>>);

        #[async_trait]
        impl DictationHistoryPort for FakeHistory {
            fn list(&self, q: Option<&str>, limit: Option<usize>) -> HistoryView {
                let mut entries = self.0.lock().unwrap().clone();
                if let Some(q) = q {
                    let ql = q.to_lowercase();
                    entries.retain(|e| e.text.to_lowercase().contains(&ql));
                }
                if let Some(l) = limit {
                    entries.truncate(l);
                }
                HistoryView {
                    retention: HistoryRetention::Days7,
                    entries,
                }
            }
            fn delete(&self, id: &str) -> bool {
                let mut g = self.0.lock().unwrap();
                let before = g.len();
                g.retain(|e| e.id != id);
                g.len() != before
            }
            fn clear(&self) {
                self.0.lock().unwrap().clear();
            }
            async fn retidy(&self, id: &str, level: u8) -> Result<HistoryEntry, ApiError> {
                let mut g = self.0.lock().unwrap();
                let entry = g
                    .iter_mut()
                    .find(|e| e.id == id)
                    .ok_or_else(|| ApiError::not_found("not found"))?;
                entry.tidy_level = level;
                entry.text = format!("Retidied({})", entry.raw_text);
                Ok(entry.clone())
            }
        }

        struct FakeKey {
            snippets: Mutex<Vec<DictationSnippet>>,
            styles: Mutex<PerAppStyles>,
        }

        #[async_trait]
        impl DictationKeyPort for FakeKey {
            fn view(&self) -> DictationKeyView {
                DictationKeyView {
                    on: false,
                    state: DictationKeyState::Off,
                    key: None,
                    typing: DictationTyping::Unknown,
                    tidy: true,
                    tidy_with: None,
                    tidy_source: TidySource::Subscription,
                    tidy_model: String::new(),
                    tidy_model_default: String::new(),
                    openrouter: false,
                    subscription: false,
                    tidy_level: 80,
                    into: DictationInto::Cursor,
                    dictionary: Vec::new(),
                    escape: DictationEscape::Unknown,
                    clipboard_mode: ClipboardMode::OnFallback,
                    history_retention: HistoryRetention::Days7,
                    snippets: self.snippets.lock().unwrap().clone(),
                    styles: self.styles.lock().unwrap().clone(),
                }
            }
            async fn set(&self, body: DictationKeyBody) -> DictationKeyView {
                if let Some(s) = body.snippets {
                    *self.snippets.lock().unwrap() = s;
                }
                if let Some(st) = body.styles {
                    *self.styles.lock().unwrap() = st;
                }
                self.view()
            }
            async fn change(&self) -> DictationKeyView {
                self.view()
            }
            async fn escape(&self) -> DictationKeyView {
                self.view()
            }
            async fn typing(&self) -> DictationKeyView {
                self.view()
            }
        }

        struct FakeDevices;
        impl DevicesPort for FakeDevices {
            fn list(&self) -> (Vec<DeviceInfo>, Vec<DeviceInfo>) {
                (
                    vec![DeviceInfo {
                        id: 1,
                        name: "alsa_input.usb-mic".into(),
                        description: "USB Mic".into(),
                        direction: "input".into(),
                        is_default: true,
                    }],
                    Vec::new(),
                )
            }
        }

        let seed = HistoryEntry {
            id: "h1".into(),
            created_at: Utc::now(),
            app_id: Some("code".into()),
            style_bucket: StyleBucket::Code,
            raw_text: "hello".into(),
            text: "Hello.".into(),
            tidy_level: 15,
            tidy_source: TidySource::Subscription,
            snippets_applied: Vec::new(),
            delivered_via: DeliveryKind::InputMethod,
        };
        let state = Arc::new(DaemonState::new("test"));
        let mut deps = Deps::minimal(state, Arc::new(Unavailable));
        deps.dictation_history = Some(Arc::new(FakeHistory(Mutex::new(vec![seed]))));
        deps.dictation_key = Some(Arc::new(FakeKey {
            snippets: Mutex::new(Vec::new()),
            styles: Mutex::new(PerAppStyles::default()),
        }));
        deps.devices = Some(Arc::new(FakeDevices));
        let (app, _) = crate::app::create_app(Arc::new(deps));

        // GET /dictation/history?q=hello
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/dictation/history?q=hello&limit=5")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let hv: HistoryView = serde_json::from_slice(
            &axum::body::to_bytes(res.into_body(), 64 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(hv.entries.len(), 1);

        // POST /dictation/history/h1/retidy
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/dictation/history/h1/retidy")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"level":75}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let retidied: HistoryEntry = serde_json::from_slice(
            &axum::body::to_bytes(res.into_body(), 64 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(retidied.tidy_level, 75);
        assert_eq!(retidied.text, "Retidied(hello)");

        // PUT + GET /dictation/snippets
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/dictation/snippets")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"snippets":[{"id":"1","trigger":"my email","expansion":"a@b.com","enabled":true}]}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let sv: SnippetsView = serde_json::from_slice(
            &axum::body::to_bytes(res.into_body(), 64 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(sv.snippets.len(), 1);

        // PUT + GET /dictation/styles
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/dictation/styles")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"enabled":true,"code_level":10,"chat_level":40,"writing_level":70,"overrides":[]}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let st: PerAppStyles = serde_json::from_slice(
            &axum::body::to_bytes(res.into_body(), 64 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(st.code_level, 10);

        // GET /audio/devices
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/audio/devices")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let dv: crate::models::DevicesView = serde_json::from_slice(
            &axum::body::to_bytes(res.into_body(), 64 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(dv.inputs.len(), 1);

        // DELETE /dictation/history/h1 + DELETE /dictation/history
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/dictation/history/h1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/dictation/history")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }
}
