//! Intentional local readback. Orca owns continuous focus announcements.
//! A repeated focus event never speaks or advances a bookmark. Only an
//! explicit request can read app text, and only completed output advances it.
mod output;
mod passage;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::time::Duration;

use ghost_core::redact::redact_text;
use serde::{Deserialize, Serialize};
use tokio::time::{Instant, timeout};
use tokio_util::sync::CancellationToken;

use super::atspi::Failure;
use crate::daemon::Daemon;
use output::{Channels, Live, Output};
use passage::{Chunk, Position};

const HELP: &str = "Say where am I, what changed, read text, read screen, what changed on screen, read selection, read headings or read links. Say next or previous with line, sentence, paragraph or heading. Say spell that, repeat, slower, normal speed, pause reading or resume reading. Say visual only, audio only or both outputs. Orca handles automatic focus announcements.";

/// Short-lived worker response. Never send this to the event bus or to chat.
/// None means unknown, distinct from an empty string or a count of zero.
#[derive(Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Document {
    pub(super) context: String,
    pub(super) role: String,
    pub(super) name: String,
    pub(super) state: String,
    pub(super) actions: String,
    pub(super) masked: bool,
    pub(super) value: Option<String>,
    pub(super) text: Option<String>,
    pub(super) caret: Option<usize>,
    pub(super) selection: Option<String>,
    pub(super) headings: Vec<String>,
    pub(super) links: Option<i32>,
}

impl std::fmt::Debug for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Document(..)")
    }
}

impl Document {
    // The daemon holds the vault redactor. Check *before* chunking or
    // spelling, so splitting a word cannot defeat the redactor.
    fn protect(&mut self) {
        if self.masked {
            *self = Self {
                context: std::mem::take(&mut self.context),
                role: "Protected field".into(),
                masked: true,
                ..Self::default()
            };
            return;
        }
        for part in [
            &mut self.role,
            &mut self.name,
            &mut self.state,
            &mut self.actions,
        ]
        .into_iter()
        .chain(&mut self.value)
        .chain(&mut self.selection)
        .chain(&mut self.headings)
        {
            *part = redact_text(part);
        }
        if let Some(text) = &mut self.text {
            let safe = redact_text(text);
            if safe != *text {
                self.caret = None;
                self.selection = None;
                *text = safe;
            }
        }
    }

    fn summary(&self) -> String {
        if self.masked {
            return "Protected field. Its contents are hidden.".into();
        }
        let mut parts = vec![self.name.clone(), self.role.clone(), self.state.clone()];
        if let Some(value) = &self.value {
            parts.push(format!("Value {value}"));
        }
        if !self.actions.is_empty() {
            parts.push(format!("Available actions include {}", self.actions));
        }
        if let Some(n) = self.links {
            parts.push(format!("Links, {n}"));
        }
        parts.retain(|p| !p.is_empty());
        format!("Focus summary. {}.", parts.join(". "))
    }

    fn changes(&self, previous: Option<&Self>) -> String {
        let Some(old) = previous else {
            return format!("This is my first look. {}", self.summary());
        };
        if old.context != self.context {
            return format!("Focus moved. {}", self.summary());
        }
        if old == self {
            return "No change detected here.".into();
        }
        let mut changes = vec![];
        if old.text != self.text {
            changes.push("Text changed.");
        }
        if old.selection != self.selection || old.caret != self.caret {
            changes.push("Selection or caret changed.");
        }
        if old.headings != self.headings {
            changes.push("Headings changed.");
        }
        if old.summary() != self.summary() {
            changes.push("Control changed.");
        }
        format!("{} {}", changes.join(" "), self.summary())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Line,
    Paragraph,
    Sentence,
    Heading,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Screen { changes: bool },
    Where,
    Changes,
    Help,
    Text,
    Selection,
    Headings,
    Links,
    Move(Unit, i8),
    Repeat,
    Spell,
    Slower,
    Normal,
    Pause,
    Resume,
    Audio,
    Visual,
    Both,
}

/// Accept only whole phrases normalized by the coordinator.
pub fn parse(core: &str) -> Option<Command> {
    use Command::*;
    Some(match core {
        "read screen" | "read the screen" => Screen { changes: false },
        "what changed on screen" | "what changed on the screen" => Screen { changes: true },
        "where am i" => Where,
        "what changed" | "what just changed" => Changes,
        "reading help" | "reader help" | "help reading" => Help,
        "read"
        | "read this"
        | "read text"
        | "read the text"
        | "read exact text"
        | "read from the start" => Text,
        "read selection" | "read the selection" | "read selected text" => Selection,
        "headings" | "read headings" | "list headings" => Headings,
        "read links" | "how many links" => Links,
        "repeat" | "repeat that" => Repeat,
        "spell" | "spell that" | "spell it" => Spell,
        "slower" | "read slower" => Slower,
        "normal speed" => Normal,
        "pause" | "pause reading" => Pause,
        "resume" | "resume reading" | "continue reading" => Resume,
        "audio only" | "speech on" => Audio,
        "visual only" | "speech off" | "mute speech" => Visual,
        "both outputs" | "show and speak" => Both,
        _ => {
            let (direction, unit) = core.split_once(' ')?;
            let step = match direction {
                "read" | "current" => 0,
                "next" => 1,
                "previous" => -1,
                _ => return None,
            };
            let unit = match unit.strip_prefix("the ").unwrap_or(unit) {
                "line" => Unit::Line,
                "paragraph" => Unit::Paragraph,
                "sentence" => Unit::Sentence,
                "heading" => Unit::Heading,
                _ => return None,
            };
            Move(unit, step)
        }
    })
}

struct Place {
    doc: Document,
    seen: Instant,
    position: Position,
    pending: VecDeque<Chunk>,
    last: Option<Chunk>,
}

#[derive(Default)]
struct Session {
    places: VecDeque<Place>,
    channels: Channels,
    slow: bool,
    last_focus: Option<Instant>,
}

#[derive(Default)]
pub struct Reader {
    session: Session,
    status: Option<zbus::Connection>,
}

impl Reader {
    pub(super) fn clear_status(&mut self) {
        self.status = None;
    }

    pub fn clear(&mut self) {
        self.session.places.clear();
        self.session.last_focus = None;
        self.status = None;
    }

    pub async fn run(
        &mut self,
        command: Command,
        source: impl Future<Output = Result<Document, Failure>>,
        d: &Daemon,
        cancel: &CancellationToken,
    ) -> bool {
        if command == Command::Audio {
            self.status = None;
        }
        let mut output = Live {
            d,
            status: self.status.take(),
        };
        let delivered = tokio::select! {
            biased;
            _ = cancel.cancelled() => false,
            result = self.session.run(command, source, &mut output) => result,
        };
        if delivered {
            self.status = output.status;
        }
        delivered
    }

    /// Desktop menus use the same output preference and completion contract.
    pub async fn say(&mut self, line: &str, d: &Daemon, cancel: &CancellationToken) -> bool {
        let mut output = Live {
            d,
            status: self.status.take(),
        };
        let safe = redact_text(line);
        let delivered = tokio::select! {
            biased;
            _ = cancel.cancelled() => false,
            result = self.session.say(&safe, &mut output) => result,
        };
        if delivered {
            self.status = output.status;
        }
        delivered
    }
}

impl Session {
    async fn say(&self, line: &str, output: &mut impl Output) -> bool {
        output.deliver(line, self.channels, self.slow).await
    }

    async fn run(
        &mut self,
        command: Command,
        source: impl Future<Output = Result<Document, Failure>>,
        output: &mut impl Output,
    ) -> bool {
        use Command::*;
        // These controls must work even when the worker cannot start.
        let local = match command {
            Screen { .. } => Some("I need a current screen image. Say check desktop access."),
            Help => Some(HELP),
            Pause => Some("Paused. Say resume reading to continue."),
            Slower | Normal => {
                self.slow = command == Slower;
                Some(if self.slow {
                    "Reading more slowly."
                } else {
                    "Normal speed."
                })
            }
            Audio | Visual | Both => {
                let (channels, line) = match command {
                    Audio => (Channels::Audio, "Speech on."),
                    Visual => (
                        Channels::Visual,
                        "Speech off. Say speech on to hear me again.",
                    ),
                    _ => (Channels::Both, "Speech and enlarged text on."),
                };
                self.channels = channels;
                Some(line)
            }
            _ => None,
        };
        if let Some(line) = local {
            return self.say(line, output).await;
        }

        let mut doc = match timeout(Duration::from_secs(3), source).await {
            Ok(Ok(doc)) => doc,
            Ok(Err(e)) => return self.say(&e.to_string(), output).await,
            Err(_) => {
                return self
                    .say("The app took too long. Say read text to try again.", output)
                    .await;
            }
        };
        doc.protect();
        self.places
            .retain(|p| p.seen.elapsed() < Duration::from_secs(300));
        let previous = self.places.front();
        // Coalesce a burst only after a successful announcement of this
        // identical focus. Explicit Repeat and changed state always get through.
        if command == Where
            && previous.is_some_and(|p| p.doc == doc)
            && self
                .last_focus
                .is_some_and(|t| t.elapsed() < Duration::from_millis(350))
        {
            return true;
        }
        self.last_focus = None;
        let changes = (command == Changes).then(|| doc.changes(previous.map(|p| &p.doc)));
        let prior = self
            .places
            .iter()
            .position(|p| p.doc.context == doc.context)
            .and_then(|index| self.places.remove(index));
        let changed = prior.as_ref().is_some_and(|p| p.doc != doc);
        let mut place = prior.filter(|_| !changed).unwrap_or_else(|| Place {
            position: Position::new(&doc),
            doc,
            seen: Instant::now(),
            pending: VecDeque::new(),
            last: None,
        });
        place.seen = Instant::now();
        self.places.push_front(place);
        self.places.truncate(8);
        let place = self.places.front_mut().unwrap();
        let doc = &place.doc;
        if let Some(line) = changes {
            return self.say(&line, output).await;
        }
        if command == Where || doc.masked {
            let line = doc.summary();
            let delivered = self.say(&line, output).await;
            if delivered && command == Where {
                self.last_focus = Some(Instant::now());
            }
            return delivered;
        }
        if changed && matches!(command, Resume | Repeat | Spell | Move(_, -1 | 1)) {
            return self
                .say(
                    "The document changed. Say read text to start again.",
                    output,
                )
                .await;
        }
        if command == Links {
            let line = doc.links.map_or_else(
                || "Link count unavailable.".into(),
                |n| format!("Links, {n}."),
            );
            return self.say(&line, output).await;
        }
        if matches!(command, Repeat | Spell) {
            let line = place.last.as_ref().or_else(|| place.pending.front());
            let line = if command == Repeat {
                Some(line.map_or_else(|| doc.summary(), Chunk::line))
            } else {
                passage::spell(doc, line)
            };
            return self
                .say(line.as_deref().unwrap_or("Say read text first."), output)
                .await;
        }
        if command != Resume {
            match passage::plan(doc, place.position, command) {
                Ok(chunks) => place.pending = chunks,
                Err(reason) => return self.say(reason, output).await,
            }
        }
        if place.pending.is_empty() {
            return self
                .say("No reading left here. Say read text to start.", output)
                .await;
        }
        // No pop before the await. Dropping this future mid-utterance
        // replays at most one short chunk on a revalidated resume.
        while let Some(chunk) = place.pending.front() {
            if !output
                .deliver(&chunk.line(), self.channels, self.slow)
                .await
            {
                return false;
            }
            place.position = chunk.position;
            place.last = place.pending.pop_front();
        }
        true
    }
}
