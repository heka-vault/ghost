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
use axum::extract::State;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::deps::SharedDeps;
use crate::error::{ApiError, ApiResult};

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
    const REASONS: [DictationReason; 22] = [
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
        use ghost_core::gate::WriteGate;
        use ghost_core::store::Store;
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
        let store = Arc::new(Store::in_memory().unwrap());
        let gate = Arc::new(WriteGate::new(store.clone()));
        let state = Arc::new(DaemonState::new("test", "test"));
        let mut deps = Deps::minimal(state, Arc::new(Unavailable), store, gate);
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
}
