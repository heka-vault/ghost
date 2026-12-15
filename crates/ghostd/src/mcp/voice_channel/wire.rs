//! The lines on the voice socket: one JSON object a line, typed, bounded.
//!
//! Up (the stdio process to the daemon): `say`, `ask`, `cancel`, each with the request's id,
//! chosen by the sender and unique among its own open requests. Down: `welcome` once, first,
//! with the channel's id; then `said`, `answered` or `refused` under the id they answer.

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufRead, AsyncBufReadExt};
use zeroize::Zeroizing;

/// What a `say` came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SayOutcome {
    /// Said now.
    Spoken,
    /// Held until the dictation that is recording finishes.
    Deferred,
    /// Not said: the operator silenced Ghost, or it was cancelled before it was said.
    Silenced,
}

impl SayOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Spoken => "spoken",
            Self::Deferred => "deferred",
            Self::Silenced => "silenced",
        }
    }
}

/// Why a request (or, with no id, a connection or a line) was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    #[error("the request was not one Ghost reads")]
    Invalid,
    #[error("the request was longer than Ghost takes")]
    TooLong,
    #[error("Ghost has too much waiting already")]
    Busy,
    #[error("a request with this id is already open")]
    Duplicate,
    #[error("Ghost's voice isn't available")]
    Unavailable,
}

impl Refusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::TooLong => "too_long",
            Self::Busy => "busy",
            Self::Duplicate => "duplicate",
            Self::Unavailable => "unavailable",
        }
    }
}

/// How a question ended, as the harness is told.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum AskReply {
    Answer { answer: String },
    Choice { choice: String, index: usize },
    Cancelled,
    TimedOut,
}

impl std::fmt::Debug for AskReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Answer { answer } => write!(f, "Answer({} chars)", answer.chars().count()),
            Self::Choice { index, .. } => write!(f, "Choice({index})"),
            Self::Cancelled => f.write_str("Cancelled"),
            Self::TimedOut => f.write_str("TimedOut"),
        }
    }
}

/// A line up, as the daemon reads it.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Up {
    Say {
        id: u64,
        text: String,
    },
    Ask {
        id: u64,
        question: String,
        #[serde(default)]
        choices: Vec<String>,
    },
    Cancel {
        id: u64,
    },
}

/// A line up, as the stdio process writes it, borrowing the words.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum UpRef<'a> {
    Say {
        id: u64,
        text: &'a str,
    },
    Ask {
        id: u64,
        question: &'a str,
        choices: &'a [String],
    },
    Cancel {
        id: u64,
    },
}

/// A line down.
#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Down {
    Welcome {
        protocol: u32,
        channel: String,
    },
    Said {
        id: u64,
        outcome: SayOutcome,
    },
    Answered {
        id: u64,
        reply: AskReply,
    },
    Refused {
        #[serde(default)]
        id: Option<u64>,
        reason: Refusal,
    },
}

impl Down {
    pub(crate) fn id(&self) -> Option<u64> {
        match self {
            Self::Welcome { .. } => None,
            Self::Said { id, .. } | Self::Answered { id, .. } => Some(*id),
            Self::Refused { id, .. } => *id,
        }
    }
}

/// One line, serialized with its newline, in a buffer wiped when it is dropped.
pub(crate) fn line_of<T: Serialize>(msg: &T) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(Vec::with_capacity(256));
    // A value of these types always serializes.
    let _ = serde_json::to_writer(&mut *out, msg);
    out.push(b'\n');
    out
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum LineError {
    #[error("a line longer than the channel takes")]
    TooLong,
    #[error("the connection ended inside a line")]
    Cut,
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

/// The next line, without its newline, at most `most` bytes; `None` at a clean end.
pub(crate) async fn read_line<R>(
    reader: &mut R,
    most: usize,
) -> Result<Option<Zeroizing<Vec<u8>>>, LineError>
where
    R: AsyncBufRead + Unpin,
{
    // The whole bound up front, so the buffer is never grown (and copied) with words in it.
    let mut line = Zeroizing::new(Vec::with_capacity(most));
    loop {
        let buf = reader.fill_buf().await?;
        if buf.is_empty() {
            return if line.is_empty() {
                Ok(None)
            } else {
                Err(LineError::Cut)
            };
        }
        match buf.iter().position(|&b| b == b'\n') {
            Some(at) => {
                if line.len() + at > most {
                    return Err(LineError::TooLong);
                }
                line.extend_from_slice(&buf[..at]);
                reader.consume(at + 1);
                return Ok(Some(line));
            }
            None => {
                let n = buf.len();
                if line.len() + n > most {
                    return Err(LineError::TooLong);
                }
                line.extend_from_slice(buf);
                reader.consume(n);
            }
        }
    }
}
