//! Terminal voice input for an explicitly enrolled shell. A local draft is
//! useful even when no terminal can prove that it is at an idle prompt.

#[path = "terminal/bash.rs"]
mod bash;
#[cfg(test)]
#[path = "terminal/tests.rs"]
mod tests;

pub use bash::{BASH_RC, Bash};

use std::fmt;

const LINE_LIMIT: usize = 4096;
pub const OUTPUT_LIMIT: usize = 2048;

#[derive(PartialEq, Eq)]
pub enum Command {
    Draft(String),
    Spell,
    ReadBack,
    Clear,
    Run,
    Interrupt,
    Running,
    LastOutput,
}

#[derive(PartialEq, Eq)]
pub enum Outcome {
    Drafted,
    Kept,
    SingleLineOnly,
    NoDraft,
    Cleared,
    DraftDiscarded,
    Changed,
    Unavailable,
    Running(u32),
    Idle,
    Started,
    InterruptSent,
    Uncertain,
    NoOutput,
    Text(String),
    Cancelled,
}

impl fmt::Debug for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("terminal::Command(..)")
    }
}

impl fmt::Debug for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("terminal::Outcome(..)")
    }
}

pub fn parse(words: &str) -> Option<Command> {
    // Preserve trailing whitespace and controls in the payload so validation
    // sees them. Only fixed command phrases receive punctuation normalization.
    let words = words.trim_start_matches(' ');
    let lower = words.to_ascii_lowercase();
    for prefix in ["type command ", "type command: ", "type this command "] {
        if lower.starts_with(prefix) {
            return Some(Command::Draft(words[prefix.len()..].to_owned()));
        }
    }
    Some(match lower.trim_end_matches([' ', '.', '?', '!']) {
        "spell command" | "spell the command" => Command::Spell,
        "read command exactly" | "read back the command" => Command::ReadBack,
        "clear the line" | "clear terminal line" => Command::Clear,
        "run it" | "run the command" => Command::Run,
        "interrupt terminal" | "interrupt the command" => Command::Interrupt,
        "what is running" => Command::Running,
        "read the last output" => Command::LastOutput,
        _ => return None,
    })
}

impl Outcome {
    /// For local speech or display only. Never parse these words as commands.
    pub fn spoken(&self) -> String {
        match self {
            Self::Text(text) => return text.clone(),
            Self::Running(group) => return format!("Foreground process group {group} is running."),
            Self::Drafted => "Command entered for review. Say read command exactly or run it.",
            Self::Kept => "I kept the draft. Wait for a verified shell prompt, then dictate it again.",
            Self::SingleLineOnly => "Command input requires one line without control characters.",
            Self::NoDraft => "There is no terminal draft.",
            Self::Cleared => "Cleared the terminal line and draft.",
            Self::DraftDiscarded => "Discarded the local draft. Check the terminal line before continuing.",
            Self::Changed => "The shell prompt or line changed. Check the terminal and dictate the command again.",
            Self::Unavailable => "I can't verify a supported shell here.",
            Self::Idle => "The shell is at its prompt.",
            Self::Started => "The shell accepted the command and showed activity.",
            Self::InterruptSent => "I sent an interrupt to the foreground process group.",
            Self::Uncertain => "Delivery may have occurred. Check what is running and read the terminal output. I kept the draft for review. Say clear the line to discard it.",
            Self::NoOutput => "There is no verified last output to read.",
            Self::Cancelled => "Cancelled before sending terminal input.",
        }.to_owned()
    }
}

fn valid_line(line: &str) -> bool {
    line.len() <= LINE_LIMIT
        && !line.trim().is_empty()
        && !line
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

/// The enrollment ID is assigned by the input owner and changes on reconnect.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Prompt {
    pub enrollment: u64,
    pub generation: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Prompt(Prompt),
    Foreground { enrollment: u64, group: u32 },
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    Observed,
    Refused,
    Uncertain,
}

pub enum Mutation<'a> {
    Stage { old: &'a str, line: &'a str },
    Clear(&'a str),
    Run(&'a str),
    Interrupt,
}

/// The worker serializes these calls. Mutations revalidate the expected state
/// before input, refuse when evidence is missing, and return Uncertain after
/// a possible write with missing evidence. Only its owner may write the PTY.
pub trait Shell {
    fn state(&mut self) -> State;
    fn apply(
        &mut self,
        expected: State,
        action: Mutation<'_>,
        cancelled: &dyn Fn() -> bool,
    ) -> Delivery;
    fn last_output(&mut self) -> Option<String>;
}

#[derive(Default)]
pub struct Session {
    draft: Option<String>,
    armed: Option<Prompt>,
    uncertain: bool,
}

impl Session {
    pub fn handle(
        &mut self,
        shell: Option<&mut dyn Shell>,
        command: Command,
        cancelled: &dyn Fn() -> bool,
    ) -> Outcome {
        if cancelled() {
            return Outcome::Cancelled;
        }
        match command {
            Command::ReadBack | Command::Spell => {
                return match (&self.draft, command) {
                    (Some(draft), Command::Spell) => Outcome::Text(spell(draft)),
                    (Some(draft), _) => Outcome::Text(draft.clone()),
                    _ => Outcome::NoDraft,
                };
            }
            Command::Draft(ref line) if !valid_line(line) => return Outcome::SingleLineOnly,
            _ => {}
        }
        let mut shell = shell;
        let state = shell.as_deref_mut().map_or(State::Unknown, Shell::state);
        if cancelled() {
            return Outcome::Cancelled;
        }

        match command {
            Command::Draft(line) => {
                if self.uncertain {
                    return Outcome::Uncertain;
                }
                let old_prompt = self.armed.take();
                let old = self.draft.replace(line);
                let (Some(shell), State::Prompt(prompt)) = (shell, state) else {
                    return Outcome::Kept;
                };
                // A new draft may replace only the exact line we staged at
                // this prompt, or an empty line at a newly observed prompt.
                let old = old.filter(|_| old_prompt == Some(prompt));
                let line = self.draft.as_deref().unwrap_or_default();
                match shell.apply(
                    state,
                    Mutation::Stage {
                        old: old.as_deref().unwrap_or_default(),
                        line,
                    },
                    cancelled,
                ) {
                    Delivery::Observed => {
                        self.armed = Some(prompt);
                        Outcome::Drafted
                    }
                    Delivery::Refused => Outcome::Kept,
                    Delivery::Uncertain => {
                        self.uncertain = true;
                        Outcome::Uncertain
                    }
                }
            }
            Command::Clear => {
                let Some(line) = self.draft.as_deref() else {
                    return Outcome::NoDraft;
                };
                let prompt = self.armed.take();
                let shell_was_cleared = if let (Some(shell), Some(prompt)) = (shell, prompt) {
                    if state != State::Prompt(prompt) {
                        return Outcome::Changed;
                    }
                    match shell.apply(state, Mutation::Clear(line), cancelled) {
                        Delivery::Observed => true,
                        Delivery::Refused => return Outcome::Changed,
                        Delivery::Uncertain => {
                            self.uncertain = true;
                            return Outcome::Uncertain;
                        }
                    }
                } else {
                    false
                };
                self.draft = None;
                self.uncertain = false;
                if shell_was_cleared {
                    Outcome::Cleared
                } else {
                    Outcome::DraftDiscarded
                }
            }
            Command::Run => {
                if self.uncertain {
                    return Outcome::Uncertain;
                }
                let Some(line) = self.draft.as_deref() else {
                    return Outcome::NoDraft;
                };
                let (Some(shell), Some(prompt)) = (shell, self.armed.take()) else {
                    return Outcome::Changed;
                };
                if state != State::Prompt(prompt) {
                    return Outcome::Changed;
                }
                match shell.apply(state, Mutation::Run(line), cancelled) {
                    Delivery::Observed => {
                        self.draft = None;
                        Outcome::Started
                    }
                    Delivery::Refused => Outcome::Changed,
                    Delivery::Uncertain => {
                        self.uncertain = true;
                        Outcome::Uncertain
                    }
                }
            }
            Command::Interrupt => match (shell, state) {
                (Some(shell), State::Foreground { .. }) => {
                    self.armed = None;
                    match shell.apply(state, Mutation::Interrupt, cancelled) {
                        Delivery::Observed => Outcome::InterruptSent,
                        Delivery::Refused => Outcome::Changed,
                        Delivery::Uncertain => Outcome::Uncertain,
                    }
                }
                (_, State::Prompt(_)) => Outcome::Idle,
                _ => Outcome::Unavailable,
            },
            Command::Running => match state {
                State::Foreground { group, .. } => Outcome::Running(group),
                State::Prompt(_) => Outcome::Idle,
                State::Unknown => Outcome::Unavailable,
            },
            Command::LastOutput => shell
                .and_then(Shell::last_output)
                .filter(|output| !output.is_empty())
                .map_or(Outcome::NoOutput, |output| {
                    Outcome::Text(
                        output
                            .chars()
                            .filter(|c| !c.is_control() || *c == '\n')
                            .take(OUTPUT_LIMIT)
                            .collect(),
                    )
                }),
            Command::ReadBack | Command::Spell => unreachable!(),
        }
    }
}

fn spell(line: &str) -> String {
    line.chars()
        .map(|c| match c {
            ' ' => "space".into(),
            '-' => "dash".into(),
            '_' => "underscore".into(),
            '/' => "slash".into(),
            '.' => "period".into(),
            ',' => "comma".into(),
            ':' => "colon".into(),
            ';' => "semicolon".into(),
            '=' => "equals".into(),
            '&' => "ampersand".into(),
            '|' => "pipe".into(),
            '*' => "asterisk".into(),
            '?' => "question mark".into(),
            '!' => "exclamation mark".into(),
            '$' => "dollar sign".into(),
            '#' => "hash".into(),
            '(' => "left parenthesis".into(),
            ')' => "right parenthesis".into(),
            '<' => "less than".into(),
            '>' => "greater than".into(),
            '\\' => "backslash".into(),
            '\'' => "single quote".into(),
            '"' => "double quote".into(),
            c if c.is_ascii_uppercase() => format!("capital {c}"),
            c => c.to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}
