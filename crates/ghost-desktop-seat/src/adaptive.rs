//! Adaptive desktop input, scanning, persistent preferences and accessible
//! feedback (ADR 0082, #241).
//!
//! One shared selection interface (`next`, `pick`, `back`, `stop`, scan pause/resume)
//! drives Ghost's existing numbered control and window menus by voice alone:
//! user-chosen short spoken aliases, with non-speech sounds (pop, hum, hiss,
//! tongue click) as an interface for a future local detector. No hardware
//! input is supported (ADR 0082).
//!
//! Coordinator integration contract:
//! - Store one [`AdaptiveController`] on `Coordinator`, initialized with
//!   `AdaptiveController::load_or_default(&d.settings.config_dir)`.
//! - Keep `Stop` local and unconditional across every input path.
//! - Route `SelectionEvent`s from [`InputMultiplexer`] alongside `Utterance`s
//!   in `coordinator::listen`; a failed speech recognition engine keeps the
//!   active choices so nothing is lost when it recovers.

pub mod feedback;
pub mod input;
pub mod prefs;
pub mod scan;
#[cfg(test)]
mod tests;

use std::fmt;
use std::path::Path;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use super::targets::{Choice, Outcome};
use super::{overlay, windows, worker::ObservationId};

pub use feedback::{AudibleCue, CUE_SAMPLE_RATE, EnlargedCard, FeedbackFrame, synthesize_cue};
pub use input::{
    AliasMatcher, ChannelInput, InputSource, NonSpeechAdapter, NonSpeechSound, SelectionCommand,
    SelectionEvent, SelectionInput, SoundDetection, SpokenRejection, UtteranceMeta,
};
pub use prefs::{
    AdaptivePreferences, CommandAliases, EndpointTiming, FILE_NAME, FeedbackPreferences,
    GroupingStrategy, NonSpeechPreferences, PrefsError, SCHEMA_VERSION, ScanPreferences,
};
pub use scan::{ChoiceItem, ChoiceSet, MenuKind, ScanEffect, ScanGroup, ScanView, Scanner};

/// Normalize spoken phrases with the exact rule used by `desktop::decision`
/// (lowercase, alphanumeric tokens separated by single spaces, keeping digits
/// and non-ASCII letters).
pub(crate) fn normalize_phrase(text: &str) -> String {
    super::decision::normalize(text)
}

/// Combined outcome returned by [`AdaptiveController::apply`] and
/// [`AdaptiveController::tick`]: the scanner effect plus rendered multi-modal
/// accessible feedback.
#[derive(Clone, PartialEq, Eq)]
pub struct AdaptiveEffect {
    pub scan: ScanEffect,
    pub feedback: FeedbackFrame,
}

impl fmt::Debug for AdaptiveEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdaptiveEffect")
            .field("scan", &self.scan)
            .field("feedback", &self.feedback)
            .finish()
    }
}

/// Stateful adaptive-input owner embedded by `desktop::coordinator::Coordinator`.
pub struct AdaptiveController {
    prefs: AdaptivePreferences,
    aliases: AliasMatcher,
    non_speech: NonSpeechAdapter,
    scanner: Scanner,
    recognition_healthy: bool,
}

impl fmt::Debug for AdaptiveController {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdaptiveController")
            .field("enabled", &self.prefs.enabled)
            .field("scanning", &self.scanner.is_active())
            .field("recognition_healthy", &self.recognition_healthy)
            .finish()
    }
}

impl AdaptiveController {
    /// Load `~/.config/ghost/adaptive.json` when present, falling back cleanly
    /// to validated defaults if the file is absent or malformed so startup is
    /// never blocked.
    pub fn load_or_default(config_dir: &Path) -> Self {
        let path = AdaptivePreferences::path_in(config_dir);
        let prefs = match AdaptivePreferences::load_file(&path) {
            Ok(Some(loaded)) => {
                info!(
                    enabled = loaded.enabled,
                    "desktop adaptive preferences loaded"
                );
                loaded
            }
            Ok(None) => AdaptivePreferences::default(),
            Err(err) => {
                warn!("desktop adaptive preferences invalid, using defaults: {err}");
                AdaptivePreferences::default()
            }
        };
        Self::new(prefs)
    }

    pub fn new(prefs: AdaptivePreferences) -> Self {
        let aliases = AliasMatcher::from_aliases(&prefs.aliases);
        let non_speech = NonSpeechAdapter::new(prefs.sounds.clone());
        let scanner = Scanner::new(prefs.scan);
        Self {
            prefs,
            aliases,
            non_speech,
            scanner,
            recognition_healthy: true,
        }
    }

    pub fn preferences(&self) -> &AdaptivePreferences {
        &self.prefs
    }

    pub fn enabled(&self) -> bool {
        self.prefs.enabled
    }

    pub fn scanning(&self) -> bool {
        self.scanner.is_active()
    }

    pub fn recognition_healthy(&self) -> bool {
        self.recognition_healthy
    }

    pub fn endpoint_timing(&self) -> EndpointTiming {
        self.prefs.endpoint
    }

    pub fn next_step_at(&self) -> Option<Duration> {
        self.scanner.next_step_at()
    }

    pub fn view(&self) -> ScanView {
        self.scanner.view()
    }

    /// Validate and apply updated preferences immediately.
    pub fn set_preferences(
        &mut self,
        prefs: AdaptivePreferences,
        now: Duration,
    ) -> Result<(), PrefsError> {
        prefs.validate()?;
        self.aliases = AliasMatcher::from_aliases(&prefs.aliases);
        self.non_speech.update_prefs(prefs.sounds.clone());
        self.scanner.update_prefs(prefs.scan, now);
        self.prefs = prefs;
        Ok(())
    }

    /// Persist the validated preferences atomically into `config_dir/adaptive.json`.
    pub fn save_preferences(&self, config_dir: &Path) -> Result<(), PrefsError> {
        let path = AdaptivePreferences::path_in(config_dir);
        self.prefs.save_file(&path)
    }

    /// Match a spoken utterance against the operator's configured short aliases,
    /// honoring echo and optional background-speech guards.
    pub fn match_spoken(
        &self,
        words: &str,
        meta: UtteranceMeta,
    ) -> Result<SelectionEvent, SpokenRejection> {
        self.aliases.resolve(words, meta, &self.prefs.endpoint)
    }

    /// Process a local non-speech sound detection (`pop`, `hum`, `hiss`,
    /// `tongue_click`) through the confidence/cooldown gate and scanner.
    pub fn on_non_speech(&mut self, detection: SoundDetection) -> Option<AdaptiveEffect> {
        let event = self.non_speech.on_detection(detection)?;
        Some(self.apply(event))
    }

    /// Offer an observed AT-SPI control list for scanning or targeted selection.
    pub fn offer_controls(
        &mut self,
        id: ObservationId,
        choices: &[Choice],
        at: Duration,
    ) -> FeedbackFrame {
        self.offer_choices(ChoiceSet::from_controls(id, choices), at)
    }

    /// Offer an `overlay::Page` from the existing coordinator menu.
    pub fn offer_page(
        &mut self,
        id: ObservationId,
        page: &overlay::Page,
        at: Duration,
    ) -> FeedbackFrame {
        self.offer_choices(ChoiceSet::from_page(id, page), at)
    }

    /// Offer a GNOME window list from the existing coordinator menu.
    pub fn offer_windows(
        &mut self,
        id: ObservationId,
        menu: &windows::Menu,
        at: Duration,
    ) -> FeedbackFrame {
        self.offer_choices(ChoiceSet::from_windows(id, menu), at)
    }

    /// Offer any pre-built [`ChoiceSet`] and render initial accessible feedback.
    pub fn offer_choices(&mut self, choices: ChoiceSet, at: Duration) -> FeedbackFrame {
        let view = self.scanner.offer(choices, at);
        let cue = match view {
            ScanView::Group { .. } => AudibleCue::StepGroup,
            ScanView::Item { .. } => AudibleCue::StepItem,
            ScanView::Confirming { .. } => AudibleCue::PendingConfirm,
            ScanView::Idle => AudibleCue::Error,
        };
        feedback::render_view(
            &view,
            cue,
            &self.prefs.feedback,
            &self.prefs.aliases,
            !self.recognition_healthy,
        )
    }

    /// Retire active scan choices (worker restart, modal/focus change, or exit).
    pub fn retire(&mut self) {
        self.scanner.retire();
    }

    /// Apply any [`SelectionEvent`] (spoken alias or non-speech sound) to the
    /// shared scanning state machine.
    pub fn apply(&mut self, event: SelectionEvent) -> AdaptiveEffect {
        let scan = self.scanner.apply(event);
        let feedback = feedback::render_effect(
            &scan,
            &self.prefs.feedback,
            &self.prefs.aliases,
            !self.recognition_healthy,
        );
        AdaptiveEffect { scan, feedback }
    }

    /// Advance auto-scan highlight if due. Returns `None` when step-scanning,
    /// paused, confirming, or idle. Never times out or drops choices.
    pub fn tick(&mut self, now: Duration) -> Option<AdaptiveEffect> {
        let scan = self.scanner.tick(now)?;
        let feedback = feedback::render_effect(
            &scan,
            &self.prefs.feedback,
            &self.prefs.aliases,
            !self.recognition_healthy,
        );
        Some(AdaptiveEffect { scan, feedback })
    }

    /// Report a failed speech recognition engine (e.g., Parakeet crash or
    /// missing model). Preserves the active choices so the operator picks up
    /// where they left off once recognition recovers.
    pub fn on_recognition_failed(&mut self, reason: &str) -> FeedbackFrame {
        self.recognition_healthy = false;
        feedback::render_degraded_stt(reason, &self.prefs.feedback)
    }

    /// Clear degraded recognition state once STT recovers.
    pub fn on_recognition_recovered(&mut self) -> FeedbackFrame {
        self.recognition_healthy = true;
        self.render_feedback()
    }

    /// Record the desktop worker's verified action outcome. Never retries an
    /// uncertain outcome; always leaves the menu retired.
    pub fn on_action_outcome(&mut self, outcome: Outcome) -> FeedbackFrame {
        self.scanner.retire();
        feedback::render_outcome(outcome, &self.prefs.feedback, !self.recognition_healthy)
    }

    /// Render the current accessible feedback snapshot without mutating state.
    pub fn render_feedback(&self) -> FeedbackFrame {
        let view = self.scanner.view();
        let cue = match view {
            ScanView::Group { paused: true, .. } | ScanView::Item { paused: true, .. } => {
                AudibleCue::Paused
            }
            ScanView::Group { .. } => AudibleCue::StepGroup,
            ScanView::Item { .. } => AudibleCue::StepItem,
            ScanView::Confirming { .. } => AudibleCue::PendingConfirm,
            ScanView::Idle => AudibleCue::Paused,
        };
        feedback::render_view(
            &view,
            cue,
            &self.prefs.feedback,
            &self.prefs.aliases,
            !self.recognition_healthy,
        )
    }
}

/// Multiplexes any number of independent [`SelectionInput`] sources (for
/// example a future non-speech sound bridge) onto one bounded channel so the
/// coordinator can `select!` on it alongside speech utterances.
pub struct InputMultiplexer {
    cancel: CancellationToken,
    tasks: Vec<JoinHandle<()>>,
    rx: mpsc::Receiver<SelectionEvent>,
}

impl InputMultiplexer {
    pub fn start(inputs: Vec<Box<dyn SelectionInput>>, parent_cancel: &CancellationToken) -> Self {
        let cancel = parent_cancel.child_token();
        let (tx, rx) = mpsc::channel(16);
        let mut tasks = Vec::with_capacity(inputs.len());
        for mut input in inputs {
            let tx = tx.clone();
            let cancel = cancel.clone();
            tasks.push(tokio::spawn(async move {
                while let Some(event) = input.next_event(&cancel).await {
                    let is_stop = event.command == SelectionCommand::Stop;
                    if is_stop && tx.try_send(event.clone()).is_ok() {
                        continue;
                    }
                    let sent = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => false,
                        res = tx.send(event) => res.is_ok(),
                    };
                    if !sent {
                        break;
                    }
                }
            }));
        }
        Self { cancel, tasks, rx }
    }

    pub async fn recv(&mut self) -> Option<SelectionEvent> {
        self.rx.recv().await
    }

    pub async fn shutdown(self) {
        self.cancel.cancel();
        drop(self.rx);
        for task in self.tasks {
            let _ = task.await;
        }
    }
}
