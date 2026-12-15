//! Spoken command parser for shell actions: launching installed applications,
//! switching or moving windows across workspaces, and taking screenshots
//! (ADR 0082, issue #255).
//!
//! Follows the shape of `browser::parse` and `pointer::spoken`: parse only
//! addressed operator utterances (never on-screen text), bound input sizes,
//! and redact user queries in `Debug` output.

use std::fmt;

use serde::{Deserialize, Serialize};

pub const MAX_UTTERANCE_BYTES: usize = 256;
pub const MAX_APP_QUERY_BYTES: usize = 128;
pub const MAX_WORKSPACE_NUMBER: u32 = 99;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppAction {
    /// Focus a single existing window of the app, or launch it if none is open.
    Open,
    /// Explicitly start a new window of the app.
    Launch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkspaceTarget {
    /// Zero-based workspace index (spoken 1-based: "workspace two" -> Index(1)).
    Index(u32),
    Next,
    Previous,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScreenshotTarget {
    /// Only the currently focused window.
    Window,
    /// The focused monitor, or a specific 0-based monitor index if requested.
    Screen { monitor: Option<u32> },
    /// The whole desktop across all monitors.
    Desktop,
    /// A 3x3 spoken grid cell (1..=9) on the focused monitor.
    GridCell(u8),
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Command {
    OpenApp {
        action: AppAction,
        query: String,
    },
    SwitchWorkspace(WorkspaceTarget),
    MoveWindowToWorkspace(WorkspaceTarget),
    CurrentWorkspace,
    Screenshot {
        target: ScreenshotTarget,
        copy_to_clipboard: bool,
    },
    WhereScreenshot,
}

impl fmt::Debug for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OpenApp { action, .. } => f
                .debug_struct("OpenApp")
                .field("action", action)
                .field("query", &"..")
                .finish(),
            Self::SwitchWorkspace(target) => {
                f.debug_tuple("SwitchWorkspace").field(target).finish()
            }
            Self::MoveWindowToWorkspace(target) => f
                .debug_tuple("MoveWindowToWorkspace")
                .field(target)
                .finish(),
            Self::CurrentWorkspace => f.write_str("CurrentWorkspace"),
            Self::Screenshot {
                target,
                copy_to_clipboard,
            } => f
                .debug_struct("Screenshot")
                .field("target", target)
                .field("copy_to_clipboard", copy_to_clipboard)
                .finish(),
            Self::WhereScreenshot => f.write_str("WhereScreenshot"),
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

fn parse_positive_number(word: &str, max: u32) -> Option<u32> {
    let w = word.trim().to_ascii_lowercase();
    let n = match w.as_str() {
        "one" | "first" | "1st" => 1,
        "two" | "second" | "2nd" => 2,
        "three" | "third" | "3rd" => 3,
        "four" | "fourth" | "4th" => 4,
        "five" | "fifth" | "5th" => 5,
        "six" | "sixth" | "6th" => 6,
        "seven" | "seventh" | "7th" => 7,
        "eight" | "eighth" | "8th" => 8,
        "nine" | "ninth" | "9th" => 9,
        "ten" | "tenth" | "10th" => 10,
        "eleven" | "eleventh" | "11th" => 11,
        "twelve" | "twelfth" | "12th" => 12,
        _ => {
            if !w.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            w.parse::<u32>().ok()?
        }
    };
    (1..=max).contains(&n).then_some(n)
}

fn parse_workspace_target(rest: &str) -> Option<WorkspaceTarget> {
    let rest = rest.trim();
    let rest = strip_prefix_ci(rest, "the ").unwrap_or(rest).trim();
    let lower = rest.to_ascii_lowercase();
    match lower.as_str() {
        "next workspace" => return Some(WorkspaceTarget::Next),
        "previous workspace" | "prev workspace" => return Some(WorkspaceTarget::Previous),
        _ => {}
    }
    if let Some(num_part) = strip_prefix_ci(rest, "workspace ") {
        let num_part = strip_prefix_ci(num_part.trim(), "number ")
            .unwrap_or(num_part)
            .trim();
        let n = parse_positive_number(num_part, MAX_WORKSPACE_NUMBER)?;
        return Some(WorkspaceTarget::Index(n - 1));
    }
    if let Some(ord_part) = strip_suffix_ci(rest, " workspace") {
        let n = parse_positive_number(ord_part.trim(), MAX_WORKSPACE_NUMBER)?;
        return Some(WorkspaceTarget::Index(n - 1));
    }
    None
}

fn parse_screenshot(core: &str) -> Option<Command> {
    let mut rest = core;
    let mut copy_to_clipboard = false;
    for suffix in [
        " and copy it to the clipboard",
        " and copy it to clipboard",
        " and copy to the clipboard",
        " and copy to clipboard",
        " and copy it",
        " to the clipboard",
        " to clipboard",
    ] {
        if let Some(before) = strip_suffix_ci(rest, suffix) {
            copy_to_clipboard = true;
            rest = before.trim();
            break;
        }
    }

    let tail = strip_prefix_ci(rest, "take a screenshot")
        .or_else(|| strip_prefix_ci(rest, "take screenshot"))
        .or_else(|| strip_prefix_ci(rest, "screenshot"))?
        .trim();

    if tail.is_empty() {
        return Some(Command::Screenshot {
            target: ScreenshotTarget::Desktop,
            copy_to_clipboard,
        });
    }

    let qualifier = strip_prefix_ci(tail, "of ").unwrap_or(tail).trim();
    let lower = qualifier.to_ascii_lowercase();
    let target = match lower.as_str() {
        "this window" | "the window" | "window" | "the current window" | "current window"
        | "the focused window" | "focused window" | "the active window" | "active window" => {
            ScreenshotTarget::Window
        }
        "this screen"
        | "the screen"
        | "screen"
        | "this monitor"
        | "the monitor"
        | "monitor"
        | "the current monitor"
        | "current monitor"
        | "the current screen"
        | "current screen" => ScreenshotTarget::Screen { monitor: None },
        "the whole desktop" | "whole desktop" | "the desktop" | "desktop" | "everything"
        | "all screens" | "all monitors" | "the whole screen" => ScreenshotTarget::Desktop,
        _ => {
            if let Some(mon) = strip_prefix_ci(qualifier, "monitor ")
                .or_else(|| strip_prefix_ci(qualifier, "screen "))
            {
                let n = parse_positive_number(mon.trim(), 16)?;
                ScreenshotTarget::Screen {
                    monitor: Some(n - 1),
                }
            } else {
                let cell = strip_prefix_ci(qualifier, "grid cell ")
                    .or_else(|| strip_prefix_ci(qualifier, "cell "))
                    .or_else(|| strip_prefix_ci(qualifier, "grid "))?;
                let n = parse_positive_number(cell.trim(), 9)?;
                ScreenshotTarget::GridCell(n as u8)
            }
        }
    };

    Some(Command::Screenshot {
        target,
        copy_to_clipboard,
    })
}

fn valid_app_query(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_APP_QUERY_BYTES {
        return None;
    }
    if trimmed.chars().any(char::is_control) {
        return None;
    }
    // Keep browser tab/link commands and Ghost's own "open the app" quick intent
    // separate from desktop application launching.
    let lower = trimmed.to_ascii_lowercase();
    if lower == "the app"
        || lower == "app"
        || lower.starts_with("tab ")
        || lower.starts_with("link ")
        || lower.ends_with(" link")
    {
        return None;
    }
    Some(trimmed.to_owned())
}

/// Parse an addressed operator utterance (with any leading wake address already
/// stripped) into a shell action command.
pub fn parse(words: &str) -> Option<Command> {
    if words.len() > MAX_UTTERANCE_BYTES || words.chars().any(char::is_control) {
        return None;
    }
    let cleaned = strip_politeness(words);
    if cleaned.is_empty() {
        return None;
    }
    let core = strip_terminal_punct(cleaned);
    if core.is_empty() {
        return None;
    }
    let lower = core.to_ascii_lowercase();

    // 1. Screenshot location query.
    match lower.as_str() {
        "where did the screenshot go"
        | "where did that screenshot go"
        | "where did my screenshot go"
        | "where is the screenshot"
        | "where's the screenshot"
        | "where s the screenshot"
        | "where was the screenshot saved"
        | "last screenshot" => return Some(Command::WhereScreenshot),
        "which workspace"
        | "what workspace am i on"
        | "which workspace am i on"
        | "current workspace" => return Some(Command::CurrentWorkspace),
        _ => {}
    }

    // 2. Screenshot capture.
    if let Some(cmd) = parse_screenshot(core) {
        return Some(cmd);
    }

    // 3. Move focused window to workspace.
    for prefix in [
        "move this window to ",
        "move the window to ",
        "move window to ",
        "send this window to ",
        "send the window to ",
        "send window to ",
        "move to ",
    ] {
        if let Some(rest) = strip_prefix_ci(core, prefix)
            && let Some(target) = parse_workspace_target(rest)
        {
            return Some(Command::MoveWindowToWorkspace(target));
        }
    }

    // 4. Switch workspace.
    for prefix in ["go to ", "switch to "] {
        if let Some(rest) = strip_prefix_ci(core, prefix)
            && let Some(target) = parse_workspace_target(rest)
        {
            return Some(Command::SwitchWorkspace(target));
        }
    }
    if let Some(target) = parse_workspace_target(core) {
        return Some(Command::SwitchWorkspace(target));
    }

    // 5. Open or launch an installed application by visible name.
    if let Some(rest) = strip_prefix_ci(core, "open ") {
        let query = valid_app_query(rest)?;
        return Some(Command::OpenApp {
            action: AppAction::Open,
            query,
        });
    }
    if let Some(rest) = strip_prefix_ci(core, "launch ") {
        let query = valid_app_query(rest)?;
        return Some(Command::OpenApp {
            action: AppAction::Launch,
            query,
        });
    }

    None
}
