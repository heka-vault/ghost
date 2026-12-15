//! The stdio process's side of the socket: one connection, one channel, each request waiting
//! for the line that answers its own id.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::OwnedWriteHalf;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::wire::{AskReply, Down, Refusal, SayOutcome, UpRef, line_of, read_line};
use super::{
    LINE_MOST, PROTOCOL, PathError, check_private_folder, existing_socket, own_uid, plain,
};

/// How long the daemon has to say its welcome.
pub const WELCOME_FOR: Duration = Duration::from_secs(5);

/// Why a request got no outcome. Its text names no words.
#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("Ghost isn't running on this computer")]
    NotRunning,
    #[error("{0}")]
    Unsafe(#[from] PathError),
    #[error("{0}")]
    Refused(Refusal),
    #[error("Ghost stopped before it answered")]
    Disconnected,
    #[error("Ghost answered in a way this version of ghostd does not read")]
    Protocol,
    #[error("the request was cancelled")]
    Cancelled,
}

type Waiting = Arc<Mutex<HashMap<u64, oneshot::Sender<Down>>>>;

/// One open connection to the daemon's voice socket.
pub struct VoiceLink {
    writer: tokio::sync::Mutex<OwnedWriteHalf>,
    waiting: Waiting,
    next: AtomicU64,
    gone: CancellationToken,
    channel: String,
    reader: tokio::task::JoinHandle<()>,
}

impl Drop for VoiceLink {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl VoiceLink {
    /// Connect to the socket at `path`: its folder must be this user's and closed to everyone
    /// else, the socket this user's, and the process serving it this user's too.
    pub async fn connect(path: &Path) -> Result<Self, LinkError> {
        let uid = own_uid();
        let dir = plain(path)?;
        match check_private_folder(dir, uid) {
            Err(PathError::NoFolder) => return Err(LinkError::NotRunning),
            r => r?,
        }
        if existing_socket(path, uid)?.is_none() {
            return Err(LinkError::NotRunning);
        }
        let stream = match UnixStream::connect(path).await {
            Ok(s) => s,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
                ) =>
            {
                return Err(LinkError::NotRunning);
            }
            Err(e) => return Err(LinkError::Unsafe(e.into())),
        };
        match stream.peer_cred() {
            Ok(cred) if cred.uid() == uid => {}
            Ok(_) => return Err(LinkError::Unsafe(PathError::SocketNotOwned)),
            Err(e) => return Err(LinkError::Unsafe(e.into())),
        }
        let (read, writer) = stream.into_split();
        let mut read = BufReader::new(read);
        let welcome = tokio::time::timeout(WELCOME_FOR, read_line(&mut read, LINE_MOST))
            .await
            .map_err(|_| LinkError::Protocol)?;
        let channel = match welcome {
            Ok(Some(line)) => match serde_json::from_slice::<Down>(&line) {
                Ok(Down::Welcome { protocol, channel }) if protocol == PROTOCOL => channel,
                Ok(Down::Refused { reason, .. }) => return Err(LinkError::Refused(reason)),
                _ => return Err(LinkError::Protocol),
            },
            // Closed without a word: the daemon refused this peer.
            Ok(None) | Err(_) => return Err(LinkError::Disconnected),
        };
        let waiting: Waiting = Arc::default();
        let gone = CancellationToken::new();
        let reader = tokio::spawn({
            let waiting = Arc::clone(&waiting);
            let gone = gone.clone();
            async move {
                while let Ok(Some(line)) = read_line(&mut read, LINE_MOST).await {
                    let Ok(down) = serde_json::from_slice::<Down>(&line) else {
                        continue;
                    };
                    let Some(id) = down.id() else { continue };
                    let to = waiting
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&id);
                    if let Some(to) = to {
                        let _ = to.send(down);
                    }
                }
                gone.cancel();
                // Every request still waiting hears that the connection is gone.
                waiting.lock().unwrap_or_else(|e| e.into_inner()).clear();
            }
        });
        Ok(Self {
            writer: tokio::sync::Mutex::new(writer),
            waiting,
            next: AtomicU64::new(1),
            gone,
            channel,
            reader,
        })
    }

    /// The channel the daemon gave this connection.
    pub fn channel(&self) -> &str {
        &self.channel
    }

    /// Whether the daemon closed the connection.
    pub fn is_closed(&self) -> bool {
        self.gone.is_cancelled()
    }

    async fn write(&self, line: &[u8]) -> Result<(), LinkError> {
        let mut w = self.writer.lock().await;
        w.write_all(line).await.map_err(|_| LinkError::Disconnected)
    }

    async fn request(
        &self,
        make: impl FnOnce(u64) -> Zeroizing<Vec<u8>>,
        cancel: &CancellationToken,
    ) -> Result<Down, LinkError> {
        if self.is_closed() {
            return Err(LinkError::Disconnected);
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.waiting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);
        let line = make(id);
        if let Err(e) = self.write(&line).await {
            self.forget(id);
            return Err(e);
        }
        drop(line);
        tokio::select! {
            r = rx => r.map_err(|_| LinkError::Disconnected),
            _ = cancel.cancelled() => {
                self.forget(id);
                let _ = self.write(&line_of(&UpRef::Cancel { id })).await;
                Err(LinkError::Cancelled)
            }
        }
    }

    fn forget(&self, id: u64) {
        self.waiting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
    }

    /// Say `text` out loud. Cancelling tells the daemon to drop it.
    pub async fn say(
        &self,
        text: &str,
        cancel: &CancellationToken,
    ) -> Result<SayOutcome, LinkError> {
        match self
            .request(|id| line_of(&UpRef::Say { id, text }), cancel)
            .await?
        {
            Down::Said { outcome, .. } => Ok(outcome),
            Down::Refused { reason, .. } => Err(LinkError::Refused(reason)),
            _ => Err(LinkError::Protocol),
        }
    }

    /// Ask the operator `question`, and wait for how it ended. Cancelling withdraws it.
    pub async fn ask(
        &self,
        question: &str,
        choices: &[String],
        cancel: &CancellationToken,
    ) -> Result<AskReply, LinkError> {
        match self
            .request(
                |id| {
                    line_of(&UpRef::Ask {
                        id,
                        question,
                        choices,
                    })
                },
                cancel,
            )
            .await?
        {
            Down::Answered { reply, .. } => Ok(reply),
            Down::Refused { reason, .. } => Err(LinkError::Refused(reason)),
            _ => Err(LinkError::Protocol),
        }
    }
}
