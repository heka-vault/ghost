//! The bridge's seams: what it routes through, what it speaks with and what it asks of the
//! desk. The daemon's are in [`super::live`]; the tests use fakes.

use std::fmt;

use async_trait::async_trait;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::commands::{AskAnswer, AskError, Outcome, Router, Speech};

/// The command router as the bridge uses it. [`Router`] is the one implementation outside
/// the tests; nothing here reads words with a model.
#[async_trait]
pub trait Commands: Send + Sync + 'static {
    /// A whole spoken utterance (already past dictation and Ghost's local controls).
    async fn hear(&self, words: &str, cancel: &CancellationToken) -> Outcome;
    /// A harness question: what to say, and the receiver for its one answer.
    fn ask(
        &self,
        question: &str,
        choices: &[String],
    ) -> Result<(Outcome, oneshot::Receiver<AskAnswer>), AskError>;
    /// Whether a question or numbered picker is still bound in the router.
    fn pending(&self) -> bool {
        false
    }
    /// Leave a harness question whose receiver was dropped. What to say, if anything.
    fn withdraw_closed(&self) -> Option<Outcome>;
}

#[async_trait]
impl Commands for Router {
    async fn hear(&self, words: &str, cancel: &CancellationToken) -> Outcome {
        Router::hear(self, words, cancel).await
    }

    fn ask(
        &self,
        question: &str,
        choices: &[String],
    ) -> Result<(Outcome, oneshot::Receiver<AskAnswer>), AskError> {
        Router::ask(self, question, choices)
    }

    fn pending(&self) -> bool {
        !matches!(self.status().mode, crate::commands::Mode::Idle)
    }

    fn withdraw_closed(&self) -> Option<Outcome> {
        Router::withdraw_closed(self)
    }
}

/// Lines to say together, in order: one reply, one `say` or one question. Words are never
/// printed: `Debug` shows how many lines and characters.
#[derive(Clone, PartialEq, Eq)]
pub struct Block {
    pub lines: Vec<Speech>,
}

impl Block {
    pub fn chars(&self) -> usize {
        self.lines.iter().map(|l| l.text.chars().count()).sum()
    }
}

impl fmt::Debug for Block {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Block {{ lines: {}, chars: {} }}",
            self.lines.len(),
            self.chars()
        )
    }
}

/// How far a block got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spoke {
    /// Every line played.
    Whole,
    /// Stopped by its token before the end.
    Cut,
}

/// The voice can't speak now (no speech models, no output). Never carries words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MouthError {
    #[error("Ghost's voice isn't available")]
    Unavailable,
}

/// What actually makes sound. The daemon's synthesizes with Kokoro and plays through the
/// sound output Ghost uses for everything else, publishing the desktop's ephemeral reply
/// events as it goes ([`super::live::DaemonMouth`]).
#[async_trait]
pub trait Mouth: Send + Sync + 'static {
    /// Say `block`'s lines in order; stop as soon as `cancel` fires (returning `Cut`).
    async fn speak(&self, block: &Block, cancel: &CancellationToken) -> Result<Spoke, MouthError>;
}

/// Who has the desk right now, as far as speaking and listening go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Floor {
    /// Nothing else is going on: speak, and a question may be listened for.
    Free,
    /// The microphone is closed (ADR 0057): Ghost may speak, but nothing is heard, so a
    /// question waits.
    NotListening,
    /// A dictation is starting, recording or being read: nothing is said (ADR 0081).
    Dictating,
    /// A session, the Hearing test, a phone call or the start: wait for it.
    Busy,
    /// Ghost is stopping.
    Gone,
}

impl Floor {
    /// Ghost may make sound now.
    pub fn speakable(self) -> bool {
        matches!(self, Self::Free | Self::NotListening)
    }
}

/// What the bridge asks of the desk.
pub trait Desk: Send + Sync + 'static {
    fn floor(&self) -> Floor;
    /// The operator said "stop listening" (ADR 0057). True when the switch was turned off.
    fn stop_listening(&self) -> bool;
}
