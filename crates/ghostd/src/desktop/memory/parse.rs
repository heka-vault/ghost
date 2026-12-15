//! The memory phrases, in the shape of `reader::parse`: normalized words in, a typed
//! command out, None for anything else. A name in a phrase is a short label the operator
//! chose (an alias, a skill, an application), never a payload of text.

use ghost_core::desktop_memory::{Cue, MAX_CUE_WORDS};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// "what did you just do"
    WhatDid,
    /// "what went wrong"
    WhatWentWrong,
    /// "do that again": found afresh, never replayed from a stored place.
    Again,
    /// "remember this as <name>": keep the run just done as a skill.
    Remember(Cue),
    /// "call this <alias>": adopt an alias for the control just used.
    Call(Cue),
    /// "run <skill>": replay a skill one checked step at a time.
    Run(Cue),
    /// "what do you know about <application>"
    Know(Cue),
    /// "forget that": the last thing remembered, or the offer on the table.
    ForgetThat,
    /// "forget everything about <application>"
    ForgetApp(Cue),
    /// "back to it": the place before the interruption.
    BackToIt,
    /// "yes" to an offer Ghost just made; meaningless without one.
    Accept,
}

const WHAT_DID: &[&str] = &[
    "what did you just do",
    "what did you do",
    "what was that",
    "what just happened",
];
const WENT_WRONG: &[&str] = &[
    "what went wrong",
    "why did that fail",
    "what failed",
    "why didn t that work",
    "why did that not work",
];
// "repeat" and "repeat that" are the reader's: they say the last line again.
const AGAIN: &[&str] = &["do that again", "do it again", "again", "same again"];
const FORGET_THAT: &[&str] = &[
    "forget that",
    "forget the last one",
    "forget the last thing",
];
const BACK: &[&str] = &[
    "back to it",
    "go back to it",
    "back to what i was doing",
    "resume what i was doing",
];
const ACCEPT: &[&str] = &["yes", "yes please", "keep it", "yes keep it"];

const REMEMBER: &[&str] = &[
    "remember this as ",
    "remember that as ",
    "save this as ",
    "remember these steps as ",
];
const CALL: &[&str] = &["call this ", "call that ", "name this "];
const RUN: &[&str] = &["run skill ", "run the skill ", "replay "];
const KNOW: &[&str] = &[
    "what do you know about ",
    "what have you learned about ",
    "what did you learn about ",
];
const FORGET_APP: &[&str] = &[
    "forget everything about ",
    "forget all about ",
    "forget what you know about ",
];

fn named<'a>(core: &'a str, leads: &[&str]) -> Option<&'a str> {
    leads.iter().find_map(|lead| core.strip_prefix(lead))
}

fn label(rest: &str) -> Option<Cue> {
    let rest = rest.strip_prefix("the ").unwrap_or(rest);
    if rest.split(' ').count() > MAX_CUE_WORDS {
        return None;
    }
    Cue::new(rest)
}

/// `core` is the coordinator's normalized utterance with a leading "please" and a
/// trailing "please" already gone.
pub fn parse(core: &str) -> Option<Command> {
    if WHAT_DID.contains(&core) {
        return Some(Command::WhatDid);
    }
    if WENT_WRONG.contains(&core) {
        return Some(Command::WhatWentWrong);
    }
    if AGAIN.contains(&core) {
        return Some(Command::Again);
    }
    if FORGET_THAT.contains(&core) {
        return Some(Command::ForgetThat);
    }
    if BACK.contains(&core) {
        return Some(Command::BackToIt);
    }
    if ACCEPT.contains(&core) {
        return Some(Command::Accept);
    }
    if let Some(rest) = named(core, REMEMBER) {
        return label(rest).map(Command::Remember);
    }
    if let Some(rest) = named(core, FORGET_APP) {
        return label(rest).map(Command::ForgetApp);
    }
    if let Some(rest) = named(core, KNOW) {
        return label(rest).map(Command::Know);
    }
    if let Some(rest) = named(core, RUN) {
        return label(rest).map(Command::Run);
    }
    if let Some(rest) = named(core, CALL) {
        return label(rest).map(Command::Call);
    }
    None
}
