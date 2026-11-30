//! The wire contract. Everything the desktop and mobile apps see is one of these.
//!
//! `packages/api/openapi.json` is generated from these types and `packages/client-ts` from
//! that. Change a type here, regenerate both. Field names, defaults and the value strings
//! are the Python daemon's, so the apps read either daemon the same way. Every field is
//! serialized, defaults included, as pydantic did.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use utoipa::ToSchema;
use zeroize::Zeroizing;

pub const API_VERSION: &str = "1";

/// A write-only value: read from a request, never serialized, never shown by `Debug`.
#[derive(Clone)]
pub struct Secret(Zeroizing<String>);

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self(Zeroizing::new(String::deserialize(d)?)))
    }
}

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    /// The value, at its point of use only.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(**********)")
    }
}

impl PartialEq for Secret {
    fn eq(&self, other: &Self) -> bool {
        subtle_eq(self.0.as_bytes(), other.0.as_bytes())
    }
}

fn subtle_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Where the daemon is. The tray tooltip and the phone's Home read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// Models loading; the socket is up so the UI can show progress.
    Starting,
    /// Not in a session: waiting for the wake phrase (idle audio stays on the machine), or,
    /// with `Status.not_listening` set, with the microphone closed (ADR 0057).
    Passive,
    /// In a session, the operator's turn.
    Listening,
    /// Model or tool working.
    Thinking,
    /// Ghost talking.
    Speaking,
    /// In a session, waiting to be addressed by name again (ADR 0021).
    Hold,
    /// Ghost greeted the operator itself and waits for a reply (ADR 0032).
    Asking,
    /// The Hearing test's recorder holds the mic (ADR 0042): Ghost is not listening for its
    /// name.
    Recording,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct PendingProposal {
    pub id: String,
    /// What it changes: an app, or Ghost's own (a `ToolSource` name).
    pub source: String,
    pub operation: String,
    pub target: String,
    pub summary: String,
    pub rationale: String,
    pub expires_at: DateTime<Utc>,
    pub expires_in_secs: f64,
    /// What the desktop's card may offer to make the decision stick (ADR 0070). None when
    /// no rule can name this tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub always: Option<AlwaysOffer>,
}

/// "Yes, and don't ask again" and "No, and never" for one waiting change (ADR 0070): one
/// tool of one app, named from the tool's name and the app's key only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AlwaysOffer {
    /// The rule a click writes (`github.issue_write`).
    pub rule: String,
    /// The tool and app in plain words: `“issue write” in github`.
    pub scope: String,
    /// Whether "don't ask again" takes effect; false when a more careful rule of the
    /// operator's would still ask.
    pub allow: bool,
    /// Said instead of "don't ask again" when it would not take effect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<String>,
}

/// Which way the operator decided, made to stick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum AlwaysChoice {
    /// Yes, and don't ask again: the change runs now and the tool runs without asking.
    Allow,
    /// No, and never: the change is dropped and the tool is blocked.
    Block,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AlwaysRequest {
    pub choice: AlwaysChoice,
}

/// A rule the operator set from a decision (ADR 0070), as Settings › Permissions shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct PermissionChoiceView {
    pub id: i64,
    /// The rule in the file (`github.issue_write`).
    pub rule: String,
    pub choice: AlwaysChoice,
    /// In a sentence: `“issue write” in github runs without asking`.
    pub sentence: String,
    pub set_at: DateTime<Utc>,
    /// The change it was decided on.
    pub proposal_id: String,
    /// False when the rule is no longer in the file (taken out by hand).
    pub in_file: bool,
}

/// What a decision made to stick did: the rule, and the change run (a yes) or dropped.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AlwaysResult {
    pub choice: PermissionChoiceView,
    /// The change's verified outcome, for a yes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<OutcomeView>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum BuildKind {
    #[default]
    Dev,
    Deploy,
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Launcher {
    MakeDev,
    MakeStart,
}

/// Which kind of build the running daemon is (docs/releasing.md): `dev` runs from a
/// checkout, `deploy` from a `make deploy` runtime, `release` from the bundle. The commit
/// is the full hash when known; `dirty` is a checkout that had uncommitted changes when
/// the daemon started. `launcher` is how a checkout's daemon was started, when the make
/// target says so (`GHOST_LAUNCHER`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default, ToSchema)]
pub struct Build {
    #[serde(default)]
    #[schema(inline)]
    #[schema(required)]
    pub kind: BuildKind,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    #[schema(required)]
    pub dirty: bool,
    #[serde(default)]
    #[schema(inline)]
    pub launcher: Option<Launcher>,
}

/// Where a live session's audio is: the desk's mic and speaker, or the paired phone over
/// WebRTC (ADR 0016).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum SessionOrigin {
    Desk,
    Phone,
}

/// Ghost's microphone is closed (ADR 0057): no capture stream is open, nothing is heard,
/// not even its name. Typed turns, the phone's own calls, schedules and watches go on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NotListening {
    /// When listening comes back by itself (RFC 3339); null: when the operator turns it on.
    #[schema(required)]
    pub until: Option<String>,
}

/// `PUT /listening`: turn Ghost's microphone on or off (ADR 0057).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ListeningRequest {
    /// `false` closes the microphone; `true` opens it again.
    pub listening: bool,
    /// With `listening: false`, for how long (1 to 1440); unset: until turned back on.
    #[serde(default)]
    pub minutes: Option<u32>,
}

/// `PUT /first-meeting`: the first run opens (or closes) its moment (ADR 0059 as amended
/// 2026-11-14). Armed, the next desk session with Ghost opens with Ghost's own first line,
/// once. The operator's window only: no tool, outside client or phone reaches it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct FirstMeetingRequest {
    pub armed: bool,
}

/// What `GET` and `PUT /first-meeting` answer: whether the next session is the first meeting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct FirstMeetingView {
    pub armed: bool,
}

/// What `GET` and `PUT /listening` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ListeningView {
    pub listening: bool,
    /// When listening comes back by itself (RFC 3339), while not listening.
    #[schema(required)]
    pub until: Option<String>,
}

fn api_version() -> String {
    API_VERSION.to_string()
}

/// `GET /status`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Status {
    pub phase: Phase,
    #[schema(required)]
    pub session_id: Option<String>,
    pub models_ready: bool,
    pub uptime_secs: f64,
    /// YYYY.M.N, the same in every copy (`tools/version.py`).
    pub version: String,
    #[serde(default)]
    #[schema(required)]
    pub build: Build,
    #[serde(default = "api_version")]
    #[schema(required)]
    pub api_version: String,
    pub wake_mode: String,
    /// The apps connected now (ADR 0034).
    #[serde(default)]
    #[schema(required)]
    pub apps: Vec<String>,
    #[serde(default)]
    pub pending: Option<PendingProposal>,
    /// Slug of the agent the session is with (ADR 0014).
    #[serde(default)]
    pub conversation: Option<String>,
    #[serde(default)]
    #[schema(inline)]
    pub session_origin: Option<SessionOrigin>,
    /// The session is a typed one (2026-11-13): started by typing with no session open, it
    /// opens no microphone, and Ghost still listens for its name beside it. False for a
    /// session Ghost hears.
    #[serde(default)]
    #[schema(required)]
    pub session_typed: bool,
    /// Ghost has decided to hang up: its goodbye may still be playing.
    #[serde(default)]
    #[schema(required)]
    pub ending: bool,
    /// Items on the waiting list the operator has still to hear (ADR 0029).
    #[serde(default)]
    #[schema(required)]
    pub waiting: u64,
    /// Set while Ghost is not listening (ADR 0057): the microphone is closed. Orthogonal to
    /// `phase`: a typed turn or the phone's call can run meanwhile.
    #[serde(default)]
    #[schema(required)]
    pub not_listening: Option<NotListening>,
    /// Set while debug mode is on (ADR 0074): Ghost is logging what it hears and its audio
    /// decisions to its own log on this computer. The desktop shows it, unmistakably.
    #[serde(default)]
    #[schema(required)]
    pub debug_audio: Option<Box<DebugAudioMark>>,
}

/// Debug mode is on (ADR 0074).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DebugAudioMark {
    /// When it turns itself off (RFC 3339); null when Ghost was started with
    /// `GHOST_DEBUG_AUDIO=1`, on until that process ends.
    #[schema(required)]
    pub until: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum TurnRole {
    User,
    Assistant,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum TurnVia {
    #[default]
    Voice,
    Text,
    Interceptor,
    System,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Turn {
    #[schema(inline)]
    pub role: TurnRole,
    pub text: String,
    pub session_id: String,
    pub at: DateTime<Utc>,
    #[serde(default)]
    #[schema(inline)]
    #[schema(required)]
    pub via: TurnVia,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum OutcomeStatus {
    Success,
    Partial,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct OutcomeView {
    pub proposal_id: String,
    pub target: String,
    #[schema(inline)]
    pub status: OutcomeStatus,
    pub applied: Vec<String>,
    #[serde(default)]
    pub failed_step: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub state_now: Option<String>,
    pub summary: String,
}

// --- events over the WebSocket ----------------------------------------------------------

/// What a live session did (`Event::Activity`, ADR 0055).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActivityKind {
    /// The operator started speaking (a turn opened).
    YouStarted,
    /// The operator's turn closed: the model is about to answer it.
    YouStopped,
    /// A tool was called (`name`, `id`).
    Call,
    /// The call came back (`name`, `id`).
    Result,
    /// The fast model handed the turn to the main one (`names`, `secs`).
    Handover,
    /// The operator cut in while Ghost was speaking.
    Cut,
    /// The turn failed; the reason is in the log.
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ActivityView {
    #[schema(inline)]
    pub kind: ActivityKind,
    /// The session it happened in.
    pub session_id: String,
    pub at: DateTime<Utc>,
    /// A call's tool, as the model calls it (`github_issue_read`).
    #[serde(default)]
    pub name: Option<String>,
    /// A call's id: its `result` carries the same one.
    #[serde(default)]
    pub id: Option<String>,
    /// A handover's calls, by name, none of them run.
    #[serde(default)]
    #[schema(required)]
    pub names: Vec<String>,
    /// How long a handover took to decide, in seconds.
    #[serde(default)]
    pub secs: Option<f64>,
}

/// The operator's spoken turn as it closed (`Event::Heard`, ADR 0058): the words the
/// model was given for it, read whole (ADR 0044), in place of the pieces `turn` events
/// showed. `reopened`: the last one closed was taken back before its answer was heard;
/// its words come back in the turn that goes on, and `text` is empty.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct HeardView {
    pub session_id: String,
    pub at: DateTime<Utc>,
    pub text: String,
    #[serde(default)]
    pub reopened: bool,
}

/// Which words of Ghost's reply are being heard now (`Event::Saying`, ADR 0058): the
/// words `from` up to `to` of the reply numbered `reply` in the session, counted as runs
/// of text with a letter or a digit in them, a line's list marker left out. Sent when the
/// piece being heard changes, in step with `voice`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SayingView {
    pub session_id: String,
    pub reply: u32,
    pub from: u32,
    pub to: u32,
}

/// What a call of the live session returned, as the model was given it (ADR 0058):
/// bounded and redacted by the apps' limits on its way in (ADR 0046), then cut to
/// `CALL_PREVIEW_CHARS` here. Kept in memory for the last calls only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CallPreview {
    pub id: String,
    pub session_id: String,
    /// The tool as the model called it.
    pub name: String,
    /// A read; else a change through the gate (the audit has what it did).
    pub read: bool,
    pub at: DateTime<Utc>,
    /// The result as JSON text, pretty-printed, cut at `CALL_PREVIEW_CHARS`.
    pub preview: String,
    /// Characters cut from the end; 0 when it is whole.
    pub dropped: u64,
}

/// What a call's preview keeps of its result.
pub const CALL_PREVIEW_CHARS: usize = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum OutcomeVia {
    Voice,
    Ui,
    Autonomous,
}

/// What the event stream carries, discriminated by `type`. Never a passive transcript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Event {
    Status {
        status: Status,
    },
    Turn {
        turn: Turn,
    },
    /// `pending` None when it was resolved or cancelled.
    Pending {
        pending: Option<PendingProposal>,
    },
    Outcome {
        outcome: OutcomeView,
        via: OutcomeVia,
    },
    Log {
        level: String,
        message: String,
        at: DateTime<Utc>,
    },
    /// The session moved to another conversation, or one was created, changed or removed.
    Conversation {
        active: Option<String>,
        #[serde(default)]
        changed: Option<String>,
    },
    /// The waiting list changed: read `GET /waiting` for it.
    Waiting {
        count: u64,
    },
    /// A question was asked, answered, declined, expired or taken back (ADR 0051).
    Question {
        question: QuestionView,
    },
    /// An app was connected, disconnected or changed state: read `GET /apps`. With
    /// `sign_in_url`, the app is waiting for the operator to sign in there.
    Apps {
        #[serde(default)]
        changed: Option<String>,
        #[serde(default)]
        sign_in_url: Option<String>,
    },
    /// How loud Ghost's own voice is at the speaker, 0.0 to 1.0: the RMS of 50 ms of what
    /// is playing, in dBFS, mapped linearly from -50 dBFS (0.0) to 0 dBFS (1.0). About
    /// twenty a second while Ghost speaks, timed to when the audio is heard, then one `0.0`
    /// when the voice stops; nothing at all while Ghost is silent. Ghost's output only:
    /// never the microphone, never passive audio.
    Voice {
        level: f32,
    },
    /// What the live session is doing (ADR 0055): the operator's turn opening and
    /// closing, a tool call starting and coming back, a handover from the fast model,
    /// Ghost cut off, a turn that failed. Names, ids and a duration only: never the words
    /// said, a reply, a tool's arguments or result, or audio. Inside a session only; not
    /// sent to the phone.
    Activity {
        activity: ActivityView,
    },
    /// The operator's spoken turn closed with these words, or was taken back (ADR 0058).
    /// A live session's own turn, never a passive transcript; sent to the phone too, whose
    /// captions show it.
    Heard {
        heard: HeardView,
    },
    /// Which words of Ghost's reply are heard now (ADR 0058). Inside a session only; not
    /// sent to the phone.
    Saying {
        saying: SayingView,
    },
    /// The Hearing test's recorder (ADR 0042), about twenty a second while it is open:
    /// what it is doing, the microphone's level 0.0 to 1.0 (the RMS of the last 50 ms,
    /// -50 dBFS to 0 dBFS) and whether the VAD hears speech; then one with the state
    /// `closed`. Only while the operator has the recorder open; never passive audio.
    Hear {
        hear: crate::hear::HearView,
        level: f32,
        speaking: bool,
    },
    /// A run with nobody there started or has ended (ADR 0060), with its row as it is now.
    /// The desktop follows the work without asking every few seconds. Not sent to the
    /// phone.
    Run {
        run: crate::schedules::ScheduleRunInfo,
        phase: RunPhase,
    },
    /// One tool call an agent made came back, in a session or a run (`run-<id>`), as
    /// counts and sizes (ADR 0060): never its arguments, its result or any words. Not sent
    /// to the phone.
    Reach {
        reach: ReachCall,
    },
    /// The operator asked by voice to see Ghost's window ("open the app", ADR 0059): the
    /// desktop brings its main window to the workspace they are on and to the front. Inside a
    /// session only; it carries nothing else and is not sent to the phone.
    #[serde(rename = "show_app")]
    ShowApp {
        session_id: String,
    },
    /// One turn of the live session, timed, at its end (ADR 0073, amended 2026-11-14): stage
    /// times, the model's name and provider. Numbers only, never words. Built only while the
    /// desktop is open; not sent to the phone or an outside tool.
    Timing {
        timing: crate::live::TimingView,
    },
    /// Developer's microphone meter (ADR 0073, amended 2026-11-14), about fifteen a second
    /// while the operator has it open, then one with `open` false: levels, the speech
    /// detector's state, the room gate's levels and decisions by kind. Never words, a
    /// transcript or audio, in a session or out of one. Not sent to the phone or an outside
    /// tool.
    Meter {
        meter: crate::live::MeterView,
    },
}

/// Where a run is (ADR 0060).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum RunPhase {
    Started,
    Ended,
}

/// One tool call as kept (ADR 0060): the app, the tool's name, whether it was a read and
/// worked, how many items came back and how many bytes (as the app sent them, before they
/// were fitted to the model's budget), and how long it took. Never contents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ReachCall {
    pub at: DateTime<Utc>,
    /// The session, or `run-<id>` for a run with nobody there.
    pub session_id: String,
    pub agent: String,
    pub app: String,
    pub tool: String,
    pub read: bool,
    pub ok: bool,
    #[serde(default)]
    pub items: Option<u64>,
    pub bytes: u64,
    pub ms: u64,
}

impl From<&ghost_core::reach::ReachRow> for ReachCall {
    fn from(r: &ghost_core::reach::ReachRow) -> Self {
        Self {
            at: r.at,
            session_id: r.session_id.clone(),
            agent: r.agent.clone(),
            app: r.app.clone(),
            tool: r.tool.clone(),
            read: r.read,
            ok: r.ok,
            items: r.items,
            bytes: r.bytes,
            ms: r.ms,
        }
    }
}

/// Totals over some calls, by one key: an app, an agent, a session or run, or `all`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ReachTotalView {
    pub key: String,
    /// The agent, for a session's or a run's total.
    #[serde(default)]
    pub agent: Option<String>,
    pub calls: u64,
    pub reads: u64,
    pub changes: u64,
    pub failed: u64,
    pub items: u64,
    pub bytes: u64,
    /// The calls' time added up, in milliseconds.
    pub ms: u64,
    /// The apps called, by name.
    pub apps: Vec<String>,
    #[serde(default)]
    pub first: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last: Option<DateTime<Utc>>,
}

impl From<ghost_core::reach::ReachTotal> for ReachTotalView {
    fn from(t: ghost_core::reach::ReachTotal) -> Self {
        Self {
            key: t.key,
            agent: t.agent,
            calls: t.calls,
            reads: t.reads,
            changes: t.changes,
            failed: t.failed,
            items: t.items,
            bytes: t.bytes,
            ms: t.ms,
            apps: t.apps,
            first: t.first,
            last: t.last,
        }
    }
}

/// How much Ghost read and did in a stretch of time (ADR 0060): everything, by app, by
/// agent, and by session or run (newest first). Counts and sizes only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ReachView {
    pub since: DateTime<Utc>,
    pub until: DateTime<Utc>,
    pub total: ReachTotalView,
    pub by_app: Vec<ReachTotalView>,
    pub by_agent: Vec<ReachTotalView>,
    pub by_session: Vec<ReachTotalView>,
    /// The latest calls in the stretch, newest first, at most `REACH_RECENT`.
    pub recent: Vec<ReachCall>,
}

/// What Ghost's memory is made of now (#196). Bytes, counts and Ghost's own model names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct MemoryView {
    pub at: DateTime<Utc>,
    pub process: MemoryProcessView,
    /// glibc's heap; absent off glibc.
    pub heap: Option<MemoryHeapView>,
    /// What Ghost's own Rust code holds; absent when the daemon doesn't count it.
    pub rust_heap: Option<u64>,
    /// The heap in use less Rust's: what the native libraries hold (ONNX Runtime,
    /// espeak-ng, PipeWire).
    pub native_heap: Option<u64>,
    pub tasks: Option<MemoryTasksView>,
    /// What each speech model cost to load, in the order loaded; empty until they are.
    pub models: Vec<ModelLoadView>,
}

/// The process as the kernel sees it, in bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct MemoryProcessView {
    pub resident: u64,
    /// Resident and anonymous: the heap, the models' weights, stacks.
    pub anonymous: u64,
    /// Resident and backed by a file: the binary and its libraries.
    pub file: u64,
    pub swapped: u64,
    pub peak_resident: u64,
    pub threads: u64,
    pub open_files: u64,
}

/// glibc's heap, in bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct MemoryHeapView {
    /// Handed out and not freed yet.
    pub in_use: u64,
    /// Freed and held for later, not given back to the kernel: fragmentation.
    pub free: u64,
    /// Of `in_use`, what was mapped on its own for large blocks.
    pub mapped: u64,
}

/// The async runtime's tasks: a number that only climbs is a task left behind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct MemoryTasksView {
    pub alive: u64,
    pub workers: u64,
}

/// What one model cost to load.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ModelLoadView {
    /// `parakeet`, `kokoro`, `kokoro_windowed` or `smart_turn`.
    pub model: String,
    pub ms: u64,
    /// Anonymous memory the process gained over the load.
    pub bytes: u64,
}

/// The daemon's memory samples, oldest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct MemoryHistoryView {
    /// How often one is taken.
    pub every_secs: u64,
    pub samples: Vec<MemorySampleView>,
}

/// One sample, in bytes and counts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct MemorySampleView {
    pub at: DateTime<Utc>,
    pub resident: u64,
    pub anonymous: u64,
    pub swapped: u64,
    pub heap_in_use: Option<u64>,
    pub heap_free: Option<u64>,
    pub rust_heap: Option<u64>,
    pub threads: u64,
    pub open_files: u64,
    pub tasks: Option<u64>,
}

/// How many of the latest calls `GET /reach` carries.
pub const REACH_RECENT: usize = 24;

// --- the waiting list (ADR 0029, ADR 0030) ----------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum WaitingState {
    New,
    Delivered,
    Acknowledged,
    Snoozed,
}

/// One item that needs the operator. `title` comes from an outside system: show it as
/// text, never as markup. `change` is set for a change waiting for a yes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct WaitingItemView {
    pub key: String,
    pub source: String,
    pub title: String,
    #[serde(default)]
    pub link: Option<String>,
    #[schema(inline)]
    pub state: WaitingState,
    pub first_seen: DateTime<Utc>,
    pub changed_at: DateTime<Utc>,
    pub age_secs: i64,
    #[serde(default)]
    pub delivered_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub delivered_via: Option<String>,
    #[serde(default)]
    pub acknowledged_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub snoozed_until: Option<DateTime<Utc>>,
    #[serde(default)]
    pub change: Option<PendingProposal>,
    /// Set for a question (ADR 0051), and for a change waiting for a yes, shown as the
    /// question it is.
    #[serde(default)]
    pub question: Option<QuestionView>,
    /// Where in the app the operator deals with it: one of a closed set, given only to
    /// Ghost's own notes (source `ghost`) from their key, never from an item's words or an
    /// app's text. None for everything else.
    #[serde(default)]
    pub place: Option<WaitingPlace>,
}

/// A place in the desktop app a waiting item can lead to. Closed: the app maps each to a
/// route of its own, and nothing an app or a model sends can name another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum WaitingPlace {
    /// Settings › Model: the connection and its check (ADR 0056).
    Model,
    /// Settings › Sound: the voice mode and the voice models (ADR 0063).
    Sound,
    /// Settings › Passwords: the vault (ADR 0036).
    Passwords,
    /// Settings › Outside tools: the listener for them (ADR 0048).
    OutsideTools,
    /// Apps: an app that isn't connected or needs a sign-in (ADR 0034).
    Apps,
    /// Watching: the schedules, watches and Ghost's folder (ADR 0035, ADR 0047).
    Watching,
    /// Settings › Developer: debug mode's note (ADR 0074).
    Developer,
}

/// Where Ghost's own note leads, from its key. Only source `ghost`: an item from a watch, a
/// webhook, an agent, an app or an outside tool never gets a place, whatever its key says.
pub fn waiting_place(source: &str, key: &str) -> Option<WaitingPlace> {
    if source != "ghost" {
        return None;
    }
    let head = key.split(':').next().unwrap_or("");
    Some(match (head, key) {
        (_, "model:slow") | (_, "model:from-environment") => WaitingPlace::Model,
        (_, "voice:realtime")
        | (_, "models:missing")
        | (_, "input:degraded")
        | (_, "output:unavailable")
        | (_, "voice:unavailable")
        | (_, "dictation:key") => WaitingPlace::Sound,
        (_, "ghost:outside-listener") => WaitingPlace::OutsideTools,
        ("passwords", _) => WaitingPlace::Passwords,
        ("app", _) => WaitingPlace::Apps,
        ("folder", _) | ("watch", _) | ("schedule", _) | ("schedules", _) => WaitingPlace::Watching,
        (_, "debug:audio") => WaitingPlace::Developer,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum QuestionKind {
    /// Someone asked the operator something.
    Question,
    /// A change waiting for the operator's yes (ADR 0030): Yes confirms it, No cancels it.
    Change,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum QuestionState {
    Open,
    Answered,
    Declined,
    Expired,
    Cancelled,
}

/// A question for the operator (ADR 0051). `question`, `detail` and `choices` are the
/// asker's words (an agent, an outside tool, an app): show them as text, never as markup.
/// `answer` is the operator's own words, as they gave them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct QuestionView {
    /// The waiting-list key: `question:<id>`, or `change:<proposal>` for a change.
    pub key: String,
    #[schema(inline)]
    pub kind: QuestionKind,
    /// Who asked, as the operator knows them: `Ledger`, `Claude Code`, `GitHub`.
    pub asked_by: String,
    /// `agent:<slug>`, `client:<name>`, `app:<name>`, or `gate` for a change.
    pub source: String,
    pub question: String,
    #[serde(default)]
    pub detail: Option<String>,
    /// Up to four; empty for a free answer.
    pub choices: Vec<String>,
    /// Only one of the choices will do.
    pub choices_only: bool,
    #[schema(inline)]
    pub urgency: Urgency,
    pub asked_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    #[schema(inline)]
    pub state: QuestionState,
    #[serde(default)]
    pub answer: Option<String>,
    /// The choice the answer clearly is, when it is one.
    #[serde(default)]
    pub choice: Option<String>,
    /// `desktop`, `phone`, `voice`, or `ghost` for an expiry.
    #[serde(default)]
    pub answered_via: Option<String>,
    #[serde(default)]
    pub answered_at: Option<DateTime<Utc>>,
    /// The change's id, for a change.
    #[serde(default)]
    pub change_id: Option<String>,
    /// Asked from a scheduled run or a watch's run, with nobody there (ADR 0047): its answer
    /// starts one more run of the agent that asked.
    #[serde(default)]
    #[schema(required)]
    pub in_run: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct QuestionsView {
    /// The open ones first, oldest first; then those settled in the last day, newest first.
    pub questions: Vec<QuestionView>,
}

/// An answer from the operator: their words, or one of the choices as it is written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct QuestionAnswer {
    pub key: String,
    pub text: String,
}

/// What came of an answer or a decline. For a change, `outcome` is what the gate did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct QuestionResult {
    pub ok: bool,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub question: Option<QuestionView>,
    #[serde(default)]
    pub outcome: Option<OutcomeView>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct WaitingView {
    pub items: Vec<WaitingItemView>,
    /// How many still need the operator to hear them.
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ItemKey {
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SnoozeRequest {
    pub key: String,
    /// 1 to a week.
    pub minutes: i64,
}

// --- requests ----------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default, ToSchema)]
pub struct WakeRequest {
    /// Words to treat as the first turn.
    #[serde(default)]
    pub text: Option<String>,
    /// The line the session opens in; Ghost when unset.
    #[serde(default)]
    pub conversation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SayRequest {
    /// 1 to 4000 characters.
    pub text: String,
    /// With no session running, the line the new one opens in; Ghost when unset.
    #[serde(default)]
    pub conversation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Ack {
    pub ok: bool,
    #[serde(default)]
    pub detail: Option<String>,
}

impl Ack {
    pub fn ok() -> Self {
        Self {
            ok: true,
            detail: None,
        }
    }

    pub fn no(detail: impl Into<String>) -> Self {
        Self {
            ok: false,
            detail: Some(detail.into()),
        }
    }
}

// --- audit -------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AuditEventView {
    pub at: DateTime<Utc>,
    pub event: String,
    #[serde(default)]
    pub detail: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AuditEntry {
    pub id: String,
    pub session_id: String,
    /// An app, or Ghost's own (conversations, skills, ...).
    pub source: String,
    pub operation: String,
    pub target: String,
    pub summary: String,
    pub autonomy: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub events: Vec<AuditEventView>,
    /// The agent it was proposed with (ADR 0014); colours the entry.
    #[serde(default)]
    pub conversation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AuditPage {
    pub items: Vec<AuditEntry>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

// --- sources + policy ----------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct OperationInfo {
    pub name: String,
    pub description: String,
    pub risk: String,
    /// By name alone; a rule with argument patterns may decide some calls.
    pub autonomy: String,
    pub properties: Map<String, Value>,
    pub required: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ReadToolInfo {
    pub name: String,
    pub description: String,
}

// --- apps and permissions (ADR 0034) --------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Allow,
    Ask,
    Block,
    Quiet,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Allow => "allow",
            Level::Ask => "ask",
            Level::Block => "block",
            Level::Quiet => "quiet",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "allow" => Some(Self::Allow),
            "ask" => Some(Self::Ask),
            "block" => Some(Self::Block),
            "quiet" => Some(Self::Quiet),
            _ => None,
        }
    }
}

/// One of an app's tools, and what Ghost's own permissions say about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AppAction {
    pub name: String,
    /// The app's, first sentence: untrusted text, shown to the operator only.
    pub description: String,
    /// Read-only, by the app's own word; anything else is a change.
    pub reads: bool,
    // For a change; a read is allow or block. (Not a doc comment: utoipa would wrap the
    // inlined enum in an allOf with a description object, which the TS client reads as an
    // intersection with Record<string, never>.)
    #[schema(inline)]
    pub level: Level,
    /// The rule that names just this tool ("github.issue_write").
    pub rule: String,
    /// A rule with argument patterns may decide some calls.
    #[serde(default)]
    #[schema(required)]
    pub conditional: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AppKind {
    SignIn,
    Key,
    Local,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AppState {
    Connected,
    Connecting,
    NeedsSignIn,
    /// Its sign-in lets in only registered clients and Ghost has none there: the person
    /// gives a client ID of their own (ADR 0076).
    NeedsClient,
    Failed,
    Stopped,
}

/// A connected app: how it is reached, whether it is up, and what it can do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AppView {
    /// Its short name: the rules' and the tools' prefix.
    pub name: String,
    pub title: String,
    #[schema(inline)]
    pub kind: AppKind,
    #[schema(inline)]
    pub state: AppState,
    /// Not connected, or tools not offered, and why; never a secret.
    #[serde(default)]
    pub problem: Option<String>,
    /// The catalog entry it came from.
    #[serde(default)]
    pub catalog: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    #[schema(required)]
    pub actions: Vec<AppAction>,
    /// Waiting for the operator's browser.
    #[serde(default)]
    pub sign_in_url: Option<String>,
    /// The code to type on the service's page, while a device sign-in waits for it.
    #[serde(default)]
    pub sign_in_code: Option<String>,
    /// The client it signs in as (ADR 0076), for an app that signs in: the person's own
    /// client ID when they gave one, and whether it has a secret; never the secret.
    #[serde(default)]
    pub sign_in_client: Option<SignInClientView>,
    /// The environment names it needs (secret values never shown).
    #[serde(default)]
    #[schema(required)]
    pub settings: Vec<String>,
    /// Its own limits and pinned tools in apps.json (ADR 0046).
    #[serde(default)]
    #[schema(required)]
    pub limits: AppLimits,
}

/// How an app signs in, for its page (ADR 0076).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SignInClientView {
    /// The person's own client ID for this app, when they gave one.
    #[serde(default)]
    pub client_id: Option<String>,
    /// A secret for it is kept in the vault.
    pub has_secret: bool,
    /// The service its sign-in belongs to, when Ghost knows it ("GitHub").
    #[serde(default)]
    pub service: Option<String>,
    /// The vendor's page where the person makes a client of their own.
    #[serde(default)]
    pub make_a_client: Option<String>,
    pub secret: ClientSecretNeed,
}

/// Whether a service wants a client's secret: none, optional or required (ADR 0076).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClientSecretNeed {
    None,
    Optional,
    Required,
}

/// The person's own client for an app (ADR 0076). The secret goes into Ghost's vault and
/// never comes back out; a null client ID clears the client and its secret. A secret left
/// empty keeps the one stored; `forget_secret` takes it away.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default, ToSchema)]
pub struct SignInClientUpdate {
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
    /// Take the stored secret away; only with no new one.
    #[serde(default)]
    pub forget_secret: Option<bool>,
}

/// An app's own limits in apps.json (ADR 0046). None is Ghost's default, given beside it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AppLimits {
    /// Seconds a call may take.
    #[schema(required)]
    pub timeout: Option<i64>,
    /// Seconds connecting may take.
    #[schema(required)]
    pub connect_timeout: Option<i64>,
    /// Characters of a result the model is given whole.
    #[schema(required)]
    pub result_chars: Option<i64>,
    /// Tools offered by name on every turn even past the limits on how many tools a turn
    /// carries.
    #[serde(default)]
    #[schema(required)]
    pub pinned: Vec<String>,
    pub default_timeout: i64,
    pub default_connect_timeout: i64,
    pub default_result_chars: i64,
}

/// What `PUT /apps/{name}/limits` sets: all four at once; null is Ghost's default.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct AppLimitsUpdate {
    /// 1 to 3,600 seconds.
    #[serde(default)]
    pub timeout: Option<i64>,
    /// 1 to 600 seconds.
    #[serde(default)]
    pub connect_timeout: Option<i64>,
    /// 1,000 to 100,000 characters.
    #[serde(default)]
    pub result_chars: Option<i64>,
    /// Tool names, as the app gives them (`search`, not `github_search`); 40 at the most.
    #[serde(default)]
    pub pinned: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CatalogSetting {
    pub key: String,
    pub label: String,
    #[serde(default)]
    #[schema(required)]
    pub secret: bool,
    #[serde(default = "default_true")]
    #[schema(required)]
    pub required: bool,
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    #[schema(required)]
    pub choices: Vec<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CatalogOptionKind {
    SignIn,
    Key,
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum HostOwner {
    Maker,
    Publisher,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Registry {
    Npm,
    Pypi,
    Oci,
}

/// One way to connect: sign in, an API key, or run on this computer. Where it runs: a
/// remote's `host`, and whose host that is; a package's `registry` and name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CatalogOption {
    pub id: String,
    #[schema(inline)]
    pub kind: CatalogOptionKind,
    pub label: String,
    #[serde(default)]
    #[schema(required)]
    pub settings: Vec<CatalogSetting>,
    /// A remote's host: what Ghost sends the app goes there.
    #[serde(default)]
    pub host: Option<String>,
    /// The product maker's host, the publisher's own, or someone else's.
    #[serde(default)]
    #[schema(inline)]
    pub host_owner: Option<HostOwner>,
    #[serde(default)]
    #[schema(inline)]
    pub registry: Option<Registry>,
    /// Its name there: "posthog-mcp".
    #[serde(default)]
    pub package: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Verified {
    Github,
    Domain,
}

/// Who published an entry, as the registry checked it. Who published it, not whether it
/// is safe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CatalogPublisher {
    /// "PostHog", "mcparmory.com"
    pub name: String,
    #[schema(inline)]
    pub verified: Verified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum MakerEvidence {
    Publisher,
    Listed,
    Remote,
    Repository,
    Website,
}

/// The entry is the product maker's own, and what agreed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CatalogMaker {
    pub product: String,
    #[schema(inline)]
    pub evidence: Vec<MakerEvidence>,
}

/// An app in the catalog. Its text is the registry's: shown to the operator, never to the
/// model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CatalogEntryView {
    /// The registry's name, reverse-DNS.
    pub name: String,
    pub title: String,
    pub description: String,
    pub version: String,
    #[serde(default)]
    pub website: Option<String>,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    #[schema(required)]
    pub featured: bool,
    #[serde(default)]
    #[schema(required)]
    pub options: Vec<CatalogOption>,
    /// The short name it would be connected under.
    pub suggested_name: String,
    /// The names it is connected under already.
    #[serde(default)]
    #[schema(required)]
    pub connected: Vec<String>,
    #[serde(default)]
    pub updated_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub publisher: Option<CatalogPublisher>,
    #[serde(default)]
    pub maker: Option<CatalogMaker>,
    #[serde(default)]
    pub product: Option<String>,
    #[serde(default)]
    pub product_maker: Option<String>,
    /// From Ghost's own list of first-party apps the registry lacks (ADR 0076), not the
    /// registry.
    #[serde(default)]
    #[schema(required)]
    pub listed_by_ghost: bool,
    /// In search results: other publishers' entries for the same product, folded under
    /// the maker's own. Always empty on `GET /catalog/{name}`.
    #[serde(default)]
    #[schema(no_recursion)]
    #[schema(required)]
    pub others: Vec<CatalogEntryView>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CatalogPage {
    pub entries: Vec<CatalogEntryView>,
    /// Results, counting a maker's own with what folds under it as one.
    pub total: i64,
    #[serde(default)]
    pub fetched_at: Option<DateTime<Utc>>,
    #[serde(default)]
    #[schema(required)]
    pub refreshing: bool,
    #[serde(default)]
    pub problem: Option<String>,
}

/// Connect an app: from the catalog (`catalog` and `option`), from a URL, or from another
/// client's pasted config. Secret values go to Ghost's vault, never into apps.json, and
/// never come back out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default, ToSchema)]
pub struct AppConnect {
    #[serde(default)]
    pub catalog: Option<String>,
    #[serde(default)]
    pub option: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    #[schema(value_type = Option<std::collections::BTreeMap<String, String>>)]
    pub values: Option<Map<String, Value>>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub config: Option<String>,
    #[serde(default)]
    pub replace: Option<bool>,
    /// The person's own client ID for signing in (ADR 0076), for a catalog entry or an
    /// address. Not read from a pasted config.
    #[serde(default)]
    pub client_id: Option<String>,
    /// Its secret, where the service wants one: into the vault, never apps.json.
    #[serde(default)]
    pub client_secret: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AppConnectResult {
    pub apps: Vec<AppView>,
    #[serde(default)]
    pub sign_in_url: Option<String>,
    /// The code to type on the service's page, for a device sign-in.
    #[serde(default)]
    pub sign_in_code: Option<String>,
    /// What the operator should know about a pasted config: keys Ghost does not read.
    #[serde(default)]
    #[schema(required)]
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum Mode {
    #[serde(rename = "open")]
    Open,
    #[serde(rename = "ask")]
    Ask,
    #[serde(rename = "read-only")]
    ReadOnly,
}

/// `[permissions]` in policy.toml: everything runs unless a rule says otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PermissionsView {
    pub path: String,
    #[schema(inline)]
    pub mode: Mode,
    #[serde(default)]
    #[schema(required)]
    pub block: Vec<String>,
    #[serde(default)]
    #[schema(required)]
    pub ask: Vec<String>,
    #[serde(default)]
    #[schema(required)]
    pub quiet: Vec<String>,
    #[serde(default)]
    #[schema(required)]
    pub allow: Vec<String>,
}

/// One toggle: move `rule` into `level`'s list, or out of every list (None).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RuleSet {
    pub rule: String,
    #[serde(default)]
    #[schema(inline)]
    pub level: Option<Level>,
}

/// Whole lists, the mode, or one rule moved; what is not given is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default, ToSchema)]
pub struct PermissionsUpdate {
    #[serde(default)]
    #[schema(inline)]
    pub mode: Option<Mode>,
    #[serde(default)]
    pub block: Option<Vec<String>>,
    #[serde(default)]
    pub ask: Option<Vec<String>>,
    #[serde(default)]
    pub quiet: Option<Vec<String>>,
    #[serde(default)]
    pub allow: Option<Vec<String>>,
    #[serde(default)]
    pub set: Option<RuleSet>,
}

// --- skills ------------------------------------------------------------------------------

/// Where one of Ghost's skills was installed from (#35), as its lock file records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SkillOriginView {
    pub source: String,
    pub source_url: String,
    pub skill_path: String,
    pub commit: String,
    pub folder_hash: String,
    #[serde(default, rename = "ref")]
    pub git_ref: Option<String>,
    #[serde(default)]
    pub installed_at: Option<String>,
}

/// A skill Ghost can read (ADR 0023): a SKILL.md folder, Ghost's own or the operator's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    /// "ghost" for Ghost's own folder, "home" for the operator's ~/.agents/skills.
    pub source: String,
    pub path: String,
    #[serde(default)]
    #[schema(required)]
    pub requires: Vec<String>,
    #[serde(default)]
    #[schema(required)]
    pub missing: Vec<String>,
    #[serde(default)]
    #[schema(required)]
    pub files: Vec<String>,
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub origin: Option<SkillOriginView>,
}

/// A skill skills.sh lists (#35). Its text is the directory's: shown to the operator,
/// never to the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SkillListing {
    pub id: String,
    pub source: String,
    pub skill: String,
    pub name: String,
    pub installs: i64,
    #[serde(default)]
    pub installed: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SkillSearchPage {
    pub query: String,
    #[serde(default)]
    #[schema(required)]
    pub skills: Vec<SkillListing>,
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub fetched_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SkillPreviewRequest {
    /// owner/repo, owner/repo/skill, or a github.com address of a skill's folder.
    pub source: String,
    #[serde(default)]
    pub skill: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SkillFileView {
    pub path: String,
    pub bytes: u64,
    /// A file an interpreter runs, or one that was executable upstream.
    pub script: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum SkillPlace {
    Ghost,
    Home,
}

/// A skill fetched from GitHub and staged, for the operator to read before installing.
/// Everything in it but the hashes is the source's text: untrusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SkillPreview {
    /// What install takes; good for 30 minutes.
    pub token: String,
    pub name: String,
    pub description: String,
    pub source: String,
    pub source_url: String,
    pub skill_path: String,
    pub commit: String,
    pub folder_hash: String,
    #[serde(default, rename = "ref")]
    pub git_ref: Option<String>,
    /// The whole SKILL.md, front matter included.
    pub skill_md: String,
    #[serde(default)]
    #[schema(required)]
    pub files: Vec<SkillFileView>,
    /// The ones ghost-scripts could run, through the gate.
    #[serde(default)]
    #[schema(required)]
    pub scripts: Vec<String>,
    #[serde(default)]
    #[schema(inline)]
    pub installed: Option<SkillPlace>,
    #[serde(default)]
    pub update_of: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SkillInstall {
    pub token: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    #[schema(required)]
    pub replace: bool,
}

/// Whether an installed skill's source has moved on, checked when the page asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SkillUpdateView {
    pub name: String,
    pub source: String,
    pub commit: String,
    #[serde(default)]
    pub latest_commit: Option<String>,
    #[serde(default)]
    #[schema(required)]
    pub update: bool,
    #[serde(default)]
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SkillBody {
    pub name: String,
    /// SKILL.md without its front matter, trimmed.
    pub body: String,
    #[serde(default)]
    #[schema(required)]
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SkillAdd {
    /// A folder on this machine holding SKILL.md.
    pub path: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    #[schema(required)]
    pub replace: bool,
}

// --- watching ------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Response {
    Tell,
    Record,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Urgency {
    Digest,
    Notify,
    Call,
}

/// A watch in watches.json (ADR 0028, ADR 0035) and how its last look went.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct WatchInfo {
    pub name: String,
    pub app: String,
    pub read: String,
    pub every_secs: i64,
    /// "check", then "jev" and "model" where declared.
    pub steps: Vec<String>,
    #[schema(inline)]
    pub response: Response,
    /// The agent a run starts for on each new item, when the watch acts (ADR 0047).
    #[serde(default)]
    pub acts_through: Option<String>,
    #[schema(inline)]
    pub urgency: Urgency,
    #[serde(default)]
    pub last_run: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_ok: Option<DateTime<Utc>>,
    #[serde(default)]
    pub error: Option<String>,
    /// Results the last look kept.
    #[serde(default)]
    #[schema(required)]
    pub seen: i64,
    /// Items it holds open now.
    #[serde(default)]
    #[schema(required)]
    pub open: i64,
    /// `agent:<slug>` for a watch an agent made (ADR 0052); None for the operator's own.
    #[serde(default)]
    #[schema(required)]
    pub made_by: Option<String>,
    /// Declared and not polled: an agent's watch paused by it or by the operator.
    #[serde(default)]
    #[schema(required)]
    pub paused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Verify {
    Github,
    Hmac,
}

/// A webhook in hooks.json (ADR 0027, ADR 0035): on or off, and what came of deliveries
/// since the daemon started. Counts only; never a body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct HookInfo {
    pub name: String,
    /// POST here on the webhook listener.
    pub path: String,
    #[schema(inline)]
    pub verify: Verify,
    pub events: Vec<String>,
    pub on: bool,
    #[serde(default)]
    pub off_reason: Option<String>,
    /// item, resolved, ignored
    #[serde(default)]
    #[schema(required, value_type = std::collections::BTreeMap<String, i64>)]
    pub accepted: Map<String, Value>,
    /// By reason.
    #[serde(default)]
    #[schema(required, value_type = std::collections::BTreeMap<String, i64>)]
    pub rejected: Map<String, Value>,
    #[serde(default)]
    pub last: Option<DateTime<Utc>>,
}

/// A file Ghost made in its out/ folder (ADR 0033). Ghost never runs it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct OutputInfo {
    pub name: String,
    pub path: String,
    pub bytes: u64,
    pub modified: DateTime<Utc>,
}

/// What Ghost watches (ADR 0035): the watches, the webhooks, where the webhook listener
/// is, and what is wrong in those files or left in Ghost's folder from an older layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default, ToSchema)]
pub struct WatchingView {
    #[serde(default)]
    #[schema(required)]
    pub watches: Vec<WatchInfo>,
    #[serde(default)]
    #[schema(required)]
    pub hooks: Vec<HookInfo>,
    /// The webhook listener's addresses; empty when it is off.
    #[serde(default)]
    #[schema(required)]
    pub listening: Vec<String>,
    #[serde(default)]
    #[schema(required)]
    pub problems: Vec<String>,
}

/// Ghost's AGENTS.md (ADR 0035): the rules in every agent's prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RulesView {
    /// The file the operator opens.
    pub path: String,
    pub text: String,
}

/// A rule appended to Ghost's AGENTS.md, verbatim (ADR 0035).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RuleAdd {
    pub text: String,
}

/// A source of tools the gate knows: Ghost's own (built in) or a connected app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SourceInfo {
    pub name: String,
    /// "built-in" or "app"
    pub kind: String,
    pub description: String,
    #[serde(default)]
    #[schema(required)]
    pub operations: Vec<OperationInfo>,
    #[serde(default)]
    #[schema(required)]
    pub read_tools: Vec<ReadToolInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum RouteName {
    Digest,
    Desk,
    Desktop,
    Phone,
    Call,
    Sms,
    Whatsapp,
    Ntfy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Carry {
    Count,
    Title,
}

/// `[routes]` in the policy file (ADR 0031): how Ghost reaches the operator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RoutesView {
    #[schema(inline)]
    pub enabled: Vec<RouteName>,
    /// Minutes.
    pub escalate_after: i64,
    /// "22:00-07:00"
    #[serde(default)]
    pub quiet_hours: Option<String>,
    pub batch_secs: i64,
    pub calls_per_hour: i64,
    pub calls_per_day: i64,
    #[schema(inline)]
    pub carry: Carry,
    pub greeting: String,
    #[serde(default)]
    #[schema(inline)]
    #[schema(required)]
    pub urgency: std::collections::BTreeMap<String, Urgency>,
    /// The routes this daemon has something behind; the others can be listed but do
    /// nothing yet.
    #[serde(default)]
    #[schema(inline)]
    #[schema(required)]
    pub available: Vec<RouteName>,
    /// The password in Ghost's vault that holds the ntfy topic's address (ADR 0051); the
    /// address itself never crosses the API.
    #[serde(default)]
    pub ntfy: Option<String>,
    /// The password that holds the topic's access token, when it needs one.
    #[serde(default)]
    pub ntfy_token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PolicyView {
    pub path: String,
    pub exists: bool,
    pub text: String,
    pub permissions: PermissionsView,
    #[serde(default)]
    pub routes: Option<RoutesView>,
}

/// Either the raw TOML, or the routes rendered into it (the permissions have their own
/// route, `PUT /permissions`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default, ToSchema)]
pub struct PolicyUpdate {
    #[serde(default)]
    pub text: Option<String>,
    /// The file as the editor opened it (ADR 0070). With `text`: when the file has changed
    /// since (a rule set from a decision, another window), the save is refused with a 409
    /// rather than writing over that change.
    #[serde(default)]
    pub base: Option<String>,
    #[serde(default)]
    pub routes: Option<RoutesView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PolicyResult {
    pub policy: PolicyView,
    /// Reloaded live.
    pub applied: bool,
}

// --- settings ------------------------------------------------------------------------------

pub const SECRET_KEYS: [&str; 6] = [
    "ANTHROPIC_AUTH_TOKEN",
    "GITHUB_TOKEN",
    "TYPESAFE_API_KEY",
    "OPENROUTER_API_KEY",
    "HF_TOKEN",
    "ELEVENLABS_API_KEY",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SecretState {
    pub name: String,
    pub set: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SettingsView {
    pub settings_path: String,
    /// Non-secret settings, as written in settings.env.
    pub values: std::collections::BTreeMap<String, String>,
    /// Ghost's own passwords and the apps', set or not (ADR 0036); /passwords has the rest.
    pub secrets: Vec<SecretState>,
}

/// `values`: a None value deletes the key. `secrets`: write-only, into the vault (ADR
/// 0036); None deletes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default, ToSchema)]
pub struct SettingsUpdate {
    #[serde(default)]
    pub values: Option<std::collections::BTreeMap<String, Option<String>>>,
    #[serde(default)]
    pub secrets: Option<std::collections::BTreeMap<String, Option<String>>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SettingsResult {
    pub settings: SettingsView,
    /// Keys the daemon picked up without a restart.
    #[serde(default)]
    #[schema(required)]
    pub applied: Vec<String>,
    /// A pending value or a secret: the service must restart.
    #[serde(default)]
    #[schema(required)]
    pub restart_required: bool,
}

// --- passwords (ADR 0036) ------------------------------------------------------------------
// A password goes in and never comes back out: these say what it is called, what uses it
// and when it was last used. No route returns a value.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum VaultState {
    Open,
    Locked,
    Unavailable,
    Broken,
}

/// Ghost's vault: one encrypted file, its key in the operator's keyring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct VaultView {
    #[schema(inline)]
    pub state: VaultState,
    /// Why it isn't open, in the operator's words.
    #[serde(default)]
    pub problem: Option<String>,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct PasswordInfo {
    /// What config files call it: ${NAME}
    pub name: String,
    /// In the vault; None while the vault is closed (locked): unknown.
    #[schema(required)]
    pub set: Option<bool>,
    /// "The model connection", "GitHub" (an app), "Webhook ci"
    #[serde(default)]
    #[schema(required)]
    pub used_by: Vec<String>,
    /// One Ghost itself reads; a new value applies at its next start.
    #[serde(default)]
    #[schema(required)]
    pub ghost: bool,
    #[serde(default)]
    pub added: Option<DateTime<Utc>>,
    #[serde(default)]
    pub updated: Option<DateTime<Utc>>,
    /// The last time Ghost filled it in.
    #[serde(default)]
    pub last_used: Option<DateTime<Utc>>,
    /// Not in the vault, and Ghost is using the value of the environment it was started in
    /// (a shell's export): it lasts until Ghost is started another way, and adding it to the
    /// vault keeps it (ADR 0037's amendment). The name only; never a value.
    #[serde(default)]
    #[schema(required)]
    pub from_environment: bool,
    /// Not in the vault, set in the environment Ghost was started in, and not used: a
    /// provider's key nobody chose for Ghost (#137). Settings › Model offers it. The name only.
    #[serde(default)]
    #[schema(required)]
    pub offered: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportSourceKind {
    HekaVault,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ImportSourceView {
    #[schema(inline)]
    pub kind: ImportSourceKind,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct PasswordsView {
    pub vault: VaultView,
    pub passwords: Vec<PasswordInfo>,
    /// What an import would take; empty after one.
    #[serde(default)]
    #[schema(required)]
    pub importable: Vec<ImportSourceView>,
}

/// Write-only; never echoed, not even in a validation error.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct PasswordSet {
    #[schema(value_type = String, format = Password, write_only)]
    pub value: Secret,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct PasswordResult {
    pub passwords: PasswordsView,
    /// Ghost's own: the service must restart to use it.
    #[serde(default)]
    #[schema(required)]
    pub restart_required: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct PasswordImportResult {
    /// Names now in the vault.
    #[serde(default)]
    #[schema(required)]
    pub imported: Vec<String>,
    /// Already in the vault; left as they were.
    #[serde(default)]
    #[schema(required)]
    pub kept: Vec<String>,
    /// Non-secret settings moved to settings.env.
    #[serde(default)]
    #[schema(required)]
    pub settings: Vec<String>,
    /// Plaintext files deleted.
    #[serde(default)]
    #[schema(required)]
    pub removed: Vec<String>,
    #[serde(default)]
    #[schema(required)]
    pub notes: Vec<String>,
    pub passwords: PasswordsView,
    #[serde(default)]
    #[schema(required)]
    pub restart_required: bool,
}

// --- devices + setup -----------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct DeviceInfo {
    pub index: i64,
    pub name: String,
    pub max_input_channels: i64,
    pub max_output_channels: i64,
    pub default_samplerate: f64,
    pub is_default_input: bool,
    pub is_default_output: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct DevicesView {
    pub devices: Vec<DeviceInfo>,
    #[schema(required)]
    pub input_device: Option<String>,
    #[schema(required)]
    pub output_device: Option<String>,
    pub echo_cancel_active: bool,
    pub echo_cancel_source_present: bool,
    /// What Ghost listens on and why (ADR 0064); null when the daemon can't say.
    #[serde(default)]
    pub microphone: Option<MicrophoneView>,
}

/// A setting Ghost suggests for a better microphone path: the key and the value to save.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SettingSuggestion {
    pub key: String,
    pub value: String,
}

/// The microphone path (ADR 0064): which case the machine is in, what Ghost did about it,
/// and whether the input is still hearing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct MicrophoneView {
    /// `on-chip` (the device cancels echo itself and Ghost plays through it), `headset`,
    /// `host-canceller` (ghost.mic), `unprotected` (nothing cancels Ghost's voice), or
    /// `unknown` (the sound devices couldn't be read).
    pub case: String,
    /// The case and what Ghost did about it, in a sentence or two.
    pub summary: String,
    /// A better choice than the settings make, if there is one.
    #[schema(required)]
    pub advice: Option<String>,
    /// The settings to save for that advice.
    pub suggest: Vec<SettingSuggestion>,
    /// A setting named a device that is not there, and Ghost listens elsewhere.
    #[schema(required)]
    pub fell_back: Option<String>,
    /// What a session hears (`node`, `node#N` for one channel alone, or `default source`).
    pub session_input: String,
    /// What the wake detector hears.
    pub wake_input: String,
    /// What is wrong with the input now, in the words of the note on the waiting list.
    #[schema(required)]
    pub problem: Option<String>,
    /// Repair can be pressed now (no session is open).
    pub can_repair: bool,
    /// `ask` (a note with Repair) or `auto` (repaired when no session is open), from
    /// `GHOST_INPUT_REPAIR`.
    pub repair: String,
}

/// What Repair did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MicrophoneRepairView {
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ModelsView {
    pub ready: bool,
    pub cache_dir: String,
    pub kokoro_present: bool,
    pub stt_model: String,
}

// --- conversations (ADR 0014) --------------------------------------------------------------

/// An agent (ADR 0014, ADR 0035): a conversation with a persona and a job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ConversationView {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub aliases: Vec<String>,
    #[serde(default)]
    #[schema(required)]
    pub job: String,
    /// The voice heard: its own, else Ghost's.
    pub voice: String,
    pub speed: f64,
    /// True when the voice is the agent's own.
    #[serde(default)]
    #[schema(required)]
    pub own_voice: bool,
    pub created_at: DateTime<Utc>,
    #[schema(required)]
    pub last_active_at: Option<DateTime<Utc>>,
    /// Set: off the roster and voice routing, still readable.
    #[serde(default)]
    pub retired_at: Option<DateTime<Utc>>,
    /// The running session is with it.
    pub active: bool,
    pub is_ghost: bool,
    /// How it is drawn, `"<shape>:<colour>"` (shapes: wisp, drop, bell, cloud,
    /// lantern, star, moth; colours 0 to 7). Null: the one the desktop picks from its slug.
    #[serde(default)]
    #[schema(required)]
    pub look: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ConversationDetail {
    #[serde(flatten)]
    pub view: ConversationView,
    pub persona: String,
    pub memory: String,
    pub notes: Vec<String>,
    pub turn_count: i64,
    pub compactions: i64,
    pub dir: String,
}

/// Hire an agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ConversationCreate {
    pub name: String,
    #[serde(default)]
    #[schema(required)]
    pub aliases: Vec<String>,
    #[serde(default)]
    #[schema(required)]
    pub job: String,
    /// None: Ghost's voice.
    #[serde(default)]
    pub voice: Option<String>,
    #[serde(default)]
    pub speed: Option<f64>,
    #[serde(default)]
    #[schema(required)]
    pub persona: String,
    /// Slug of a retired agent whose memory.md becomes this one's first memory, as a
    /// handoff. Never Ghost.
    #[serde(default)]
    pub seed_from: Option<String>,
    /// How it is drawn, `"<shape>:<colour>"`; empty or left out for the one picked from its slug.
    #[serde(default)]
    pub look: Option<String>,
}

/// Each field present is applied as its own audited write. `voice` "" means back to
/// Ghost's voice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default, ToSchema)]
pub struct ConversationUpdate {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub aliases: Option<Vec<String>>,
    #[serde(default)]
    pub job: Option<String>,
    #[serde(default)]
    pub voice: Option<String>,
    #[serde(default)]
    pub speed: Option<f64>,
    #[serde(default)]
    pub persona: Option<String>,
    #[serde(default)]
    pub memory: Option<String>,
    #[serde(default)]
    pub notes: Option<Vec<String>>,
    #[serde(default)]
    pub seed_from: Option<String>,
    /// `"<shape>:<colour>"`, or "" for the one picked from its slug. Not Ghost's: Ghost is Wisp.
    #[serde(default)]
    pub look: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum TurnViewRole {
    User,
    Assistant,
    Call,
    System,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct TurnView {
    pub id: i64,
    pub session_id: String,
    #[schema(inline)]
    pub role: TurnViewRole,
    pub text: String,
    pub at: DateTime<Utc>,
    pub compacted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CompactionView {
    pub id: String,
    pub at: DateTime<Utc>,
    pub source: String,
    pub summary: String,
    #[schema(required)]
    pub through_turn_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct VoiceInfo {
    pub id: String,
    /// "American female: Heart"
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SampleRequest {
    #[serde(default = "default_speed")]
    #[schema(required)]
    pub speed: f64,
    #[serde(default)]
    pub text: Option<String>,
}

fn default_speed() -> f64 {
    1.0
}

// --- the paired phone (ADR 0016) -----------------------------------------------------------

/// A fresh pairing code for the phone listener. Shown to the operator only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct PhonePairing {
    /// Six digits.
    pub code: String,
    /// The first GHOST_PHONE_LISTEN address, host:port; what the operator types.
    pub address: String,
    /// Every address the listener serves.
    #[serde(default)]
    pub addresses: Vec<String>,
    pub expires_at: DateTime<Utc>,
    /// The QR code's payload: ghost://pair?code=…&address=…, every address in order.
    pub link: String,
}

/// The network a phone address is on (ADR 0020): the home network, or the operator's
/// WireGuard tunnel for away from home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum PhoneNetwork {
    Home,
    Tunnel,
}

/// One `GHOST_PHONE_LISTEN` address and the network it is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PhoneAddress {
    pub address: String,
    /// None when Ghost can't tell: the address is on every interface (0.0.0.0), or on
    /// none of this computer's right now.
    #[schema(required)]
    #[schema(inline)]
    pub network: Option<PhoneNetwork>,
    /// Bound now; a tunnel address whose interface isn't up yet is retried.
    pub listening: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct PhoneDevice {
    pub id: String,
    pub name: String,
    pub paired_at: DateTime<Utc>,
    /// The phone's last verified request.
    #[schema(required)]
    pub last_seen: Option<DateTime<Utc>>,
    /// The listen address that request came in on.
    #[serde(default)]
    pub last_address: Option<String>,
    /// And the network it came over.
    #[serde(default)]
    #[schema(inline)]
    pub last_network: Option<PhoneNetwork>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct PhoneView {
    /// None when the listener is off.
    #[schema(required)]
    pub address: Option<String>,
    /// LAN first, then the tunnel (ADR 0020).
    #[serde(default)]
    pub addresses: Vec<String>,
    /// The same, with each network.
    #[serde(default)]
    pub listen: Vec<PhoneAddress>,
    #[schema(required)]
    pub device: Option<PhoneDevice>,
}

// --- the model connection (ADR 0037) -------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Anthropic,
    Openai,
}

/// One way to reach a model, as the Model page offers it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ModelProviderView {
    pub id: String,
    pub title: String,
    pub blurb: String,
    #[schema(inline)]
    pub protocol: Protocol,
    /// "" for a URL of the operator's own.
    pub base_url: String,
    /// The Password's name it uses by default.
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    #[schema(required)]
    pub password_optional: bool,
    /// OpenRouter: signing in gives the key.
    #[serde(default)]
    #[schema(required)]
    pub sign_in: bool,
    #[serde(default)]
    #[schema(required)]
    pub local: bool,
    /// A program on this computer Ghost runs (ADR 0069: Claude Code): no address, no
    /// password.
    #[serde(default)]
    #[schema(required)]
    pub program: bool,
    /// None: the first the provider lists.
    #[serde(default)]
    pub default_model: Option<String>,
}

/// The model connection now. No key is in it: only whether its Password is set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ModelConnectionView {
    pub provider: String,
    #[schema(inline)]
    pub protocol: Protocol,
    /// Where calls go.
    pub base_url: String,
    /// Set when it isn't the provider's own.
    #[serde(default)]
    pub base_url_override: Option<String>,
    /// As saved; "" means the provider's default.
    pub model: String,
    /// What is sent.
    pub wire_model: String,
    /// A second model for a spoken turn's first call (ADR 0050), as saved; none, and the
    /// one model answers everything.
    #[serde(default)]
    pub fast_model: Option<String>,
    /// What is sent for it.
    #[serde(default)]
    pub fast_wire_model: Option<String>,
    /// The name.
    #[serde(default)]
    pub password: Option<String>,
    pub password_set: bool,
    #[serde(default)]
    #[schema(required)]
    pub headers: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub timeout_secs: Option<f64>,
    /// The older setting it comes from ("GHOST_LLM_ENDPOINT=openrouter").
    #[serde(default)]
    pub legacy: Option<String>,
    #[serde(default)]
    #[schema(required)]
    pub problems: Vec<String>,
    pub ready: bool,
    /// The GHOST_LLM_* values that say this connection explicitly.
    #[serde(default)]
    #[schema(required)]
    pub values: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    #[schema(required)]
    pub providers: Vec<ModelProviderView>,
    /// OpenRouter is waiting for the browser.
    #[serde(default)]
    #[schema(required)]
    pub sign_in_pending: bool,
    /// The last sign-in didn't go through.
    #[serde(default)]
    pub sign_in_error: Option<String>,
    /// The settings and the Password this connection reads now whose value comes only from
    /// the environment Ghost was started in (a shell's export), not settings.env or the
    /// vault: names, never a value. They last until Ghost is started another way.
    #[serde(default)]
    #[schema(required)]
    pub from_environment: Vec<String>,
    /// A provider's key or address the environment Ghost was started in holds and Ghost does
    /// not use, because nobody chose it for Ghost (#137): offered, by name, never a value.
    /// Using one writes its name to `GHOST_LLM_FROM_ENV` in settings.env.
    #[serde(default)]
    #[schema(required)]
    pub offered: Vec<String>,
    /// The names `GHOST_LLM_FROM_ENV` chooses now of what that environment holds ("1" is all
    /// of them). What an update kept is `kept_from_before`.
    #[serde(default)]
    #[schema(required)]
    pub chosen_from_environment: Vec<String>,
    /// Of `from_environment`, those Ghost uses because an update kept them, not because the
    /// person chose them: the waiting list's note says so (#137).
    #[serde(default)]
    #[schema(required)]
    pub kept_from_before: Vec<String>,
}

/// A connection being edited: GHOST_LLM_* values over the saved ones (None removes one),
/// and a key typed but not saved yet, used for this one request and dropped.
#[derive(Debug, Clone, Deserialize, Default, ToSchema)]
pub struct ModelDraft {
    #[serde(default)]
    #[schema(required)]
    pub values: std::collections::BTreeMap<String, Option<String>>,
    /// Write-only, like `PasswordSet.value`: never echoed.
    #[serde(default)]
    #[schema(value_type = Option<String>, format = Password, write_only, max_length = 4096)]
    pub password_value: Option<Secret>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ModelOptionView {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ModelListView {
    pub models: Vec<ModelOptionView>,
    /// The provider's default, when it lists it.
    #[serde(default)]
    pub default: Option<String>,
    /// Why the list couldn't be read; models is empty then.
    #[serde(default)]
    pub error: Option<String>,
}

/// One finding of the provider check (ADR 0056).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelCheckState {
    Yes,
    No,
    /// The provider gave no figure to tell.
    NotReported,
    /// Nothing to check on this route.
    NotApplicable,
    /// Not tried: the model didn't answer.
    Untested,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ModelCheckVerdict {
    #[schema(inline)]
    pub state: ModelCheckState,
    /// In plain words.
    #[serde(default)]
    pub detail: Option<String>,
}

/// Median and worst over the timed calls, in milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ModelCheckTiming {
    #[serde(default)]
    pub median_ms: Option<i64>,
    #[serde(default)]
    pub worst_ms: Option<i64>,
}

/// What the check found for one model of the connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ModelCheckModel {
    /// `main` or `fast` (ADR 0050).
    pub role: String,
    /// What was asked for.
    pub model: String,
    /// What the provider said answered, when it says.
    #[serde(default)]
    pub answered_by: Option<String>,
    pub reachable: bool,
    /// Why it didn't answer, or what failed after it did, in plain words.
    #[serde(default)]
    pub error: Option<String>,
    pub first_byte: ModelCheckTiming,
    pub first_word: ModelCheckTiming,
    /// Timed calls that answered.
    pub samples: u32,
    pub streaming: ModelCheckVerdict,
    pub tools: ModelCheckVerdict,
    pub caching: ModelCheckVerdict,
    pub thinking: ModelCheckVerdict,
    /// The thinking setting tried, if any.
    #[serde(default)]
    pub thinking_mode: Option<String>,
}

/// The provider check (ADR 0056): the connection's models with a fixed synthetic prompt,
/// kept with a time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ModelCheckView {
    pub checked_at: DateTime<Utc>,
    /// Provider, protocol and host; never a key.
    #[serde(rename = "where")]
    pub where_: String,
    pub models: Vec<ModelCheckModel>,
    /// What would help when the connection is too slow for a good spoken reply; Ghost
    /// never changes the connection itself.
    #[serde(default)]
    pub advice: Option<String>,
}

/// The latest kept check of the saved connection, if there is one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ModelCheckLatest {
    #[serde(default)]
    pub check: Option<ModelCheckView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ModelSignInResult {
    /// The desktop opens it; the loopback takes the browser's way back.
    pub url: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_ghosts_own_notes_lead_somewhere_and_only_to_a_closed_set() {
        assert_eq!(
            waiting_place("ghost", "model:slow"),
            Some(WaitingPlace::Model)
        );
        assert_eq!(
            waiting_place("ghost", "voice:realtime"),
            Some(WaitingPlace::Sound)
        );
        assert_eq!(
            waiting_place("ghost", "models:missing"),
            Some(WaitingPlace::Sound)
        );
        assert_eq!(
            waiting_place("ghost", "dictation:key"),
            Some(WaitingPlace::Sound)
        );
        assert_eq!(
            waiting_place("ghost", "voice:unavailable"),
            Some(WaitingPlace::Sound)
        );
        assert_eq!(
            waiting_place("ghost", "output:unavailable"),
            Some(WaitingPlace::Sound)
        );
        assert_eq!(
            waiting_place("ghost", "ghost:outside-listener"),
            Some(WaitingPlace::OutsideTools)
        );
        assert_eq!(
            waiting_place("ghost", "passwords:locked"),
            Some(WaitingPlace::Passwords)
        );
        assert_eq!(
            waiting_place("ghost", "app:github:sign-in"),
            Some(WaitingPlace::Apps)
        );
        assert_eq!(
            waiting_place("ghost", "app:github"),
            Some(WaitingPlace::Apps)
        );
        assert_eq!(
            waiting_place("ghost", "schedule:abc:agent"),
            Some(WaitingPlace::Watching)
        );
        assert_eq!(
            waiting_place("ghost", "watch:ci:act"),
            Some(WaitingPlace::Watching)
        );
        assert_eq!(
            waiting_place("ghost", "folder"),
            Some(WaitingPlace::Watching)
        );
        assert_eq!(waiting_place("ghost", "something:else"), None);
        // A watch, an agent, an app or an outside tool never gets a place, even with Ghost's keys.
        for source in [
            "watch:ci",
            "agent:ledger",
            "client:cursor",
            "gate",
            "hook:jobs",
        ] {
            assert_eq!(waiting_place(source, "model:slow"), None, "{source}");
            assert_eq!(waiting_place(source, "app:github"), None, "{source}");
        }
        assert_eq!(
            serde_json::to_value(WaitingPlace::OutsideTools).unwrap(),
            json!("outside-tools")
        );
    }

    #[test]
    fn events_are_discriminated_by_type() {
        let e = Event::Waiting { count: 3 };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type": "waiting", "count": 3})
        );
        let e: Event = serde_json::from_value(json!({"type": "activity", "activity": {
            "kind": "call", "session_id": "s1", "at": "2026-11-12T10:00:00Z",
            "name": "github_issue_read", "id": "c1"}}))
        .unwrap();
        let Event::Activity { activity } = &e else {
            panic!("not an activity: {e:?}")
        };
        assert_eq!(activity.kind, ActivityKind::Call);
        assert!(activity.names.is_empty());
        assert_eq!(
            serde_json::to_value(&e).unwrap()["activity"]["kind"],
            json!("call")
        );
        let e = Event::Voice { level: 0.5 };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type": "voice", "level": 0.5})
        );
        let back: Event = serde_json::from_value(json!({"type": "voice", "level": 0.5})).unwrap();
        assert_eq!(back, e);
        let e: Event = serde_json::from_value(
            json!({"type": "apps", "changed": "github", "sign_in_url": null}),
        )
        .unwrap();
        assert_eq!(
            e,
            Event::Apps {
                changed: Some("github".into()),
                sign_in_url: None
            }
        );
        let e = Event::Log {
            level: "info".into(),
            message: "hi".into(),
            at: Utc::now(),
        };
        assert_eq!(serde_json::to_value(&e).unwrap()["type"], "log");
    }

    #[test]
    fn a_secret_never_shows_and_is_never_serialized() {
        let s: PasswordSet = serde_json::from_value(json!({"value": "hunter2-hunter2"})).unwrap();
        assert_eq!(s.value.expose(), "hunter2-hunter2");
        assert_eq!(format!("{:?}", s.value), "Secret(**********)");
        let d: ModelDraft = serde_json::from_value(
            json!({"values": {"GHOST_LLM_MODEL": null}, "password_value": "k"}),
        )
        .unwrap();
        assert!(d.password_value.is_some());
        assert_eq!(d.values["GHOST_LLM_MODEL"], None);
    }

    #[test]
    fn the_status_and_a_detail_keep_the_python_shape() {
        let v = serde_json::to_value(Build::default()).unwrap();
        assert_eq!(
            v,
            json!({"kind": "dev", "commit": null, "dirty": false, "launcher": null})
        );
        let view = ConversationView {
            id: "i".into(),
            slug: "ledger".into(),
            name: "Ledger".into(),
            aliases: vec![],
            job: String::new(),
            voice: "af_heart".into(),
            speed: 1.0,
            own_voice: false,
            created_at: Utc::now(),
            last_active_at: None,
            retired_at: None,
            active: false,
            is_ghost: false,
            look: None,
        };
        let detail = ConversationDetail {
            view,
            persona: "p".into(),
            memory: "m".into(),
            notes: vec![],
            turn_count: 0,
            compactions: 0,
            dir: "/d".into(),
        };
        let v = serde_json::to_value(&detail).unwrap();
        assert_eq!(v["slug"], "ledger");
        assert_eq!(v["persona"], "p");
        let m: Mode = serde_json::from_value(json!("read-only")).unwrap();
        assert_eq!(m, Mode::ReadOnly);
        assert_eq!(
            serde_json::to_value(AppState::NeedsSignIn).unwrap(),
            "needs_sign_in"
        );
        assert_eq!(serde_json::to_value(Launcher::MakeDev).unwrap(), "make-dev");
        assert_eq!(
            serde_json::to_value(ImportSourceKind::HekaVault).unwrap(),
            "heka_vault"
        );
    }
}
