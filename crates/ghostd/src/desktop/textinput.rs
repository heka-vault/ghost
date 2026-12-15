//! Worker-local keyboard editor. Keys go to the seat, so every operation
//! needs both a still-current field and independent evidence of its effect.
//! No app strings cross the worker boundary except through edit::History.
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use super::edit::{Command, Editor, History, Outcome, Snapshot, Step, Target};

pub(super) mod screen;
#[cfg(test)]
mod tests;

const LIMIT: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Key {
    Left,
    Right,
    Backspace,
}

/// One exclusive, already granted seat. Check the focus lease and Stop
/// between events. A false reply includes partial or unanswered delivery.
/// Preflight complete runs. Unicode composition must be a single scalar
/// transaction (Ctrl+Shift+U, release, hex, Space), never Return or paste.
/// release_all must synchronously release or revoke even on future drop.
pub(super) trait Keyboard {
    async fn type_text(&mut self, literal: &str) -> bool;
    async fn press(&mut self, key: Key) -> bool;
    fn release_all(&mut self);
}

/// Revalidate the pinned window, modal, document and field before reading.
/// Only a positively identified public, writable, focused plain field may
/// return Ok. Reject unknown protection, composition, clipped text, missing
/// caret and ambiguous identity. Wait for a fresh observation after input.
/// Epoch tracks changes to the field, not frames or caret blink cycles.
pub(super) trait Evidence {
    async fn read(&mut self, target: &Target) -> Result<Snapshot, Outcome>;
}

struct Writer<'a, K: Keyboard, E> {
    keyboard: &'a mut K,
    evidence: &'a mut E,
    target: &'a Target,
    unicode: bool,
}

impl<K: Keyboard, E> Drop for Writer<'_, K, E> {
    fn drop(&mut self) {
        self.keyboard.release_all();
    }
}

// One arrow/backspace must mean one scalar. Keep this prototype to simple
// left-to-right text. Combining sequences, bidi and embedded objects need
// a grapheme-aware adapter. Never strip or transliterate a requested edit.
fn simple(c: char) -> bool {
    matches!(c, ' '..='~' | 'À'..='ÿ' | '一'..='鿿' | '😀'..='🙏')
}

pub(super) async fn run(
    history: &mut History,
    keyboard: &mut impl Keyboard,
    evidence: &mut impl Evidence,
    target: &Target,
    unicode: bool,
    command: Command,
    cancel: &CancellationToken,
) -> Outcome {
    let mut writer = Writer {
        keyboard,
        evidence,
        target,
        unicode,
    };
    let valid = |s: &str| {
        s.chars().count() <= 128 && s.chars().all(|c| simple(c) && (unicode || c.is_ascii()))
    };
    match &command {
        Command::Insert(s) if !valid(s) => return Outcome::Blocked,
        Command::Change {
            find, replacement, ..
        } if !valid(find) || !valid(replacement) => return Outcome::Blocked,
        _ => {}
    }
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Outcome::Uncertain,
        result = tokio::time::timeout(Duration::from_secs(20), history.run(&mut writer, command)) =>
            result.unwrap_or(Outcome::Uncertain),
    }
}

impl<K: Keyboard, E: Evidence> Writer<'_, K, E> {
    async fn verify(&mut self, expected: &mut Snapshot) -> bool {
        let Ok(now) = self.snapshot(Some(&expected.target)).await else {
            return false;
        };
        expected.epoch = now.epoch;
        *expected == now
    }

    async fn position(&mut self, image: &mut Snapshot, caret: usize) -> bool {
        if caret > image.text.chars().count() {
            return false;
        }
        if image.caret == caret {
            return true;
        }
        let key = if image.caret < caret {
            Key::Right
        } else {
            Key::Left
        };
        for _ in 0..image.caret.abs_diff(caret) {
            if !self.keyboard.press(key).await {
                return false;
            }
        }
        image.caret = caret;
        self.verify(image).await
    }

    async fn insert(&mut self, image: &mut Snapshot, text: &str) -> bool {
        let mut rest = text;
        while let Some(first) = rest.chars().next() {
            // Check every Unicode commit before starting another composition.
            let len = if first.is_ascii() {
                rest.find(|c: char| !c.is_ascii()).unwrap_or(rest.len())
            } else {
                first.len_utf8()
            };
            let (part, tail) = rest.split_at(len);
            if !self.keyboard.type_text(part).await {
                return false;
            }
            let byte = image
                .text
                .char_indices()
                .nth(image.caret)
                .map_or(image.text.len(), |(i, _)| i);
            image.text.insert_str(byte, part);
            image.caret += part.chars().count();
            if !self.verify(image).await {
                return false;
            }
            rest = tail;
        }
        true
    }
}

impl<K: Keyboard, E: Evidence> Editor for Writer<'_, K, E> {
    async fn snapshot(&mut self, expected: Option<&Target>) -> Result<Snapshot, Outcome> {
        if expected.is_some_and(|old| old != self.target) {
            return Err(Outcome::Changed);
        }
        if !matches!(self.target.role, 61 | 79) {
            return Err(Outcome::Blocked);
        }
        let s = self.evidence.read(self.target).await?;
        if s.target != *self.target {
            return Err(Outcome::Changed);
        }
        if s.selection.is_some()
            || s.text.chars().count() > LIMIT
            || s.caret > s.text.chars().count()
            || !s.text.chars().all(simple)
            || (!s.text.is_empty() && s.text.chars().all(|c| c == '*'))
        {
            return Err(Outcome::Blocked);
        }
        Ok(s)
    }

    async fn apply(&mut self, before: &Snapshot, step: &Step<'_>) -> bool {
        if !self
            .snapshot(Some(&before.target))
            .await
            .is_ok_and(|s| s == *before)
        {
            return false;
        }
        let mut image = before.clone();
        // History inserts after the source, verifies, then deletes the source.
        // Emulate the original editor's caret gravity between those steps.
        let caret = match step {
            Step::Caret(at) => *at,
            Step::Insert(at, text) => {
                let added = text.chars().count();
                if added > 128
                    || added + image.text.chars().count() > LIMIT
                    || !text
                        .chars()
                        .all(|c| simple(c) && (self.unicode || c.is_ascii()))
                    || !self.position(&mut image, *at).await
                    || !self.insert(&mut image, text).await
                {
                    return false;
                }
                before.caret + if before.caret >= *at { added } else { 0 }
            }
            Step::Delete(range) => {
                if range.is_empty() || !self.position(&mut image, range.end).await {
                    return false;
                }
                for index in range.clone().rev() {
                    let Some((byte, _)) = image.text.char_indices().nth(index) else {
                        return false;
                    };
                    if !self.keyboard.press(Key::Backspace).await {
                        return false;
                    }
                    image.text.remove(byte);
                    image.caret = index;
                    if !self.verify(&mut image).await {
                        return false;
                    }
                }
                before.caret - before.caret.saturating_sub(range.start).min(range.len())
            }
        };
        self.position(&mut image, caret).await
    }
}
