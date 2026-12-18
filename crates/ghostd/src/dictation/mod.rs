//! Ghost's own dictation (ADR 0077, amended 2026-11-25): the operator holds or taps the
//! dictation key (`key`, through the desktop's shortcut portal, `portal`) or runs `ghostd
//! dictate`, speaks, and the Parakeet Ghost already has reads the audio, a piece at each
//! pause while they speak. From the key the text is tidied by the model when the operator
//! allows it (`review`) and typed into the window that has the keyboard (`typing`). A
//! command, a spoken note and a failed typing go to Ghost's box as a private draft; with no
//! desktop to hold it a command is refused (`NoDesktop`). Ghost never writes the clipboard.
//!
//! - [`Dictation`] is the one coordinator: start, stop, toggle and cancel are serialized
//!   (`ops`), each dictation has a generation, and a read that finishes after its dictation
//!   was cancelled does nothing. Recording stops by itself at [`LIMIT`].
//! - The audio barrier is the passive loop's: dictation asks it for the microphone with a
//!   [`Lease`], as the Hearing test does, and the loop stops the wake listener before it
//!   grants it (its capture closed, its pipeline, pre-roll and reads dropped, and the kept
//!   takes' array tape stopped and cleared), and builds a fresh one only once dictation's
//!   own capture has closed. So no dictated frame reaches the wake detector, the passive VAD,
//!   Parakeet's wake check, a session's speech-to-text or the realtime uplink, and no kept
//!   take holds one.
//! - The words leave this module only for the window they are typed into, the operator's
//!   own desktop as the live view (`Live`, on its own channel, never the
//!   event bus) and, by the operator's switch, their model for the tidy: no log line, no
//!   event on the bus, no store, no `debug::audio`, no report. What the API, the CLI and the
//!   notification get is kinds and numbers ([`ghost_api::dictation`]). The audio and the text
//!   are wiped when dropped (`Zeroizing`).

pub mod cleanup;
pub mod desk;
pub mod focus;
pub mod history;
pub mod key;
pub mod partial;
pub mod portal;
pub mod review;
pub mod shell;
pub mod snippets;
pub mod stt;
pub mod styles;
pub mod typing;

use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use ghost_api::Phase;
use ghost_api::dictation::{
    ClipboardMode, DeliveryKind, DictationInto, DictationLiveView, DictationOutcome, DictationPort,
    DictationReason, DictationResult, DictationScene, DictationSnippet, DictationState,
    DictationView, PerAppStyles, StyleBucket, TidySource,
};
use partial::{FinalTurn, PartialConfig, PartialSink, PartialWords, Snapshots};
use stt::{MediaIn, SharedRecognizer, TRAILING_SECS, dithered};
use tokio::sync::{Notify, oneshot, watch};

/// Kind of spoken dictation trigger (retained for unit test coverage of typed vs draft origin).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spoken {
    Note,
    Dictate,
}

const NOTIFY_SEND: &str = "notify-send";
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};
use zeroize::Zeroizing;

pub use review::{NoReviewer, Reviewer};

use crate::daemon::{Daemon, lock};

/// The longest a dictation records, held, locked by a tap or run from a command; it then
/// stops by itself and what was said is read (two minutes to start, 2026-11-25; ten from
/// 2026-12-09). What it holds does not grow with it: the audio is read a piece at a time and
/// let go ([`PIECE_MOST`]), so only the words so far are kept for the whole dictation.
pub const LIMIT: Duration = Duration::from_secs(600);
/// A piece is read at a pause only once it is at least this long; shorter ones wait for the
/// next pause or the end.
pub const PIECE_MIN: Duration = Duration::from_millis(600);
/// The longest piece Parakeet is given: speech with no pause this long is cut at its quietest
/// moment in the last [`CUT_WINDOW`] and read. It bounds both the audio held while recording
/// and what one read costs (ONNX Runtime's working memory grows with the length read), however
/// long the dictation.
pub const PIECE_MOST: Duration = Duration::from_secs(30);
/// Where a piece with no pause is cut: the quietest tenth of a second in its last ten seconds.
pub const CUT_WINDOW: Duration = Duration::from_secs(10);
/// How often the live view's level is sent while recording (about fifteen a second).
pub const LEVEL_EVERY: Duration = Duration::from_millis(66);
/// The rate the capture gives and Parakeet reads.
pub const RATE: u32 = 16_000;
/// How long a start waits for the passive loop to let go of the microphone.
pub const LEASE_WAIT: Duration = Duration::from_secs(3);
/// How long a start waits for the microphone's first frame.
pub const FIRST_FRAME_WAIT: Duration = Duration::from_secs(3);
/// The longest the ready chime may hold up the mute: it is 180 ms of sound.
pub const CHIME_MOST: Duration = Duration::from_millis(800);

// --- the microphone, taken from the passive loop ---------------------------------------------

/// The passive loop's side of a lease: say the microphone is free, then wait to get it back.
pub struct Lease {
    pub granted: oneshot::Sender<()>,
    pub release: oneshot::Receiver<()>,
}

/// The microphone while dictation holds it; dropped, the passive loop has it back.
pub struct MicHold(Option<oneshot::Sender<()>>);

impl MicHold {
    /// A hold with no passive loop behind it (a test's).
    pub fn free() -> Self {
        Self(None)
    }
}

impl Drop for MicHold {
    fn drop(&mut self) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(());
        }
    }
}

/// One lease at a time, asked for by dictation and taken by the passive loop.
#[derive(Default)]
pub struct Leases {
    q: Mutex<Option<(u64, Lease)>>,
    asked: std::sync::atomic::AtomicU64,
    notify: Notify,
}

/// Withdraws a lease nobody took when the ask ends (granted, timed out or cancelled), so a
/// later loop never grants a stale one.
struct Withdraw<'a>(&'a Leases, u64);

impl Drop for Withdraw<'_> {
    fn drop(&mut self) {
        let mut q = lock(&self.0.q);
        if q.as_ref().is_some_and(|(id, _)| *id == self.1) {
            q.take();
        }
    }
}

impl Leases {
    /// Ask for the microphone; `None` when the loop did not let go within `wait`. Dropping
    /// the future withdraws the ask; a grant that raced it is given straight back.
    pub async fn ask(&self, wait: Duration) -> Option<MicHold> {
        let (granted_tx, granted_rx) = oneshot::channel();
        let (release_tx, release_rx) = oneshot::channel();
        let id = self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        *lock(&self.q) = Some((
            id,
            Lease {
                granted: granted_tx,
                release: release_rx,
            },
        ));
        let _withdraw = Withdraw(self, id);
        self.notify.notify_one();
        let hold = MicHold(Some(release_tx));
        match tokio::time::timeout(wait, granted_rx).await {
            Ok(Ok(())) => Some(hold),
            _ => None,
        }
    }

    /// The next lease asked for: the passive loop waits on this beside the wake.
    pub async fn next(&self) -> Lease {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if let Some((_, l)) = lock(&self.q).take() {
                return l;
            }
            notified.await;
        }
    }
}

// --- what the coordinator stands on ---------------------------------------------------------

/// Who started a dictation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// `ghostd dictate`, the control API: ends as a draft in Ghost's box, never tidied or
    /// typed; refused while not listening, and without a desktop to hold the draft.
    Command,
    /// The dictation key, seen through the desktop's shortcut portal: a real key press. It may
    /// open the microphone while not listening, for that dictation only (ADR 0057 as amended
    /// 2026-11-25), and types into the focused field through the same protection as spoken
    /// dictation when targeting the cursor.
    Key,
    /// A complete, locally recognized request after the wake phrase.
    Voice,
}

fn phrase_is(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| {
        let mut words = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty());
        phrase.split_whitespace().all(|w| {
            words
                .next()
                .is_some_and(|said| said.eq_ignore_ascii_case(w))
        }) && words.next().is_none()
    })
}

fn note_done(text: &str) -> bool {
    phrase_is(text, &["ghost stop dictating", "hey ghost stop dictating"])
}

/// A separate "Ghost, cancel dictation": the spoken Escape.
fn note_cancel(text: &str) -> bool {
    phrase_is(
        text,
        &["ghost cancel dictation", "hey ghost cancel dictation"],
    )
}

/// A spoken dictation as the passive loop hands it over: the microphone it already freed, the
/// words said after the request, and whether they are to be typed into the field that had the
/// keyboard ("dictate this for me") or kept as a note.
pub(crate) struct VoiceStart {
    hold: MicHold,
    first: Zeroizing<String>,
    typed: bool,
}

/// Why a dictation meant for a text field kept a draft instead. The result's reason
/// stays one of the API's kinds; this picks the live view's sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kept {
    /// Typing isn't allowed yet (GNOME would have to ask, and its dialog takes the keyboard).
    NotReady,
    /// The keyboard was somewhere else just before typing.
    Moved,
    /// Typing failed before any key was sent.
    Failed,
    /// Typing failed after keys were sent, or the keyboard moved while typing.
    Partial,
    /// A character with no key.
    NoKeys,
    /// It stopped at the limit, or the microphone went away: nothing is typed unasked.
    Limit,
    MicrophoneEnded,
}

impl Kept {
    fn reason(self) -> DictationReason {
        match self {
            Kept::NoKeys => DictationReason::NoKeys,
            Kept::Limit => DictationReason::Limit,
            Kept::MicrophoneEnded => DictationReason::MicrophoneEnded,
            _ => DictationReason::TypingFailed,
        }
    }

    /// Ghost's own sentence for the live view, when the result's own isn't enough.
    fn sentence(self) -> Option<&'static str> {
        Some(match self {
            Kept::NotReady => {
                "Ghost isn't allowed to type yet, so nothing was typed. Open Ghost to edit or \
                 copy your draft."
            }
            Kept::Moved => {
                "The keyboard moved to somewhere else, so nothing was typed. Open Ghost to edit \
                 or copy your draft."
            }
            Kept::Partial => {
                "Typing stopped partway, so some of it may already be in the app. Check there \
                 before you use your draft."
            }
            Kept::MicrophoneEnded => {
                "The microphone went away, so nothing was typed. Open Ghost to edit or copy \
                 your draft."
            }
            Kept::Limit => {
                "Stopped at the limit, so nothing was typed. Open Ghost to edit or copy your \
                 draft."
            }
            Kept::Failed | Kept::NoKeys => return None,
        })
    }
}

/// The daemon's side, or a test's.
#[async_trait]
pub trait Host: Send + Sync {
    /// Why a dictation cannot start now, if it cannot.
    fn refusal(&self, origin: Origin) -> Option<DictationReason>;
    /// Why a dictation that has been opening its microphone must not record after all:
    /// listening was turned off (a command's), or Ghost is stopping. Asked again just
    /// before recording.
    fn still_allowed(&self, origin: Origin) -> Option<DictationReason>;
    /// The microphone from the passive loop.
    async fn take_mic(&self) -> Result<MicHold, DictationReason>;
    /// Dictation's own capture on the session's microphone.
    async fn open(&self) -> Result<Box<dyn MediaIn>, DictationReason>;
    /// The shared Parakeet.
    fn recognizer(&self) -> Option<SharedRecognizer>;
    /// A speech detector to cut pieces at pauses, fresh for each dictation. None: one whole
    /// read at the end.
    fn pauses(&self) -> Option<Box<dyn Pauses>> {
        None
    }
    /// Keep a dictation's timing record (#197): numbers and kinds, never its words.
    fn timing(&self, _record: serde_json::Value) {}
    /// The chime that says the microphone is open and the operator can speak (2026-12-01),
    /// played and waited for on the muter's thread before the mute; None when chimes are off.
    fn ready_chime(&self) -> Option<Chime> {
        None
    }
    /// The chime that says the draft is ready (the wake's falling one), played
    /// after the output's sound is put back; None when chimes are off.
    fn done_chime(&self) -> Option<Chime> {
        None
    }
    /// Where the key's words go, by the operator's choice.
    fn dictate_into(&self) -> DictationInto {
        DictationInto::Cursor
    }
    /// Clipboard copy policy (`on_fallback`, `always`, `never`).
    fn clipboard_mode(&self) -> ClipboardMode {
        ClipboardMode::default()
    }
    /// Deterministic voice snippets applied after cleanup/tidy.
    fn snippets(&self) -> Vec<DictationSnippet> {
        Vec::new()
    }
    /// Per-app tidy style buckets and overrides.
    fn styles(&self) -> PerAppStyles {
        PerAppStyles::default()
    }
    /// Active tidy source metadata (recorded in History entries).
    fn tidy_source(&self) -> TidySource {
        TidySource::Off
    }
}

/// A sound played to its end on the thread that calls it.
pub type Chime = Box<dyn FnOnce() + Send>;

/// Whether a frame is speech, for cutting pieces at pauses: true from the start of speech
/// until a pause long enough to end it (the detector's own stop time, about half a second).
pub trait Pauses: Send {
    fn speaking(&mut self, frame: &[i16]) -> bool;
}

/// Types into the window that has the keyboard (the RemoteDesktop portal in the daemon).
#[async_trait]
pub trait Typer: Send + Sync {
    /// Type `text`, printable ASCII only ([`typing::plan`] made it). An error is the reason
    /// it couldn't, and the text goes to the message box.
    async fn type_text(&self, text: &str) -> Result<(), DictationReason>;
    /// Whether typing can start without asking first: a spoken dictation doesn't wait on a
    /// dialog, which would take the keyboard from the field it is meant for.
    fn ready(&self) -> bool {
        true
    }
    /// Type `text` once, asking `still_there` as late as it can before the first key (once
    /// typing is ready to send), and say how it went. Never sent again: a partial typing is the
    /// operator's to check. The default asks before it starts, and counts any failure as
    /// partial since it can't tell.
    async fn type_once(&self, text: &str, still_there: Check<'_>) -> TypeOnce {
        if !still_there().await {
            return TypeOnce::Moved;
        }
        match self.type_text(text).await {
            Ok(()) => TypeOnce::Typed,
            Err(_) => TypeOnce::Failed { partial: true },
        }
    }
}

/// Whether the field is still the one that had the keyboard.
pub type Check<'a> = &'a (dyn Fn() -> futures::future::BoxFuture<'static, bool> + Send + Sync);

/// How one typing went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeOnce {
    Typed,
    /// The check said no: nothing was sent.
    Moved,
    /// It failed; `partial` when a key may already have reached the window.
    Failed {
        partial: bool,
    },
}

/// No typing available.
pub struct NoTyper;

#[async_trait]
impl Typer for NoTyper {
    async fn type_text(&self, _text: &str) -> Result<(), DictationReason> {
        Err(DictationReason::TypingFailed)
    }
    fn ready(&self) -> bool {
        false
    }
}

/// The operator's own desktop, for the live view (`DaemonState::publish_dictation`).
pub trait Live: Send + Sync {
    fn available(&self) -> bool {
        true
    }
    fn show(&self, view: DictationLiveView);
}

pub struct NoLive;

impl Live for NoLive {
    fn available(&self) -> bool {
        false
    }
    fn show(&self, _view: DictationLiveView) {}
}

/// The default output muted while recording, and its earlier state put back.
pub trait Muter: Send + Sync {
    fn mute(&self);
    fn restore(&self);
    /// Play `chime` to its end, then mute, in the same order as every other mute and
    /// restore: a restore asked for meanwhile comes after the mute. The default plays it on
    /// a thread of its own and mutes at once, for a muter with no order to keep.
    fn chime_then_mute(&self, chime: Chime) {
        std::thread::spawn(chime);
        self.mute();
    }
    /// Play `chime` after every mute and restore asked for so far, so it is heard: the
    /// recording's mute is put back first.
    fn chime(&self, chime: Chime) {
        std::thread::spawn(chime);
    }
}

pub struct NoMute;

impl Muter for NoMute {
    fn mute(&self) {}
    fn restore(&self) {}
}

/// Escape, held while a dictation can still be dropped (2026-12-09): from the start until the
/// text is being written down. A press calls [`Dictation::escape`] with the generation it was
/// armed for. Disarming lets Escape go back to every app; both are idempotent, and a disarm
/// for another generation changes nothing.
pub trait Escape: Send + Sync {
    fn arm(&self, generation: u64);
    fn disarm(&self, generation: u64);
}

pub struct NoEscape;

impl Escape for NoEscape {
    fn arm(&self, _generation: u64) {}
    fn disarm(&self, _generation: u64) {}
}

/// What the coordinator uses beside its host: each has a default that does nothing.
pub struct Parts {
    pub typer: Arc<dyn Typer>,
    pub reviewer: Arc<dyn Reviewer>,
    pub live: Arc<dyn Live>,
    pub muter: Arc<dyn Muter>,
    pub escape: Arc<dyn Escape>,
    /// Which text field has the keyboard, for a dictation into a focused field.
    pub focus: Arc<dyn focus::Focus>,
    /// Native GNOME Shell helper for UTF-8 commit, focused app identity, and PIN/password guards.
    pub shell: Arc<dyn shell::ShellInput>,
    /// Text-only dictation history sink.
    pub history: Arc<dyn history::HistorySink>,
}

impl Default for Parts {
    fn default() -> Self {
        Self {
            typer: Arc::new(NoTyper),
            reviewer: Arc::new(NoReviewer),
            live: Arc::new(NoLive),
            muter: Arc::new(NoMute),
            escape: Arc::new(NoEscape),
            focus: Arc::new(focus::NoFocus),
            shell: Arc::new(shell::NoShellInput),
            history: Arc::new(history::NoHistory),
        }
    }
}

/// What the operator sees when nobody is at a terminal: Ghost's fixed sentences and counts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Note {
    Recording,
    Ended(DictationResult),
    /// How it ended, in Ghost's own more specific sentence (a spoken dictation's draft).
    Said(DictationResult, &'static str),
}

pub trait Notifier: Send + Sync {
    fn show(&self, note: Note);
}

/// No notifications (a test's, or a desk with no display).
pub struct NoNotes;

impl Notifier for NoNotes {
    fn show(&self, _note: Note) {}
}

/// A desktop notification through `notify-send`, as the desktop route sends them, replaced
/// in place from start to end and transient, so none stays in the list.
#[derive(Default)]
pub struct DesktopNotes {
    id: Arc<Mutex<Option<u32>>>,
}

impl Notifier for DesktopNotes {
    fn show(&self, note: Note) {
        let (title, body, expire) = match note {
            Note::Recording => (
                "Dictating",
                format!(
                    "Speak, then run the shortcut again to stop. Up to {}.",
                    span(LIMIT.as_secs_f64())
                ),
                LIMIT.as_millis() + 5_000,
            ),
            Note::Ended(r) => ("Dictation", r.sentence(), 4_000),
            Note::Said(_, said) => ("Dictation", said.to_owned(), 4_000),
        };
        let id = self.id.clone();
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        rt.spawn(async move {
            let mut cmd = tokio::process::Command::new(NOTIFY_SEND);
            cmd.args([
                "--app-name=Ghost",
                "--urgency=low",
                "--transient",
                "--icon=audio-input-microphone",
                "--print-id",
            ])
            .arg(format!("--expire-time={expire}"));
            if let Some(n) = *lock(&id) {
                cmd.arg(format!("--replace-id={n}"));
            }
            let out = cmd
                .arg(title)
                .arg(body)
                .env_clear()
                .envs(crate::passwords::child_env()) // never a password (ADR 0036)
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true)
                .output()
                .await;
            if let Ok(out) = out
                && let Ok(n) = String::from_utf8_lossy(&out.stdout).trim().parse::<u32>()
            {
                *lock(&id) = Some(n);
            }
        });
    }
}

// --- the coordinator ----------------------------------------------------------------------

/// How a recording ended.
#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    Stopped,
    Limit,
    MicrophoneEnded,
}

/// A piece's cleaned text and how long its read took (#197).
type PieceRead = (Zeroizing<String>, Duration);

struct Captured {
    /// What was recorded since the last piece: read at the end.
    rest: Zeroizing<Vec<i16>>,
    /// How long the whole recording was.
    seconds: f64,
    end: End,
    /// The pieces read at pauses while recording, in order.
    pieces: Vec<tokio::task::JoinHandle<Option<PieceRead>>>,
}

/// What a start holds once the first frame is in. Fields drop in this order: the capture,
/// then the lease (the passive loop is told only after the capture is gone), then the first
/// frame, wiped.
struct Opened {
    media: Box<dyn MediaIn>,
    _hold: MicHold,
    first: Zeroizing<Vec<i16>>,
}

/// Close what a start or a recording held, off the runtime: dropping a capture joins its
/// thread, which may take a while. The live-capture registry, not this, is what says when
/// it is gone.
fn close_off(mut o: Opened) {
    o.media.close();
    drop(tokio::task::spawn_blocking(move || drop(o)));
}

/// A start between the request and the first frame.
struct Starting {
    generation: u64,
    cancel: CancellationToken,
}

struct Recording {
    /// Words after a spoken note command, before the microphone handoff.
    first: Zeroizing<String>,
    generation: u64,
    origin: Origin,
    since: Instant,
    first_frame_ms: u64,
    /// The microphone handed over, and the capture's open after it (#197).
    mic: Duration,
    open: Duration,
    stop: CancellationToken,
    /// What was recorded, sent by the recording task as it stops; dropped unread (and wiped)
    /// when the dictation is cancelled.
    captured: oneshot::Receiver<Captured>,
    /// The operator's effective tidy level, resolved from per-app styles as the recording began.
    level: u8,
    /// A dictation into a field: the AT-SPI field that had the keyboard at the start (if exposed).
    target: Option<focus::Target>,
    /// GNOME Shell dictation lease acquired at start, when the Shell helper is reachable.
    shell_begin: Option<shell::ShellBegin>,
    /// Detected focused application id at start.
    app_id: Option<String>,
    /// Resolved per-app style bucket at start.
    style_bucket: StyleBucket,
    /// True if a protected/password/PIN field was detected at start.
    sensitive: bool,
    /// True if this dictation originally targeted the cursor (before any fallback to Ghost).
    intended_cursor: bool,
    /// Why it already knows it will keep a draft instead of typing.
    kept: Option<Kept>,
    /// The tidy's model, started as the recording began (`Reviewer::warm`); ended with the
    /// dictation when it isn't used.
    warm: Option<Warming>,
}

/// A model starting for this dictation's tidy, beside the recording. Dropped, the start is
/// stopped, and a model it already started is ended with it.
struct Warming(tokio::task::JoinHandle<Option<review::Warmed>>);

impl Warming {
    fn start(reviewer: Arc<dyn Reviewer>, level: u8) -> Self {
        Self(tokio::spawn(async move { reviewer.warm(level).await }))
    }

    /// The started model, waiting for it to finish starting (the tidy's own limit bounds the
    /// wait); None when it couldn't start.
    async fn take(mut self) -> Option<review::Warmed> {
        (&mut self.0).await.ok().flatten()
    }
}

impl Drop for Warming {
    fn drop(&mut self) {
        self.0.abort();
    }
}

enum Stage {
    Idle,
    Starting(Starting),
    Recording(Box<Recording>),
    Reading {
        generation: u64,
    },
    /// Delivery has started. Cancellation can only wait for its outcome.
    Writing {
        generation: u64,
    },
}

impl Stage {
    fn generation(&self) -> Option<u64> {
        match self {
            Stage::Idle => None,
            Stage::Starting(s) => Some(s.generation),
            Stage::Recording(r) => Some(r.generation),
            Stage::Reading { generation } | Stage::Writing { generation } => Some(*generation),
        }
    }
}

struct Inner {
    generation: u64,
    /// Who started the current (or last) generation: what the end shows and says.
    origin: Origin,
    /// Where the current (or last) generation's words go.
    into: DictationInto,
    /// Focused application id for the active dictation.
    app_id: Option<String>,
    /// Resolved per-app style bucket for the active dictation.
    style_bucket: Option<StyleBucket>,
    phase: Stage,
    last: Option<DictationResult>,
}

/// Why a start did not reach its first frame.
enum Unstarted {
    Refused(DictationReason),
    Cancelled,
}

/// The longest a cancel waits for a delivery already under way.
const WRITING_WAIT: Duration = Duration::from_secs(6);

/// One operation's settling, whatever way it ends: dropped while armed (an early return
/// that forgot, or a panic unwinding), it puts the stage back to idle if the stage is still
/// this operation's, with the result `Cancelled (Failed)`.
struct Settle {
    me: Weak<Dictation>,
    generation: u64,
    armed: bool,
}

impl Settle {
    fn new(me: &Weak<Dictation>, generation: u64) -> Self {
        Self {
            me: me.clone(),
            generation,
            armed: true,
        }
    }
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for Settle {
    fn drop(&mut self) {
        if self.armed
            && let Some(d) = self.me.upgrade()
        {
            d.failed(self.generation);
        }
    }
}

pub struct Dictation {
    host: Arc<dyn Host>,
    notes: Arc<dyn Notifier>,
    parts: Parts,
    limit: Duration,
    /// Each change of stage, one at a time. Never held across a capture's open or close, a
    /// read, or a delivery.
    ops: tokio::sync::Mutex<()>,
    inner: Mutex<Inner>,
    /// Each dictation's result as it is decided, by generation.
    done: watch::Sender<Option<(u64, DictationResult)>>,
    me: Weak<Dictation>,
}

impl Dictation {
    pub fn new(host: Arc<dyn Host>, notes: Arc<dyn Notifier>, limit: Duration) -> Arc<Self> {
        Self::with_parts(host, notes, Parts::default(), limit)
    }

    pub fn with_parts(
        host: Arc<dyn Host>,
        notes: Arc<dyn Notifier>,
        parts: Parts,
        limit: Duration,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            host,
            notes,
            parts,
            limit,
            ops: tokio::sync::Mutex::new(()),
            inner: Mutex::new(Inner {
                generation: 0,
                origin: Origin::Command,
                into: DictationInto::Ghost,
                app_id: None,
                style_bucket: None,
                phase: Stage::Idle,
                last: None,
            }),
            done: watch::channel(None).0,
            me: me.clone(),
        })
    }

    fn state_of(stage: &Stage) -> DictationState {
        match stage {
            Stage::Idle => DictationState::Idle,
            Stage::Starting(_) => DictationState::Starting,
            Stage::Recording(_) => DictationState::Recording,
            Stage::Reading { .. } | Stage::Writing { .. } => DictationState::Reading,
        }
    }

    pub fn state(&self) -> DictationState {
        Self::state_of(&lock(&self.inner).phase)
    }

    fn view_with(&self, result: Option<DictationResult>) -> DictationView {
        let inner = lock(&self.inner);
        let (recording_secs, first_frame_ms) = match &inner.phase {
            Stage::Recording(r) => (
                Some(r.since.elapsed().as_secs_f64()),
                Some(r.first_frame_ms),
            ),
            _ => (None, None),
        };
        DictationView {
            state: Self::state_of(&inner.phase),
            limit_secs: self.limit.as_secs_f64(),
            recording_secs,
            first_frame_ms,
            result,
        }
    }

    pub fn view(&self) -> DictationView {
        let last = lock(&self.inner).last;
        self.view_with(last)
    }

    /// Each result as it is decided: the key's loop watches it for a dictation that ended
    /// by itself.
    pub fn decided(&self) -> watch::Receiver<Option<(u64, DictationResult)>> {
        self.done.subscribe()
    }

    /// The result decided for `generation`, if it was.
    fn result_of(&self, generation: u64) -> Option<DictationResult> {
        self.done
            .borrow()
            .filter(|(g, _)| *g == generation)
            .map(|(_, r)| r)
    }

    /// Decide `generation`'s result: remembered, sent to whoever waits, shown.
    fn decide(&self, generation: u64, r: DictationResult) {
        self.complete(generation, r, None, None, false);
    }

    fn complete(
        &self,
        generation: u64,
        r: DictationResult,
        draft: Option<String>,
        say: Option<&'static str>,
        copy_to_clipboard: bool,
    ) {
        self.parts.escape.disarm(generation);
        let origin = {
            let mut inner = lock(&self.inner);
            inner.last = Some(r);
            inner.origin
        };
        self.done.send_replace(Some((generation, r)));
        self.ended(origin, r, draft, say, copy_to_clipboard);
    }

    /// Show a notification for commands and errors. For a successful note the
    /// final event carries the draft to the desktop in one step.
    fn ended(
        &self,
        origin: Origin,
        r: DictationResult,
        draft: Option<String>,
        say: Option<&'static str>,
        copy_to_clipboard: bool,
    ) {
        use DictationOutcome as O;
        let (into, app_id, style_bucket) = {
            let inner = lock(&self.inner);
            (inner.into, inner.app_id.clone(), inner.style_bucket)
        };
        let quiet = origin != Origin::Command
            && match r.outcome {
                O::Typed | O::NothingHeard => true,
                O::Draft => r.reason.is_none(),
                O::Cancelled => r.reason != Some(DictationReason::Failed),
                O::OnClipboard | O::NotOnClipboard | O::Refused => false,
            };
        if !quiet {
            self.notes.show(match say {
                Some(said) => Note::Said(r, said),
                None => Note::Ended(r),
            });
        }
        let scene = match r.outcome {
            O::Typed => DictationScene::Typed,
            O::Draft => DictationScene::Draft,
            O::OnClipboard => DictationScene::Clipboard,
            O::NothingHeard => DictationScene::NothingHeard,
            O::NotOnClipboard | O::Cancelled | O::Refused => DictationScene::Stopped,
        };
        self.parts.live.show(DictationLiveView {
            scene,
            key: origin == Origin::Key,
            level: None,
            text: draft,
            into,
            seconds: r.seconds,
            limit_secs: self.limit.as_secs_f64(),
            sentence: Some(say.map_or_else(|| r.sentence(), str::to_owned)),
            copy_to_clipboard,
            app_id,
            style_bucket,
        });
    }

    /// The live view while recording or writing.
    fn live(
        &self,
        origin: Origin,
        scene: DictationScene,
        level: Option<f32>,
        text: Option<String>,
        seconds: f64,
    ) {
        let (into, app_id, style_bucket) = {
            let inner = lock(&self.inner);
            (inner.into, inner.app_id.clone(), inner.style_bucket)
        };
        self.parts.live.show(DictationLiveView {
            scene,
            key: origin == Origin::Key,
            level,
            text,
            into,
            seconds,
            limit_secs: self.limit.as_secs_f64(),
            sentence: None,
            copy_to_clipboard: false,
            app_id,
            style_bucket,
        });
    }

    /// An operation of `generation` failed (a panic, or an exit that did not settle): the
    /// stage goes back to idle if it is still that operation's.
    fn failed(&self, generation: u64) {
        let ours = {
            let mut inner = lock(&self.inner);
            let ours = inner.phase.generation() == Some(generation);
            if ours {
                inner.phase = Stage::Idle;
            }
            ours
        };
        if ours {
            warn!("dictation: an operation failed; nothing was kept");
            self.decide(
                generation,
                DictationResult::cancelled(DictationReason::Failed),
            );
        }
    }

    /// A refusal: said and answered.
    fn refuse(&self, origin: Origin, reason: DictationReason) -> DictationView {
        let r = DictationResult::refused(reason);
        info!("dictation: refused ({reason:?})");
        self.ended(origin, r, None, None, false);
        self.view_with(Some(r))
    }

    /// Open the microphone and record, from a command. The dictation is the coordinator's
    /// from here: the start runs as its own task, so dropping this request (a client gone)
    /// changes nothing.
    pub async fn start(&self) -> DictationView {
        self.start_from(Origin::Command, None).await
    }

    /// Open the microphone and record, from the dictation key.
    pub async fn start_key(&self) -> DictationView {
        self.start_from(Origin::Key, None).await
    }

    /// Spoken-trigger dictation entry (used by tests covering voice-origin behavior).
    #[cfg(test)]
    pub(crate) async fn start_spoken(
        &self,
        kind: Spoken,
        first: Zeroizing<String>,
    ) -> oneshot::Receiver<()> {
        let (tx, rx) = oneshot::channel();
        let voice = VoiceStart {
            hold: MicHold(Some(tx)),
            first,
            typed: kind == Spoken::Dictate,
        };
        self.start_from(Origin::Voice, Some(voice)).await;
        rx
    }

    /// A spoken note ("write this down for me"): an unsent draft.
    #[cfg(test)]
    pub(crate) async fn start_note(&self, first: Zeroizing<String>) -> oneshot::Receiver<()> {
        self.start_spoken(Spoken::Note, first).await
    }

    fn recording_note(&self) -> Option<u64> {
        match &lock(&self.inner).phase {
            Stage::Recording(r) if r.origin == Origin::Voice => Some(r.generation),
            _ => None,
        }
    }

    async fn start_from(&self, origin: Origin, note: Option<VoiceStart>) -> DictationView {
        let (generation, cancel, into) = {
            let _op = self.ops.lock().await;
            match self.state() {
                DictationState::Idle => {}
                DictationState::Starting | DictationState::Recording => {
                    return self.refuse(origin, DictationReason::AlreadyDictating);
                }
                DictationState::Reading => {
                    return self.refuse(origin, DictationReason::StillReading);
                }
            }
            if let Some(r) = self.host.refusal(origin) {
                return self.refuse(origin, r);
            }
            if self.host.recognizer().is_none() {
                return self.refuse(origin, DictationReason::NoSpeechModel);
            }
            let cancel = CancellationToken::new();
            let into = match (origin, &note) {
                (Origin::Key | Origin::Command, _) => self.host.dictate_into(),
                (Origin::Voice, Some(v)) if v.typed => DictationInto::Cursor,
                (Origin::Voice, _) => DictationInto::Ghost,
            };
            // A draft or voice note needs a connected desktop shell. A cursor-targeted
            // command can run headless when either the GNOME Shell helper or RemoteDesktop
            // typing is ready; otherwise it also needs the desktop shell for fallback draft.
            let needs_desktop = into == DictationInto::Ghost
                || origin == Origin::Voice
                || (origin == Origin::Command
                    && !self.parts.typer.ready()
                    && !self.parts.shell.available().await);
            if needs_desktop && !self.parts.live.available() {
                return self.refuse(origin, DictationReason::NoDesktop);
            }
            let mut inner = lock(&self.inner);
            inner.generation += 1;
            inner.origin = origin;
            inner.into = into;
            inner.app_id = None;
            inner.style_bucket = None;
            inner.phase = Stage::Starting(Starting {
                generation: inner.generation,
                cancel: cancel.clone(),
            });
            let generation = inner.generation;
            drop(inner);
            // Arm and announce before a concurrent cancellation can disarm.
            self.parts.escape.arm(generation);
            self.live(origin, DictationScene::Starting, None, None, 0.0);
            (generation, cancel, into)
        };
        let Some(me) = self.me.upgrade() else {
            return self.view();
        };
        let task = tokio::spawn(me.run_start(generation, cancel, origin, into, note));
        if origin == Origin::Voice {
            return self.view();
        }
        match task.await {
            Ok(v) => v,
            Err(_) => self.view_with(self.result_of(generation)),
        }
    }

    async fn run_start(
        self: Arc<Self>,
        generation: u64,
        cancel: CancellationToken,
        origin: Origin,
        into: DictationInto,
        note: Option<VoiceStart>,
    ) -> DictationView {
        let mut settle = Settle::new(&self.me, generation);
        let t0 = Instant::now();
        let typed = into == DictationInto::Cursor;
        let (granted, first) = note.map(|v| (v.hold, v.first)).unzip();
        // Probe AT-SPI focus (for cursor delivery) and GNOME Shell helper in parallel with opening the mic.
        let focus = self.parts.focus.clone();
        let shell = self.parts.shell.clone();
        let (acquired, focus_kind, shell_begin) = tokio::join!(
            self.acquire(&cancel, t0, granted),
            async {
                if typed {
                    tokio::select! {
                        k = focus.probe() => k,
                        _ = cancel.cancelled() => focus::FocusKind::None,
                    }
                } else {
                    focus::FocusKind::None
                }
            },
            async {
                tokio::select! {
                    b = shell.begin() => b,
                    _ = cancel.cancelled() => None,
                }
            }
        );
        let _op = self.ops.lock().await;
        let current = matches!(&lock(&self.inner).phase,
            Stage::Starting(s) if s.generation == generation)
            && !cancel.is_cancelled();
        let (opened, leased, open_ms) = match acquired {
            Ok(a) if current => a,
            Ok((o, _, _)) => {
                if let Some(sb) = &shell_begin {
                    let s = self.parts.shell.clone();
                    let g = sb.generation;
                    tokio::spawn(async move { s.cancel(g).await });
                }
                close_off(o);
                settle.disarm();
                return self.view_with(self.result_of(generation));
            }
            Err(why) => {
                if let Some(sb) = &shell_begin {
                    let s = self.parts.shell.clone();
                    let g = sb.generation;
                    tokio::spawn(async move { s.cancel(g).await });
                }
                settle.disarm();
                return self.unstarted(generation, why);
            }
        };
        // Asked again just before recording: listening may have gone off meanwhile.
        if let Some(why) = self.host.still_allowed(origin) {
            if let Some(sb) = &shell_begin {
                let s = self.parts.shell.clone();
                let g = sb.generation;
                tokio::spawn(async move { s.cancel(g).await });
            }
            close_off(opened);
            settle.disarm();
            return self.unstarted(generation, Unstarted::Refused(why));
        }
        let sensitive = matches!(focus_kind, focus::FocusKind::Protected)
            || shell_begin.as_ref().is_some_and(|s| s.sensitive);
        if sensitive && typed {
            if let Some(sb) = &shell_begin {
                let s = self.parts.shell.clone();
                let g = sb.generation;
                tokio::spawn(async move { s.cancel(g).await });
            }
            close_off(opened);
            settle.disarm();
            return self.unstarted(
                generation,
                Unstarted::Refused(DictationReason::ProtectedField),
            );
        }
        let target = match focus_kind {
            focus::FocusKind::Editable(t) => Some(t),
            focus::FocusKind::Protected | focus::FocusKind::None => None,
        };
        let app_id = shell_begin.as_ref().and_then(|s| s.effective_app());
        let styles = self.host.styles();
        let global_level = self.parts.reviewer.level();
        let (style_bucket, level) = styles::resolve(&styles, global_level, app_id.as_deref());
        {
            let mut inner = lock(&self.inner);
            inner.app_id = app_id.clone();
            inner.style_bucket = Some(style_bucket);
        }
        let first_frame_ms = t0.elapsed().as_millis() as u64;
        info!(
            "dictation: recording; first frame {first_frame_ms} ms after the start (the \
             microphone handed over in {} ms, the capture open in {} ms)",
            leased.as_millis(),
            open_ms.as_millis()
        );
        let stop = CancellationToken::new();
        let (captured_tx, captured_rx) = oneshot::channel();
        // The ready chime, then muted for the recording only: `record` puts the sound back as
        // it stops, however it stops. The chime plays on the muter's own order, so a stop
        // that comes during it still finds the sound put back last.
        match self.host.ready_chime() {
            Some(chime) => self.parts.muter.chime_then_mute(chime),
            None => self.parts.muter.mute(),
        }
        // The tidy's model starts now, beside the speaking (with a level that asks one).
        let warm = (matches!(origin, Origin::Key | Origin::Command)
            && review::system(level).is_some())
        .then(|| Warming::start(self.parts.reviewer.clone(), level));
        let first = first
            .map(|words| cleanup::dictated(&words, review::keeps_fillers(level)))
            .unwrap_or_default();
        let preview = (!first.is_empty()).then(|| first.to_string());
        // A field dictation can use Native GNOME Shell CommitText OR RemoteDesktop typing
        // (even when AT-SPI exposes no node, e.g., Electron/terminals). Only mark NotReady
        // when neither delivery path is available.
        let can_shell_commit = shell_begin
            .as_ref()
            .is_some_and(|s| s.has_text_input && !s.sensitive);
        let kept = if !typed {
            None
        } else if !can_shell_commit && !self.parts.typer.ready() {
            Some(Kept::NotReady)
        } else {
            None
        };
        if let Some(k) = kept {
            info!("dictation: field dictation keeps a draft ({k:?})");
            lock(&self.inner).into = DictationInto::Ghost;
        }
        tokio::spawn(record(
            opened,
            Recorder {
                first: first.clone(),
                stop: stop.clone(),
                limit: self.limit,
                me: self.me.clone(),
                generation,
                origin,
                pauses: self.host.pauses(),
                model: self.host.recognizer(),
                keep_fillers: review::keeps_fillers(level),
            },
            captured_tx,
        ));
        lock(&self.inner).phase = Stage::Recording(Box::new(Recording {
            first,
            generation,
            origin,
            since: t0,
            first_frame_ms,
            mic: leased,
            open: open_ms,
            stop,
            captured: captured_rx,
            level,
            warm,
            target,
            shell_begin,
            app_id,
            style_bucket,
            sensitive,
            intended_cursor: typed,
            kept,
        }));
        settle.disarm();
        if origin == Origin::Command {
            self.notes.show(Note::Recording); // the key's scene says it
        }
        self.live(origin, DictationScene::Listening, Some(0.0), preview, 0.0);
        self.view_with(None)
    }

    /// The microphone from the passive loop, the capture, and its first frame. A cancel
    /// interrupts the wait for the loop and for the first frame; an open in flight is not
    /// interrupted, and what it opens is closed as soon as it returns. Whatever this gives up
    /// is closed off the runtime (`close_off`); the registry says when it is gone.
    async fn acquire(
        &self,
        cancel: &CancellationToken,
        t0: Instant,
        granted: Option<MicHold>,
    ) -> Result<(Opened, Duration, Duration), Unstarted> {
        let hold = match granted {
            Some(hold) => hold,
            None => tokio::select! {
                h = self.host.take_mic() => h.map_err(Unstarted::Refused)?,
                _ = cancel.cancelled() => return Err(Unstarted::Cancelled),
            },
        };
        let leased = t0.elapsed();
        let media = self.host.open().await.map_err(Unstarted::Refused)?;
        let open_ms = t0.elapsed() - leased;
        let mut opened = Opened {
            media,
            _hold: hold,
            first: Zeroizing::new(Vec::new()),
        };
        if cancel.is_cancelled() {
            close_off(opened);
            return Err(Unstarted::Cancelled);
        }
        let first = tokio::select! {
            f = tokio::time::timeout(FIRST_FRAME_WAIT, opened.media.next_frame()) => f,
            _ = cancel.cancelled() => {
                close_off(opened);
                return Err(Unstarted::Cancelled);
            }
        };
        match first {
            Ok(Some(f)) => {
                opened.first = Zeroizing::new(f.samples);
                Ok((opened, leased, open_ms))
            }
            _ => {
                close_off(opened);
                Err(Unstarted::Refused(DictationReason::MicrophoneFailed))
            }
        }
    }

    /// A start that did not record (the caller holds `ops`): the answer is the refusal, or
    /// the cancel's own result.
    fn unstarted(&self, generation: u64, why: Unstarted) -> DictationView {
        let ours = {
            let mut inner = lock(&self.inner);
            let ours = matches!(&inner.phase, Stage::Starting(s) if s.generation == generation);
            if ours {
                inner.phase = Stage::Idle;
            }
            ours
        };
        match why {
            Unstarted::Refused(r) if ours => {
                info!("dictation: refused ({r:?})");
                self.decide(generation, DictationResult::refused(r));
                self.view_with(Some(DictationResult::refused(r)))
            }
            _ => self.view_with(self.result_of(generation)),
        }
    }

    /// Stop recording and read; the answer comes once the text has been delivered. Runs as
    /// the coordinator's own task, like a start. A stop while the microphone is still opening
    /// cancels the start.
    pub async fn stop(&self) -> DictationView {
        let Some(me) = self.me.upgrade() else {
            return self.view();
        };
        match tokio::spawn(me.finish(None)).await {
            Ok(v) => v,
            Err(_) => self.view(),
        }
    }

    /// Start when idle, stop when starting or recording, refuse while reading.
    pub async fn toggle(&self) -> DictationView {
        match self.state() {
            DictationState::Idle => self.start().await,
            DictationState::Starting | DictationState::Recording => self.stop().await,
            DictationState::Reading => self.refuse(Origin::Command, DictationReason::StillReading),
        }
    }

    async fn finish(self: Arc<Self>, only: Option<u64>) -> DictationView {
        enum Next {
            NotDictating,
            Unchanged,
            CancelStart,
            Wait(u64),
            Read(Box<Recording>),
        }
        let mut done = self.done.subscribe();
        let next = {
            let _op = self.ops.lock().await;
            let mut inner = lock(&self.inner);
            match std::mem::replace(&mut inner.phase, Stage::Idle) {
                Stage::Idle if only.is_some() => Next::Unchanged,
                Stage::Idle => Next::NotDictating,
                Stage::Starting(s) => {
                    inner.phase = Stage::Starting(s);
                    if only.is_some() {
                        Next::Unchanged
                    } else {
                        Next::CancelStart
                    }
                }
                stage @ (Stage::Reading { .. } | Stage::Writing { .. }) => {
                    let g = stage.generation().unwrap_or(0);
                    inner.phase = stage;
                    Next::Wait(g)
                }
                Stage::Recording(r) if only.is_some_and(|g| g != r.generation) => {
                    inner.phase = Stage::Recording(r);
                    Next::Unchanged
                }
                Stage::Recording(r) => {
                    inner.phase = Stage::Reading {
                        generation: r.generation,
                    };
                    Next::Read(r)
                }
            }
        };
        let mut rec = match next {
            Next::NotDictating => {
                return self.view_with(Some(DictationResult::refused(
                    DictationReason::NotDictating,
                )));
            }
            Next::Unchanged => return self.view(),
            Next::CancelStart => return self.cancel(DictationReason::Operator).await,
            Next::Wait(generation) => {
                let r = done
                    .wait_for(|d| d.is_some_and(|(g, _)| g >= generation))
                    .await
                    .ok()
                    .and_then(|d| *d)
                    .map(|(_, r)| r);
                return self.view_with(r);
            }
            Next::Read(rec) => rec,
        };
        let generation = rec.generation;
        let origin = rec.origin;
        let level = rec.level;
        let keep_fillers = review::keeps_fillers(level);
        let warm = rec.warm.take();
        let stopping = Instant::now();
        let mut settle = Settle::new(&self.me, generation);
        rec.stop.cancel();
        // What was recorded: the capture closes on its own (the registry tracks it).
        let captured = rec.captured.await.ok();
        let failed = captured.is_none();
        let captured = captured.unwrap_or(Captured {
            rest: Zeroizing::new(Vec::new()),
            seconds: 0.0,
            end: End::Stopped,
            pieces: Vec::new(),
        });
        let seconds = captured.seconds;
        // Escape may have cancelled this read while capture was closing.
        // Never show Writing after Stopped, even for a slow capture.
        {
            let _op = self.ops.lock().await;
            if !matches!(lock(&self.inner).phase, Stage::Reading { generation: g } if g == generation)
            {
                settle.disarm();
                return self.view_with(self.result_of(generation));
            }
            self.live(origin, DictationScene::Writing, None, None, seconds);
        }
        let mut result = DictationResult {
            seconds,
            first_frame_ms: Some(rec.first_frame_ms),
            ..DictationResult::of(DictationOutcome::NothingHeard, None)
        };
        result.reason = match captured.end {
            End::Limit => Some(DictationReason::Limit),
            End::MicrophoneEnded => Some(DictationReason::MicrophoneEnded),
            End::Stopped => None,
        };
        let mut read_failed = failed;
        // The rest since the last piece, read now; then the pieces read while recording, in
        // order, and the rest after them.
        let Captured { rest, pieces, .. } = captured;
        let tail = match self.host.recognizer() {
            Some(model) => {
                let read = tokio::task::spawn_blocking(move || {
                    let out = if !rest.is_empty() {
                        let (text, queue, took) = read(&model, &rest);
                        (cleanup::dictated(&text, keep_fillers), queue, took)
                    } else {
                        (
                            Zeroizing::new(String::new()),
                            Duration::ZERO,
                            Duration::ZERO,
                        )
                    };
                    drop(rest); // wiped here, off the runtime
                    out
                })
                .await;
                match read {
                    Ok((text, queue, took)) => {
                        result.queue_ms = Some(queue.as_millis() as u64);
                        result.read_ms = Some(took.as_millis() as u64);
                        text
                    }
                    Err(_) => {
                        read_failed = true;
                        Zeroizing::new(String::new())
                    }
                }
            }
            None => Zeroizing::new(String::new()),
        };
        let mut parts: Vec<Zeroizing<String>> = Vec::with_capacity(pieces.len() + 1);
        if !rec.first.is_empty() {
            parts.push(rec.first);
        }
        let mut piece_reads = Vec::with_capacity(pieces.len());
        for p in pieces {
            match p.await {
                Ok(Some((t, took))) => {
                    piece_reads.push(took);
                    if !t.is_empty() {
                        parts.push(t);
                    }
                }
                Ok(None) => {}
                Err(_) => read_failed = true,
            }
        }
        // "Ghost, cancel dictation" as the last thing said drops it all, as Escape does.
        if origin == Origin::Voice && note_cancel(&tail) {
            drop(parts);
            settle.disarm();
            return self
                .cancel_only(DictationReason::Operator, Some(generation))
                .await;
        }
        if !tail.is_empty() && !(origin == Origin::Voice && note_done(&tail)) {
            parts.push(tail);
        }
        let raw_text = joined(&parts);
        drop(parts);
        if read_failed {
            drop(raw_text);
            settle.disarm();
            self.failed(generation);
            return self.view_with(self.result_of(generation));
        }
        let raw_for_history = raw_text.to_string();
        // The model's tidy, by the operator's switch: still in Reading, so a cancel meanwhile
        // drops it all.
        let (tidied_text, tidy) =
            if matches!(origin, Origin::Key | Origin::Command) && !raw_text.is_empty() {
                let began = Instant::now();
                let (text, how) = self.tidy(raw_text, level, warm).await;
                (text, Some((how, began.elapsed())))
            } else {
                (raw_text, None)
            };
        // Deterministic voice snippets (zero LLM latency; preserves multi-line expansions).
        let (text, snippets_applied) = if tidied_text.is_empty() {
            (tidied_text, Vec::new())
        } else {
            let (expanded, applied) = snippets::apply_snippets(&tidied_text, &self.host.snippets());
            drop(tidied_text);
            (Zeroizing::new(expanded), applied)
        };
        // The commit: only while this dictation is still the one being read. `ops` is not
        // held while the text is typed or the draft handed over; the stage says Writing
        // meanwhile.
        {
            let _op = self.ops.lock().await;
            let mut inner = lock(&self.inner);
            if !matches!(inner.phase, Stage::Reading { generation: g } if g == generation) {
                drop(inner);
                drop(text); // wiped; a cancelled read does nothing
                if let Some(sb) = rec.shell_begin.take() {
                    let s = self.parts.shell.clone();
                    tokio::spawn(async move { s.cancel(sb.generation).await });
                }
                settle.disarm();
                return self.view_with(self.result_of(generation));
            }
            inner.phase = Stage::Writing { generation };
        }
        // Too late to drop it now: Escape is the app's again while the text is typed.
        self.parts.escape.disarm(generation);
        let mut deliver = None;
        let mut draft = None;
        let mut say = None;
        let mut copy_to_clipboard = false;
        if !text.is_empty() {
            result.chars = text.chars().count();
            let began = Instant::now();
            let field = Typing {
                target: rec.target.take(),
                shell_begin: rec.shell_begin.take(),
                app_id: rec.app_id.clone(),
                sensitive: rec.sensitive,
                intended_cursor: rec.intended_cursor,
                kept: match captured.end {
                    End::Limit => Some(Kept::Limit),
                    End::MicrophoneEnded => Some(Kept::MicrophoneEnded),
                    End::Stopped => rec.kept,
                },
            };
            let delivered = self.deliver(origin, text.clone(), field).await;
            draft = delivered.draft;
            say = delivered.say;
            copy_to_clipboard = delivered.copy_to_clipboard;
            let delivered_via = delivered.via;
            deliver = Some(began.elapsed());
            result.outcome = delivered.outcome;
            result.clipboard = copy_to_clipboard;
            if delivered.reason.is_some() {
                result.reason = delivered.reason;
            }
            // Record non-sensitive, non-refused dictations into text-only History.
            if let Some(via) = delivered_via
                && !rec.sensitive
                && delivered.outcome != DictationOutcome::Refused
            {
                let tidy_source = if level == 0 || tidy.is_none() {
                    TidySource::Off
                } else {
                    self.host.tidy_source()
                };
                self.parts.history.record(history::NewEntry {
                    app_id: rec.app_id.clone(),
                    style_bucket: rec.style_bucket,
                    raw_text: raw_for_history,
                    text: text.to_string(),
                    tidy_level: level,
                    tidy_source,
                    snippets_applied,
                    delivered_via: via,
                });
            }
            // A draft is ready to edit or copy.
            if delivered.outcome == DictationOutcome::Draft
                && let Some(chime) = self.host.done_chime()
            {
                self.parts.muter.chime(chime);
            }
        }
        drop(text);
        info!(
            "dictation: {:?}{}; {:.1} s recorded, the rest read in {} ms after {} ms in the \
             queue, {} characters{}{}",
            result.outcome,
            result
                .reason
                .map(|r| format!(" ({r:?})"))
                .unwrap_or_default(),
            result.seconds,
            result.read_ms.unwrap_or(0),
            result.queue_ms.unwrap_or(0),
            result.chars,
            tidy.map(|(how, took)| format!(
                ", the tidy {how} in {} ms at level {level}",
                took.as_millis()
            ))
            .unwrap_or_default(),
            deliver
                .map(|d| format!(", delivered in {} ms", d.as_millis()))
                .unwrap_or_default(),
        );
        let _op = self.ops.lock().await;
        {
            let mut inner = lock(&self.inner);
            if matches!(inner.phase, Stage::Writing { generation: g } if g == generation) {
                inner.phase = Stage::Idle;
            }
        }
        settle.disarm();
        self.complete(generation, result, draft, say, copy_to_clipboard);
        drop(_op);
        let ms = |d: Duration| d.as_millis() as u64;
        self.host.timing(serde_json::json!({
            "kind": "dictation",
            "origin": match origin {
                Origin::Key => "key",
                Origin::Voice => "voice",
                Origin::Command => "command",
            },
            "outcome": result.outcome,
            "reason": result.reason,
            "first_frame_ms": result.first_frame_ms,
            "mic_ms": ms(rec.mic),
            "open_ms": ms(rec.open),
            "recorded_secs": (result.seconds * 100.0).round() / 100.0,
            "pieces": piece_reads.len(),
            "pieces_read_ms": ms(piece_reads.iter().sum::<Duration>()),
            "piece_read_max_ms": piece_reads.iter().max().map(|d| ms(*d)),
            "last_read_ms": result.read_ms,
            "last_queue_ms": result.queue_ms,
            "tidy": tidy.map(|(k, _)| k),
            "tidy_ms": tidy.map(|(_, d)| ms(d)),
            "deliver_ms": deliver.map(ms),
            "wait_ms": ms(stopping.elapsed()),
            "chars": result.chars,
        }));
        self.view_with(Some(result))
    }

    /// The model's tidy at the operator's level, within [`review::wait`] for its length,
    /// taken only when [`review::accept`] says so, and how it went by kind (#197). The model
    /// started with the recording is used when it started; its own start counts against the
    /// same limit.
    async fn tidy(
        &self,
        text: Zeroizing<String>,
        level: u8,
        warm: Option<Warming>,
    ) -> (Zeroizing<String>, &'static str) {
        if review::system(level).is_none() {
            return (text, "none");
        }
        // Too long to come back whole within the tidy's limits: typed as read, and the model
        // started for it is ended unasked.
        if !review::fits(text.chars().count()) {
            info!("dictation: too long to tidy; typing what was read");
            return (text, "too_long");
        }
        let reviewer = self.parts.reviewer.clone();
        let asked = tokio::time::timeout(review::wait(text.chars().count()), async {
            let warm = match warm {
                Some(w) => w.take().await,
                None => None,
            };
            reviewer.review(&text, level, warm).await
        })
        .await;
        match asked {
            Ok(Some(tidied)) if review::accept(&text, &tidied, level) => {
                info!("dictation: tidied by the model");
                (cleanup::sanitize(&tidied), "taken")
            }
            Ok(Some(_)) => {
                info!("dictation: the model changed too much; typing what was read");
                (text, "changed_too_much")
            }
            Ok(None) => (text, "none"),
            Err(_) => {
                info!("dictation: the model took too long; typing what was read");
                (text, "timed_out")
            }
        }
    }

    /// Deliver finished text according to priority:
    /// 0. Protected/password/PIN guard (AT-SPI password role OR GNOME Shell sensitive flag):
    ///    strictly refuse insertion, never copy to clipboard, never record in history.
    /// 1. Primary (when `into == Cursor`): Native GNOME Shell UTF-8 `CommitText`.
    /// 2. Secondary (when `into == Cursor`): `RemoteDesktop` portal typing (works even when
    ///    AT-SPI returned `None`, e.g. Electron/terminals, as long as focused app didn't change).
    /// 3. Fallback (or `into == Ghost`): desktop draft + clipboard according to `clipboard_mode`.
    async fn deliver(&self, _origin: Origin, text: Zeroizing<String>, field: Typing) -> Delivered {
        let clipboard_mode = self.host.clipboard_mode();

        // Always re-verify protected/password/PIN state before any delivery or clipboard copy.
        let shell_sensitive = if field.shell_begin.is_some() {
            self.parts
                .shell
                .current_app()
                .await
                .is_some_and(|w| w.is_sensitive())
        } else {
            false
        };
        if field.sensitive || shell_sensitive {
            if let Some(sb) = &field.shell_begin {
                self.parts.shell.cancel(sb.generation).await;
            }
            info!("dictation: protected password/PIN field focused; refusing delivery");
            return Delivered {
                outcome: DictationOutcome::Refused,
                reason: Some(DictationReason::ProtectedField),
                draft: None,
                say: None,
                copy_to_clipboard: false,
                via: None,
            };
        }

        let mut why = None;
        let mut say = None;
        let cursor_mode = field.intended_cursor && lock(&self.inner).into == DictationInto::Cursor;
        if cursor_mode {
            match self.type_field(&text, &field).await {
                Ok(via) => {
                    let copy = clipboard_mode == ClipboardMode::Always;
                    return Delivered {
                        outcome: DictationOutcome::Typed,
                        reason: None,
                        draft: copy.then(|| text.to_string()),
                        say: None,
                        copy_to_clipboard: copy,
                        via: Some(via),
                    };
                }
                Err(TypeError::Protected) => {
                    info!("dictation: field became protected before typing; refusing delivery");
                    return Delivered {
                        outcome: DictationOutcome::Refused,
                        reason: Some(DictationReason::ProtectedField),
                        draft: None,
                        say: None,
                        copy_to_clipboard: false,
                        via: None,
                    };
                }
                Err(TypeError::Fallback(k)) => {
                    info!("dictation: field dictation keeps a draft ({k:?})");
                    why = Some(k.reason());
                    say = k.sentence();
                    lock(&self.inner).into = DictationInto::Ghost;
                }
            }
        } else if let Some(k) = field.kept.filter(|_| field.intended_cursor) {
            // Kept as a draft from the start: the same reason and sentence at the end.
            if matches!(k, Kept::NotReady | Kept::Limit | Kept::MicrophoneEnded) {
                why = Some(k.reason());
                say = k.sentence();
            }
        }

        if !self.parts.live.available() {
            return Delivered {
                outcome: DictationOutcome::Refused,
                reason: Some(DictationReason::NoDesktop),
                draft: None,
                say: None,
                copy_to_clipboard: false,
                via: None,
            };
        }

        let copy = match clipboard_mode {
            ClipboardMode::Always => true,
            ClipboardMode::OnFallback => field.intended_cursor,
            ClipboardMode::Never => false,
        };
        let via = if copy {
            DeliveryKind::Clipboard
        } else {
            DeliveryKind::Draft
        };
        Delivered {
            outcome: DictationOutcome::Draft,
            reason: why,
            draft: Some(text.to_string()),
            say,
            copy_to_clipboard: copy,
            via: Some(via),
        }
    }

    /// Try Primary (Native GNOME Shell UTF-8 `CommitText`), then Secondary (`RemoteDesktop`
    /// portal typing). Never sends twice; respects protected-field and focus-movement guards.
    async fn type_field(&self, text: &str, field: &Typing) -> Result<DeliveryKind, TypeError> {
        if let Some(k) = field.kept {
            return Err(TypeError::Fallback(k));
        }

        // 1. Primary: Native GNOME Shell UTF-8 commit (no ASCII stripping, no clipboard clobber).
        if let Some(sb) = &field.shell_begin
            && sb.has_text_input
            && !sb.sensitive
        {
            if self.parts.focus.probe().await == focus::FocusKind::Protected {
                self.parts.shell.cancel(sb.generation).await;
                return Err(TypeError::Protected);
            }
            if self.parts.shell.commit(sb.generation, text).await {
                return Ok(DeliveryKind::InputMethod);
            }
            // Commit returned false: check whether focus moved to a sensitive field or another app.
            if let Some(now) = self.parts.shell.current_app().await {
                if now.is_sensitive() {
                    return Err(TypeError::Protected);
                }
                if sb.effective_app().is_some() && now.effective_app() != sb.effective_app() {
                    return Err(TypeError::Fallback(Kept::Moved));
                }
            }
        }

        // 2. Secondary: RemoteDesktop portal typing.
        if !self.parts.typer.ready() {
            return Err(TypeError::Fallback(Kept::NotReady));
        }
        let typing::Plan::Type(keys) = typing::plan(text) else {
            return Err(TypeError::Fallback(Kept::NoKeys));
        };

        let protected_seen = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let still_there = {
            let focus = self.parts.focus.clone();
            let shell = self.parts.shell.clone();
            let target = field.target.clone();
            let start_app = field.app_id.clone();
            let protected_seen = protected_seen.clone();
            move || {
                let focus = focus.clone();
                let shell = shell.clone();
                let target = target.clone();
                let start_app = start_app.clone();
                let protected_seen = protected_seen.clone();
                Box::pin(async move {
                    match focus.probe().await {
                        focus::FocusKind::Protected => {
                            protected_seen.store(true, std::sync::atomic::Ordering::SeqCst);
                            return false;
                        }
                        focus::FocusKind::Editable(now) => {
                            if let Some(expected) = &target {
                                return &now == expected;
                            }
                        }
                        focus::FocusKind::None => {
                            // If we had an AT-SPI target at start and it disappeared, focus moved.
                            if target.is_some() {
                                return false;
                            }
                        }
                    }
                    // No AT-SPI target was exposed at start (e.g. Electron, terminal): verify
                    // Shell sensitivity and focused app_id didn't change when Shell is available.
                    if let Some(now) = shell.current_app().await {
                        if now.is_sensitive() {
                            protected_seen.store(true, std::sync::atomic::Ordering::SeqCst);
                            return false;
                        }
                        if let Some(expected) = &start_app
                            && now.effective_app().as_deref() != Some(expected.as_str())
                        {
                            return false;
                        }
                    }
                    true
                }) as futures::future::BoxFuture<'static, bool>
            }
        };

        match self.parts.typer.type_once(&keys, &still_there).await {
            TypeOnce::Typed => {}
            TypeOnce::Moved => {
                if protected_seen.load(std::sync::atomic::Ordering::SeqCst) {
                    return Err(TypeError::Protected);
                }
                return Err(TypeError::Fallback(Kept::Moved));
            }
            TypeOnce::Failed { partial: true } => {
                return Err(TypeError::Fallback(Kept::Partial));
            }
            TypeOnce::Failed { partial: false } => {
                return Err(TypeError::Fallback(Kept::Failed));
            }
        }
        // Somewhere else now: some keys may have gone there.
        if !still_there().await {
            return Err(TypeError::Fallback(Kept::Partial));
        }
        Ok(DeliveryKind::Typed)
    }

    /// Drop the dictation, starting, recording or being read: nothing is kept. Returns at
    /// once: what it had open closes on its own, and the passive loop waits for that through
    /// the live-capture registry. A dictation already being delivered (typed, or handed to
    /// the desktop) is too late to stop: the cancel waits for it (bounded) and says how it
    /// ended.
    pub async fn cancel(&self, why: DictationReason) -> DictationView {
        self.cancel_only(why, None).await
    }

    /// Escape, pressed while `generation` could still be dropped (`Escape::arm`): it is
    /// cancelled and nothing is kept, as `ghostd dictate cancel` does. A press that comes
    /// once that dictation is being written down, or is over, changes nothing.
    pub async fn escape(&self, generation: u64) -> DictationView {
        self.cancel_only(DictationReason::Operator, Some(generation))
            .await
    }

    async fn cancel_only(&self, why: DictationReason, only: Option<u64>) -> DictationView {
        let mut done = self.done.subscribe();
        let writing = {
            let _op = self.ops.lock().await;
            let mut inner = lock(&self.inner);
            let other = |stage: &Stage| {
                only.is_some_and(|g| {
                    stage.generation() != Some(g) || matches!(stage, Stage::Writing { .. })
                })
            };
            if other(&inner.phase) {
                drop(inner);
                return self.view();
            }
            match std::mem::replace(&mut inner.phase, Stage::Idle) {
                Stage::Idle => {
                    drop(inner);
                    return self.view_with(Some(DictationResult::refused(
                        DictationReason::NotDictating,
                    )));
                }
                Stage::Writing { generation } => {
                    inner.phase = Stage::Writing { generation };
                    Some(generation)
                }
                stage => {
                    let generation = stage.generation().unwrap_or(0);
                    let shell_gen = match stage {
                        Stage::Starting(s) => {
                            s.cancel.cancel();
                            None
                        }
                        Stage::Recording(r) => {
                            r.stop.cancel(); // its samples are dropped unread
                            r.shell_begin.map(|sb| sb.generation)
                        }
                        _ => None,
                    };
                    drop(inner);
                    if let Some(g) = shell_gen {
                        let s = self.parts.shell.clone();
                        tokio::spawn(async move { s.cancel(g).await });
                    }
                    let r = DictationResult::cancelled(why);
                    info!("dictation: cancelled ({why:?})");
                    self.decide(generation, r);
                    None
                }
            }
        };
        match writing {
            Some(generation) => {
                let r = tokio::time::timeout(
                    WRITING_WAIT,
                    done.wait_for(|d| d.is_some_and(|(g, _)| g >= generation)),
                )
                .await
                .ok()
                .and_then(|d| d.ok().and_then(|d| *d))
                .map(|(_, r)| r);
                self.view_with(r)
            }
            None => {
                let last = lock(&self.inner).last;
                self.view_with(last)
            }
        }
    }

    /// Cancel if anything is going on, a start included; nothing to say otherwise.
    pub async fn end(&self, why: DictationReason) {
        if self.state() != DictationState::Idle {
            self.cancel(why).await;
        }
    }
}

/// What a dictation into a focused field takes to its typing.
struct Typing {
    target: Option<focus::Target>,
    shell_begin: Option<shell::ShellBegin>,
    app_id: Option<String>,
    sensitive: bool,
    intended_cursor: bool,
    kept: Option<Kept>,
}

enum TypeError {
    Protected,
    Fallback(Kept),
}

struct Delivered {
    outcome: DictationOutcome,
    reason: Option<DictationReason>,
    draft: Option<String>,
    say: Option<&'static str>,
    copy_to_clipboard: bool,
    via: Option<DeliveryKind>,
}

/// What a recording runs with.
struct Recorder {
    first: Zeroizing<String>,
    stop: CancellationToken,
    limit: Duration,
    me: Weak<Dictation>,
    generation: u64,
    origin: Origin,
    pauses: Option<Box<dyn Pauses>>,
    model: Option<SharedRecognizer>,
    /// The cleanup keeps the fillers (a tidy level of 0, pure dictation).
    keep_fillers: bool,
}

/// The words read so far, a slot per piece in order, for the live view. Wiped when dropped.
#[derive(Default)]
struct Heard {
    first: Zeroizing<String>,
    slots: Vec<Option<Zeroizing<String>>>,
}

/// The open piece's words so far (`ghost_voice::partial`), cleaned as a piece is, for the
/// live view only; cleared when the piece is cut and read. Wiped when replaced or dropped.
type Tail = Arc<Mutex<Option<Zeroizing<String>>>>;

/// The words read so far and the open piece's partial words after them.
fn shown(heard: &Mutex<Heard>, tail: &Mutex<Option<Zeroizing<String>>>) -> Option<String> {
    let read = lock(heard).text();
    let tail = lock(tail);
    match (read, tail.as_deref().filter(|t| !t.is_empty())) {
        (Some(r), Some(t)) => Some(format!("{r} {t}")),
        (r, t) => r.or_else(|| t.map(|t| t.to_string())),
    }
}

/// Partial words in a dictation: the open piece's first snapshot after this much of it
/// (a piece has no pre-roll), then on the stage's cadence (docs/benchmarks/2026-12-15-partial-words.md).
const DICTATION_PARTIALS: PartialConfig = PartialConfig {
    every_secs: 0.4,
    first_secs: 0.8,
    trim_after_secs: 3.0,
    lead_secs: 0.5,
};

impl Heard {
    fn text(&self) -> Option<String> {
        let parts: Vec<&str> = std::iter::once(&self.first)
            .chain(self.slots.iter().flatten())
            .map(|t| t.as_str())
            .filter(|t| !t.is_empty())
            .collect();
        (!parts.is_empty()).then(|| parts.join(" "))
    }
}

/// Puts the output's sound back when the recording ends, however it ends.
struct Unmute(Weak<Dictation>);

impl Drop for Unmute {
    fn drop(&mut self) {
        if let Some(d) = self.0.upgrade() {
            d.parts.muter.restore();
        }
    }
}

/// The pieces' texts joined, sanitized; wiped when dropped.
fn joined(parts: &[Zeroizing<String>]) -> Zeroizing<String> {
    let len = parts.iter().map(|p| p.len() + 1).sum();
    let mut all = Zeroizing::new(String::with_capacity(len));
    for p in parts {
        if !all.is_empty() {
            all.push(' ');
        }
        all.push_str(p);
    }
    cleanup::sanitize(&all)
}

/// A frame's level, 0.0 to 1.0: its RMS in dBFS from -50 (0.0) to 0 (1.0).
fn level_of(frame: &[i16]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    let sum: f64 = frame.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    let rms = (sum / frame.len() as f64).sqrt() / 32768.0;
    if rms <= 0.0 {
        return 0.0;
    }
    ((20.0 * rms.log10() + 50.0) / 50.0).clamp(0.0, 1.0) as f32
}

impl Dictation {
    /// Whether `generation` is the one recording now.
    fn recording(&self, generation: u64) -> bool {
        matches!(&lock(&self.inner).phase, Stage::Recording(r) if r.generation == generation)
    }
}

/// Read one piece on the shared Parakeet while the recording goes on; its cleaned text goes
/// into its slot and the live view.
#[allow(clippy::too_many_arguments)]
fn read_piece(
    model: SharedRecognizer,
    piece: Zeroizing<Vec<i16>>,
    index: usize,
    heard: Arc<Mutex<Heard>>,
    me: Weak<Dictation>,
    generation: u64,
    origin: Origin,
    since: Instant,
    keep_fillers: bool,
) -> tokio::task::JoinHandle<Option<PieceRead>> {
    tokio::spawn(async move {
        let (text, took) = tokio::task::spawn_blocking(move || {
            let (text, _, took) = read(&model, &piece);
            drop(piece); // wiped here, off the runtime
            (cleanup::dictated(&text, keep_fillers), took)
        })
        .await
        .ok()?;
        // Only a separate utterance ends a voice note. Never interpret a
        // command in ordinary F9 text. The finish task joins this read.
        if origin == Origin::Voice && note_done(&text) {
            if let Some(d) = me.upgrade()
                && d.recording(generation)
            {
                tokio::spawn(d.finish(Some(generation)));
            }
            return Some((Zeroizing::new(String::new()), took));
        }
        // "Ghost, cancel dictation" on its own drops the whole preview, as Escape does.
        if origin == Origin::Voice && note_cancel(&text) {
            if let Some(d) = me.upgrade() {
                tokio::spawn(async move { d.escape(generation).await });
            }
            return Some((Zeroizing::new(String::new()), took));
        }
        let now = {
            let mut h = lock(&heard);
            if h.slots.len() <= index {
                h.slots.resize_with(index + 1, || None);
            }
            h.slots[index] = Some(text.clone());
            h.text()
        };
        if let Some(d) = me.upgrade()
            && let Ok(_op) = d.ops.try_lock()
            && d.recording(generation)
        {
            d.live(
                origin,
                DictationScene::Listening,
                None,
                now,
                since.elapsed().as_secs_f64(),
            );
        }
        Some((text, took))
    })
}

/// Record until stopped, the limit (in samples, or in time for a capture that stalls), or
/// the microphone going away; cut a piece at each pause after speech, or at the quietest
/// moment of one that runs to [`PIECE_MOST`], and read it while recording goes on; send the
/// level to the live view; send what was recorded, then close the capture and give the
/// microphone back, and if it ended by itself, finish the dictation. Only the audio since the
/// last piece is held: each piece goes to its read and is wiped there, so what a dictation
/// holds stays the same however long it runs. A panic here settles the stage (`Settle`), and
/// unwinding drops the capture before the lease; the output's sound is put back either way.
async fn record(mut opened: Opened, r: Recorder, captured: oneshot::Sender<Captured>) {
    let Recorder {
        first,
        stop,
        limit,
        me,
        generation,
        origin,
        mut pauses,
        model,
        keep_fillers,
    } = r;
    let mut settle = Settle::new(&me, generation);
    let _unmute = Unmute(me.clone());
    let max = (limit.as_secs_f64() * f64::from(RATE)) as usize;
    let piece_min = samples_in(PIECE_MIN);
    let piece_most = samples_in(PIECE_MOST);
    let deadline = tokio::time::Instant::now() + limit;
    let since = Instant::now();
    let fresh = || Zeroizing::new(Vec::with_capacity(piece_most.min(max) + RATE as usize));
    // What was recorded since the last piece, and how much in all.
    let mut rest: Zeroizing<Vec<i16>> = fresh();
    let mut total = 0usize;
    let take = |frame: &[i16], rest: &mut Vec<i16>, total: &mut usize| {
        let n = frame.len().min(max - *total);
        rest.extend_from_slice(&frame[..n]);
        *total += n;
    };
    take(&opened.first, &mut rest, &mut total);
    opened.first = Zeroizing::new(Vec::new()); // the old one is wiped as it drops
    let heard = Arc::new(Mutex::new(Heard {
        first,
        ..Heard::default()
    }));
    let mut pieces = Vec::new();
    let mut speech = false;
    let mut shown_at = Instant::now();
    let mut end = End::Stopped;
    // The open piece's words while the person talks, in the live view only.
    let tail: Tail = Arc::new(Mutex::new(None));
    let level = Arc::new(Mutex::new(None::<f32>));
    let mut partials = model.as_ref().map(|m| {
        let (tail, heard, me, level) = (tail.clone(), heard.clone(), me.clone(), level.clone());
        let sink: PartialSink = Arc::new(move |p: PartialWords| {
            *lock(&tail) = Some(cleanup::dictated(&p.text(), keep_fillers));
            if let Some(d) = me.upgrade()
                && let Ok(_op) = d.ops.try_lock()
                && d.recording(generation)
            {
                d.live(
                    origin,
                    DictationScene::Listening,
                    *lock(&level),
                    shown(&heard, &tail),
                    since.elapsed().as_secs_f64(),
                );
            }
            Box::pin(async {})
        });
        Snapshots::new(m.clone(), DICTATION_PARTIALS, sink)
    });
    if let Some(p) = partials.as_mut() {
        p.begin().await;
    }
    loop {
        if total >= max {
            end = End::Limit;
            break;
        }
        tokio::select! {
            biased;
            _ = stop.cancelled() => break,
            _ = tokio::time::sleep_until(deadline) => {
                end = End::Limit;
                break;
            }
            f = opened.media.next_frame() => match f {
                Some(f) => {
                    let f = Zeroizing::new(f.samples);
                    take(&f, &mut rest, &mut total);
                    // A pause after speech ends a piece; speech with no pause is cut at its
                    // quietest moment once it is as long as a piece may be.
                    let paused = match pauses.as_mut().map(|p| p.speaking(&f)) {
                        Some(true) => {
                            speech = true;
                            false
                        }
                        Some(false) if speech && rest.len() >= piece_min => {
                            speech = false;
                            true
                        }
                        _ => false,
                    };
                    let at = if paused {
                        Some(rest.len())
                    } else if rest.len() >= piece_most {
                        Some(quietest_cut(&rest, samples_in(CUT_WINDOW)))
                    } else {
                        None
                    };
                    if let (Some(at), Some(m)) = (at, &model) {
                        // The piece's own read replaces its partial words.
                        if let Some(p) = partials.as_mut() {
                            p.end().await;
                            *lock(&tail) = None;
                        }
                        let piece = split_piece(&mut rest, at, fresh());
                        pieces.push(read_piece(
                            m.clone(),
                            piece,
                            pieces.len(),
                            heard.clone(),
                            me.clone(),
                            generation,
                            origin,
                            since,
                            keep_fillers,
                        ));
                        if let Some(p) = partials.as_mut() {
                            p.begin().await;
                        }
                    } else if let Some(p) = partials.as_mut() {
                        p.tick(&rest);
                    }
                    if shown_at.elapsed() >= LEVEL_EVERY {
                        shown_at = Instant::now();
                        *lock(&level) = Some(level_of(&f));
                        if let Some(d) = me.upgrade()
                            && let Ok(_op) = d.ops.try_lock()
                            && d.recording(generation) {
                            let text = shown(&heard, &tail);
                            d.live(
                                origin,
                                DictationScene::Listening,
                                Some(level_of(&f)),
                                text,
                                since.elapsed().as_secs_f64(),
                            );
                        }
                    }
                }
                None => {
                    end = End::MicrophoneEnded;
                    break;
                }
            },
        }
    }
    // Nothing more of the open piece is shown: its read (or the end's) takes over.
    if let Some(mut p) = partials.take() {
        p.cancel();
    }
    *lock(&tail) = None;
    // A cancelled dictation dropped the receiver: the audio goes, wiped, and the pieces
    // still being read are dropped unread.
    let _ = captured.send(Captured {
        rest,
        seconds: total as f64 / f64::from(RATE),
        end,
        pieces,
    });
    close_off(opened);
    settle.disarm();
    if end != End::Stopped {
        if end == End::MicrophoneEnded {
            warn!("dictation: the microphone went away; reading what was said");
        }
        if let Some(d) = me.upgrade() {
            tokio::spawn(d.finish(Some(generation)));
        }
    }
}

/// How many samples `d` is at [`RATE`].
fn samples_in(d: Duration) -> usize {
    (d.as_secs_f64() * f64::from(RATE)) as usize
}

/// The piece before `at`, taken out of `rest`; what comes after it stays in `rest`, which
/// starts again in `fresh`. The piece is `rest`'s own buffer, so nothing is copied but the
/// few seconds after the cut, and the old buffer is wiped when its read drops it.
fn split_piece(
    rest: &mut Zeroizing<Vec<i16>>,
    at: usize,
    mut fresh: Zeroizing<Vec<i16>>,
) -> Zeroizing<Vec<i16>> {
    let at = at.min(rest.len());
    fresh.extend_from_slice(&rest[at..]);
    let mut piece = std::mem::replace(rest, fresh);
    // Truncating keeps the tail in the buffer's spare room, which `Zeroizing` wipes too.
    piece.truncate(at);
    piece
}

/// Where to cut speech that has gone on with no pause: the start of its quietest tenth of a
/// second (the least energy) in its last `window` samples, or its end when it is too short to
/// choose.
fn quietest_cut(samples: &[i16], window: usize) -> usize {
    const STEP: usize = (RATE / 20) as usize; // 50 ms
    const SPAN: usize = (RATE / 10) as usize; // 100 ms
    let len = samples.len();
    if len < SPAN {
        return len;
    }
    let from = len.saturating_sub(window);
    let mut best = (u64::MAX, len);
    let mut at = from;
    while at + SPAN <= len {
        let energy: u64 = samples[at..at + SPAN]
            .iter()
            .map(|&s| (i64::from(s) * i64::from(s)) as u64)
            .sum();
        if energy < best.0 {
            best = (energy, at);
        }
        at += STEP;
    }
    // Cut in the middle of the quiet, so neither side keeps half a word.
    (best.1 + SPAN / 2).min(len)
}

/// One whole read on the shared Parakeet, as `ghost_voice::stt::recognize` makes it (the
/// trailing silence a segment gets, the dither, the trim), with the wait for the model and
/// the read timed apart. Every buffer here is sized once and wiped when dropped: the f32
/// copy, the dithered copy, and what Parakeet returned. Parakeet's own buffers inside the
/// model are not ours to wipe. Its error is a kind, never words, and is not logged here.
fn read(model: &SharedRecognizer, samples: &[i16]) -> (Zeroizing<String>, Duration, Duration) {
    let trailing = (TRAILING_SECS * f64::from(RATE)) as usize;
    let mut audio: Zeroizing<Vec<f32>> =
        Zeroizing::new(Vec::with_capacity(samples.len() + trailing));
    audio.extend(samples.iter().map(|&s| f32::from(s) / 32768.0));
    audio.extend(std::iter::repeat_n(0.0f32, trailing));
    let asked = Instant::now();
    // A piece's read goes before any snapshot of the open piece (`ghost_voice::partial`).
    let _first = FinalTurn::begin(model);
    let mut guard = model.lock().unwrap_or_else(|e| e.into_inner());
    let queue = asked.elapsed();
    let began = Instant::now();
    let audio = Zeroizing::new(dithered(&audio));
    let text = match guard.transcribe(&audio) {
        Ok(t) => {
            let t = Zeroizing::new(t);
            let trimmed = t.trim();
            let mut out = Zeroizing::new(String::with_capacity(trimmed.len()));
            out.push_str(trimmed);
            out
        }
        Err(_) => {
            warn!("dictation: Parakeet failed to read it");
            Zeroizing::new(String::new())
        }
    };
    (text, queue, began.elapsed())
}

/// The control API's port.
pub struct DictationDesk(pub Arc<Dictation>);

#[async_trait]
impl DictationPort for DictationDesk {
    fn view(&self) -> DictationView {
        self.0.view()
    }
    async fn start(&self) -> DictationView {
        self.0.start().await
    }
    async fn stop(&self) -> DictationView {
        self.0.stop().await
    }
    async fn toggle(&self) -> DictationView {
        self.0.toggle().await
    }
    async fn cancel(&self) -> DictationView {
        self.0.cancel(DictationReason::Operator).await
    }
}

// --- the command line ------------------------------------------------------------------------

/// A length of time as said: "10 minutes", "1 minute", "90 seconds".
pub fn span(secs: f64) -> String {
    let secs = secs.round() as u64;
    match (secs / 60, secs % 60) {
        (1, 0) => "1 minute".into(),
        (m, 0) if m > 0 => format!("{m} minutes"),
        _ => format!("{secs} seconds"),
    }
}

/// What `ghostd dictate` prints for an answer, and its exit code: 0 recording or done, 1 a
/// refusal or nothing written down. Ghost's own sentences and numbers, never words.
pub fn describe(v: &DictationView) -> (String, i32) {
    match (v.state, v.result) {
        (DictationState::Recording, None) => (
            format!(
                "Dictating: speak, then `ghostd dictate stop` (or the shortcut again). Up to {}. \
                 The microphone was ready {} ms after the request.",
                span(v.limit_secs),
                v.first_frame_ms.unwrap_or(0)
            ),
            0,
        ),
        (DictationState::Reading, None) => ("Writing it down…".into(), 0),
        (DictationState::Starting, None) => ("Opening the microphone…".into(), 0),
        (DictationState::Idle, None) => ("Not dictating.".into(), 0),
        (_, Some(r)) => {
            let mut line = r.sentence();
            if r.read_ms.is_some() {
                line.push_str(&format!(
                    " ({:.1} s recorded; read in {} ms after {} ms waiting for the speech model; \
                     the microphone was ready {} ms after the start)",
                    r.seconds,
                    r.read_ms.unwrap_or(0),
                    r.queue_ms.unwrap_or(0),
                    r.first_frame_ms.unwrap_or(0)
                ));
            }
            let ok = matches!(
                r.outcome,
                DictationOutcome::OnClipboard | DictationOutcome::Draft | DictationOutcome::Typed
            ) || (v.state == DictationState::Recording);
            (line, if ok { 0 } else { 1 })
        }
    }
}

/// What `ghostd dictate status` prints: where dictation is now, then, when nothing is going
/// on, how the last one ended. `GET /dictation` carries the last result beside a dictation
/// that is recording or being read; that result is not this one's, so it is left out then
/// (#177). Exit 0 whenever the daemon answered.
pub fn describe_status(v: &DictationView) -> (String, i32) {
    let line = match (v.state, v.result) {
        (DictationState::Idle, Some(r)) => format!("Not dictating. Last time: {}", r.sentence()),
        _ => describe(&DictationView { result: None, ..*v }).0,
    };
    (line, 0)
}

/// `ghostd dictate start|stop|toggle|cancel|status`.
pub async fn cli(
    args: &[String],
    client: &ghost_api::GhostClient,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> i32 {
    let usage = "ghostd dictate start|stop|toggle|cancel|status";
    let status = matches!(args.first().map(String::as_str), None | Some("status"));
    let reply = match args.first().map(String::as_str) {
        None | Some("status") => client.dictation(None).await,
        Some(verb @ ("start" | "stop" | "toggle" | "cancel")) => client.dictation(Some(verb)).await,
        Some(other) => {
            let _ = writeln!(err, "unknown: ghostd dictate {other}; {usage}");
            return 2;
        }
    };
    let view = match reply.map(serde_json::from_value::<DictationView>) {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            let _ = writeln!(err, "ghostd dictate: an answer this build cannot read: {e}");
            return 1;
        }
        Err(e) => {
            let _ = writeln!(err, "ghostd dictate: {e}");
            return 1;
        }
    };
    let (line, code) = if status {
        describe_status(&view)
    } else {
        describe(&view)
    };
    let _ = writeln!(out, "{line}");
    code
}

// --- the daemon's side ----------------------------------------------------------------------

/// What dictation stands on in `ghostd`.
pub struct DaemonHost {
    pub d: Weak<Daemon>,
}

impl DaemonHost {
    /// The wake's own chime, rising or falling, by the same switch (`GHOST_CHIME`), on the
    /// device Ghost speaks through. One that doesn't end within [`CHIME_MOST`] is let go, so
    /// the mute's thread is never held up.
    fn chime(&self, up: bool) -> Option<Chime> {
        let d = self.d.upgrade()?;
        if !d.cfg().chime {
            return None;
        }
        let play = d.ports.play.clone();
        let device = d.cfg().output_device;
        let rt = tokio::runtime::Handle::current();
        Some(Box::new(move || {
            let played = rt.block_on(async {
                tokio::time::timeout(
                    CHIME_MOST,
                    play(ghost_audio::chime(up), ghost_audio::CHIME_RATE, device),
                )
                .await
            });
            match played {
                Ok(Ok(())) => {}
                Ok(Err(e)) => warn!("dictation: a chime failed: {e}"),
                Err(_) => warn!("dictation: a chime took too long"),
            }
        }))
    }
}

#[async_trait]
impl Host for DaemonHost {
    fn refusal(&self, origin: Origin) -> Option<DictationReason> {
        let Some(d) = self.d.upgrade() else {
            return Some(DictationReason::Stopping);
        };
        if d.stop.is_cancelled() {
            return Some(DictationReason::Stopping);
        }
        // ADR 0057 as amended 2026-11-25: only a real key press opens the microphone while
        // not listening, for that dictation; a command is refused.
        if d.mic.is_off() && origin != Origin::Key {
            return Some(DictationReason::NotListening);
        }
        let phase = d.state.phase();
        if phase != Phase::Passive {
            return Some(DictationReason::Busy);
        }
        if d.models().is_none() {
            return Some(DictationReason::NoSpeechModel);
        }
        if (d.ports.sound_facts)().is_some_and(|f| !f.nodes.iter().any(|n| n.is_source())) {
            return Some(DictationReason::NoMicrophone);
        }
        None
    }

    fn still_allowed(&self, origin: Origin) -> Option<DictationReason> {
        let Some(d) = self.d.upgrade() else {
            return Some(DictationReason::Stopping);
        };
        if d.stop.is_cancelled() {
            Some(DictationReason::Stopping)
        } else if d.mic.is_off() && origin != Origin::Key {
            Some(DictationReason::ListeningTurnedOff)
        } else {
            None
        }
    }

    async fn take_mic(&self) -> Result<MicHold, DictationReason> {
        let d = self.d.upgrade().ok_or(DictationReason::Stopping)?;
        if !d.captures.until(LEASE_WAIT, |c| c.total() == 0).await {
            return Err(DictationReason::Busy);
        }
        Ok(MicHold(None))
    }

    async fn open(&self) -> Result<Box<dyn MediaIn>, DictationReason> {
        let d = self.d.upgrade().ok_or(DictationReason::Stopping)?;
        let token = d.captures.take(ghost_audio::live::Holder::Dictation);
        let port = d.ports.dictation_media.clone();
        let spec = d.input_spec();
        let opened = tokio::task::spawn_blocking(move || -> Result<Box<dyn MediaIn>, String> {
            if let Some(f) = port {
                return f();
            }
            ghost_audio::Capture::open(ghost_audio::CaptureConfig {
                name: "ghost-dictation-capture".into(),
                description: "Ghost (dictation)".into(),
                ..ghost_audio::CaptureConfig::for_spec(&spec)
            })
            .map(|c| Box::new(stt::CaptureIn(c)) as Box<dyn MediaIn>)
            .map_err(|e| e.to_string())
        })
        .await;
        match opened {
            Ok(Ok(media)) => Ok(Box::new(stt::CountedIn::new(media, token))),
            Ok(Err(e)) => {
                warn!("dictation: the microphone did not open: {e}");
                Err(DictationReason::MicrophoneFailed)
            }
            Err(_) => Err(DictationReason::MicrophoneFailed),
        }
    }

    fn recognizer(&self) -> Option<SharedRecognizer> {
        self.d.upgrade()?.models().map(|m| m.stt.clone())
    }

    fn timing(&self, _record: serde_json::Value) {}

    /// The rising chime: the mute that follows it silences the device it plays on.
    fn ready_chime(&self) -> Option<Chime> {
        self.chime(true)
    }

    fn done_chime(&self) -> Option<Chime> {
        self.chime(false)
    }

    fn dictate_into(&self) -> DictationInto {
        self.d
            .upgrade()
            .map(|d| d.dictation_key().choice().dictate_into())
            .unwrap_or_default()
    }

    fn clipboard_mode(&self) -> ClipboardMode {
        self.d
            .upgrade()
            .map(|d| d.dictation_key().choice().clipboard_mode)
            .unwrap_or_default()
    }

    fn snippets(&self) -> Vec<DictationSnippet> {
        self.d
            .upgrade()
            .map(|d| d.dictation_key().choice().snippets)
            .unwrap_or_default()
    }

    fn styles(&self) -> PerAppStyles {
        self.d
            .upgrade()
            .map(|d| d.dictation_key().choice().styles)
            .unwrap_or_default()
    }

    fn tidy_source(&self) -> TidySource {
        self.d
            .upgrade()
            .map(|d| d.dictation_key().view().tidy_source)
            .unwrap_or(TidySource::Off)
    }

    fn pauses(&self) -> Option<Box<dyn Pauses>> {
        let d = self.d.upgrade()?;
        let models = d.models()?;
        let silero = ghost_infer::Silero::load(&models.silero).ok()?;
        let params = ghost_infer::VadParams {
            stop_secs: PAUSE.as_secs_f32(),
            ..ghost_infer::VadParams::default()
        };
        Some(Box::new(SileroPauses {
            vad: ghost_infer::VadAnalyzer::new(silero, params),
            now: 0.0,
        }))
    }
}

/// The pause that ends a piece: half a second of quiet after speech.
pub const PAUSE: Duration = Duration::from_millis(500);

/// Silero over dictation's own frames, on the samples' own clock.
struct SileroPauses {
    vad: ghost_infer::VadAnalyzer,
    now: f64,
}

impl Pauses for SileroPauses {
    fn speaking(&mut self, frame: &[i16]) -> bool {
        self.now += frame.len() as f64 / f64::from(RATE);
        match self.vad.analyze(frame, self.now) {
            Ok(state) => state != ghost_infer::VadState::Quiet,
            Err(_) => false,
        }
    }
}

#[cfg(test)]
mod barrier_tests;
#[cfg(test)]
mod key_tests;
#[cfg(test)]
mod phase2_tests;
#[cfg(test)]
mod tests;
