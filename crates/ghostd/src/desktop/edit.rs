//! One synchronous sequence of AT-SPI operations in the desktop worker.
//! Positions are Unicode scalar offsets throughout. Only InsertText's length
//! and Rust string slices use bytes. Dropping the future stops the sequence.
//! After dispatch, a lost reply or missing evidence always means Uncertain.

mod spoken;
#[cfg(test)]
mod tests;

use std::ops::Range;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::{ZeroizeOnDrop, Zeroizing};

pub use spoken::parse;

pub(super) const DOCUMENT_LIMIT: usize = 24_000;
const EDIT_BYTES: usize = 4096;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ZeroizeOnDrop)]
#[serde(deny_unknown_fields)]
pub enum Command {
    Insert(String),
    Change {
        find: String,
        occurrence: Option<usize>,
        replacement: String,
    },
    Undo,
    ReadBack,
    Instructions,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ZeroizeOnDrop)]
pub enum Outcome {
    Done,
    Undone,
    ReadBack(String),
    Ambiguous(String),
    Missing,
    Unchanged,
    Changed,
    NoEdit,
    Blocked,
    Composing,
    Instructions,
    Uncertain,
}

/// No document or application text on the socket except explicitly requested
/// readback and short contexts for resolving a repeated phrase.
#[derive(Default)]
pub struct History(Option<Confirmed>);

impl History {
    /// True until an edit is confirmed. Undo and read back follow the
    /// writer that holds the last confirmed edit.
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }
}

struct Confirmed {
    target: Target,
    epoch: u64,
    caret: usize,
    original_caret: usize,
    digest: [u8; 32],
    range: Range<usize>,
    removed: Zeroizing<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Target {
    pub session: String,
    pub window: String,
    pub modal: Option<String>,
    pub object: crate::dictation::focus::Node,
    pub role: u32,
    pub multiline: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Snapshot {
    pub target: Target,
    pub epoch: u64,
    pub text: Zeroizing<String>,
    pub caret: usize,
    pub selection: Option<Range<usize>>,
}

pub(super) enum Step<'a> {
    Insert(usize, &'a str),
    Delete(Range<usize>),
    Caret(usize),
}

pub(super) trait Editor {
    async fn snapshot(&mut self, expected: Option<&Target>) -> Result<Snapshot, Outcome>;
    async fn apply(&mut self, before: &Snapshot, step: &Step<'_>) -> bool;
}

fn byte(text: &str, offset: usize) -> usize {
    text.char_indices()
        .nth(offset)
        .map_or(text.len(), |(i, _)| i)
}

impl Snapshot {
    fn slice(&self, range: &Range<usize>) -> &str {
        &self.text[byte(&self.text, range.start)..byte(&self.text, range.end)]
    }

    fn digest(&self) -> [u8; 32] {
        Sha256::digest(self.text.as_bytes()).into()
    }

    fn confirms(&self, edit: &Confirmed) -> bool {
        self.target == edit.target
            && self.epoch == edit.epoch
            && self.caret == edit.caret
            && self.selection.is_none()
            && self.digest() == edit.digest
    }

    // GTK Entry leaves marks at an insertion point in place. TextView
    // advances them. Accept either gravity, but no unrelated cursor motion.
    fn follows(&self, before: &Self, step: &Step<'_>) -> bool {
        if self.target != before.target {
            return false;
        }
        let mut expected = before.text.clone();
        let (range, replacement) = match step {
            Step::Caret(offset) => {
                return self.text == expected && self.caret == *offset && self.selection.is_none();
            }
            Step::Insert(at, text) => (*at..*at, *text),
            Step::Delete(range) => (range.clone(), ""),
        };
        expected.replace_range(
            byte(&before.text, range.start)..byte(&before.text, range.end),
            replacement,
        );
        if self.text != expected {
            return false;
        }
        let added = replacement.chars().count();
        let moved = |old: usize, new: usize| {
            if old < range.start {
                new == old
            } else if old > range.end {
                new == old - range.len() + added
            } else {
                new == range.start || new == range.start + added
            }
        };
        moved(before.caret, self.caret)
            && match (&before.selection, &self.selection) {
                (None, None) => true,
                (Some(old), Some(new)) => moved(old.start, new.start) && moved(old.end, new.end),
                (Some(old), None) => moved(old.start, self.caret) && moved(old.end, self.caret),
                _ => false,
            }
    }
}

async fn verified(
    editor: &mut impl Editor,
    before: &Snapshot,
    step: Step<'_>,
) -> Result<Snapshot, Outcome> {
    if editor.apply(before, &step).await
        && let Ok(after) = editor.snapshot(Some(&before.target)).await
        && after.follows(before, &step)
    {
        return Ok(after);
    }
    Err(Outcome::Uncertain)
}

impl History {
    pub(super) async fn run(&mut self, editor: &mut impl Editor, command: Command) -> Outcome {
        match self.execute(editor, &command).await {
            Ok(outcome) | Err(outcome) => outcome,
        }
    }

    async fn execute(
        &mut self,
        editor: &mut impl Editor,
        command: &Command,
    ) -> Result<Outcome, Outcome> {
        if *command == Command::Instructions {
            return Ok(Outcome::Instructions);
        }
        let expected = match command {
            Command::Undo | Command::ReadBack => {
                Some(&self.0.as_ref().ok_or(Outcome::NoEdit)?.target)
            }
            _ => None,
        };
        let before = editor.snapshot(expected).await?;
        let (range, replacement, caret) = match command {
            Command::Insert(text) => (
                before
                    .selection
                    .clone()
                    .unwrap_or(before.caret..before.caret),
                text.as_str(),
                None,
            ),
            Command::Change {
                find,
                occurrence,
                replacement,
            } => {
                let range = spoken::locate(&before.text, find, *occurrence)?;
                if before.selection.as_ref().is_some_and(|s| *s != range) {
                    return Err(Outcome::Changed);
                }
                (range, replacement.as_str(), None)
            }
            Command::Undo | Command::ReadBack => {
                let last = self.0.as_ref().ok_or(Outcome::NoEdit)?;
                if !before.confirms(last) {
                    self.0 = None;
                    return Err(Outcome::Changed);
                }
                if *command == Command::ReadBack {
                    return Ok(Outcome::ReadBack(before.slice(&last.range).to_owned()));
                }
                (
                    last.range.clone(),
                    last.removed.as_str(),
                    Some(last.original_caret),
                )
            }
            Command::Instructions => unreachable!(),
        };
        let undo = *command == Command::Undo;
        let removed = Zeroizing::new(before.slice(&range).to_owned());
        let inserted = range.start..range.start + replacement.chars().count();
        // Never let an editor's automatic select-all on focus erase a draft.
        if (!undo && (replacement.is_empty() || (!range.is_empty() && removed == before.text)))
            || replacement.len() > EDIT_BYTES
            || removed.len() > EDIT_BYTES
            || before.text.chars().count() + inserted.len() > DOCUMENT_LIMIT
            || replacement
                .chars()
                .chain(removed.chars())
                .any(|c| c.is_control() && !(before.target.multiline && matches!(c, '\n' | '\t')))
        {
            return Err(Outcome::Blocked);
        }
        if removed.as_str() == replacement {
            return Ok(Outcome::Unchanged);
        }

        // Resolve the range once. Never search again after an offset change.
        let replacement = Zeroizing::new(replacement.to_owned());
        let mut current = editor.snapshot(Some(&before.target)).await?;
        if current != before {
            return Err(Outcome::Changed);
        }
        self.0 = None;
        // Insert *after* the original. A failed insertion leaves its source
        // intact. Only an exact intermediate image authorizes deletion.
        if !replacement.is_empty() {
            current = verified(editor, &current, Step::Insert(range.end, &replacement)).await?;
        }
        if !range.is_empty() {
            current = verified(editor, &current, Step::Delete(range)).await?;
        }
        let caret = caret.unwrap_or(inserted.end);
        if current.caret != caret || current.selection.is_some() {
            current = verified(editor, &current, Step::Caret(caret)).await?;
        }
        if undo {
            return Ok(Outcome::Undone);
        }
        self.0 = Some(Confirmed {
            digest: current.digest(),
            target: current.target,
            epoch: current.epoch,
            caret: current.caret,
            original_caret: before.caret,
            range: inserted,
            removed,
        });
        Ok(Outcome::Done)
    }
}
