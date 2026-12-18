//! Accessible multi-modal feedback for adaptive desktop selection (ADR 0082, #241):
//!
//! 1. Concise spoken summary (for Kokoro / Speech Dispatcher).
//! 2. Enlarged text card (`EnlargedCard`, plus a <=128-char `ShowStatus` line).
//! 3. Distinct 24 kHz audible cues (`AudibleCue` + pure-Rust PCM synthesis matching
//!    `ghost_audio::sounds::CHIME_RATE` without touching `ghost-audio`).

use std::f64::consts::PI;
use std::fmt;

use ghost_core::redact::redact_text;

use super::super::targets::Outcome;
use super::input::SelectionCommand;
use super::prefs::{CommandAliases, FeedbackPreferences};
use super::scan::{ScanEffect, ScanGroup, ScanView, sanitize_text};

/// Playback rate matching `ghost_audio::sounds::CHIME_RATE` (24 kHz mono s16).
pub const CUE_SAMPLE_RATE: u32 = 24_000;
/// Maximum characters emitted into GNOME Shell's `ShowStatus` banner.
const STATUS_LINE_MAX_CHARS: usize = 128;

/// Distinct short non-verbal earcons for adaptive navigation state transitions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AudibleCue {
    StepGroup,
    StepItem,
    EnterGroup,
    PendingConfirm,
    Activated,
    Back,
    Paused,
    Stop,
    Error,
}

/// Synthesize one smooth-enveloped 24 kHz mono s16 PCM cue ready for
/// `Daemon::ports.play(samples, CUE_SAMPLE_RATE, output_device)`.
pub fn synthesize_cue(cue: AudibleCue, volume: f32) -> Vec<i16> {
    let gain = f64::from(volume.clamp(0.05, 0.80));
    match cue {
        AudibleCue::StepGroup => render_notes(&[(440.0, 0.040)], gain),
        AudibleCue::StepItem => render_notes(&[(587.33, 0.035)], gain),
        AudibleCue::EnterGroup => render_notes(&[(523.25, 0.045), (659.25, 0.045)], gain),
        AudibleCue::PendingConfirm => render_notes(&[(659.25, 0.065)], gain),
        AudibleCue::Activated => render_notes(&[(660.0, 0.060), (880.0, 0.070)], gain),
        AudibleCue::Back => render_notes(&[(587.33, 0.045), (440.0, 0.045)], gain),
        AudibleCue::Paused => render_notes(&[(330.0, 0.040), (0.0, 0.025), (330.0, 0.040)], gain),
        AudibleCue::Stop => render_notes(&[(440.0, 0.070), (261.63, 0.080)], gain),
        AudibleCue::Error => render_notes(&[(240.0, 0.055), (0.0, 0.025), (220.0, 0.065)], gain),
    }
}

fn render_notes(notes: &[(f64, f64)], gain: f64) -> Vec<i16> {
    let sr = f64::from(CUE_SAMPLE_RATE);
    let total: usize = notes.iter().map(|(_, secs)| (sr * secs) as usize).sum();
    let mut out = Vec::with_capacity(total);
    for &(freq, secs) in notes {
        let len = (sr * secs) as usize;
        if len == 0 {
            continue;
        }
        if freq <= 0.0 {
            out.extend(std::iter::repeat_n(0i16, len));
            continue;
        }
        let attack = (sr * 0.008).max(1.0);
        let release = (sr * 0.015).max(1.0);
        for i in 0..len {
            let t = i as f64 / sr;
            let env = (i as f64 / attack)
                .min(((len - 1 - i) as f64) / release)
                .min(1.0);
            let sample = gain * env * (2.0 * PI * freq * t).sin();
            out.push((sample * 32767.0).round().clamp(-32767.0, 32767.0) as i16);
        }
    }
    out
}

/// High-contrast enlarged text presentation for visual feedback.
#[derive(Clone, PartialEq, Eq)]
pub struct EnlargedCard {
    pub headline: String,
    pub detail: String,
    pub hint: String,
    pub scale_pt: u8,
    pub high_contrast: bool,
    pub paused: bool,
}

impl fmt::Debug for EnlargedCard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnlargedCard")
            .field("scale_pt", &self.scale_pt)
            .field("high_contrast", &self.high_contrast)
            .field("paused", &self.paused)
            .finish()
    }
}

impl EnlargedCard {
    /// Compact single line (<=128 chars) suitable for GNOME Shell's `ShowStatus`.
    pub fn status_line(&self) -> String {
        let combined = if self.detail.is_empty() {
            format!("{} - {}", self.headline, self.hint)
        } else {
            format!("{} ({}) - {}", self.headline, self.detail, self.hint)
        };
        truncate_chars(&combined, STATUS_LINE_MAX_CHARS)
    }
}

/// Multi-modal feedback bundle emitted after every adaptive state transition.
#[derive(Clone, PartialEq, Eq)]
pub struct FeedbackFrame {
    pub spoken: Option<String>,
    pub enlarged: Option<EnlargedCard>,
    pub cue: Option<AudibleCue>,
    pub speech_input_degraded: bool,
}

impl fmt::Debug for FeedbackFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FeedbackFrame")
            .field("has_spoken", &self.spoken.is_some())
            .field("enlarged", &self.enlarged)
            .field("cue", &self.cue)
            .field("speech_input_degraded", &self.speech_input_degraded)
            .finish()
    }
}

/// Render multi-modal accessible feedback for a [`ScanView`].
pub fn render_view(
    view: &ScanView,
    cue: AudibleCue,
    prefs: &FeedbackPreferences,
    aliases: &CommandAliases,
    speech_input_degraded: bool,
) -> FeedbackFrame {
    let pick = aliases.primary(SelectionCommand::Pick);
    let next = aliases.primary(SelectionCommand::Next);
    let back = aliases.primary(SelectionCommand::Back);
    let stop = aliases.primary(SelectionCommand::Stop);
    let resume = aliases.primary(SelectionCommand::ResumeScan);

    let (spoken, headline, detail, hint, paused) = match view {
        ScanView::Idle => (
            "No active choices.".to_string(),
            "No choices".to_string(),
            String::new(),
            "Show choices to begin".to_string(),
            false,
        ),
        ScanView::Group {
            group_index,
            group_count,
            group,
            paused,
        } => {
            let names = summarize_group_names(group);
            let spoken = if *paused {
                format!(
                    "Scanning paused on group {} of {}: {names}. Say {resume}, {next}, or {pick}.",
                    group_index + 1,
                    group_count
                )
            } else {
                format!(
                    "Group {} of {}: {names}. {pick} to enter, {next} for next group.",
                    group_index + 1,
                    group_count
                )
            };
            let headline = format!("Group {} of {}", group_index + 1, group_count);
            let detail = names.clone();
            let hint = if *paused {
                format!("Paused | {resume} | {next} | {pick} | {stop}")
            } else {
                format!("{pick} enter | {next} | {back} | {stop}")
            };
            (spoken, headline, detail, hint, *paused)
        }
        ScanView::Item {
            group_index,
            group_count,
            item_index,
            item_count,
            item,
            paused,
            ..
        } => {
            let spoken = if *paused {
                format!(
                    "Paused on number {}, {} {}. {pick} to select, {next}, or {back}.",
                    item.number, item.label, item.role
                )
            } else {
                format!("Number {}, {} {}.", item.number, item.label, item.role)
            };
            let headline = format!("#{} {}", item.number, item.label);
            let detail = format!(
                "{} | Group {}/{} | Item {}/{}",
                item.role,
                group_index + 1,
                group_count,
                item_index + 1,
                item_count
            );
            let hint = if *paused {
                format!("Paused | {pick} | {next} | {back} | {stop}")
            } else {
                format!("{pick} | {next} | {back} | {stop}")
            };
            (spoken, headline, detail, hint, *paused)
        }
        ScanView::Confirming {
            group_index,
            group_count,
            item_index,
            item_count,
            item,
            ..
        } => {
            let spoken = format!(
                "Selected number {}, {} {}. {pick} to activate, or {back} to cancel.",
                item.number, item.label, item.role
            );
            let headline = format!("Confirm: #{} {}", item.number, item.label);
            let detail = format!(
                "{} | Group {}/{} | Item {}/{}",
                item.role,
                group_index + 1,
                group_count,
                item_index + 1,
                item_count
            );
            let hint = format!("{pick} activate | {back} cancel | {stop}");
            (spoken, headline, detail, hint, true)
        }
    };

    build_frame(
        spoken,
        headline,
        detail,
        hint,
        paused,
        cue,
        prefs,
        speech_input_degraded,
    )
}

/// Render accessible feedback for any [`ScanEffect`].
pub fn render_effect(
    effect: &ScanEffect,
    prefs: &FeedbackPreferences,
    aliases: &CommandAliases,
    speech_input_degraded: bool,
) -> FeedbackFrame {
    match effect {
        ScanEffect::Updated(view) => {
            let cue = match view {
                ScanView::Group { .. } => AudibleCue::StepGroup,
                ScanView::Item { .. } => AudibleCue::StepItem,
                ScanView::Confirming { .. } => AudibleCue::PendingConfirm,
                ScanView::Idle => AudibleCue::Paused,
            };
            render_view(view, cue, prefs, aliases, speech_input_degraded)
        }
        ScanEffect::EnteredGroup(view) => render_view(
            view,
            AudibleCue::EnterGroup,
            prefs,
            aliases,
            speech_input_degraded,
        ),
        ScanEffect::PendingConfirmation(view) => render_view(
            view,
            AudibleCue::PendingConfirm,
            prefs,
            aliases,
            speech_input_degraded,
        ),
        ScanEffect::Recovered(view) => {
            let mut frame = render_view(
                view,
                AudibleCue::Back,
                prefs,
                aliases,
                speech_input_degraded,
            );
            if let Some(spoken) = &mut frame.spoken {
                spoken.insert_str(0, "Back. ");
            }
            frame
        }
        ScanEffect::AutoPaused(view) => render_view(
            view,
            AudibleCue::Paused,
            prefs,
            aliases,
            speech_input_degraded,
        ),
        ScanEffect::PauseChanged { paused, view } => {
            let cue = if *paused {
                AudibleCue::Paused
            } else {
                AudibleCue::EnterGroup
            };
            render_view(view, cue, prefs, aliases, speech_input_degraded)
        }
        ScanEffect::Activate { item, .. } => build_frame(
            format!("Activating number {}, {}.", item.number, item.label),
            format!("Activating #{} {}", item.number, item.label),
            item.role.clone(),
            "Please wait".into(),
            false,
            AudibleCue::Activated,
            prefs,
            speech_input_degraded,
        ),
        ScanEffect::GoBack => build_frame(
            "Going back.".into(),
            "Back".into(),
            String::new(),
            "Returning to previous view".into(),
            false,
            AudibleCue::Back,
            prefs,
            speech_input_degraded,
        ),
        ScanEffect::Stopped { .. } => build_frame(
            "Stopped.".into(),
            "Stopped".into(),
            "All pending desktop actions cancelled".into(),
            "Show choices to resume".into(),
            false,
            AudibleCue::Stop,
            prefs,
            speech_input_degraded,
        ),
        ScanEffect::StaleTarget { number } => build_frame(
            format!("Choice {number} is no longer current. Show choices again."),
            format!("Choice #{number} changed"),
            "Target is out of date".into(),
            "Show choices to refresh".into(),
            false,
            AudibleCue::Error,
            prefs,
            speech_input_degraded,
        ),
        ScanEffect::NotActivatable { item } => build_frame(
            format!("I cannot activate number {}, {}.", item.number, item.label),
            format!("Cannot activate #{}", item.number),
            item.label.clone(),
            "Pick another choice".into(),
            false,
            AudibleCue::Error,
            prefs,
            speech_input_degraded,
        ),
        ScanEffect::NoChoices => build_frame(
            "No active choices. Show choices first.".into(),
            "No choices".into(),
            String::new(),
            "Show choices to begin".into(),
            false,
            AudibleCue::Error,
            prefs,
            speech_input_degraded,
        ),
    }
}

/// Render accessible feedback for a verified action outcome from the worker.
pub fn render_outcome(
    outcome: Outcome,
    prefs: &FeedbackPreferences,
    speech_input_degraded: bool,
) -> FeedbackFrame {
    let (spoken, headline, detail, cue) = match outcome {
        Outcome::Done => ("Done.", "Done", "Action verified", AudibleCue::Activated),
        Outcome::Unchanged => (
            "Nothing changed.",
            "Nothing changed",
            "Control did not change state",
            AudibleCue::Paused,
        ),
        Outcome::TargetChanged => (
            "That moved. Show choices again.",
            "Target moved",
            "Choices were refreshed",
            AudibleCue::Error,
        ),
        Outcome::Blocked => (
            "I could not use that control. Show choices again.",
            "Blocked",
            "Control refused activation",
            AudibleCue::Error,
        ),
        Outcome::Uncertain => (
            "I could not verify the result. Check before trying again.",
            "Unverified",
            "Not retried automatically",
            AudibleCue::Error,
        ),
    };
    build_frame(
        spoken.into(),
        headline.into(),
        detail.into(),
        "Show choices when ready".into(),
        false,
        cue,
        prefs,
        speech_input_degraded,
    )
}

/// Render the accessible alert when the speech recognition engine fails. The
/// active choices are kept; the operator picks up where they left off once
/// recognition recovers.
pub fn render_degraded_stt(reason: &str, prefs: &FeedbackPreferences) -> FeedbackFrame {
    let safe_reason = sanitize_text(reason, 64);
    let spoken = prefs.speech.then(|| {
        format!(
            "Speech recognition is unavailable ({safe_reason}). Your choices are kept until it is back."
        )
    });
    let enlarged = prefs.enlarged_text.then(|| EnlargedCard {
        headline: "Speech recognition unavailable".into(),
        detail: "Your choices are kept until it is back".into(),
        hint: safe_reason,
        scale_pt: prefs.text_scale_pt,
        high_contrast: prefs.high_contrast,
        paused: false,
    });
    FeedbackFrame {
        spoken,
        enlarged,
        cue: prefs.audible_cues.then_some(AudibleCue::Error),
        speech_input_degraded: true,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_frame(
    spoken: String,
    headline: String,
    detail: String,
    hint: String,
    paused: bool,
    cue: AudibleCue,
    prefs: &FeedbackPreferences,
    speech_input_degraded: bool,
) -> FeedbackFrame {
    let spoken = prefs.speech.then(|| redact_text(&spoken));
    let enlarged = prefs.enlarged_text.then(|| EnlargedCard {
        headline: redact_text(&headline),
        detail: redact_text(&detail),
        hint: redact_text(&hint),
        scale_pt: prefs.text_scale_pt,
        high_contrast: prefs.high_contrast,
        paused,
    });
    FeedbackFrame {
        spoken,
        enlarged,
        cue: prefs.audible_cues.then_some(cue),
        speech_input_degraded,
    }
}

fn summarize_group_names(group: &ScanGroup) -> String {
    let labels: Vec<&str> = group.items.iter().map(|i| i.label.as_str()).collect();
    labels.join(", ")
}

fn truncate_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(limit.saturating_sub(3)).collect();
    out.push_str("...");
    out
}
