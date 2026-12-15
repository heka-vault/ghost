//! The local voice channel (ADR 0081, decision 3; `docs/design/ghost-voice-refactor.md`, "Voice
//! channel"): how a harness on this computer has Ghost say something or ask the operator a
//! question out loud.
//!
//! Two halves, one private socket between them:
//!
//! - **`ghostd voice serve`** ([`stdio`]) is the stdio server a harness starts. It offers two
//!   tools only, `say` and `ask`, and forwards each call to the running daemon over the
//!   socket ([`client::VoiceLink`]). One process is one channel.
//! - **The daemon's side** ([`socket::VoiceSocket`]) listens on
//!   `$XDG_RUNTIME_DIR/ghost/voice.sock`: the socket 0600 in Ghost's 0700 runtime folder, every
//!   peer's uid checked (`SO_PEERCRED`) against the daemon's own. It shares no route with the
//!   control API. Each accepted connection is a channel with an id the daemon chose, and its
//!   requests are handed to a [`Voice`]: the speech side, injected, so this transport knows
//!   nothing of the pipeline. [`Unwired`] is the honest stand-in until that integration lands
//!   (every call refused as unavailable); [`queue`] hands requests over a bounded channel to
//!   whichever loop owns speech.
//!
//! # Binding
//!
//! A request's outcome is written only to the connection that sent it, under the id it sent:
//! the daemon keeps each connection's requests in that connection's own table, so another
//! channel cannot name them, and an id reused by another channel is another request. Closing
//! the connection (the harness ends `ghostd voice serve`, or it dies) cancels every request it
//! had open, through the [`CancellationToken`] the [`Voice`] was given; so do the harness's own
//! cancel, the daemon stopping, and [`ASK_FOR`] running out.
//!
//! # What is kept out
//!
//! The words of a `say`, a question, its choices and an answer are never logged, never put on
//! argv, never in an error's text and never in a `Debug` print ([`Say`], [`Ask`] and
//! [`AskOutcome`] print lengths only). Lines are bounded ([`LINE_MOST`]) and so is every text
//! ([`SAY_MOST`], [`QUESTION_MOST`], [`CHOICES_MOST`], [`CHOICE_MOST`], [`ANSWER_MOST`]); a
//! connection has at most [`IN_FLIGHT_MOST`] requests open and the daemon at most
//! [`CHANNELS_MOST`] channels. Ghost's side forwards nothing else: no recall, transcripts,
//! settings, passwords, audio or control.
//!
//! # For the integration
//!
//! ```ignore
//! let (voice, mut requests) = voice_channel::queue(16);
//! let socket = VoiceSocket::bind(&voice_channel::socket_path_in(&config::runtime_dir()), Arc::new(voice))?;
//! tokio::spawn(socket.serve(daemon.stop.clone()));
//! while let Some(req) = requests.recv().await {
//!     match req {
//!         VoiceRequest::Say { say, cancel, reply } => { /* speak, or defer behind a dictation */ }
//!         VoiceRequest::Ask { ask, cancel, reply } => { /* `questions` row as harness:<channel>, speak, listen */ }
//!     }
//! }
//! ```

pub mod client;
pub mod socket;
pub mod stdio;
pub mod wire;

#[cfg(test)]
mod tests;

use std::fmt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

pub use client::{LinkError, VoiceLink};
pub use socket::{Limits, VoiceSocket};
pub use wire::{AskReply, Refusal, SayOutcome};

/// The socket's name in Ghost's runtime folder.
pub const SOCKET_NAME: &str = "voice.sock";
/// The version of the lines on the socket. The daemon says it first; a client refuses another.
pub const PROTOCOL: u32 = 1;
/// The longest line either side reads, in bytes. A longer one closes the connection.
pub const LINE_MOST: usize = 16 * 1024;
/// The most characters a `say` may carry.
pub const SAY_MOST: usize = 2_000;
/// The most characters a question may carry.
pub const QUESTION_MOST: usize = 500;
/// The most choices a question may offer.
pub const CHOICES_MOST: usize = 8;
/// The most characters one choice may carry.
pub const CHOICE_MOST: usize = 100;
/// The most characters of an answer handed back; a longer one is cut at a character.
pub const ANSWER_MOST: usize = 2_000;
/// How long a question waits for its answer before it is `timed_out` (the plan's ten minutes).
pub const ASK_FOR: Duration = Duration::from_secs(600);
/// How long a `say` waits for the voice to take it (spoken, deferred or silenced).
pub const SAY_FOR: Duration = Duration::from_secs(120);
/// The most requests one channel may have open at once.
pub const IN_FLIGHT_MOST: usize = 4;
/// The most channels the daemon serves at once.
pub const CHANNELS_MOST: usize = 8;

/// The socket in a runtime folder (`config::runtime_dir()` in the daemon).
pub fn socket_path_in(runtime: &Path) -> PathBuf {
    runtime.join(SOCKET_NAME)
}

/// Where `ghostd voice serve` looks for the daemon: the folder `config::runtime_dir()` names
/// (`$XDG_RUNTIME_DIR/ghost`, `/tmp/ghost` without it), without creating it.
pub fn default_socket_path() -> PathBuf {
    let base =
        std::env::var_os("XDG_RUNTIME_DIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    socket_path_in(&base.join("ghost"))
}

/// The id the daemon gave one connection. A harness question's asker is `harness:<id>`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ChannelId(pub(crate) String);

impl ChannelId {
    pub(crate) fn fresh() -> Self {
        let id = uuid::Uuid::new_v4().simple().to_string();
        Self(id[..12].to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The asker to record a question under (the `questions` table).
    pub fn asker(&self) -> String {
        format!("harness:{}", self.0)
    }
}

impl fmt::Debug for ChannelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ChannelId({})", self.0)
    }
}

impl fmt::Display for ChannelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Something to say, from one request of one channel. Checked against the bounds already.
pub struct Say {
    pub channel: ChannelId,
    pub request: u64,
    pub text: Zeroizing<String>,
}

impl fmt::Debug for Say {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Say")
            .field("channel", &self.channel)
            .field("request", &self.request)
            .field("chars", &self.text.chars().count())
            .finish()
    }
}

/// A question, from one request of one channel. Checked against the bounds already.
pub struct Ask {
    pub channel: ChannelId,
    pub request: u64,
    pub question: Zeroizing<String>,
    pub choices: Vec<Zeroizing<String>>,
}

impl fmt::Debug for Ask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ask")
            .field("channel", &self.channel)
            .field("request", &self.request)
            .field("chars", &self.question.chars().count())
            .field("choices", &self.choices.len())
            .finish()
    }
}

/// How a question ended on the voice's side. `Choice` is an index into [`Ask::choices`]; the
/// channel turns it back into the choice's words. A time out is the channel's own.
pub enum AskOutcome {
    /// The operator's words, verbatim (matched against no choice).
    Answer(Zeroizing<String>),
    /// One of the choices, matched by the fixed rules (`questions::match_choice`).
    Choice(usize),
    /// Withdrawn: the voice gave up on it (a cancellation, a local control, dictation began).
    Cancelled,
}

impl fmt::Debug for AskOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Answer(a) => write!(f, "Answer({} chars)", a.chars().count()),
            Self::Choice(i) => write!(f, "Choice({i})"),
            Self::Cancelled => f.write_str("Cancelled"),
        }
    }
}

/// Why the voice took nothing. Said to the harness as a refusal, never as an outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceError {
    /// No speech is attached to the channel (yet), or it went away.
    Unavailable,
    /// The voice has more waiting than it takes.
    Busy,
}

impl From<VoiceError> for Refusal {
    fn from(e: VoiceError) -> Self {
        match e {
            VoiceError::Unavailable => Refusal::Unavailable,
            VoiceError::Busy => Refusal::Busy,
        }
    }
}

/// The speech side of the channel. `cancel` is the request's: cancelled when the harness
/// cancels it, its connection closes, the daemon stops or it runs out of time. A `Voice`
/// that spawns work of its own stops that work on it; the channel drops the future too.
#[async_trait]
pub trait Voice: Send + Sync + 'static {
    async fn say(&self, say: Say, cancel: CancellationToken) -> Result<SayOutcome, VoiceError>;
    async fn ask(&self, ask: Ask, cancel: CancellationToken) -> Result<AskOutcome, VoiceError>;
}

/// The voice before the speech integration exists: everything is unavailable. Nothing is
/// said or heard, and nothing claims it was.
pub struct Unwired;

#[async_trait]
impl Voice for Unwired {
    async fn say(&self, _: Say, _: CancellationToken) -> Result<SayOutcome, VoiceError> {
        Err(VoiceError::Unavailable)
    }
    async fn ask(&self, _: Ask, _: CancellationToken) -> Result<AskOutcome, VoiceError> {
        Err(VoiceError::Unavailable)
    }
}

/// One request handed over by [`queue`]. Answer on `reply`; dropping it unanswered is
/// `Unavailable`. `cancel` is the request's token (see [`Voice`]).
pub enum VoiceRequest {
    Say {
        say: Say,
        cancel: CancellationToken,
        reply: oneshot::Sender<Result<SayOutcome, VoiceError>>,
    },
    Ask {
        ask: Ask,
        cancel: CancellationToken,
        reply: oneshot::Sender<Result<AskOutcome, VoiceError>>,
    },
}

impl fmt::Debug for VoiceRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Say { say, .. } => say.fmt(f),
            Self::Ask { ask, .. } => ask.fmt(f),
        }
    }
}

/// A [`Voice`] that hands every request to a bounded queue, for a loop that owns speech.
#[derive(Clone)]
pub struct Queued {
    tx: mpsc::Sender<VoiceRequest>,
}

/// A [`Queued`] voice and the receiving end, `depth` requests deep. A full queue is `Busy`; a
/// receiver that is gone is `Unavailable`.
pub fn queue(depth: usize) -> (Queued, mpsc::Receiver<VoiceRequest>) {
    let (tx, rx) = mpsc::channel(depth.max(1));
    (Queued { tx }, rx)
}

impl Queued {
    fn hand(&self, req: VoiceRequest) -> Result<(), VoiceError> {
        self.tx.try_send(req).map_err(|e| match e {
            mpsc::error::TrySendError::Full(_) => VoiceError::Busy,
            mpsc::error::TrySendError::Closed(_) => VoiceError::Unavailable,
        })
    }
}

#[async_trait]
impl Voice for Queued {
    async fn say(&self, say: Say, cancel: CancellationToken) -> Result<SayOutcome, VoiceError> {
        let (reply, rx) = oneshot::channel();
        self.hand(VoiceRequest::Say { say, cancel, reply })?;
        rx.await.unwrap_or(Err(VoiceError::Unavailable))
    }

    async fn ask(&self, ask: Ask, cancel: CancellationToken) -> Result<AskOutcome, VoiceError> {
        let (reply, rx) = oneshot::channel();
        self.hand(VoiceRequest::Ask { ask, cancel, reply })?;
        rx.await.unwrap_or(Err(VoiceError::Unavailable))
    }
}

/// Why a path for the socket is not used. Says the path's kind of problem, never contents.
#[derive(Debug, thiserror::Error)]
pub enum PathError {
    #[error("the voice socket's path must be absolute, with no `..`")]
    NotPlain,
    #[error("the voice socket's folder does not exist")]
    NoFolder,
    #[error("the voice socket's folder is a link or not a folder")]
    NotAFolder,
    #[error("the voice socket's folder belongs to another user")]
    FolderNotOwned,
    #[error("the voice socket's folder can be opened by other users (mode {0:o}); it must be 0700")]
    FolderShared(u32),
    #[error("something that is not Ghost's voice socket is at its path")]
    NotASocket,
    #[error("the voice socket belongs to another user")]
    SocketNotOwned,
    #[error("another Ghost is serving the voice socket")]
    InUse,
    #[error("the voice socket: {0}")]
    Io(#[from] std::io::Error),
}

pub(crate) fn own_uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// An absolute path with no `.` or `..`, and its parent.
pub(crate) fn plain(path: &Path) -> Result<&Path, PathError> {
    use std::os::unix::ffi::OsStrExt;
    // By its bytes: `components()` quietly drops a `.` inside a path.
    let dotted = path
        .as_os_str()
        .as_bytes()
        .split(|&b| b == b'/')
        .any(|part| part == b"." || part == b"..");
    if !path.is_absolute() || dotted || path.file_name().is_none() {
        return Err(PathError::NotPlain);
    }
    path.parent().ok_or(PathError::NotPlain)
}

/// The folder is a real folder (not a link), this user's, and closed to everyone else.
pub(crate) fn check_private_folder(dir: &Path, uid: u32) -> Result<(), PathError> {
    let meta = match std::fs::symlink_metadata(dir) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(PathError::NoFolder),
        Err(e) => return Err(e.into()),
    };
    if !meta.file_type().is_dir() {
        return Err(PathError::NotAFolder);
    }
    if meta.uid() != uid {
        return Err(PathError::FolderNotOwned);
    }
    let mode = meta.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(PathError::FolderShared(mode));
    }
    Ok(())
}

/// What is at the socket's path: nothing, or a socket of this user's (its device and inode).
pub(crate) fn existing_socket(path: &Path, uid: u32) -> Result<Option<(u64, u64)>, PathError> {
    use std::os::unix::fs::FileTypeExt;
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if !meta.file_type().is_socket() {
        return Err(PathError::NotASocket);
    }
    if meta.uid() != uid {
        return Err(PathError::SocketNotOwned);
    }
    Ok(Some((meta.dev(), meta.ino())))
}

/// Checks a text against its bound: not empty, at most `most` characters, and no control
/// character but a line break or a tab (`line_breaks` false allows neither).
pub(crate) fn check_text(text: &str, most: usize, line_breaks: bool) -> Result<(), Refusal> {
    if text.trim().is_empty() {
        return Err(Refusal::Invalid);
    }
    if text.chars().count() > most {
        return Err(Refusal::TooLong);
    }
    let allowed = |c: char| line_breaks && (c == '\n' || c == '\t');
    if text.chars().any(|c| c.is_control() && !allowed(c)) {
        return Err(Refusal::Invalid);
    }
    Ok(())
}

/// Checks a question and its choices: bounded, and no two choices the same.
pub(crate) fn check_question(question: &str, choices: &[impl AsRef<str>]) -> Result<(), Refusal> {
    check_text(question, QUESTION_MOST, true)?;
    if choices.len() > CHOICES_MOST {
        return Err(Refusal::TooLong);
    }
    let mut seen = std::collections::HashSet::new();
    for c in choices {
        let c = c.as_ref();
        check_text(c, CHOICE_MOST, false)?;
        if !seen.insert(c.trim().to_lowercase()) {
            return Err(Refusal::Invalid);
        }
    }
    Ok(())
}

/// At most `most` characters of `text`, cut at a character.
pub(crate) fn bounded(text: &str, most: usize) -> Zeroizing<String> {
    match text.char_indices().nth(most) {
        Some((at, _)) => Zeroizing::new(text[..at].to_string()),
        None => Zeroizing::new(text.to_string()),
    }
}
