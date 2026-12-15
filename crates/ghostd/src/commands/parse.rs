//! What the operator said, as the router's input (ADR 0081).
//!
//! A fixed, deterministic reading of one whole utterance: a control counts only when it is
//! the entire utterance (after an optional "hey Ghost" and "please"), so "…and then switch to
//! the docs thread…" inside a sentence stays an ordinary command. No model reads it.
//!
//! The wake and dictation classifier (slice A's `Opening`) runs before this. When it exists it
//! can hand the router an [`Input`] directly; [`parse`] is the router's own reading for words
//! that reach it as plain text.

use std::fmt;

/// One thing the operator said or did, for [`super::Router::handle`].
#[derive(Clone, PartialEq, Eq)]
pub enum Input {
    /// Anything that isn't a control: an instruction for the linked thread, or, while a
    /// bound question waits, the answer to it. Kept as transcribed.
    Command(String),
    /// "Which thread is linked?"
    WhichThread,
    /// "Switch to the documentation thread (in ghost)": a thread name and, optionally, the
    /// project's name.
    SwitchThread {
        thread: String,
        project: Option<String>,
    },
    /// The tray's explicit choice of a thread by its identifiers.
    Link {
        project_id: String,
        thread_id: String,
    },
    /// "Number two", "the second one", "3": a choice from the numbered list just offered.
    Choose(usize),
    /// "Send it": send the instruction Ghost is holding, once, to the linked thread.
    SendIt,
    /// "Repeat that."
    Repeat,
    /// "Read the rest."
    ReadTheRest,
    /// "Never mind": leave a question or a choice, or drop what Ghost is holding.
    NeverMind,
}

impl fmt::Debug for Input {
    // The operator's words never reach a log line through Debug.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Command(text) => write!(f, "Command({} chars)", text.chars().count()),
            Self::WhichThread => f.write_str("WhichThread"),
            Self::SwitchThread { project, .. } => {
                write!(f, "SwitchThread {{ project: {} }}", project.is_some())
            }
            Self::Link { .. } => f.write_str("Link"),
            Self::Choose(n) => write!(f, "Choose({n})"),
            Self::SendIt => f.write_str("SendIt"),
            Self::Repeat => f.write_str("Repeat"),
            Self::ReadTheRest => f.write_str("ReadTheRest"),
            Self::NeverMind => f.write_str("NeverMind"),
        }
    }
}

const WHICH: &[&str] = &[
    "which thread",
    "which thread is linked",
    "which thread am i on",
    "which thread are you on",
    "which thread is this",
    "what thread",
    "what thread is linked",
    "what thread am i on",
    "what thread are you on",
    "what's linked",
    "what is linked",
    "where are commands going",
];
const SEND: &[&str] = &["send it", "send it now", "send that", "send it there"];
const REPEAT: &[&str] = &[
    "repeat",
    "repeat that",
    "repeat it",
    "say that again",
    "say again",
    "what did you say",
];
const REST: &[&str] = &[
    "read the rest",
    "read the rest of it",
    "keep reading",
    "continue reading",
    "read more",
];
// Plain "cancel" is left out on purpose: it is a likely answer to a question.
const NEVER_MIND: &[&str] = &[
    "never mind",
    "nevermind",
    "forget it",
    "forget that",
    "cancel that",
];
const SWITCH: &[&str] = &[
    "switch to ",
    "switch over to ",
    "change to ",
    "link to ",
    "link ",
];
const NUMBERS: &[(&str, &str, usize)] = &[
    ("one", "first", 1),
    ("two", "second", 2),
    ("three", "third", 3),
    ("four", "fourth", 4),
    ("five", "fifth", 5),
    ("six", "sixth", 6),
    ("seven", "seventh", 7),
    ("eight", "eighth", 8),
    ("nine", "ninth", 9),
];

/// Reads one whole utterance.
pub fn parse(utterance: &str) -> Input {
    let norm = normalize(utterance);
    let s = strip_wake(&norm);
    let s = s.strip_prefix("please ").unwrap_or(s);
    let s = s.strip_suffix(" please").unwrap_or(s);

    if WHICH.contains(&s) {
        return Input::WhichThread;
    }
    if SEND.contains(&s) {
        return Input::SendIt;
    }
    if REPEAT.contains(&s) {
        return Input::Repeat;
    }
    if REST.contains(&s) {
        return Input::ReadTheRest;
    }
    if NEVER_MIND.contains(&s) {
        return Input::NeverMind;
    }
    if let Some((thread, project)) = switch(s) {
        return Input::SwitchThread { thread, project };
    }
    if let Some(n) = choice(s) {
        return Input::Choose(n);
    }
    Input::Command(utterance.trim().to_string())
}

/// Lowercase, punctuation to spaces (apostrophes kept), single spaces.
pub(crate) fn normalize(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '\'' {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn strip_wake(s: &str) -> &str {
    for wake in [
        "hey ghost ",
        "hi ghost ",
        "okay ghost ",
        "ok ghost ",
        "ghost ",
    ] {
        if let Some(rest) = s.strip_prefix(wake) {
            return rest;
        }
    }
    s
}

/// "switch to [the] <name> thread [in [the] <project> [project]]", "switch to thread <name>",
/// "switch threads to <name>". The word "thread" is required, so an ordinary instruction that
/// starts with "switch to" stays a command.
fn switch(s: &str) -> Option<(String, Option<String>)> {
    if let Some(rest) = s.strip_prefix("switch threads to ") {
        let rest = rest.strip_prefix("the ").unwrap_or(rest);
        let rest = rest.strip_suffix(" thread").unwrap_or(rest);
        return (!rest.is_empty()).then(|| (rest.to_string(), None));
    }
    let rest = SWITCH.iter().find_map(|p| s.strip_prefix(p))?;
    let words: Vec<&str> = rest.split(' ').collect();
    let at = words.iter().position(|w| *w == "thread")?;
    if at == 0 {
        let name = words[1..].join(" ");
        return (!name.is_empty()).then_some((name, None));
    }
    let mut name = &words[..at];
    if name.first() == Some(&"the") {
        name = &name[1..];
    }
    if name.is_empty() {
        return None;
    }
    let after = &words[at + 1..];
    let project = match after {
        [] => None,
        ["in", project @ ..] => {
            let mut p = project;
            if p.first() == Some(&"the") {
                p = &p[1..];
            }
            if p.last() == Some(&"project") {
                p = &p[..p.len() - 1];
            }
            if p.is_empty() {
                return None;
            }
            Some(p.join(" "))
        }
        _ => return None,
    };
    Some((name.join(" "), project))
}

fn choice(s: &str) -> Option<usize> {
    let mut s = s;
    for prefix in ["choose ", "pick ", "number ", "option ", "choice ", "the "] {
        s = s.strip_prefix(prefix).unwrap_or(s);
    }
    let s = s.strip_suffix(" one").unwrap_or(s);
    if let Ok(n) = s.parse::<usize>() {
        return (1..=9).contains(&n).then_some(n);
    }
    NUMBERS
        .iter()
        .find(|(word, ordinal, _)| s == *word || s == *ordinal)
        .map(|(_, _, n)| *n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn switch_to(thread: &str, project: Option<&str>) -> Input {
        Input::SwitchThread {
            thread: thread.into(),
            project: project.map(Into::into),
        }
    }

    #[test]
    fn whole_utterance_controls() {
        assert_eq!(parse("Ghost, which thread is linked?"), Input::WhichThread);
        assert_eq!(parse("Hey Ghost, what thread am I on"), Input::WhichThread);
        assert_eq!(parse("send it"), Input::SendIt);
        assert_eq!(parse("Ghost, repeat that."), Input::Repeat);
        assert_eq!(parse("Read the rest, please"), Input::ReadTheRest);
        assert_eq!(parse("Never mind."), Input::NeverMind);
        assert_eq!(
            parse("Ghost, switch to the documentation thread."),
            switch_to("documentation", None)
        );
        assert_eq!(
            parse("switch to the release notes thread in the ghost project"),
            switch_to("release notes", Some("ghost"))
        );
        assert_eq!(parse("switch to thread docs"), switch_to("docs", None));
        assert_eq!(parse("switch threads to docs"), switch_to("docs", None));
        assert_eq!(parse("link the docs thread"), switch_to("docs", None));
        assert_eq!(parse("Number two"), Input::Choose(2));
        assert_eq!(parse("the second one"), Input::Choose(2));
        assert_eq!(parse("3"), Input::Choose(3));
        assert_eq!(parse("first"), Input::Choose(1));
    }

    #[test]
    fn non_controls_preserve_the_command_except_for_surrounding_whitespace() {
        for said in [
            "run the tests and then switch to the docs thread",
            "please send it to the staging server",
            "switch to dark mode",
            "switch to the worker thread pool implementation",
            "repeat that test five times",
            "never mind the flaky test, fix the build",
            "cancel",
            "10",
            "  Run the tests, please.  ",
        ] {
            assert_eq!(parse(said), Input::Command(said.trim().into()), "{said}");
        }
    }

    #[test]
    fn debug_never_shows_the_words() {
        let shown = format!("{:?}", parse("deploy the secret project"));
        assert!(!shown.contains("secret"), "{shown}");
        let shown = format!("{:?}", parse("switch to the secret thread"));
        assert!(!shown.contains("secret"), "{shown}");
    }
}
