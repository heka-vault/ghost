//! How Ghost Desktop delivers an answer.

use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::{Action, Controls, Feedback, Reply, normalize, route};
use crate::daemon::{Daemon, lock};
use crate::desktop::{seat, world::DrawnKind};
use crate::wake::Utterance;

pub const READ_ANSWERS_ALOUD: &str = "GHOST_DESKTOP_READ_ANSWERS_ALOUD";
pub(in crate::desktop) const MAX_TEXT: usize = 3000;
pub(in crate::desktop) const MAX_ITEMS: usize = 32;

#[derive(Default)]
pub enum Kind {
    VisibleSuccess,
    Question,
    #[default]
    Note,
    Answer,
    Receipt,
    Applications,
    /// Arrow tail and tip, in surface-local logical coordinates.
    Point([[u16; 2]; 2]),
    /// Opposite corners of each item, in surface-local logical coordinates.
    Items(Vec<[[u16; 2]; 2]>),
    /// The coordinator matched the request to the pending question.
    Resolved(Box<Kind>),
}

impl Kind {
    pub fn resolved(self) -> Self {
        match self {
            Self::Resolved(_) => self,
            kind => Self::Resolved(Box::new(kind)),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub enum Drawing {
    Begin,
    Dismiss,
    Resolve,
    Show {
        kind: DrawnKind,
        text: String,
        geometry: Vec<[[u16; 2]; 2]>,
        lifetime_ms: u32,
    },
}

// The worker protocol's Debug path can report the operation, never its words.
impl std::fmt::Debug for Drawing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Begin => "Begin",
            Self::Dismiss => "Dismiss",
            Self::Resolve => "Resolve",
            Self::Show { .. } => "Show",
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum Control {
    Dismiss,
    SetVoice(bool),
    Read,
}

pub(super) enum Turn {
    Reply,
    Control(Control),
    Stopped,
}

pub(super) fn command(core: &str) -> Option<Control> {
    Some(match core {
        "dismiss that" | "clear that" | "got it" => Control::Dismiss,
        "read answers aloud" => Control::SetVoice(true),
        "stop reading answers aloud" => Control::SetVoice(false),
        "read it aloud" => Control::Read,
        _ => return None,
    })
}

/// Keep Stop local even while the worker waits for a committed drawing.
/// Other requests stay in order for the desk loop.
pub(super) async fn finish(
    work: impl Future<Output = ()>,
    rx: &mut mpsc::Receiver<Utterance>,
    deferred: &mut VecDeque<Utterance>,
    playback: Option<&CancellationToken>,
) -> bool {
    tokio::pin!(work);
    loop {
        tokio::select! {
            biased;
            _ = &mut work => return true,
            incoming = rx.recv() => {
                let Some(incoming) = incoming else {
                    work.as_mut().await;
                    return true;
                };
                match route(&incoming.words, None) {
                    // The pause cuts an answer short as Stop does.
                    Action::Stop(_) | Action::Pause => {
                        deferred.clear();
                        deferred.push_back(incoming);
                        return false;
                    }
                    Action::Quiet => {
                        if let Some(playback) = playback {
                            playback.cancel();
                        }
                    }
                    _ => {
                        if let Some(playback) = playback
                            && matches!(
                                command(&normalize(&super::desk::strip_address(&incoming.words))),
                                Some(Control::SetVoice(false))
                            )
                        {
                            playback.cancel();
                        }
                        deferred.push_back(incoming);
                    }
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Session {
    last: Option<Zeroizing<String>>,
    transient_until: Option<Instant>,
    question: bool,
}

impl Session {
    pub(super) async fn begin(&mut self, controls: &mut dyn Controls) {
        if self
            .transient_until
            .take()
            .is_some_and(|end| end > Instant::now())
        {
            controls.seat(seat::Request::Answer(Drawing::Begin)).await;
        }
    }

    pub(super) fn stopped(&mut self, receipt: bool) {
        // Matches STOP_RECEIPT_MS in the compositor protocol.
        self.transient_until = receipt.then(|| Instant::now() + Duration::from_millis(1200));
        self.question = false;
    }

    pub(super) async fn dismiss(&mut self, controls: &mut dyn Controls) {
        controls.seat(seat::Request::Answer(Drawing::Dismiss)).await;
        self.stopped(false);
    }

    /// The seat's only answer sink. The original line is also the readback
    /// and the optional speech, even when the visual answer is a set of marks.
    pub(super) async fn deliver(
        &mut self,
        reply: Reply,
        turn: Turn,
        seat: &mut dyn Controls,
        speech: &mut dyn Feedback,
        daemon: &Daemon,
        playback: &CancellationToken,
    ) {
        let mut line = Zeroizing::new(reply.line);
        let (mut kind, resolved) = match reply.kind {
            Kind::Resolved(kind) => (*kind, true),
            kind => (kind, false),
        };
        let mut force = false;
        match turn {
            Turn::Control(Control::Read) => {
                if let Some(last) = &self.last {
                    line = last.clone();
                    force = true;
                    kind = Kind::VisibleSuccess;
                } else {
                    line = Zeroizing::new("There isn't an answer to read yet.".into());
                    kind = Kind::Note;
                    force = true;
                }
            }
            Turn::Control(Control::SetVoice(enabled)) => {
                (line, kind) = match set_voice(daemon, enabled) {
                    Ok(()) => (
                        Zeroizing::new(if enabled {
                            "Reading desktop answers aloud.".into()
                        } else {
                            "Desktop answers will appear on screen.".into()
                        }),
                        Kind::Receipt,
                    ),
                    Err(_) => (
                        Zeroizing::new("I couldn't save the desktop voice setting.".into()),
                        Kind::Note,
                    ),
                };
            }
            Turn::Reply if !line.trim().is_empty() => {
                self.last = Some(line.clone());
            }
            _ => {}
        }
        if !matches!(turn, Turn::Stopped)
            && !matches!(turn, Turn::Control(Control::Read) if matches!(kind, Kind::VisibleSuccess))
        {
            if self.question && resolved && matches!(turn, Turn::Reply) {
                seat.seat(seat::Request::Answer(Drawing::Resolve)).await;
                self.question = false;
            }
            if let Some(drawing) = drawing(kind, &line) {
                let Drawing::Show { lifetime_ms, .. } = &drawing else {
                    unreachable!()
                };
                let lifetime_ms = *lifetime_ms;
                seat.seat(seat::Request::Answer(drawing)).await;
                if lifetime_ms == 0 {
                    self.question = true;
                } else {
                    self.transient_until =
                        Some(Instant::now() + Duration::from_millis(u64::from(lifetime_ms)));
                }
            }
        }
        let speaking = force || lock(&daemon.cfg).desktop_read_answers_aloud;
        if speaking && !playback.is_cancelled() && !line.trim().is_empty() {
            speech.say(&line, daemon, playback).await;
        }
    }
}

fn set_voice(daemon: &Daemon, enabled: bool) -> std::io::Result<()> {
    let mut config = lock(&daemon.cfg);
    let value = if enabled { "1" } else { "0" };
    ghost_core::envfile::update_env(
        &config.settings_path,
        &BTreeMap::from([(READ_ANSWERS_ALOUD.to_string(), Some(value.to_string()))]),
        0o600,
    )?;
    config.desktop_read_answers_aloud = enabled;
    lock(&daemon.environ).insert(READ_ANSWERS_ALOUD.into(), value.into());
    Ok(())
}

fn drawing(kind: Kind, line: &str) -> Option<Drawing> {
    let (kind, geometry) = match kind {
        Kind::Resolved(kind) => return drawing(*kind, line),
        Kind::VisibleSuccess => return None,
        Kind::Question => (DrawnKind::Question, Vec::new()),
        Kind::Note => (DrawnKind::Note, Vec::new()),
        Kind::Answer => (DrawnKind::Answer, Vec::new()),
        Kind::Receipt => (DrawnKind::Receipt, Vec::new()),
        Kind::Applications => (DrawnKind::Applications, Vec::new()),
        Kind::Point(points) => (DrawnKind::Point, vec![points]),
        Kind::Items(items) => (DrawnKind::Items, items),
    };
    let text = plain_text(line);
    if text.is_empty()
        && geometry.is_empty()
        && !matches!(kind, DrawnKind::Applications | DrawnKind::Items)
    {
        return None;
    }
    let length = text.chars().count().min(400) as u32;
    let lifetime_ms = match kind {
        DrawnKind::Question => 0,
        DrawnKind::Receipt => (2300 + 32 * length).min(6500),
        DrawnKind::Note => (3000 + 38 * length).min(12_000),
        DrawnKind::Applications | DrawnKind::Point => 3900,
        DrawnKind::Answer | DrawnKind::Items => (4200 + 40 * length).min(18_000),
    };
    Some(Drawing::Show {
        kind,
        text,
        geometry,
        lifetime_ms,
    })
}

fn plain_text(line: &str) -> String {
    let mut plain = String::new();
    for ch in line
        .trim()
        .chars()
        .filter(|ch| *ch == '\n' || !ch.is_control())
    {
        if plain.len() + ch.len_utf8() > MAX_TEXT {
            break;
        }
        plain.push(ch);
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longer_notes_last_longer_and_questions_wait() {
        fn length(kind: Kind, text: &str) -> u32 {
            let Some(Drawing::Show { lifetime_ms, .. }) = drawing(kind, text) else {
                panic!("expected a drawing for {text}");
            };
            lifetime_ms
        }
        for (text, expected) in [("Short note.", 3418), ("A somewhat longer note.", 3874)] {
            assert_eq!(length(Kind::Note, text), expected, "{text}");
        }
        assert_eq!(length(Kind::Question, "Which draft?"), 0);
        assert!(drawing(Kind::VisibleSuccess, "The edit is visible.").is_none());
    }

    #[test]
    fn a_display_literal_is_utf8_and_has_no_control_sequences() {
        let line = format!("  {}\u{1b}\0\n\n fixture  ", "é".repeat(MAX_TEXT));
        let text = plain_text(&line);
        assert_eq!(text, "é".repeat(MAX_TEXT / 2));
        assert_eq!(plain_text("  first\0\nsecond  "), "first\nsecond");
    }
}
