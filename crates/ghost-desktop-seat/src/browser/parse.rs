//! Spoken command parser for browser navigation (ADR 0082, #231).
//! Follows the shape of `reader::parse` and `edit::parse`: match commands
//! explicitly from the operator's words, preserve case/Unicode in literal
//! search and fill payloads, and never parse page text as commands.

use std::fmt;

use serde::{Deserialize, Serialize};

pub const MAX_QUERY_BYTES: usize = 256;
pub const MAX_FILL_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    Next,
    Previous,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ElementKind {
    Heading,
    Landmark,
    Link,
    Field,
    Button,
    Error,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Command {
    Step {
        kind: ElementKind,
        direction: Direction,
        level: Option<u8>,
    },
    List(ElementKind),
    FocusHeading(String),
    FocusLandmark(String),
    FocusLink(String),
    ActivateLink(String),
    FocusField {
        label: String,
        section: Option<String>,
        occurrence: Option<usize>,
    },
    /// Focuses the target field and delegates text insertion to the verified
    /// editing path (`desktop::edit`). Never submits a form.
    FillField {
        label: String,
        section: Option<String>,
        occurrence: Option<usize>,
        text: String,
    },
    /// Explicit form submission, kept separate from filling a field.
    SubmitForm {
        form_name: Option<String>,
    },
    ReadErrors {
        field: Option<String>,
    },
    ListTabs,
    CurrentTab,
    StepTab(Direction),
    SwitchTab {
        name: String,
    },
    PreviousTab,
    HistoryBack,
    HistoryForward,
    Find(String),
    FindStep(Direction),
    Where,
    Help,
}

impl fmt::Debug for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Step {
                kind,
                direction,
                level,
            } => f
                .debug_struct("Step")
                .field("kind", kind)
                .field("direction", direction)
                .field("level", level)
                .finish(),
            Self::List(kind) => f.debug_tuple("List").field(kind).finish(),
            Self::FocusHeading(_) => f.write_str("FocusHeading(..)"),
            Self::FocusLandmark(_) => f.write_str("FocusLandmark(..)"),
            Self::FocusLink(_) => f.write_str("FocusLink(..)"),
            Self::ActivateLink(_) => f.write_str("ActivateLink(..)"),
            Self::FocusField { .. } => f.write_str("FocusField(..)"),
            Self::FillField { .. } => f.write_str("FillField(..)"),
            Self::SubmitForm { .. } => f.write_str("SubmitForm(..)"),
            Self::ReadErrors { .. } => f.write_str("ReadErrors(..)"),
            Self::ListTabs => f.write_str("ListTabs"),
            Self::CurrentTab => f.write_str("CurrentTab"),
            Self::StepTab(dir) => f.debug_tuple("StepTab").field(dir).finish(),
            Self::SwitchTab { .. } => f.write_str("SwitchTab(..)"),
            Self::PreviousTab => f.write_str("PreviousTab"),
            Self::HistoryBack => f.write_str("HistoryBack"),
            Self::HistoryForward => f.write_str("HistoryForward"),
            Self::Find(_) => f.write_str("Find(..)"),
            Self::FindStep(dir) => f.debug_tuple("FindStep").field(dir).finish(),
            Self::Where => f.write_str("Where"),
            Self::Help => f.write_str("Help"),
        }
    }
}

fn strip_politeness(text: &str) -> &str {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    let start = if lower.starts_with("please ") { 7 } else { 0 };
    let rest = &trimmed[start..];
    let rest_lower = rest.to_ascii_lowercase();
    let end = if rest_lower.ends_with(" please") {
        rest.len() - 7
    } else {
        rest.len()
    };
    rest[..end].trim()
}

fn strip_terminal_punct(text: &str) -> &str {
    text.trim().trim_end_matches(['.', '?', '!']).trim()
}

fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let bytes = prefix.len();
    if text.len() >= bytes && text.is_char_boundary(bytes) {
        let head = &text[..bytes];
        if head.eq_ignore_ascii_case(prefix) {
            return Some(&text[bytes..]);
        }
    }
    None
}

fn strip_suffix_ci<'a>(text: &'a str, suffix: &str) -> Option<&'a str> {
    let bytes = suffix.len();
    if text.len() >= bytes {
        let split = text.len() - bytes;
        if text.is_char_boundary(split) && text[split..].eq_ignore_ascii_case(suffix) {
            return Some(&text[..split]);
        }
    }
    None
}

fn parse_ordinal(word: &str) -> Option<usize> {
    match word.to_ascii_lowercase().as_str() {
        "first" | "1st" => Some(1),
        "second" | "2nd" => Some(2),
        "third" | "3rd" => Some(3),
        "fourth" | "4th" => Some(4),
        "fifth" | "5th" => Some(5),
        _ => None,
    }
}

fn parse_level(word: &str) -> Option<u8> {
    match word.to_ascii_lowercase().as_str() {
        "1" | "one" => Some(1),
        "2" | "two" => Some(2),
        "3" | "three" => Some(3),
        "4" | "four" => Some(4),
        "5" | "five" => Some(5),
        "6" | "six" => Some(6),
        _ => None,
    }
}

fn valid_query(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_QUERY_BYTES {
        return None;
    }
    if trimmed.chars().any(char::is_control) {
        return None;
    }
    Some(trimmed.to_owned())
}

fn strip_leading_article(text: &str) -> &str {
    let trimmed = text.trim();
    for article in ["the ", "a ", "an "] {
        if let Some(rest) = strip_prefix_ci(trimmed, article) {
            return rest.trim();
        }
    }
    trimmed
}

fn parse_field_spec(raw: &str) -> Option<(String, Option<String>, Option<usize>)> {
    let mut text = strip_leading_article(raw);
    let mut occurrence = None;
    if let Some((first, rest)) = text.split_once(' ')
        && let Some(ord) = parse_ordinal(first)
    {
        occurrence = Some(ord);
        text = rest.trim();
    }

    // Check trailing " in <section>" qualifier (e.g. "address field in shipping").
    let mut section = None;
    let lower = text.to_ascii_lowercase();
    if let Some(pos) = lower.rfind(" in ") {
        let before = text[..pos].trim();
        let after = strip_leading_article(text[pos + 4..].trim());
        let after = strip_suffix_ci(after, " section")
            .or_else(|| strip_suffix_ci(after, " form"))
            .unwrap_or(after)
            .trim();
        if !before.is_empty() && !after.is_empty() {
            section = valid_query(after);
            text = before;
        }
    }

    // Strip optional trailing field noun ("field", "input", "text box", "box").
    for suffix in [
        " form field",
        " text box",
        " textbox",
        " field",
        " input",
        " box",
    ] {
        if let Some(stripped) = strip_suffix_ci(text, suffix) {
            text = stripped.trim();
            break;
        }
    }
    let label = valid_query(text)?;
    Some((label, section, occurrence))
}

fn has_field_noun(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let base = lower.rfind(" in ").map_or(lower.as_str(), |i| &lower[..i]);
    [" field", " input", " text box", " textbox", " box"]
        .iter()
        .any(|s| base.ends_with(s))
}

fn parse_step(core: &str) -> Option<Command> {
    let (direction, rest) = if let Some(rest) = strip_prefix_ci(core, "next ") {
        (Direction::Next, rest.trim())
    } else {
        (
            Direction::Previous,
            strip_prefix_ci(core, "previous ")?.trim(),
        )
    };
    let rest = strip_leading_article(rest);
    let lower = rest.to_ascii_lowercase();
    match lower.as_str() {
        "heading" => Some(Command::Step {
            kind: ElementKind::Heading,
            direction,
            level: None,
        }),
        "landmark" | "region" => Some(Command::Step {
            kind: ElementKind::Landmark,
            direction,
            level: None,
        }),
        "link" => Some(Command::Step {
            kind: ElementKind::Link,
            direction,
            level: None,
        }),
        "field" | "form field" | "input" => Some(Command::Step {
            kind: ElementKind::Field,
            direction,
            level: None,
        }),
        "button" => Some(Command::Step {
            kind: ElementKind::Button,
            direction,
            level: None,
        }),
        "error" | "form error" => Some(Command::Step {
            kind: ElementKind::Error,
            direction,
            level: None,
        }),
        "tab" => Some(Command::StepTab(direction)),
        "match" | "result" => Some(Command::FindStep(direction)),
        _ => {
            // "level 2 heading" or "heading 2" or "heading level 2"
            if let Some(after) = lower.strip_prefix("level ")
                && let Some((num, tail)) = after.split_once(' ')
                && tail.trim() == "heading"
            {
                return parse_level(num).map(|level| Command::Step {
                    kind: ElementKind::Heading,
                    direction,
                    level: Some(level),
                });
            }
            if let Some(after) = lower.strip_prefix("heading ") {
                let num = after.strip_prefix("level ").unwrap_or(after).trim();
                return parse_level(num).map(|level| Command::Step {
                    kind: ElementKind::Heading,
                    direction,
                    level: Some(level),
                });
            }
            None
        }
    }
}

/// Parse an operator utterance (after stripping a leading wake address) into a
/// browser navigation command. Preserves case and Unicode in search and fill
/// payloads while normalizing command keywords.
pub fn parse(words: &str) -> Option<Command> {
    let cleaned = strip_politeness(words);
    if cleaned.is_empty() {
        return None;
    }

    // 1. Fill field: preserve exact case/punctuation/Unicode in the value after " with ".
    for prefix in ["fill ", "set ", "type into ", "enter into "] {
        if let Some(rest) = strip_prefix_ci(cleaned, prefix) {
            let lower = rest.to_ascii_lowercase();
            let (field_part, value_part) = if let Some(idx) = lower.find(" with ") {
                (&rest[..idx], &rest[idx + 6..])
            } else if let Some(idx) = lower.find(" to ") {
                (&rest[..idx], &rest[idx + 4..])
            } else {
                continue;
            };
            let text = value_part.trim();
            if text.is_empty() || text.len() > MAX_FILL_BYTES {
                return None;
            }
            let (label, section, occurrence) = parse_field_spec(field_part)?;
            return Some(Command::FillField {
                label,
                section,
                occurrence,
                text: text.to_owned(),
            });
        }
    }

    // 2. Commands without arbitrary trailing punctuation payloads.
    let core = strip_terminal_punct(cleaned);
    let lower = core.to_ascii_lowercase();

    // Fixed exact phrases.
    match lower.as_str() {
        "browser help" | "web help" => return Some(Command::Help),
        "where in page" | "where in the page" | "browser status" => return Some(Command::Where),
        "list headings" | "show headings" | "read headings" | "headings" => {
            return Some(Command::List(ElementKind::Heading));
        }
        "list landmarks" | "show landmarks" | "read landmarks" | "landmarks" => {
            return Some(Command::List(ElementKind::Landmark));
        }
        "list links" | "show links" | "read links" | "links" => {
            return Some(Command::List(ElementKind::Link));
        }
        "list fields" | "show fields" | "list form fields" | "show form fields" => {
            return Some(Command::List(ElementKind::Field));
        }
        "list buttons" | "show buttons" | "unlabeled buttons" => {
            return Some(Command::List(ElementKind::Button));
        }
        "read errors"
        | "list errors"
        | "show errors"
        | "form errors"
        | "read form errors"
        | "what are the errors" => {
            return Some(Command::ReadErrors { field: None });
        }
        "list tabs" | "show tabs" | "which tabs are open" | "what tabs are open" => {
            return Some(Command::ListTabs);
        }
        "which tab" | "current tab" | "what tab am i on" | "which tab am i on" => {
            return Some(Command::CurrentTab);
        }
        "go back to that tab"
        | "back to that tab"
        | "return to that tab"
        | "go back to the last tab"
        | "go back to previous tab"
        | "last tab"
        | "other tab" => {
            return Some(Command::PreviousTab);
        }
        "browser back" | "page back" | "go back a page" | "navigate back" => {
            return Some(Command::HistoryBack);
        }
        "browser forward" | "page forward" | "go forward" | "go forward a page"
        | "navigate forward" => {
            return Some(Command::HistoryForward);
        }
        "find next" => return Some(Command::FindStep(Direction::Next)),
        "find previous" => return Some(Command::FindStep(Direction::Previous)),
        "submit form" | "submit the form" | "submit this form" => {
            return Some(Command::SubmitForm { form_name: None });
        }
        _ => {}
    }

    // 3. Step commands ("next heading", "previous level 2 heading", "next tab", ...).
    if let Some(step) = parse_step(core) {
        return Some(step);
    }

    // 4. Explicit form submission by name ("submit Delivery details form").
    if let Some(rest) = strip_prefix_ci(core, "submit ") {
        let rest = strip_leading_article(rest);
        if let Some(name) = strip_suffix_ci(rest, " form") {
            let form_name = valid_query(name)?;
            return Some(Command::SubmitForm {
                form_name: Some(form_name),
            });
        }
    }

    // 5. Field error query ("read errors for address", "error on billing address").
    for prefix in [
        "read errors for ",
        "errors for ",
        "error for ",
        "error on ",
        "errors on ",
    ] {
        if let Some(rest) = strip_prefix_ci(core, prefix) {
            let (label, _, _) = parse_field_spec(rest)?;
            return Some(Command::ReadErrors { field: Some(label) });
        }
    }

    // 6. Tab switching by visible name ("switch to Release notes tab", "go to tab Release notes").
    for prefix in [
        "switch to tab ",
        "go to tab ",
        "open tab ",
        "focus tab ",
        "tab ",
    ] {
        if let Some(rest) = strip_prefix_ci(core, prefix) {
            let name = valid_query(strip_leading_article(rest))?;
            return Some(Command::SwitchTab { name });
        }
    }
    for prefix in ["switch to ", "go to ", "return to ", "go back to "] {
        if let Some(rest) = strip_prefix_ci(core, prefix)
            && let Some(before_tab) = strip_suffix_ci(rest.trim(), " tab")
        {
            let name = valid_query(strip_leading_article(before_tab))?;
            return Some(Command::SwitchTab { name });
        }
    }

    // 7. Activate link vs focus link.
    for prefix in [
        "open link ",
        "follow link ",
        "click link ",
        "activate link ",
    ] {
        if let Some(rest) = strip_prefix_ci(core, prefix) {
            let name = valid_query(strip_leading_article(rest))?;
            return Some(Command::ActivateLink(name));
        }
    }
    for prefix in ["open ", "follow "] {
        if let Some(rest) = strip_prefix_ci(core, prefix)
            && let Some(before) = strip_suffix_ci(rest.trim(), " link")
        {
            let name = valid_query(strip_leading_article(before))?;
            return Some(Command::ActivateLink(name));
        }
    }
    for prefix in ["find link ", "focus link ", "go to link "] {
        if let Some(rest) = strip_prefix_ci(core, prefix) {
            let name = valid_query(strip_leading_article(rest))?;
            return Some(Command::FocusLink(name));
        }
    }

    // 8. Headings and landmarks by name.
    for prefix in [
        "go to heading ",
        "focus heading ",
        "find heading ",
        "heading ",
    ] {
        if let Some(rest) = strip_prefix_ci(core, prefix) {
            let name = valid_query(strip_leading_article(rest))?;
            return Some(Command::FocusHeading(name));
        }
    }
    for prefix in [
        "go to landmark ",
        "focus landmark ",
        "find landmark ",
        "landmark ",
    ] {
        if let Some(rest) = strip_prefix_ci(core, prefix) {
            let name = valid_query(strip_leading_article(rest))?;
            return Some(Command::FocusLandmark(name));
        }
    }
    for prefix in ["go to ", "focus ", "find "] {
        if let Some(rest) = strip_prefix_ci(core, prefix) {
            let trimmed = rest.trim();
            if let Some(before) = strip_suffix_ci(trimmed, " landmark") {
                let name = valid_query(strip_leading_article(before))?;
                return Some(Command::FocusLandmark(name));
            }
            if let Some(before) = strip_suffix_ci(trimmed, " heading") {
                let name = valid_query(strip_leading_article(before))?;
                return Some(Command::FocusHeading(name));
            }
            if let Some(before) = strip_suffix_ci(trimmed, " link") {
                let name = valid_query(strip_leading_article(before))?;
                return Some(Command::FocusLink(name));
            }
            if has_field_noun(trimmed) {
                let (label, section, occurrence) = parse_field_spec(trimmed)?;
                return Some(Command::FocusField {
                    label,
                    section,
                    occurrence,
                });
            }
        }
    }

    // 9. Explicit "focus field <label>" / "find field <label>".
    for prefix in ["focus field ", "find field ", "go to field "] {
        if let Some(rest) = strip_prefix_ci(core, prefix) {
            let (label, section, occurrence) = parse_field_spec(rest)?;
            return Some(Command::FocusField {
                label,
                section,
                occurrence,
            });
        }
    }

    // 10. Generic in-document text search: "find <text>" (preserve case/Unicode).
    if let Some(rest) = strip_prefix_ci(cleaned, "find text ")
        .or_else(|| strip_prefix_ci(cleaned, "find in page "))
        .or_else(|| strip_prefix_ci(cleaned, "find "))
    {
        let query = valid_query(strip_terminal_punct(rest))?;
        return Some(Command::Find(query));
    }

    None
}
