//! Replaying from memory: "do that again" is a replay of one step, a skill of several.
//! Each step is found afresh on the live desktop ([`super::fresh`]), done once, and its
//! evidence compared with what the step expects; the first mismatch stops the replay. An
//! uncertain action is never tried again, and Stop drops the replay with its future.

use std::time::Duration;

use async_trait::async_trait;
use ghost_core::desktop_memory::{Family, Outcome, Skill, Step, Verified};
use tokio::time::Instant;

use super::fresh::Fresh;
use super::record::Record;

/// Why a replay stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mismatch {
    /// A fresh look did not find exactly one match.
    Fresh(Fresh),
    /// The action ran and came out otherwise.
    Outcome(Outcome),
    /// The action ran, but the evidence was not what the step expects.
    Evidence { expected: Verified, got: Verified },
}

/// Where a replay stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Every step was done and checked.
    Finished { steps: usize },
    /// Stopped before step `step` (from zero) could be checked.
    Stopped { step: usize, reason: Mismatch },
}

/// What the desktop must do for a replay. The coordinator implements it over its own
/// controls: `find` observes afresh and resolves with [`super::fresh`], `act` performs
/// exactly what was found once.
#[async_trait]
pub trait Hands: Send {
    /// Find the step's target now. The token is valid only for the following `act`.
    async fn find(&mut self, step: &Step) -> Result<Found, Fresh>;
    /// Do the step on what was found. Returns the action as the journal records it.
    async fn act(&mut self, step: &Step, found: Found) -> Record;
}

/// A fresh match, good for one action on the observation it came from.
#[derive(Debug, PartialEq, Eq)]
pub struct Found {
    /// The observation's number of the control, or the window's index.
    pub index: u64,
}

/// A replay in progress.
#[derive(Debug)]
pub struct Replay {
    /// The skill's name, None for "do that again".
    pub name: Option<String>,
    pub steps: Vec<Step>,
    /// The application was updated since the skill was recorded.
    pub stale: bool,
}

impl Replay {
    pub fn once(step: Step) -> Self {
        Self {
            name: None,
            steps: vec![step],
            stale: false,
        }
    }

    pub fn skill(skill: Skill) -> Self {
        Self {
            name: Some(skill.name),
            steps: skill.steps,
            stale: skill.stale,
        }
    }

    /// Run every step, checking each, and stop on the first mismatch. `record` is
    /// called for every action taken, so the journal holds the replay's own steps.
    pub async fn run(
        &self,
        hands: &mut dyn Hands,
        mut record: impl FnMut(&Step, Record) + Send,
    ) -> Progress {
        for (i, step) in self.steps.iter().enumerate() {
            let started = Instant::now();
            let found = match hands.find(step).await {
                Ok(found) => found,
                Err(fresh) => {
                    let mut r = super::record::not_found(
                        step.target.as_ref().map(|t| t.role.as_str()),
                        "",
                        matches!(fresh, Fresh::Several(_)),
                        started.elapsed(),
                    );
                    r.family = step.family;
                    record(step, r);
                    return Progress::Stopped {
                        step: i,
                        reason: Mismatch::Fresh(fresh),
                    };
                }
            };
            let done = hands.act(step, found).await;
            let (outcome, got) = (done.outcome, done.verified);
            record(step, done);
            if outcome != Outcome::Done {
                return Progress::Stopped {
                    step: i,
                    reason: Mismatch::Outcome(outcome),
                };
            }
            if !evidence_matches(step, got) {
                return Progress::Stopped {
                    step: i,
                    reason: Mismatch::Evidence {
                        expected: step.expect,
                        got,
                    },
                };
            }
        }
        Progress::Finished {
            steps: self.steps.len(),
        }
    }
}

/// The evidence after a step must be the evidence it was learned with. A window step
/// is checked by focus; a control by its observed effect.
pub fn evidence_matches(step: &Step, got: Verified) -> bool {
    match step.family {
        Family::Window | Family::OpenApp => got == Verified::Focus,
        _ => got == step.expect && got != Verified::Unverified,
    }
}

/// A bound for one replay, so a long skill cannot hold the floor: 20 steps at the most
/// (the store's bound) and this much time per step, after which the coordinator's
/// own deadlines apply.
pub const STEP_BUDGET: Duration = Duration::from_secs(5);
