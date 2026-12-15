//! Finding a remembered target again. Memory holds a role and a name, never an object
//! id, a number or a place on screen; each use looks at the current desktop and acts only
//! on exactly one live match.

use ghost_core::desktop_memory::{Fact, Step, plain_words};

use crate::desktop::decision::ACTIVATE;
use crate::desktop::targets::Choice;
use crate::desktop::windows::Place;

/// What a fresh look found for a remembered step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fresh {
    /// Exactly one live match: its number on this observation.
    One(u64),
    /// Nothing matches now: it moved, was renamed or is gone. Never act.
    Missing,
    /// More than one match: offer them, never pick from memory.
    Several(Vec<u64>),
    /// The focused application is not the one the step was learned in.
    WrongApp,
    /// The step names no control memory can find (a role kept without its name).
    Unnamed,
}

/// The application id as memory keeps it.
pub fn app_key(id: &str) -> &str {
    id.strip_suffix(".desktop").unwrap_or(id)
}

fn same_name(choice: &Choice, name: &str) -> bool {
    std::iter::once(&choice.target.name)
        .chain(&choice.labels)
        .any(|label| plain_words(label) == name)
}

/// Find a control step's target in a complete, current observation.
pub fn control(step: &Step, focused_app: Option<&str>, choices: &[Choice]) -> Fresh {
    if let (Some(want), Some(now)) = (step.app.as_deref(), focused_app)
        && app_key(want) != app_key(now)
    {
        return Fresh::WrongApp;
    }
    let Some(target) = &step.target else {
        return Fresh::Unnamed;
    };
    let Some(name) = target.spoken_name() else {
        return Fresh::Unnamed;
    };
    // Only a conventional activation verb, as `activate` requires.
    let verb = if ACTIVATE.contains(&step.verb.as_str()) {
        step.verb.as_str()
    } else {
        return Fresh::Unnamed;
    };
    let found: Vec<u64> = choices
        .iter()
        .filter(|c| {
            c.target.enabled
                && c.target.visible
                && plain_words(&c.target.role) == target.role
                && c.target.verbs.contains(verb)
                && same_name(c, &name)
        })
        .map(|c| c.number)
        .collect();
    match found.as_slice() {
        [] => Fresh::Missing,
        [one] => Fresh::One(*one),
        _ => Fresh::Several(found),
    }
}

/// Find a window step's application among the current windows. Returns the index into
/// `places`.
pub fn window(step: &Step, places: &[Place]) -> Result<usize, Fresh> {
    let Some(app) = step.app.as_deref() else {
        return Err(Fresh::Unnamed);
    };
    let found: Vec<usize> = places
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.dialog && p.app_id.as_deref().map(app_key) == Some(app_key(app)))
        .map(|(i, _)| i)
        .collect();
    match found.as_slice() {
        [] => Err(Fresh::Missing),
        [one] => Ok(*one),
        _ => Err(Fresh::Several(
            found.iter().map(|i| *i as u64 + 1).collect(),
        )),
    }
}

/// Order the numbers of an offer by what explicit picks chose for the same words
/// before, best first; the rest keep their order. Ranking only: it never removes a
/// choice and never chooses one.
pub fn rank(picks: &[Fact], choices: &[Choice]) -> Vec<u64> {
    let score = |c: &Choice| {
        picks
            .iter()
            .filter(|p| {
                p.target.as_ref().is_some_and(|t| {
                    plain_words(&c.target.role) == t.role
                        && t.spoken_name().is_some_and(|n| same_name(c, &n))
                })
            })
            .map(Fact::score)
            .max()
            .unwrap_or(0)
    };
    let mut ranked: Vec<(i64, usize, u64)> = choices
        .iter()
        .enumerate()
        .map(|(i, c)| (score(c), i, c.number))
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    ranked.into_iter().map(|(_, _, n)| n).collect()
}
