//! Spoken command parser for anchored desktop notes (ADR 0082, issue #238).
//!
//! Matches commands only at the start of the operator's utterance. Preserves
//! original case, punctuation, and Unicode in note bodies, names, and search
//! queries. Never claims tray draft openings (`take a note`, `write this down`),
//! dictation openings (`dictate this`, `start dictation`), or temporary control
//! overlay pins (`pin 4`, `pin that`, `undo pin`).
//!
//! On-screen text is untrusted data and must never be passed to [`parse`].

use std::fmt;

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

pub const HELP: &str = "Anchored notes. Say pin a note here saying your text, list notes, \
    read note one or by name, rename, move, search, hide, restore, edit, undo note, or remove note.";

/// How the operator refers to an existing anchored note.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "by",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum NoteRef {
    Number(u64),
    Name(String),
    Last,
}

impl fmt::Debug for NoteRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(n) => f.debug_tuple("NoteRef::Number").field(n).finish(),
            Self::Name(_) => f.write_str("NoteRef::Name(..)"),
            Self::Last => f.write_str("NoteRef::Last"),
        }
    }
}

impl Drop for NoteRef {
    fn drop(&mut self) {
        if let Self::Name(name) = self {
            name.zeroize();
        }
    }
}

/// Where a newly pinned note should attach.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinTarget {
    /// Use the strongest available anchor at current focus/selection.
    Here,
    /// Pin to a specific numbered control from the current choices.
    ControlNumber(u64),
    /// Pin to a fixed workspace/monitor location.
    Workspace,
}

/// Where an existing note should be moved or reattached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveDestination {
    /// Reattach to the strongest available anchor at current focus/selection.
    Here,
    /// Keep the note in the active window's margin as a relative window region.
    Margin,
    /// Move the note to a fixed workspace/monitor location.
    Workspace,
    /// Reattach to a numbered control from the current choices.
    ControlNumber(u64),
}

/// Which notes to read aloud in `list notes`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListFilter {
    Active,
    All,
    Unresolved,
    Hidden,
}

/// Parsed anchored-note voice command.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Pin {
        target: PinTarget,
        name: Option<String>,
        text: String,
    },
    List {
        filter: ListFilter,
    },
    Read(NoteRef),
    Rename {
        target: NoteRef,
        new_name: String,
    },
    Move {
        target: NoteRef,
        destination: MoveDestination,
    },
    Search {
        query: String,
    },
    Hide {
        target: Option<NoteRef>,
    },
    Restore {
        target: Option<NoteRef>,
    },
    Edit {
        target: NoteRef,
        new_text: String,
    },
    Undo,
    Remove {
        target: NoteRef,
    },
    Help,
}

impl fmt::Debug for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pin { target, .. } => f
                .debug_struct("notes::Command::Pin")
                .field("target", target)
                .finish(),
            Self::List { filter } => f
                .debug_struct("notes::Command::List")
                .field("filter", filter)
                .finish(),
            Self::Read(target) => f.debug_tuple("notes::Command::Read").field(target).finish(),
            Self::Rename { target, .. } => f
                .debug_struct("notes::Command::Rename")
                .field("target", target)
                .finish(),
            Self::Move {
                target,
                destination,
            } => f
                .debug_struct("notes::Command::Move")
                .field("target", target)
                .field("destination", destination)
                .finish(),
            Self::Search { .. } => f.write_str("notes::Command::Search(..)"),
            Self::Hide { target } => f
                .debug_struct("notes::Command::Hide")
                .field("target", target)
                .finish(),
            Self::Restore { target } => f
                .debug_struct("notes::Command::Restore")
                .field("target", target)
                .finish(),
            Self::Edit { target, .. } => f
                .debug_struct("notes::Command::Edit")
                .field("target", target)
                .finish(),
            Self::Undo => f.write_str("notes::Command::Undo"),
            Self::Remove { target } => f
                .debug_struct("notes::Command::Remove")
                .field("target", target)
                .finish(),
            Self::Help => f.write_str("notes::Command::Help"),
        }
    }
}

impl Drop for Command {
    fn drop(&mut self) {
        match self {
            Self::Pin { name, text, .. } => {
                if let Some(n) = name {
                    n.zeroize();
                }
                text.zeroize();
            }
            Self::Rename { new_name, .. } => new_name.zeroize(),
            Self::Search { query } => query.zeroize(),
            Self::Edit { new_text, .. } => new_text.zeroize(),
            Self::List { .. }
            | Self::Read(_)
            | Self::Move { .. }
            | Self::Hide { .. }
            | Self::Restore { .. }
            | Self::Undo
            | Self::Remove { .. }
            | Self::Help => {}
        }
    }
}

/// Parse a positive spoken or digit number (1..=999).
pub(crate) fn parse_spoken_number(raw: &str) -> Option<u64> {
    let cleaned = raw
        .trim()
        .trim_end_matches(['.', '?', '!', ',', ':'])
        .to_ascii_lowercase();
    let cleaned = cleaned.strip_prefix("number ").unwrap_or(&cleaned).trim();
    if let Ok(n) = cleaned.parse::<u64>() {
        return (n > 0 && n <= 999).then_some(n);
    }
    let single = |w: &str| -> Option<u64> {
        Some(match w {
            "one" | "first" => 1,
            "two" | "second" => 2,
            "three" | "third" => 3,
            "four" | "fourth" => 4,
            "five" | "fifth" => 5,
            "six" | "sixth" => 6,
            "seven" | "seventh" => 7,
            "eight" | "eighth" => 8,
            "nine" | "ninth" => 9,
            "ten" | "tenth" => 10,
            "eleven" => 11,
            "twelve" => 12,
            "thirteen" => 13,
            "fourteen" => 14,
            "fifteen" => 15,
            "sixteen" => 16,
            "seventeen" => 17,
            "eighteen" => 18,
            "nineteen" => 19,
            "twenty" => 20,
            "thirty" => 30,
            "forty" => 40,
            "fifty" => 50,
            "sixty" => 60,
            "seventy" => 70,
            "eighty" => 80,
            "ninety" => 90,
            _ => return None,
        })
    };
    if let Some(n) = single(cleaned) {
        return Some(n);
    }
    let parts: Vec<&str> = cleaned
        .split(|c: char| c.is_whitespace() || c == '-')
        .filter(|p| !p.is_empty())
        .collect();
    if let [tens, ones] = parts.as_slice() {
        let t = match *tens {
            "twenty" => 20,
            "thirty" => 30,
            "forty" => 40,
            "fifty" => 50,
            "sixty" => 60,
            "seventy" => 70,
            "eighty" => 80,
            "ninety" => 90,
            _ => return None,
        };
        let o = match *ones {
            "one" => 1,
            "two" => 2,
            "three" => 3,
            "four" => 4,
            "five" => 5,
            "six" => 6,
            "seven" => 7,
            "eight" => 8,
            "nine" => 9,
            _ => return None,
        };
        return Some(t + o);
    }
    None
}

fn strip_ascii_prefix<'a>(
    orig: &'a str,
    lower: &'a str,
    prefix: &str,
) -> Option<(&'a str, &'a str)> {
    lower
        .starts_with(prefix)
        .then(|| (&orig[prefix.len()..], &lower[prefix.len()..]))
}

fn strip_trailing_punct(s: &str) -> &str {
    s.trim().trim_end_matches(['.', '?', '!']).trim()
}

fn parse_note_ref(orig: &str) -> Option<NoteRef> {
    let orig = strip_trailing_punct(orig);
    let lower = orig.to_ascii_lowercase();
    let lower = lower.as_str();

    if matches!(
        lower,
        "last"
            | "last note"
            | "the last note"
            | "my last note"
            | "that"
            | "that note"
            | "this note"
            | "current note"
    ) {
        return Some(NoteRef::Last);
    }

    // "the <name> note" / "my <name> note"
    for lead in ["the ", "my "] {
        if let Some((rest_o, rest_l)) = strip_ascii_prefix(orig, lower, lead)
            && let Some(inner_l) = rest_l.strip_suffix(" note")
        {
            let inner_o = rest_o[..inner_l.len()].trim();
            if inner_l == "last" {
                return Some(NoteRef::Last);
            }
            if let Some(n) = parse_spoken_number(inner_o) {
                return Some(NoteRef::Number(n));
            }
            if !inner_o.is_empty() {
                return Some(NoteRef::Name(inner_o.to_owned()));
            }
        }
    }

    // Strip leading "note " / "the note " / "my note "
    let (rest_o, rest_l) = strip_ascii_prefix(orig, lower, "the note ")
        .or_else(|| strip_ascii_prefix(orig, lower, "my note "))
        .or_else(|| strip_ascii_prefix(orig, lower, "note "))
        .unwrap_or((orig, lower));

    let rest_o = rest_o.trim();
    let rest_l = rest_l.trim();
    if rest_o.is_empty() {
        return None;
    }
    if matches!(rest_l, "last" | "that" | "this") {
        return Some(NoteRef::Last);
    }
    if let Some(n) = parse_spoken_number(rest_o) {
        return Some(NoteRef::Number(n));
    }
    // Strip optional "named " / "called "
    let (name_o, _) = strip_ascii_prefix(rest_o, rest_l, "named ")
        .or_else(|| strip_ascii_prefix(rest_o, rest_l, "called "))
        .unwrap_or((rest_o, rest_l));
    let name_o = name_o.trim();
    (!name_o.is_empty()).then(|| NoteRef::Name(name_o.to_owned()))
}

fn parse_pin(orig: &str, lower: &str) -> Option<Command> {
    // Never capture bare overlay pins like "pin 4", "pin number 4", "pin that".
    let (rest_o, rest_l, default_target) =
        if let Some((o, l)) = strip_ascii_prefix(orig, lower, "pin a sticky note") {
            (o, l, PinTarget::Workspace)
        } else if let Some((o, l)) = strip_ascii_prefix(orig, lower, "pin sticky note") {
            (o, l, PinTarget::Workspace)
        } else if let Some((o, l)) = strip_ascii_prefix(orig, lower, "pin a note") {
            (o, l, PinTarget::Here)
        } else if let Some((o, l)) = strip_ascii_prefix(orig, lower, "pin note") {
            (o, l, PinTarget::Here)
        } else {
            return None;
        };

    // Must be end-of-phrase or followed by whitespace/punctuation (not "pin notes..." unless handled).
    if let Some(first) = rest_l.chars().next()
        && first.is_alphanumeric()
    {
        return None;
    }

    let mut cur_o = rest_o.trim_start();
    let mut cur_l = rest_l.trim_start();
    if cur_o.is_empty() {
        return Some(Command::Help);
    }

    let mut target = default_target;
    let mut name: Option<String> = None;

    // Optional location qualifier before name/body.
    for prefix in [
        "on the workspace",
        "to the workspace",
        "on workspace",
        "to workspace",
        "here",
    ] {
        if let Some((o, l)) = strip_ascii_prefix(cur_o, cur_l, prefix)
            && !l.chars().next().is_some_and(char::is_alphanumeric)
        {
            if prefix != "here" {
                target = PinTarget::Workspace;
            }
            cur_o = o.trim_start();
            cur_l = l.trim_start();
            break;
        }
    }

    // Optional "on number N" / "on control N" / "to number N" / "on N"
    for prefix in [
        "on number ",
        "on control ",
        "to number ",
        "to control ",
        "on ",
    ] {
        if let Some((o, l)) = strip_ascii_prefix(cur_o, cur_l, prefix) {
            // Try matching a 1- or 2-word spoken number at the start of `o`.
            if let Some((n, consumed)) = take_leading_number(o, l) {
                target = PinTarget::ControlNumber(n);
                cur_o = o[consumed..].trim_start();
                cur_l = l[consumed..].trim_start();
                break;
            }
        }
    }

    // Allow "pin a note here, named <name> saying ..." while keeping
    // "pin a note here, <body...>" working when no name qualifier follows.
    if let Some((o, l)) = strip_ascii_prefix(cur_o, cur_l, ", ")
        && (l.starts_with("named ") || l.starts_with("called "))
    {
        cur_o = o;
        cur_l = l;
    }

    // Optional "named <name>" / "called <name>" before "saying ..." / ": ..." / ", ..."
    for lead in ["named ", "called "] {
        if let Some((o, l)) = strip_ascii_prefix(cur_o, cur_l, lead) {
            if let Some((idx, sep_len)) = find_body_separator(l) {
                let raw_name = o[..idx].trim().trim_end_matches([',', ':']);
                if !raw_name.is_empty() {
                    name = Some(raw_name.to_owned());
                }
                let body = o[idx + sep_len..].trim();
                if body.is_empty() {
                    return Some(Command::Help);
                }
                return Some(Command::Pin {
                    target,
                    name,
                    text: body.to_owned(),
                });
            }
            return Some(Command::Help);
        }
    }

    // Extract body after "saying ", "that says ", ": ", or ", ".
    for sep in ["saying ", "that says ", "with text ", ": ", ", "] {
        if let Some((o, _)) = strip_ascii_prefix(cur_o, cur_l, sep) {
            let body = o.trim();
            if body.is_empty() {
                return Some(Command::Help);
            }
            return Some(Command::Pin {
                target,
                name,
                text: body.to_owned(),
            });
        }
    }

    Some(Command::Help)
}

fn find_body_separator(lower: &str) -> Option<(usize, usize)> {
    for sep in [" saying ", " that says ", " with text ", ": ", ", "] {
        if let Some(pos) = lower.find(sep) {
            return Some((pos, sep.len()));
        }
    }
    None
}

fn take_leading_number(orig: &str, lower: &str) -> Option<(u64, usize)> {
    // Check 2-word number first (e.g. "twenty one"), then 1-word (e.g. "4" or "four").
    let mut iter = lower.split_whitespace();
    let w1 = iter.next()?;
    let w1_end = w1.len();
    if let Some(w2) = iter.next() {
        let after_w1 = &lower[w1_end..];
        let gap = after_w1.len() - after_w1.trim_start().len();
        let w2_end = w1_end + gap + w2.len();
        if let Some(n) = parse_spoken_number(&orig[..w2_end]) {
            return Some((n, w2_end));
        }
    }
    parse_spoken_number(&orig[..w1_end]).map(|n| (n, w1_end))
}

fn parse_move(orig: &str, lower: &str) -> Option<Command> {
    let (rest_o, rest_l, implicit_here) =
        if let Some((o, l)) = strip_ascii_prefix(orig, lower, "move ") {
            (o, l, false)
        } else if let Some((o, l)) = strip_ascii_prefix(orig, lower, "reattach ") {
            (o, l, true)
        } else if let Some((o, l)) = strip_ascii_prefix(orig, lower, "attach ") {
            (o, l, true)
        } else if let Some((o, l)) = strip_ascii_prefix(orig, lower, "keep ") {
            (o, l, false)
        } else {
            return None;
        };

    // Must refer to a note (never intercept window "move left" / "move to monitor one").
    if !mentions_note_prefix(rest_l) {
        return None;
    }

    let trimmed_o = strip_trailing_punct(rest_o);
    let trimmed_l = trimmed_o.to_ascii_lowercase();

    for (suffix, dest) in [
        (" to the margin", MoveDestination::Margin),
        (" in the margin", MoveDestination::Margin),
        (" to margin", MoveDestination::Margin),
        (" to the workspace", MoveDestination::Workspace),
        (" to workspace", MoveDestination::Workspace),
        (" on the workspace", MoveDestination::Workspace),
        (" here", MoveDestination::Here),
        (" again", MoveDestination::Here),
    ] {
        if trimmed_l.ends_with(suffix) {
            let ref_part = trimmed_o[..trimmed_o.len() - suffix.len()].trim();
            let target = parse_note_ref(ref_part)?;
            return Some(Command::Move {
                target,
                destination: dest,
            });
        }
    }

    // "move note 2 to number 5" / "reattach note deadline to control 5" / "move note 2 to five"
    for sep in [" to number ", " to control ", " to "] {
        if let Some(pos) = trimmed_l.rfind(sep) {
            let ref_part = trimmed_o[..pos].trim();
            let dest_part = trimmed_o[pos + sep.len()..].trim();
            if let Some(n) = parse_spoken_number(dest_part)
                && let Some(target) = parse_note_ref(ref_part)
            {
                return Some(Command::Move {
                    target,
                    destination: MoveDestination::ControlNumber(n),
                });
            }
        }
    }

    if implicit_here {
        let target = parse_note_ref(trimmed_o)?;
        return Some(Command::Move {
            target,
            destination: MoveDestination::Here,
        });
    }

    None
}

fn mentions_note_prefix(lower: &str) -> bool {
    lower.starts_with("note ")
        || lower.starts_with("the note ")
        || lower.starts_with("my note ")
        || lower.starts_with("last note")
        || lower.starts_with("the last note")
        || lower.starts_with("this note")
        || lower.starts_with("that note")
        || (lower.starts_with("the ") && lower.contains(" note"))
        || (lower.starts_with("my ") && lower.contains(" note"))
}

fn parse_rename(orig: &str, lower: &str) -> Option<Command> {
    if let Some((o, l)) = strip_ascii_prefix(orig, lower, "rename ") {
        if !mentions_note_prefix(l) {
            return None;
        }
        let trimmed_o = strip_trailing_punct(o);
        let trimmed_l = trimmed_o.to_ascii_lowercase();
        let pos = trimmed_l.rfind(" to ")?;
        let target = parse_note_ref(&trimmed_o[..pos])?;
        let new_name = trimmed_o[pos + 4..].trim();
        if new_name.is_empty() {
            return Some(Command::Help);
        }
        return Some(Command::Rename {
            target,
            new_name: new_name.to_owned(),
        });
    }

    for lead in ["name note ", "call note "] {
        if let Some((o, _)) = strip_ascii_prefix(orig, lower, lead) {
            let trimmed_o = strip_trailing_punct(o);
            let trimmed_l = trimmed_o.to_ascii_lowercase();
            // "name note 2 deadline" or "name note 2 to deadline"
            if let Some((n, consumed)) = take_leading_number(trimmed_o, &trimmed_l) {
                let mut rest = trimmed_o[consumed..].trim();
                let rest_l = rest.to_ascii_lowercase();
                if let Some(after_to) = rest_l.strip_prefix("to ") {
                    rest = &rest[rest.len() - after_to.len()..];
                }
                let new_name = rest.trim();
                if new_name.is_empty() {
                    return Some(Command::Help);
                }
                return Some(Command::Rename {
                    target: NoteRef::Number(n),
                    new_name: new_name.to_owned(),
                });
            }
            if let Some(pos) = trimmed_l.rfind(" to ") {
                let target = parse_note_ref(&trimmed_o[..pos])?;
                let new_name = trimmed_o[pos + 4..].trim();
                if !new_name.is_empty() {
                    return Some(Command::Rename {
                        target,
                        new_name: new_name.to_owned(),
                    });
                }
            }
        }
    }
    None
}

fn parse_edit(orig: &str, lower: &str) -> Option<Command> {
    let (o, l) = strip_ascii_prefix(orig, lower, "edit ")
        .or_else(|| strip_ascii_prefix(orig, lower, "update "))
        .or_else(|| strip_ascii_prefix(orig, lower, "change "))?;
    if !mentions_note_prefix(l) {
        return None;
    }
    for sep in [" saying ", " to ", ": "] {
        if let Some(pos) = l.find(sep) {
            let target = parse_note_ref(&o[..pos])?;
            let new_text = o[pos + sep.len()..].trim();
            if new_text.is_empty() {
                return Some(Command::Help);
            }
            return Some(Command::Edit {
                target,
                new_text: new_text.to_owned(),
            });
        }
    }
    Some(Command::Help)
}

/// Parse an anchored-note command from the operator's spoken utterance (after
/// stripping a leading wake address and checking `dictation_opening`).
///
/// Returns `None` for non-note utterances, tray draft openings, dictation
/// openings, and temporary control overlay pins.
pub fn parse(words: &str) -> Option<Command> {
    let words = words.trim();
    if words.is_empty() {
        return None;
    }
    let lower = words.to_ascii_lowercase();
    let lower_s = lower.as_str();
    let core = strip_trailing_punct(lower_s);

    // Explicitly refuse tray draft and dictation openings, even if called directly.
    for forbidden in [
        "take a note",
        "write this down",
        "dictate this",
        "start dictation",
        "undo pin",
        "unpin",
    ] {
        if core == forbidden || core.starts_with(&format!("{forbidden} ")) {
            return None;
        }
    }

    match core {
        "notes help" | "note help" | "help notes" => return Some(Command::Help),
        "list notes"
        | "list my notes"
        | "list pinned notes"
        | "what notes are here"
        | "what notes do i have"
        | "show note list" => {
            return Some(Command::List {
                filter: ListFilter::Active,
            });
        }
        "list all notes" => {
            return Some(Command::List {
                filter: ListFilter::All,
            });
        }
        "list unresolved notes"
        | "unresolved notes"
        | "which notes moved"
        | "list detached notes"
        | "detached notes" => {
            return Some(Command::List {
                filter: ListFilter::Unresolved,
            });
        }
        "list hidden notes" | "hidden notes" => {
            return Some(Command::List {
                filter: ListFilter::Hidden,
            });
        }
        "hide notes" | "hide all notes" | "hide pinned notes" => {
            return Some(Command::Hide { target: None });
        }
        "restore notes" | "restore all notes" | "show notes" | "show all notes"
        | "show pinned notes" => {
            return Some(Command::Restore { target: None });
        }
        "undo note" | "undo last note" | "undo that note" | "undo note change"
        | "undo note edit" => return Some(Command::Undo),
        _ => {}
    }

    if let Some(cmd) = parse_pin(words, lower_s) {
        return Some(cmd);
    }

    // Read note N / by name / last note.
    if let Some((o, l)) = strip_ascii_prefix(words, lower_s, "read ")
        && mentions_note_prefix(l)
    {
        return parse_note_ref(o).map(Command::Read);
    }

    if let Some(cmd) = parse_rename(words, lower_s) {
        return Some(cmd);
    }

    if let Some(cmd) = parse_move(words, lower_s) {
        return Some(cmd);
    }

    // Search notes.
    for prefix in [
        "search notes for ",
        "search my notes for ",
        "search notes ",
        "find notes about ",
        "find notes for ",
        "find note ",
    ] {
        if let Some((o, _)) = strip_ascii_prefix(words, lower_s, prefix) {
            let query = strip_trailing_punct(o);
            if query.is_empty() {
                return Some(Command::Help);
            }
            return Some(Command::Search {
                query: query.to_owned(),
            });
        }
    }

    // Hide single note.
    if let Some((o, l)) = strip_ascii_prefix(words, lower_s, "hide ")
        && mentions_note_prefix(l)
    {
        return parse_note_ref(o).map(|target| Command::Hide {
            target: Some(target),
        });
    }

    // Restore / show single note.
    if let Some((o, l)) = strip_ascii_prefix(words, lower_s, "restore ")
        .or_else(|| strip_ascii_prefix(words, lower_s, "show "))
        && mentions_note_prefix(l)
    {
        return parse_note_ref(o).map(|target| Command::Restore {
            target: Some(target),
        });
    }

    if let Some(cmd) = parse_edit(words, lower_s) {
        return Some(cmd);
    }

    // Remove / delete note.
    if let Some((o, l)) = strip_ascii_prefix(words, lower_s, "remove ")
        .or_else(|| strip_ascii_prefix(words, lower_s, "delete "))
        && mentions_note_prefix(l)
    {
        return parse_note_ref(o).map(|target| Command::Remove { target });
    }

    None
}
