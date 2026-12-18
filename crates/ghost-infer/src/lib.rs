//! Ghost's local models on ONNX Runtime: Parakeet TDT 0.6B v3 for speech to text and
//! Silero for voice activity detection.
//!
//! Nothing here reads a microphone, keeps a transcript, or writes a log line with words in
//! it: a model takes samples and returns text or a speech probability.

pub mod audio;
pub mod loudness;
pub mod mel;
pub mod models;
pub mod parakeet;
pub mod runtime;
pub mod session;
pub mod silero;

pub use parakeet::{Parakeet, ParakeetPaths};
pub use session::{Memory, SessionConfig, environment};
pub use silero::{Silero, VadAnalyzer, VadParams, VadState};

/// What a model can fail with. Messages name files and shapes, never audio or words.
#[derive(Debug, thiserror::Error)]
pub enum InferError {
    #[error("onnxruntime: {0}")]
    Ort(#[from] ort::Error),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// A model file that doesn't fit what the port expects (an input, a shape, a vocabulary).
    #[error("{0}")]
    Model(String),
    /// Audio that isn't 16 kHz mono int16, or a chunk of the wrong length.
    #[error("{0}")]
    Audio(String),
    /// ONNX Runtime's library is not where `runtime` looks for it.
    #[error("{0}")]
    Runtime(String),
}

impl InferError {
    /// The variant's name, for an error report (ADR 0067): Ghost's own word, never the text.
    pub fn variant(&self) -> &'static str {
        match self {
            Self::Ort(_) => "Ort",
            Self::Io(_) => "Io",
            Self::Model(_) => "Model",
            Self::Audio(_) => "Audio",
            Self::Runtime(_) => "Runtime",
        }
    }
}

pub type Result<T> = std::result::Result<T, InferError>;
