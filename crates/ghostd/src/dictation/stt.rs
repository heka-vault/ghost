//! Speech-to-text and microphone input primitives for local dictation.
//!
//! Extracted from the former `ghost-voice` crate: Parakeet's [`Recognizer`] trait, the
//! deterministic noise floor ([`dithered`]) that keeps Parakeet from dropping speech before
//! digital silence, [`recognize`] with [`super::partial::FinalTurn`] preemption, and the
//! [`MediaIn`] capture trait with [`CaptureIn`] / [`CountedIn`] wrappers for PipeWire.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use ghost_infer::Parakeet;
use ghost_infer::parakeet::Preempt;
use tracing::{info, warn};

use super::partial::{FinalTurn, HeardWord};

/// Microphone sample rate (16 kHz mono s16).
pub const SAMPLE_RATE: u32 = 16_000;
/// Silence appended after a segment so Parakeet sees its end.
pub const TRAILING_SECS: f64 = 0.2;
/// Noise floor laid under every recognition, in dBFS, so exact digital silence does not cause
/// Parakeet to drop words.
pub const DITHER_DBFS: f32 = -72.0;

static DEBUG_AUDIO: AtomicBool = AtomicBool::new(false);

/// Enable or disable `GHOST_DEBUG_AUDIO` logging. Off by default.
pub fn enable_debug_audio(on: bool) {
    DEBUG_AUDIO.store(on, Ordering::SeqCst);
    if on {
        warn!("GHOST_DEBUG_AUDIO is on: transcripts and audio decisions are being logged");
    }
}

/// Whether `GHOST_DEBUG_AUDIO` logging is currently enabled.
pub fn debug_audio_enabled() -> bool {
    DEBUG_AUDIO.load(Ordering::SeqCst)
}

/// Log an audio-path event when `GHOST_DEBUG_AUDIO` is enabled.
pub fn debug_audio(msg: impl FnOnce() -> String) {
    if DEBUG_AUDIO.load(Ordering::SeqCst) {
        info!("[audio] {}", msg());
    }
}

/// Mono s16 audio frame (16 kHz from the microphone).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Audio {
    pub samples: Vec<i16>,
    pub rate: u32,
}

impl Audio {
    pub fn new(samples: Vec<i16>, rate: u32) -> Self {
        Self { samples, rate }
    }

    pub fn seconds(&self) -> f64 {
        self.samples.len() as f64 / f64::from(self.rate)
    }
}

/// The microphone side: 20 ms of 16 kHz mono s16 at a time.
#[async_trait]
pub trait MediaIn: Send {
    /// The next frame; None when the source closed.
    async fn next_frame(&mut self) -> Option<Audio>;
    fn close(&mut self) {}
}

/// A PipeWire capture wrapped as [`MediaIn`].
pub struct CaptureIn(pub ghost_audio::Capture);

#[async_trait]
impl MediaIn for CaptureIn {
    async fn next_frame(&mut self) -> Option<Audio> {
        let f = self.0.next_frame().await?;
        Some(Audio::new(f.samples, f.rate))
    }
}

/// A capture counted in the live-capture registry: the token is taken before the open starts
/// and dropped after the inner capture (which is declared first so it drops first).
pub struct CountedIn {
    inner: Box<dyn MediaIn>,
    _token: ghost_audio::live::CaptureToken,
}

impl CountedIn {
    pub fn new(inner: Box<dyn MediaIn>, token: ghost_audio::live::CaptureToken) -> Self {
        Self {
            inner,
            _token: token,
        }
    }
}

#[async_trait]
impl MediaIn for CountedIn {
    async fn next_frame(&mut self) -> Option<Audio> {
        self.inner.next_frame().await
    }

    fn close(&mut self) {
        self.inner.close();
    }
}

/// A silent input source that never yields a frame (for tests).
pub struct Silent;

#[async_trait]
impl MediaIn for Silent {
    async fn next_frame(&mut self) -> Option<Audio> {
        std::future::pending().await
    }
}

/// The ASR model behind dictation: Parakeet, or a fake in tests.
pub trait Recognizer: Send {
    /// float32 16 kHz -> text.
    fn transcribe(&mut self, audio: &[f32]) -> ghost_infer::Result<String>;

    /// A snapshot's read (`partial`): the words with their times when the model has them,
    /// `None` when `preempt` stopped it.
    fn transcribe_words(
        &mut self,
        audio: &[f32],
        preempt: &Preempt,
    ) -> ghost_infer::Result<Option<Vec<HeardWord>>> {
        if preempt.is_set() {
            return Ok(None);
        }
        let text = self.transcribe(audio)?;
        if preempt.is_set() {
            return Ok(None);
        }
        Ok(Some(
            text.split_whitespace()
                .map(|w| HeardWord {
                    text: w.to_string(),
                    span: None,
                })
                .collect(),
        ))
    }
}

impl Recognizer for Parakeet {
    fn transcribe(&mut self, audio: &[f32]) -> ghost_infer::Result<String> {
        Parakeet::transcribe(self, audio)
    }

    fn transcribe_words(
        &mut self,
        audio: &[f32],
        preempt: &Preempt,
    ) -> ghost_infer::Result<Option<Vec<HeardWord>>> {
        Ok(self.transcribe_preemptible(audio, preempt)?.map(|t| {
            t.words()
                .into_iter()
                .map(|w| HeardWord {
                    text: w.text.clone(),
                    span: Some((w.start_secs, w.end_secs)),
                })
                .collect()
        }))
    }
}

/// One loaded ASR model, shared across dictation pieces and snapshots.
pub type SharedRecognizer = Arc<Mutex<dyn Recognizer>>;

/// `audio` with [`DITHER_DBFS`] of deterministic noise under it: identical samples yield the
/// same transcript, and nothing audible changes.
pub fn dithered(audio: &[f32]) -> Vec<f32> {
    let amplitude = 10f32.powf(DITHER_DBFS / 20.0) * 3.0_f32.sqrt();
    let mut state: u32 = 0x9E37_79B9;
    audio
        .iter()
        .map(|&x| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let unit = (state as f32 / u32::MAX as f32) * 2.0 - 1.0;
            x + unit * amplitude
        })
        .collect()
}

/// Transcribe on the calling thread (off the async runtime), taking a turn on the shared
/// model. With `wait` off, returns `None` without running when the model is busy.
pub fn recognize(model: &SharedRecognizer, audio: &[f32], wait: bool) -> Option<String> {
    let _first = wait.then(|| FinalTurn::begin(model));
    let mut guard = if wait {
        model.lock().unwrap_or_else(|e| e.into_inner())
    } else {
        match model.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        }
    };
    let audio = dithered(audio);
    match guard.transcribe(&audio) {
        Ok(text) => Some(text.trim().to_string()),
        Err(e) => {
            warn!("Parakeet failed: {e}");
            Some(String::new())
        }
    }
}
