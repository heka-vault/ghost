//! Local speech-effort decisions. Answers refer to a view or bookmark only.
//! The coordinator owns delivery, invalidation, revalidation and dispatch.

pub mod choices;
pub mod handles;
pub mod memory;
pub mod resume;

pub const MAX_CHOICES: usize = 64;
pub type Id = u64;

/// Coordinator-issued identity for one immutable view. Include delivery epoch
/// and invalidate on changes to targets, order, focus, modal or worker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct View(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cue {
    Windows,
    Choices,
    Read,
    Next,
    Back,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Cues {
    pub windows: bool,
    pub choices: bool,
    pub read: bool,
    pub next: bool,
    pub back: bool,
}

impl Cues {
    pub fn allows(self, cue: Cue) -> bool {
        match cue {
            Cue::Windows => self.windows,
            Cue::Choices => self.choices,
            Cue::Read => self.read,
            Cue::Next => self.next,
            Cue::Back => self.back,
        }
    }
}

/// Only the input owner can attest this. A transcript alone cannot distinguish
/// a one-word command from the same word spoken in conversation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Input {
    FinalAddressedCommand,
    Unverified,
    Literal,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    EnableCues,
    DisableCues,
    Cue(Cue),
    Other,
    All,
    SplitAnswer(choices::Answer),
    Handle(handles::Handle),
    Resume,
}

/// Pass the normalized core only after existing local Stop handling. A cue
/// requires both a disclosed binding and a valid target in the current state.
pub fn parse(core: &str, input: Input, enabled: Option<Cues>, available: Cues) -> Option<Command> {
    if input != Input::FinalAddressedCommand || core.len() > 64 {
        return None;
    }
    let cue = match core {
        "short cues on" => return Some(Command::EnableCues),
        "short cues off" => return Some(Command::DisableCues),
        "the other one" => return Some(Command::Other),
        "all" => return Some(Command::All),
        "back to it" => return Some(Command::Resume),
        "windows" => Cue::Windows,
        "choices" => Cue::Choices,
        "read" => Cue::Read,
        "next" => Cue::Next,
        "back" => Cue::Back,
        _ => {
            return choices::parse_answer(core)
                .map(Command::SplitAnswer)
                .or_else(|| {
                    core.strip_prefix("handle ")
                        .and_then(handles::Handle::parse)
                        .map(Command::Handle)
                });
        }
    };
    (enabled?.allows(cue) && available.allows(cue)).then_some(Command::Cue(cue))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_gated_cues() {
        let bindings = Cues {
            windows: true,
            read: true,
            ..Cues::default()
        };
        for (words, input, mode, available, expected) in [
            (
                "windows",
                Input::FinalAddressedCommand,
                Some(bindings),
                bindings,
                Some(Command::Cue(Cue::Windows)),
            ),
            ("windows", Input::Literal, Some(bindings), bindings, None),
            ("windows", Input::Unverified, Some(bindings), bindings, None),
            (
                "windows",
                Input::FinalAddressedCommand,
                None,
                bindings,
                None,
            ),
            (
                "read",
                Input::FinalAddressedCommand,
                Some(bindings),
                Cues::default(),
                None,
            ),
            (
                "next",
                Input::FinalAddressedCommand,
                Some(bindings),
                bindings,
                None,
            ),
            (
                "read that",
                Input::FinalAddressedCommand,
                Some(bindings),
                bindings,
                None,
            ),
            (
                "short cues on",
                Input::FinalAddressedCommand,
                None,
                bindings,
                Some(Command::EnableCues),
            ),
            (
                "the other one",
                Input::FinalAddressedCommand,
                None,
                bindings,
                Some(Command::Other),
            ),
            (
                "all",
                Input::FinalAddressedCommand,
                None,
                bindings,
                Some(Command::All),
            ),
            (
                "handle maple",
                Input::FinalAddressedCommand,
                None,
                bindings,
                Some(Command::Handle(handles::Handle::Maple)),
            ),
            (
                "back to it",
                Input::FinalAddressedCommand,
                None,
                bindings,
                Some(Command::Resume),
            ),
        ] {
            assert_eq!(
                parse(words, input, mode, available),
                expected,
                "{words:?} {input:?} {mode:?} {available:?}"
            );
        }
    }
}
