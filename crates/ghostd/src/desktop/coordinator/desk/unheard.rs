//! No spoken request ends in silence (epic #216, loop #259): when Ghost did
//! not understand, it draws the words it heard and says so, so the person can
//! tell a mishearing from a missing ability. When the words were judged not
//! meant for Ghost nothing is drawn: the state mark already showed that speech
//! was heard (`desktop::state`).
//!
//! The words are drawn only on this screen, only while no protected field has
//! the keyboard (and only when Ghost knows which field has it), and only after
//! the vault's redaction. They are the reply's line, so the trial trace keeps
//! them like any other reply and nothing else does.

use std::sync::Arc;

use crate::desktop::world;

/// The most of the heard words a note shows; the rest is elided.
const SHOWN: usize = 120;

/// Why Ghost did not act on the words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Unheard {
    /// No reading of the words led to anything Ghost can do.
    Unknown,
    /// The words seemed to stop before the request did.
    Unfinished,
}

impl Unheard {
    fn says(self) -> &'static str {
        match self {
            Self::Unknown => "I don't know how to do that.",
            Self::Unfinished => "It sounded unfinished, so I did nothing.",
        }
    }
}

/// The note for words Ghost did not understand.
pub(in crate::desktop) fn note(
    words: &str,
    why: Unheard,
    desktop: Option<Arc<world::Desktop>>,
) -> String {
    let shown = shown(words);
    // Draw the words only when Ghost knows no protected field has the
    // keyboard. Unknown protection keeps them off the screen too.
    let safe = desktop.is_some_and(|d| !d.field.as_ref().is_some_and(|f| f.protected));
    if !safe || shown.is_empty() {
        return format!("I didn't understand that. {}", why.says());
    }
    format!("Heard: \u{201c}{shown}\u{201d}. {}", why.says())
}

/// The heard words as drawn: one line, the leading name and a final full stop
/// dropped, bounded, then redacted against the vault.
fn shown(words: &str) -> String {
    let plain = super::strip_address(words);
    let mut one: String = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    while one.ends_with(['.', '!', ',', ';']) {
        one.pop();
    }
    if one.chars().count() > SHOWN {
        one = one.chars().take(SHOWN).collect::<String>();
        let cut = one.rfind(' ').unwrap_or(one.len());
        one.truncate(cut);
        one.push('\u{2026}');
    }
    ghost_core::redact::redact_text(&one)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desktop(protected: bool) -> Option<Arc<world::Desktop>> {
        Some(Arc::new(world::Desktop {
            field: Some(world::FocusedField {
                surface: 7,
                window: Some(3),
                protected,
                nonempty: None,
            }),
            ..Default::default()
        }))
    }

    /// The note shows what was heard, says what happened, and keeps the
    /// words off the screen whenever a protected field has the keyboard or
    /// Ghost cannot tell which field does.
    #[test]
    fn the_note_shows_the_heard_words_only_where_that_is_safe() {
        let elephant = "Ghost, make the purple elephant dance on the ceiling.";
        for (words, why, desktop, expected) in [
            (
                elephant,
                Unheard::Unknown,
                Some(Arc::new(world::Desktop::default())),
                "Heard: \u{201c}make the purple elephant dance on the ceiling\u{201d}. I don't know how to do that.",
            ),
            (
                "Open the",
                Unheard::Unfinished,
                desktop(false),
                "Heard: \u{201c}Open the\u{201d}. It sounded unfinished, so I did nothing.",
            ),
            (
                elephant,
                Unheard::Unknown,
                desktop(true),
                "I didn't understand that. I don't know how to do that.",
            ),
            (
                elephant,
                Unheard::Unknown,
                None,
                "I didn't understand that. I don't know how to do that.",
            ),
            (
                "  ",
                Unheard::Unknown,
                desktop(false),
                "I didn't understand that. I don't know how to do that.",
            ),
        ] {
            assert_eq!(note(words, why, desktop), expected, "{words:?} {why:?}");
        }
    }

    #[test]
    fn long_words_are_cut_at_a_word_and_marked() {
        let words = "word ".repeat(60);
        let line = note(&words, Unheard::Unknown, desktop(false));
        assert!(line.contains("word\u{2026}\u{201d}"), "{line}");
        assert!(line.chars().count() < SHOWN + 60, "{line}");
    }
}
