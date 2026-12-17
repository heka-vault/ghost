//! What the coordinator's outcomes become in the journal. Each function takes the
//! coordinator's own types and keeps their kind only: an edit's words, a read's text, a
//! note's body and a window's title have no field here.

use std::time::Duration;

use ghost_core::desktop_memory::{Cue, Family, Outcome, Region, Route, Target, Verified};

use crate::desktop::{edit, targets, windows};

/// One action, ready for [`super::Memory::record`], which adds the session, the time and
/// the application.
#[derive(Clone, Debug)]
pub struct Record {
    pub family: Family,
    pub verb: String,
    pub target: Option<Target>,
    pub cue: Option<Cue>,
    pub outcome: Outcome,
    pub verified: Verified,
    pub route: Option<Route>,
    pub place: Option<Region>,
    pub elapsed: Duration,
}

impl Record {
    fn new(family: Family, outcome: Outcome, verified: Verified, elapsed: Duration) -> Self {
        Self {
            family,
            verb: String::new(),
            target: None,
            cue: None,
            outcome,
            verified,
            route: None,
            place: None,
            elapsed,
        }
    }

    /// The route the action took, when the coordinator knows it.
    pub fn via(mut self, route: Route) -> Self {
        self.route = Some(route);
        self
    }

    /// Where the control was in its window, when the worker reported its frame.
    pub fn at(mut self, place: Option<Region>) -> Self {
        self.place = place;
        self
    }
}

/// An activation of a numbered or named control. `cue` is the operator's words for the
/// control when they named it ("click save") and then confirmed it by a unique match or
/// an explicit number; None when they chose by number alone.
pub fn activation(
    role: &str,
    name: &str,
    verb: &str,
    cue: Option<&str>,
    outcome: &targets::Outcome,
    elapsed: Duration,
) -> Record {
    let (outcome, verified) = match outcome {
        targets::Outcome::Done => (Outcome::Done, Verified::Effect),
        targets::Outcome::Unchanged => (Outcome::Unchanged, Verified::Unchanged),
        targets::Outcome::TargetChanged => (Outcome::Moved, Verified::Unverified),
        targets::Outcome::Blocked => (Outcome::Blocked, Verified::Unverified),
        targets::Outcome::Uncertain => (Outcome::Uncertain, Verified::Unverified),
    };
    let mut r = Record::new(Family::Activate, outcome, verified, elapsed).via(Route::Accessible);
    r.verb = verb.to_owned();
    r.target = Target::new(role, name);
    // A cue describes a named control; beside a text field or a password field it could
    // only be what the operator said about its content.
    if r.target.as_ref().is_some_and(|t| t.name.is_some()) {
        r.cue = cue.and_then(Cue::new);
    }
    r
}

/// A named control that was not there, or was there more than once.
pub fn not_found(role: Option<&str>, cue: &str, several: bool, elapsed: Duration) -> Record {
    let outcome = if several {
        Outcome::Ambiguous
    } else {
        Outcome::NotFound
    };
    let mut r = Record::new(Family::Activate, outcome, Verified::Unverified, elapsed);
    r.target = role.and_then(|role| Target::new(role, ""));
    r.cue = Cue::new(cue);
    r
}

/// A text command. The command's words are matched by kind only and never kept.
pub fn edit(command: &edit::Command, outcome: &edit::Outcome, elapsed: Duration) -> Record {
    let family = match command {
        edit::Command::Insert(_) => Family::EditInsert,
        edit::Command::Change { .. } => Family::EditChange,
        edit::Command::Undo => Family::EditUndo,
        edit::Command::ReadBack | edit::Command::Instructions => Family::ReadBack,
    };
    let (outcome, verified) = match outcome {
        edit::Outcome::Done | edit::Outcome::Undone => (Outcome::Done, Verified::ReadBack),
        edit::Outcome::ReadBack(_) | edit::Outcome::Instructions => {
            (Outcome::Done, Verified::Unverified)
        }
        edit::Outcome::Ambiguous(_) => (Outcome::Ambiguous, Verified::Unverified),
        edit::Outcome::Missing => (Outcome::NotFound, Verified::Unverified),
        edit::Outcome::Unchanged => (Outcome::Unchanged, Verified::ReadBack),
        edit::Outcome::Changed => (Outcome::Moved, Verified::Unverified),
        edit::Outcome::NoEdit | edit::Outcome::Blocked | edit::Outcome::Composing => {
            (Outcome::Blocked, Verified::Unverified)
        }
        edit::Outcome::Uncertain => (Outcome::Uncertain, Verified::Unverified),
    };
    let mut r = Record::new(family, outcome, verified, elapsed);
    r.target = Target::new("text", "");
    r
}

/// A window command. The window's title is never kept; the application is.
pub fn window(
    command: &windows::Command,
    result: &Result<(), windows::Failure>,
    elapsed: Duration,
) -> Record {
    let (family, verb) = match command {
        windows::Command::Focus(_) => (Family::Window, "focus"),
        windows::Command::Open(_) => (Family::OpenApp, "open"),
        windows::Command::Other => (Family::Window, "other"),
        windows::Command::Back => (Family::Window, "back"),
        windows::Command::Tile(_) => (Family::Window, "tile"),
        windows::Command::Move(_) => (Family::Window, "move"),
    };
    let (outcome, verified) = match result {
        Ok(()) => (Outcome::Done, Verified::Focus),
        Err(windows::Failure::Changed) => (Outcome::Moved, Verified::Unverified),
        Err(windows::Failure::Ambiguous) => (Outcome::Ambiguous, Verified::Unverified),
        Err(windows::Failure::NoPrevious) => (Outcome::NotFound, Verified::Unverified),
        Err(windows::Failure::Uncertain) => (Outcome::Uncertain, Verified::Unverified),
        Err(windows::Failure::Unavailable | windows::Failure::Refused) => {
            (Outcome::Blocked, Verified::Unverified)
        }
    };
    let mut r = Record::new(family, outcome, verified, elapsed).via(Route::Shell);
    r.verb = verb.into();
    r
}

/// A reading command (where am I, read text, read screen). Nothing read is kept.
pub fn read(elapsed: Duration) -> Record {
    Record::new(Family::Read, Outcome::Done, Verified::Unverified, elapsed)
}

/// A voice note was taken. Its words are the notes module's, never memory's.
pub fn note(outcome: Outcome, elapsed: Duration) -> Record {
    Record::new(Family::Note, outcome, Verified::Unverified, elapsed)
}

/// Stop cut an action short.
pub fn cancelled(family: Family, elapsed: Duration) -> Record {
    Record::new(family, Outcome::Cancelled, Verified::Unverified, elapsed)
}

/// One action in Ghost's own session, checked on a fresh export. Typed
/// text is a kind only here; a label is the control's visible name.
pub fn seat(
    task: &crate::desktop::seat::Task,
    outcome: crate::desktop::seat::Outcome,
    effect_seen: bool,
    elapsed: Duration,
) -> Record {
    use crate::desktop::seat::{Outcome as O, Task};
    let (family, verb, route) = match task {
        Task::Click(_) => (Family::Activate, "click", Route::Pointer),
        Task::Type(_) => (Family::EditInsert, "type", Route::EditableText),
        Task::Window(_) => (Family::Window, "place", Route::Shell),
        Task::Launch(_) => (Family::OpenApp, "open", Route::Shell),
        Task::Find(_) => (Family::Read, "find", Route::Pointer),
        Task::Send => (Family::Activate, "send", Route::Pointer),
    };
    let (outcome, verified) = match outcome {
        O::Verified if effect_seen => (Outcome::Done, Verified::Effect),
        O::Verified => (Outcome::Done, Verified::Receipt),
        O::Unverified => (Outcome::Unchanged, Verified::Unverified),
        O::Changed => (Outcome::Moved, Verified::Unverified),
        O::Refused => (Outcome::NotFound, Verified::Unverified),
        O::Unavailable => (Outcome::Blocked, Verified::Unverified),
        O::Uncertain => (Outcome::Uncertain, Verified::Unverified),
    };
    let mut r = Record::new(family, outcome, verified, elapsed).via(route);
    r.verb = verb.to_owned();
    r.target = match task {
        Task::Click(label) => Target::new("button", label),
        Task::Type(_) => Target::new("text", ""),
        Task::Launch(name) => Target::new("application", name),
        Task::Send => Target::new("button", "send"),
        Task::Window(_) | Task::Find(_) => None,
    };
    if let Task::Click(label) = task {
        r.cue = Cue::new(label);
    }
    r
}

/// One namespace per explicit application shorthand. Forgetting an alias
/// must never delete the application's activity or any other shorthand.
impl super::Memory {
    fn shorthand(words: &str) -> Option<(ghost_core::desktop_memory::App, Cue)> {
        use sha2::{Digest, Sha256};
        let cue = Cue::new(words)?;
        let id = format!("ghost.role.{:x}", Sha256::digest(cue.as_str().as_bytes()));
        Some((
            ghost_core::desktop_memory::App::new(&id, cue.as_str(), None)?,
            cue,
        ))
    }

    pub(crate) fn application(&self, words: &str) -> Option<String> {
        let (scope, cue) = Self::shorthand(words)?;
        let target = self.store()?.desktop_alias(&scope.id, &cue).ok()??.target;
        (target.role == "application").then_some(target.name)?
    }

    pub(crate) fn name_application(&self, words: &str, desktop_id: &str) -> Option<()> {
        let (scope, cue) = Self::shorthand(words)?;
        let target = Target::new("application", desktop_id)?;
        self.store()?
            .adopt_desktop_alias(self.session(), &scope, &cue, &target, self.now())
            .ok()?;
        Some(())
    }

    pub(crate) fn forget_application(&self, words: &str) -> Option<()> {
        let (scope, _) = Self::shorthand(words)?;
        self.store()?.forget_desktop_app(&scope.id).ok()?;
        Some(())
    }
}
