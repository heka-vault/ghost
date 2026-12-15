//! Desktop memory (ADR 0082, issue #256): the coordinator's short-term journal and
//! long-term knowledge, over Ghost's own store ([`ghost_core::desktop_memory`]).
//!
//! - **Record** every desktop action as a typed [`Record`] ([`Memory::record`]). Memory
//!   may answer with an offer (an alias after repeated explicit picks, a skill after a
//!   repeated run), said after the action's own reply and good for [`OFFER_FOR`].
//! - **Answer** the memory phrases ([`parse`], [`Memory::handle`]): what did you just do,
//!   what went wrong, do that again, remember this as, call this, run skill, what do you
//!   know about, forget that, forget everything about, back to it.
//! - **Replay** "do that again" and skills through [`Replay::run`]: every step is found
//!   afresh on the live desktop and checked; the first mismatch stops it.
//! - **Read** for the decision layer ([`Memory::alias`], [`Memory::rank`],
//!   [`Memory::predict`]) and for Ghost's persona ([`Memory::persona_context`]).
//!
//! Memory ranks and prepares. It never authorises an action: everything it names is
//! found again on a fresh observation and acted on only through the coordinator's usual
//! one-use ticket. Nothing here reaches the phone, an outside client or a tool.

pub mod fresh;
pub mod parse;
pub mod predict;
pub mod record;
pub mod replay;
pub mod speech;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use ghost_core::desktop_memory::{
    App, Cue, Entry, Family, KnownApp, NewEntry, Outcome, Step, Target, plain_words,
};
use ghost_core::store::Store;

pub use parse::{Command, parse};
pub use predict::{Bookmark, Prediction};
pub use record::Record;
pub use replay::{Found, Hands, Mismatch, Progress, Replay};

use crate::desktop::targets::Choice;

/// How long an offer waits for its yes.
pub const OFFER_FOR: Duration = Duration::seconds(20);
/// Journal rows read for runs, repetition and predictions.
pub const RECENT: usize = 200;

pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// Something Ghost offered to remember, waiting for the operator's own yes.
#[derive(Clone, Debug)]
pub enum Offer {
    Alias { app: App, cue: Cue, target: Target },
    Skill { app: Option<App>, steps: Vec<Step> },
}

struct Pending {
    offer: Offer,
    made: DateTime<Utc>,
}

/// What the coordinator does with a memory phrase.
#[derive(Debug)]
pub enum Answer {
    /// Say this line.
    Say(String),
    /// Say the line (when not empty), then run the replay through [`Hands`] and say
    /// [`Memory::replayed`]'s line.
    Replay(Replay, String),
    /// Focus the bookmark's application, found afresh among the current windows.
    Back(Bookmark),
    /// Not a memory answer (a yes with nothing offered): route the words as before.
    Pass,
}

/// The coordinator's memory. One per coordinator; a new session id per daemon start, so
/// "before the restart" can be told apart.
pub struct Memory {
    store: Option<Arc<Store>>,
    session: String,
    clock: Clock,
    pending: Option<Pending>,
}

const NO_STORE: &str = "I can't reach my memory right now.";

fn warn(what: &'static str, e: impl std::fmt::Display) {
    tracing::warn!(what, error = %e, "desktop memory: the store failed");
}

impl Memory {
    pub fn new(store: Option<Arc<Store>>) -> Self {
        Self::with_clock(
            store,
            format!("desktop-{}", uuid::Uuid::new_v4()),
            Arc::new(Utc::now),
        )
    }

    pub fn with_clock(store: Option<Arc<Store>>, session: String, clock: Clock) -> Self {
        Self {
            store,
            session,
            clock,
            pending: None,
        }
    }

    /// The store, for the speech-effort adapter that shares it.
    pub fn store(&self) -> Option<Arc<Store>> {
        self.store.clone()
    }

    pub fn session(&self) -> &str {
        &self.session
    }

    fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }

    fn recent(&self) -> Vec<Entry> {
        let Some(store) = &self.store else {
            return vec![];
        };
        store.desktop_journal(RECENT).unwrap_or_else(|e| {
            warn("journal", e);
            vec![]
        })
    }

    /// The application in front. Call when focus moves to a new application, so an
    /// update is seen before anything is learned or ranked. Returns whether the
    /// application was updated (its layout is now forgotten).
    pub fn see(&self, app: &App) -> bool {
        let Some(store) = &self.store else {
            return false;
        };
        store.see_desktop_app(app, self.now()).unwrap_or_else(|e| {
            warn("see", e);
            false
        })
    }

    /// Record an action. Returns an offer to say after the action's own reply.
    pub fn record(&mut self, app: Option<&App>, r: Record) -> Option<String> {
        self.pending = None;
        let store = self.store.clone()?;
        let mut e = NewEntry::new(&self.session, self.now(), r.family, r.outcome);
        e.verb = r.verb;
        e.target = r.target;
        e.cue = r.cue;
        e.app = app.cloned();
        e.verified = r.verified;
        e.route = r.route;
        e.place = r.place;
        e.duration_ms = r.elapsed.as_millis().min(u64::MAX as u128) as u64;
        let entry = match store.record_desktop_action(&e) {
            Ok(entry) => entry,
            Err(err) => {
                warn("record", err);
                return None;
            }
        };
        self.offer_after(&store, &entry, app)
    }

    fn offer_after(&mut self, store: &Store, entry: &Entry, app: Option<&App>) -> Option<String> {
        if entry.outcome != Outcome::Done {
            return None;
        }
        if let (Family::Activate, Some(cue), Some(target), Some(app)) = (
            entry.family,
            entry.cue.as_deref().and_then(Cue::new),
            entry.target.as_ref(),
            app,
        ) {
            let picks = store.desktop_picks(&app.id, &cue).unwrap_or_default();
            let adopted = store.desktop_alias(&app.id, &cue).ok().flatten().is_some();
            if !adopted && predict::alias_offer(&picks, &cue, target) {
                let name = target.name.clone().unwrap_or_default();
                let line = format!(
                    "Next time, {} can mean {}. Say yes to keep that.",
                    cue.as_str(),
                    speech_name(&name)
                );
                self.pending = Some(Pending {
                    offer: Offer::Alias {
                        app: app.clone(),
                        cue,
                        target: target.clone(),
                    },
                    made: self.now(),
                });
                return Some(line);
            }
        }
        let journal = self.recent();
        let steps = predict::repeated(&journal, &self.session)?;
        let known = store.desktop_skill_names(None).unwrap_or_default();
        let already = known.iter().any(|name| {
            Cue::new(name)
                .and_then(|n| store.desktop_skill(&n).ok().flatten())
                .is_some_and(|s| s.steps == steps)
        });
        if already {
            return None;
        }
        let line = format!(
            "You've done these {} steps {} times. Say remember this as, and a name, to keep them.",
            steps.len(),
            predict::SKILL_AFTER
        );
        self.pending = Some(Pending {
            offer: Offer::Skill {
                app: app.cloned(),
                steps,
            },
            made: self.now(),
        });
        Some(line)
    }

    fn take_offer(&mut self) -> Option<Offer> {
        let pending = self.pending.take()?;
        (self.now() - pending.made <= OFFER_FOR).then_some(pending.offer)
    }

    /// Any other command was heard: an offer is good for the next utterance only.
    pub fn heard_other(&mut self) {
        self.pending = None;
    }

    /// A remembered pick for `cue` was not found on a fresh look.
    pub fn missed(&self, app: &App, cue: &str, target: &Target) {
        let (Some(store), Some(cue)) = (&self.store, Cue::new(cue)) else {
            return;
        };
        if let Err(e) =
            store.desktop_pick_missed(&app.id, app.version.as_deref(), &cue, target, self.now())
        {
            warn("missed", e);
        }
    }

    /// The control an adopted alias names in `app`, to be found afresh. Lookup only.
    pub fn alias(&self, app: &str, words: &str) -> Option<Target> {
        let store = self.store.as_ref()?;
        let cue = Cue::new(words)?;
        store
            .desktop_alias(fresh::app_key(app), &cue)
            .ok()
            .flatten()
            .map(|a| a.target)
    }

    /// An alias was used and found (`hit`) or not found afresh.
    pub fn alias_used(&self, app: &str, words: &str, hit: bool) {
        let (Some(store), Some(cue)) = (&self.store, Cue::new(words)) else {
            return;
        };
        if let Err(e) = store.desktop_alias_used(fresh::app_key(app), &cue, hit, self.now()) {
            warn("alias", e);
        }
    }

    /// Order an offer's numbers by what the operator picked before for these words.
    pub fn rank(&self, app: &str, words: &str, choices: &[Choice]) -> Vec<u64> {
        let picks = match (&self.store, Cue::new(words)) {
            (Some(store), Some(cue)) => store
                .desktop_picks(fresh::app_key(app), &cue)
                .unwrap_or_default(),
            _ => vec![],
        };
        fresh::rank(&picks, choices)
    }

    /// Likely next steps, to prepare and never to do.
    pub fn predict(&self) -> Vec<Prediction> {
        predict::next(&self.recent())
    }

    /// Ghost's record of its desktop work, for its persona's prompt in desktop mode.
    pub fn persona_context(&self, limit: usize) -> String {
        speech::persona_context(&self.recent(), &self.session, limit)
    }

    /// Record one step a replay took. Pass as `Replay::run`'s `record`.
    pub fn record_step(&mut self, replay: &Replay, step: &Step, mut r: Record) {
        let app = step
            .app
            .as_deref()
            .and_then(|id| App::new(id, step.app_name.as_deref().unwrap_or(""), None));
        if r.target.is_none() {
            r.target = step.target.clone();
        }
        if r.verb.is_empty() {
            r.verb = step.verb.clone();
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        let mut e = NewEntry::new(&self.session, self.now(), r.family, r.outcome);
        e.verb = r.verb;
        e.target = r.target;
        e.app = app;
        e.verified = r.verified;
        e.route = r.route;
        e.duration_ms = r.elapsed.as_millis().min(u64::MAX as u128) as u64;
        e.skill = replay.name.as_deref().and_then(Cue::new);
        if let Err(err) = store.record_desktop_action(&e) {
            warn("record", err);
        }
    }

    /// What to say when a replay ends, and the skill's tally.
    pub fn replayed(&mut self, replay: &Replay, progress: &Progress) -> String {
        if let (Some(store), Some(name)) = (&self.store, replay.name.as_deref().and_then(Cue::new))
            && let Err(e) = store.desktop_skill_ran(
                &name,
                matches!(progress, Progress::Finished { .. }),
                self.now(),
            )
        {
            warn("skill", e);
        }
        let total = replay.steps.len();
        match progress {
            Progress::Finished { .. } if total == 1 => "Done again, and checked.".into(),
            Progress::Finished { steps } => format!("Done: all {steps} steps, each checked."),
            Progress::Stopped { step, reason } => {
                let at = if total == 1 {
                    String::new()
                } else {
                    format!("I stopped at step {} of {total}. ", step + 1)
                };
                let why = match reason {
                    Mismatch::Fresh(fresh::Fresh::Missing) => {
                        "It isn't where it was, so I didn't act. Say show choices to find it."
                    }
                    Mismatch::Fresh(fresh::Fresh::Several(_)) => {
                        "There's more than one now, so I didn't pick. Say show choices."
                    }
                    Mismatch::Fresh(fresh::Fresh::WrongApp) => {
                        "A different application is in front, so I didn't act."
                    }
                    Mismatch::Fresh(fresh::Fresh::Unnamed | fresh::Fresh::One(_)) => {
                        "I can't find that again from memory. Say show choices."
                    }
                    Mismatch::Outcome(outcome) => speech::advice(*outcome),
                    Mismatch::Evidence { .. } => {
                        "It didn't have the effect it had before, so I stopped. Check the window."
                    }
                };
                format!("{at}{why}")
            }
        }
    }

    fn find_app(&self, cue: &Cue) -> Result<KnownApp, String> {
        let store = self.store.as_ref().ok_or_else(|| NO_STORE.to_string())?;
        let apps = store.desktop_apps().map_err(|e| {
            warn("apps", e);
            NO_STORE.to_string()
        })?;
        let want = cue.as_str();
        let words = |a: &KnownApp| {
            let last = a.id.rsplit('.').next().unwrap_or(&a.id);
            [plain_words(&a.name), plain_words(last)]
        };
        let exact: Vec<&KnownApp> = apps
            .iter()
            .filter(|a| words(a).iter().any(|w| w == want))
            .collect();
        let matches = if exact.is_empty() {
            apps.iter()
                .filter(|a| {
                    words(a)
                        .iter()
                        .any(|w| want.split(' ').all(|part| w.split(' ').any(|x| x == part)))
                })
                .collect()
        } else {
            exact
        };
        match matches.as_slice() {
            [one] => Ok((*one).clone()),
            [] => Err(format!("I don't know an application called {want}.")),
            several => Err(format!(
                "More than one application matches: {}. Say the full name.",
                several
                    .iter()
                    .take(3)
                    .map(|a| speech_name(&a.name))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
    }

    /// Answer a memory phrase. `focused` is the application in front now.
    pub fn handle(&mut self, command: Command, focused: Option<&App>) -> Answer {
        if !matches!(
            command,
            Command::Accept | Command::ForgetThat | Command::Remember(_)
        ) {
            self.pending = None;
        }
        let Some(store) = self.store.clone() else {
            return match command {
                Command::Accept => Answer::Pass,
                _ => Answer::Say(NO_STORE.into()),
            };
        };
        let now = self.now();
        match command {
            Command::WhatDid => Answer::Say(speech::what_did(&self.recent(), &self.session)),
            Command::WhatWentWrong => Answer::Say(speech::went_wrong(
                &store.desktop_failures(3).unwrap_or_default(),
            )),
            Command::Again => self.again(),
            Command::Remember(name) => {
                let steps = match self.take_offer() {
                    Some(Offer::Skill { steps, .. }) => steps,
                    _ => predict::trailing_run(&self.recent(), &self.session),
                };
                if steps.is_empty() {
                    return Answer::Say(
                        "There's nothing just done that I can repeat. Do the steps, then say remember this as, and a name."
                            .into(),
                    );
                }
                let app = skill_app(&steps, focused);
                match store.save_desktop_skill(&self.session, &name, app.as_ref(), &steps, now) {
                    Ok(_) => Answer::Say(format!(
                        "I'll remember {} as {}. Say run skill {}.",
                        match steps.len() {
                            1 => "that step".to_string(),
                            n => format!("those {n} steps"),
                        },
                        name.as_str(),
                        name.as_str()
                    )),
                    Err(e) => {
                        warn("skill", e);
                        Answer::Say("I couldn't keep that as a skill.".into())
                    }
                }
            }
            Command::Call(alias) => {
                let last = self
                    .recent()
                    .into_iter()
                    .find(|e| !matches!(e.family, Family::Read | Family::ReadBack | Family::Alias));
                let Some(last) = last.filter(|e| {
                    e.session == self.session
                        && e.family == Family::Activate
                        && e.outcome == Outcome::Done
                        && e.target.as_ref().is_some_and(|t| t.name.is_some())
                }) else {
                    return Answer::Say(
                        "Use the control first, then say call this, and the name.".into(),
                    );
                };
                let (Some(target), Some(app)) = (
                    last.target.clone(),
                    last.app.as_deref().and_then(|id| {
                        App::new(
                            id,
                            last.app_name.as_deref().unwrap_or(""),
                            last.app_version.as_deref(),
                        )
                    }),
                ) else {
                    return Answer::Say("I can't name that control.".into());
                };
                self.adopt(&store, &app, &alias, &target)
            }
            Command::Accept => match self.take_offer() {
                Some(Offer::Alias { app, cue, target }) => self.adopt(&store, &app, &cue, &target),
                Some(offer @ Offer::Skill { .. }) => {
                    self.pending = Some(Pending { offer, made: now });
                    Answer::Say("Say remember this as, and a name.".into())
                }
                None => Answer::Pass,
            },
            Command::Run(name) => match store.desktop_skill(&name) {
                Ok(Some(skill)) => {
                    let intro = if skill.stale {
                        format!(
                            "The application changed since I learned {}, so I'll check every step.",
                            name.as_str()
                        )
                    } else {
                        String::new()
                    };
                    Answer::Replay(Replay::skill(skill), intro)
                }
                Ok(None) => Answer::Say(format!("I don't have a skill called {}.", name.as_str())),
                Err(e) => {
                    warn("skill", e);
                    Answer::Say(NO_STORE.into())
                }
            },
            Command::Know(name) => match self.find_app(&name) {
                Ok(app) => match store.desktop_knowledge(&app.id) {
                    Ok(Some(k)) => Answer::Say(speech::knowledge(&k)),
                    Ok(None) => Answer::Say(format!("I don't know {} yet.", name.as_str())),
                    Err(e) => {
                        warn("knowledge", e);
                        Answer::Say(NO_STORE.into())
                    }
                },
                Err(line) => Answer::Say(line),
            },
            Command::ForgetThat => {
                if self.take_offer().is_some() {
                    return Answer::Say("Okay, I won't.".into());
                }
                match store.forget_last_desktop_entry() {
                    Ok(Some(e)) => Answer::Say(format!(
                        "I've forgotten that. {}",
                        speech::sentence(&e, "I")
                    )),
                    Ok(None) => Answer::Say("There's nothing to forget.".into()),
                    Err(e) => {
                        warn("forget", e);
                        Answer::Say(NO_STORE.into())
                    }
                }
            }
            Command::ForgetApp(name) => match self.find_app(&name) {
                Ok(app) => match store.forget_desktop_app(&app.id) {
                    Ok(gone) => Answer::Say(format!(
                        "I've forgotten everything about {}: {} records.",
                        speech_name(&app.name),
                        gone.total()
                    )),
                    Err(e) => {
                        warn("forget", e);
                        Answer::Say(NO_STORE.into())
                    }
                },
                Err(line) => Answer::Say(line),
            },
            Command::BackToIt => {
                match predict::back_to_it(&self.recent(), focused.map(|a| a.id.as_str())) {
                    Some(bookmark) => Answer::Back(bookmark),
                    None => Answer::Say("I don't have an earlier place to go back to.".into()),
                }
            }
        }
    }

    fn again(&self) -> Answer {
        let last = self.recent().into_iter().find(|e| {
            !matches!(
                e.family,
                Family::Read | Family::ReadBack | Family::Alias | Family::Skill
            )
        });
        let Some(last) = last else {
            return Answer::Say("I haven't done anything I can repeat yet.".into());
        };
        match last.outcome {
            Outcome::Uncertain => {
                return Answer::Say(
                    "I couldn't verify that last time, so I won't repeat it. Check the destination first."
                        .into(),
                );
            }
            Outcome::Done => {}
            other => {
                return Answer::Say(format!(
                    "That didn't work last time. {}",
                    speech::advice(other)
                ));
            }
        }
        match Step::from_entry(&last) {
            Some(step) => Answer::Replay(Replay::once(step), String::new()),
            None if matches!(
                last.family,
                Family::EditInsert | Family::EditChange | Family::EditUndo | Family::Note
            ) =>
            {
                Answer::Say("I don't keep your words, so I can't repeat that. Say it again.".into())
            }
            None => Answer::Say("I can only repeat a named control or a window.".into()),
        }
    }

    fn adopt(&mut self, store: &Store, app: &App, alias: &Cue, target: &Target) -> Answer {
        match store.adopt_desktop_alias(&self.session, app, alias, target, self.now()) {
            Ok(_) => Answer::Say(format!(
                "Okay. In {}, {} means {}.",
                speech_name(&app.name),
                alias.as_str(),
                speech_name(target.name.as_deref().unwrap_or(""))
            )),
            Err(e) => {
                warn("alias", e);
                Answer::Say("I couldn't keep that name.".into())
            }
        }
    }
}

fn speech_name(name: &str) -> String {
    name.chars().take(48).collect()
}

/// The application a skill belongs to: the one all its steps share, with the focused
/// application's version when it is that one.
fn skill_app(steps: &[Step], focused: Option<&App>) -> Option<App> {
    let first = steps.first()?.app.as_deref()?;
    if steps
        .iter()
        .any(|s| s.app.as_deref().map(fresh::app_key) != Some(fresh::app_key(first)))
    {
        return None;
    }
    match focused {
        Some(app) if fresh::app_key(&app.id) == fresh::app_key(first) => Some(app.clone()),
        _ => App::new(first, steps[0].app_name.as_deref().unwrap_or(""), None),
    }
}
