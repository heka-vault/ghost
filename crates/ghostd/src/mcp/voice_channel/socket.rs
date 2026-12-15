//! The daemon's side of the voice channel: the private socket, one channel per connection,
//! each request handed to the [`Voice`] and its outcome written back to that connection only.

use std::collections::HashMap;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};
use zeroize::Zeroizing;

use super::wire::{AskReply, Down, LineError, Refusal, SayOutcome, Up, line_of, read_line};
use super::{
    ANSWER_MOST, ASK_FOR, Ask, AskOutcome, CHANNELS_MOST, ChannelId, IN_FLIGHT_MOST, LINE_MOST,
    PROTOCOL, PathError, SAY_FOR, SAY_MOST, Say, Voice, bounded, check_private_folder,
    check_question, check_text, existing_socket, own_uid, plain,
};

/// How long the channel waits for each kind of request. The plan's bounds by default.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub ask_for: Duration,
    pub say_for: Duration,
    pub channels_most: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            ask_for: ASK_FOR,
            say_for: SAY_FOR,
            channels_most: CHANNELS_MOST,
        }
    }
}

/// The voice socket, bound and not served yet. Dropping it (or the end of [`Self::serve`])
/// removes the socket file, only if it is still the one this bound.
pub struct VoiceSocket {
    listener: UnixListener,
    path: PathBuf,
    /// The bound socket's device and inode, so a socket another process put there since is
    /// never removed.
    bound: (u64, u64),
    voice: Arc<dyn Voice>,
    limits: Limits,
    uid: u32,
}

impl VoiceSocket {
    /// Bind the socket at `path`. Its folder is made 0700 when missing, and must be a real
    /// folder of this user's, closed to everyone else. Something at the path that is not this
    /// user's socket is refused and left alone; so is a socket another Ghost serves. A socket
    /// nobody serves is replaced. The socket is 0600.
    pub fn bind(path: &Path, voice: Arc<dyn Voice>) -> Result<Self, PathError> {
        let uid = own_uid();
        let dir = plain(path)?;
        if std::fs::symlink_metadata(dir).is_err() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
        check_private_folder(dir, uid)?;
        if existing_socket(path, uid)?.is_some() {
            match std::os::unix::net::UnixStream::connect(path) {
                Ok(_) => return Err(PathError::InUse),
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                    // Nobody serves it: a Ghost that stopped without removing it. The folder
                    // is this user's alone, so nobody else can have put one there since.
                    std::fs::remove_file(path)?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        let listener = UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        let meta = std::fs::symlink_metadata(path)?;
        Ok(Self {
            listener,
            path: path.to_path_buf(),
            bound: (meta.dev(), meta.ino()),
            voice,
            limits: Limits::default(),
            uid,
        })
    }

    /// Other bounds than the plan's (tests, and an integration that measures them).
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// For the tests only: the uid a peer must have, to see a wrong one refused without
    /// a second user.
    #[cfg(test)]
    pub(crate) fn expecting_uid(mut self, uid: u32) -> Self {
        self.uid = uid;
        self
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Serve until `stop` is cancelled. Every channel's requests are cancelled with it.
    pub async fn serve(self, stop: CancellationToken) {
        let channels = Arc::new(AtomicUsize::new(0));
        loop {
            let accepted = tokio::select! {
                _ = stop.cancelled() => break,
                a = self.listener.accept() => a,
            };
            let stream = match accepted {
                Ok((s, _)) => s,
                Err(e) => {
                    warn!("voice channel: accept failed: {}", e.kind());
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            match stream.peer_cred() {
                Ok(cred) if cred.uid() == self.uid => {}
                Ok(_) => {
                    // Not read, not answered: another user's process.
                    warn!("voice channel: refused a connection from another user");
                    continue;
                }
                Err(e) => {
                    warn!("voice channel: no peer credentials: {}", e.kind());
                    continue;
                }
            }
            let Some(slot) = Slot::take(&channels, self.limits.channels_most) else {
                debug!("voice channel: refused a connection, too many channels");
                tokio::spawn(refuse_whole(stream));
                continue;
            };
            let channel = ChannelId::fresh();
            debug!("voice channel {channel}: open");
            tokio::spawn(connection(
                stream,
                channel,
                Arc::clone(&self.voice),
                self.limits,
                stop.child_token(),
                slot,
            ));
        }
    }
}

impl Drop for VoiceSocket {
    fn drop(&mut self) {
        if let Ok(meta) = std::fs::symlink_metadata(&self.path)
            && (meta.dev(), meta.ino()) == self.bound
        {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// One of the channels the daemon serves, given back when the connection ends.
struct Slot(Arc<AtomicUsize>);

impl Slot {
    fn take(count: &Arc<AtomicUsize>, most: usize) -> Option<Self> {
        count
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < most).then_some(n + 1)
            })
            .ok()
            .map(|_| Self(Arc::clone(count)))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

async fn refuse_whole(mut stream: UnixStream) {
    let line = line_of(&Down::Refused {
        id: None,
        reason: Refusal::Busy,
    });
    let _ = tokio::time::timeout(Duration::from_secs(1), stream.write_all(&line)).await;
}

type Writer = mpsc::Sender<Zeroizing<Vec<u8>>>;

/// The open requests of one connection: its own table, which no other channel reaches.
type Open = Arc<Mutex<HashMap<u64, CancellationToken>>>;

/// Closes a request's entry however its task ends.
struct Closing {
    open: Open,
    id: u64,
}

impl Drop for Closing {
    fn drop(&mut self) {
        self.open
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
    }
}

async fn connection(
    stream: UnixStream,
    channel: ChannelId,
    voice: Arc<dyn Voice>,
    limits: Limits,
    conn: CancellationToken,
    _slot: Slot,
) {
    let (read, mut write) = stream.into_split();
    let (down, mut lines) = mpsc::channel::<Zeroizing<Vec<u8>>>(IN_FLIGHT_MOST * 2 + 4);
    let writer = tokio::spawn(async move {
        while let Some(line) = lines.recv().await {
            if write.write_all(&line).await.is_err() {
                break;
            }
        }
        let _ = write.shutdown().await;
    });
    let _ = down
        .send(line_of(&Down::Welcome {
            protocol: PROTOCOL,
            channel: channel.as_str().to_string(),
        }))
        .await;
    let open: Open = Arc::default();
    let mut read = BufReader::new(read);
    loop {
        let line = tokio::select! {
            _ = conn.cancelled() => break,
            l = read_line(&mut read, LINE_MOST) => l,
        };
        let line = match line {
            Ok(Some(l)) => l,
            Ok(None) => break,
            Err(LineError::TooLong) => {
                debug!("voice channel {channel}: a line too long; closing");
                refuse(&down, None, Refusal::TooLong).await;
                break;
            }
            Err(_) => break,
        };
        let up: Up = match serde_json::from_slice(&line) {
            Ok(u) => u,
            Err(_) => {
                debug!("voice channel {channel}: a line it does not read");
                refuse(&down, None, Refusal::Invalid).await;
                continue;
            }
        };
        drop(line);
        handle(up, &channel, &voice, limits, &conn, &open, &down).await;
    }
    debug!("voice channel {channel}: closed");
    // Everything it had open is cancelled: nobody is there for the answer.
    conn.cancel();
    drop(down);
    // The cancelled requests end at once; a peer that reads nothing more is not waited on.
    let stop_writing = writer.abort_handle();
    if tokio::time::timeout(Duration::from_secs(1), writer)
        .await
        .is_err()
    {
        stop_writing.abort();
    }
}

async fn refuse(down: &Writer, id: Option<u64>, reason: Refusal) {
    let _ = down.send(line_of(&Down::Refused { id, reason })).await;
}

/// Opens a request in this connection's table, or says why not.
fn open_request(
    open: &Open,
    id: u64,
    conn: &CancellationToken,
) -> Result<(CancellationToken, Closing), Refusal> {
    let mut table = open.lock().unwrap_or_else(|e| e.into_inner());
    if table.contains_key(&id) {
        return Err(Refusal::Duplicate);
    }
    if table.len() >= IN_FLIGHT_MOST {
        return Err(Refusal::Busy);
    }
    let token = conn.child_token();
    table.insert(id, token.clone());
    Ok((
        token,
        Closing {
            open: Arc::clone(open),
            id,
        },
    ))
}

async fn handle(
    up: Up,
    channel: &ChannelId,
    voice: &Arc<dyn Voice>,
    limits: Limits,
    conn: &CancellationToken,
    open: &Open,
    down: &Writer,
) {
    match up {
        Up::Cancel { id } => {
            if let Some(token) = open.lock().unwrap_or_else(|e| e.into_inner()).get(&id) {
                debug!("voice channel {channel}: request {id} cancelled");
                token.cancel();
            }
        }
        Up::Say { id, text } => {
            let text = Zeroizing::new(text);
            if let Err(why) = check_text(&text, SAY_MOST, true) {
                debug!(
                    "voice channel {channel}: say {id} refused ({})",
                    why.as_str()
                );
                return refuse(down, Some(id), why).await;
            }
            let (token, closing) = match open_request(open, id, conn) {
                Ok(t) => t,
                Err(why) => return refuse(down, Some(id), why).await,
            };
            let say = Say {
                channel: channel.clone(),
                request: id,
                text,
            };
            let voice = Arc::clone(voice);
            let down = down.clone();
            tokio::spawn(async move {
                let _closing = closing;
                let said = tokio::select! {
                    r = voice.say(say, token.clone()) => r.map_err(Refusal::from),
                    _ = token.cancelled() => Ok(SayOutcome::Silenced),
                    _ = tokio::time::sleep(limits.say_for) => {
                        token.cancel();
                        Err(Refusal::Unavailable)
                    }
                };
                let line = match said {
                    Ok(outcome) => Down::Said { id, outcome },
                    Err(reason) => Down::Refused {
                        id: Some(id),
                        reason,
                    },
                };
                let _ = down.send(line_of(&line)).await;
            });
        }
        Up::Ask {
            id,
            question,
            choices,
        } => {
            let question = Zeroizing::new(question);
            let choices: Vec<Zeroizing<String>> = choices.into_iter().map(Zeroizing::new).collect();
            if let Err(why) = check_question(
                &question,
                &choices.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
            ) {
                debug!(
                    "voice channel {channel}: ask {id} refused ({})",
                    why.as_str()
                );
                return refuse(down, Some(id), why).await;
            }
            let (token, closing) = match open_request(open, id, conn) {
                Ok(t) => t,
                Err(why) => return refuse(down, Some(id), why).await,
            };
            let kept = choices.clone();
            let ask = Ask {
                channel: channel.clone(),
                request: id,
                question,
                choices,
            };
            let voice = Arc::clone(voice);
            let down = down.clone();
            let channel = channel.clone();
            tokio::spawn(async move {
                let _closing = closing;
                let asked = tokio::select! {
                    r = voice.ask(ask, token.clone()) => r.map(|o| reply_of(o, &kept, &channel, id)),
                    _ = token.cancelled() => Ok(AskReply::Cancelled),
                    _ = tokio::time::sleep(limits.ask_for) => {
                        token.cancel();
                        Ok(AskReply::TimedOut)
                    }
                };
                let line = match asked {
                    Ok(reply) => {
                        debug!("voice channel {channel}: ask {id} ended ({reply:?})");
                        line_of(&Down::Answered { id, reply })
                    }
                    Err(e) => line_of(&Down::Refused {
                        id: Some(id),
                        reason: e.into(),
                    }),
                };
                let _ = down.send(line).await;
            });
        }
    }
}

fn reply_of(
    outcome: AskOutcome,
    choices: &[Zeroizing<String>],
    channel: &ChannelId,
    id: u64,
) -> AskReply {
    match outcome {
        AskOutcome::Answer(words) => AskReply::Answer {
            answer: bounded(&words, ANSWER_MOST).to_string(),
        },
        AskOutcome::Choice(index) => match choices.get(index) {
            Some(choice) => AskReply::Choice {
                choice: choice.to_string(),
                index,
            },
            None => {
                warn!("voice channel {channel}: ask {id} answered with a choice it did not offer");
                AskReply::Cancelled
            }
        },
        AskOutcome::Cancelled => AskReply::Cancelled,
    }
}
