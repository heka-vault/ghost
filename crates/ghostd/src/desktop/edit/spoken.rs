//! Match commands only at the start of the operator's utterance. Literal
//! payloads and application text never go through command recognition.

use std::{fmt, ops::Range};

use regex::RegexBuilder;

use super::{Command, EDIT_BYTES, Outcome};

impl fmt::Debug for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("edit::Command(..)")
    }
}

impl fmt::Debug for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReadBack(_) => f.write_str("ReadBack(..)"),
            Self::Ambiguous(_) => f.write_str("Ambiguous(..)"),
            _ => f.write_str(&self.spoken()),
        }
    }
}

impl Outcome {
    /// Only for local speech and accessible status. Never route as input.
    pub fn spoken(&self) -> String {
        match self {
            Self::Done => "Edited.",
            Self::Undone => "Undid that edit.",
            Self::ReadBack(text) => return text.clone(),
            Self::Ambiguous(examples) => return format!(
                "I found more than one match. {examples} Say change the first or second one by name."
            ),
            Self::Missing => "I couldn't find that match. Say the exact words to change.",
            Self::Unchanged => "That text is already there.",
            Self::Changed => "The editor or selection changed. Check the text first.",
            Self::NoEdit => "I have no confirmed edit here.",
            Self::Blocked => "I couldn't verify a writable text field for that edit.",
            Self::Composing => "Finish composing the current text first.",
            Self::Instructions => "Say write this followed by the text, or change Tuesday to Thursday.",
            Self::Uncertain => "The edit may be incomplete. Check the text before another edit.",
        }.to_owned()
    }
}

fn punctuation(name: &str) -> Option<&'static str> {
    Some(match name {
        "comma" => ",",
        "period" | "full stop" => ".",
        "question mark" => "?",
        "exclamation mark" => "!",
        "colon" => ":",
        "semicolon" => ";",
        "space" => " ",
        "dash" | "hyphen" => "-",
        "underscore" => "_",
        "apostrophe" => "'",
        "double quote" => "\"",
        "open parenthesis" => "(",
        "close parenthesis" => ")",
        "new line" => "\n",
        _ => return None,
    })
}

/// Pass the original text after stripping a leading wake address and
/// checking the existing draft/dictation openings. Preserve case and marks.
pub fn parse(words: &str) -> Option<Command> {
    let words = words.trim();
    let lower = words.to_ascii_lowercase();
    let core = lower.trim_end_matches(['.', '?', '!']);
    match core {
        "scratch that" | "undo that edit" => return Some(Command::Undo),
        "read it back" | "read back my edit" => return Some(Command::ReadBack),
        "spell" | "spell that" | "spell it" => return None, // Read the current passage.
        "write" | "write this" | "change" => return Some(Command::Instructions),
        "indent" => return Some(Command::Insert("    ".into())),
        _ => {}
    }
    for prefix in ["write this ", "write this, ", "write this: ", "write "] {
        if lower.starts_with(prefix) {
            return Some(Command::Insert(words[prefix.len()..].to_owned()));
        }
    }
    if let Some(name) = core.strip_prefix("insert ") {
        return punctuation(name).map(|s| Command::Insert(s.into()));
    }
    if let Some(letters) = core.strip_prefix("spell ") {
        let mut text = String::new();
        for part in words[6..6 + letters.len()].split_whitespace() {
            if part.chars().count() == 1 {
                text.push_str(part);
            } else if let Some(mark) = punctuation(&part.to_ascii_lowercase()) {
                text.push_str(mark);
            } else {
                return Some(Command::Instructions);
            }
        }
        return Some(Command::Insert(text));
    }
    let change = lower.strip_prefix("change ")?;
    let Some((from, to)) = change.split_once(" to ") else {
        return Some(Command::Instructions);
    };
    let mut find = &words[7..7 + from.len()];
    let mut occurrence = None;
    let numbered = from.strip_prefix("the ").unwrap_or(from);
    if let Some((ordinal, rest)) = numbered.split_once(' ') {
        occurrence = match ordinal {
            "first" => Some(1),
            "second" => Some(2),
            "third" => Some(3),
            "fourth" => Some(4),
            "fifth" => Some(5),
            _ => ordinal.parse().ok(),
        };
        if occurrence.is_some() {
            find = &find[find.len() - rest.len()..];
        }
    }
    Some(Command::Change {
        find: find.trim().to_owned(),
        occurrence,
        replacement: words[words.len() - to.len()..].to_owned(),
    })
}

// Return character offsets into the original buffer, even if Unicode case
// folding changes the number of bytes. "Tue" must not match "Tuesday".
pub(super) fn locate(
    text: &str,
    find: &str,
    occurrence: Option<usize>,
) -> Result<Range<usize>, Outcome> {
    if find.trim().is_empty() || find.len() > EDIT_BYTES || occurrence == Some(0) {
        return Err(Outcome::Instructions);
    }
    let boundary = |word| if word { r"\b" } else { "" };
    let pattern = format!(
        "{}{}{}",
        boundary(find.starts_with(char::is_alphanumeric)),
        regex::escape(find),
        boundary(find.ends_with(char::is_alphanumeric))
    );
    let re = RegexBuilder::new(&pattern)
        .case_insensitive(true)
        .build()
        .map_err(|_| Outcome::Blocked)?;
    let mut matches = re.find_iter(text);
    let found = matches
        .nth(occurrence.unwrap_or(1) - 1)
        .ok_or(Outcome::Missing)?;
    if occurrence.is_none()
        && let Some(second) = matches.next()
    {
        let context = |m: regex::Match<'_>| {
            let start = text[..m.start()]
                .char_indices()
                .rev()
                .nth(15)
                .map_or(0, |(i, _)| i);
            let left = &text[start..m.start()];
            let right = text[m.end()..].chars().take(16).collect::<String>();
            let phrase = m.as_str().chars().take(24).collect::<String>();
            format!("{left}“{phrase}”{right}")
        };
        return Err(Outcome::Ambiguous(format!(
            "First, {}. Second, {}.",
            context(found),
            context(second)
        )));
    }
    let start = text[..found.start()].chars().count();
    Ok(start..start + found.as_str().chars().count())
}
