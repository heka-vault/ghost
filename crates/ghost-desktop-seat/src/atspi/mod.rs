//! Native AT-SPI session for the desktop worker. Keep this connection private
//! to the worker. A failed observation or an attempted action retires the view.
//! Names stay in memory and never become instructions, diagnostics or logs.

pub mod browser;
mod editing;
mod events;
mod geometry;
pub(crate) mod native;
mod reading;
#[cfg(test)]
mod tests;
mod tree;

use std::collections::HashSet;
use std::time::Duration;

use tokio::time::{sleep, timeout};

use super::targets::{Candidate, Context, Evidence};
use events::Events;
pub(super) use geometry::Geometry;
use ghost_desktop_platform::focus::{
    Atspi as Bus, AtspiFocus, Budget, Node, REGISTRY, ROOT, States, Tree,
};
use tree::{Identity, Scope};

mod state {
    pub use ghost_desktop_platform::focus::state::*;
    pub const BUSY: u32 = 3;
    pub const CHECKED: u32 = 4;
    pub const EXPANDED: u32 = 10;
    pub const ICONIFIED: u32 = 15;
    pub const MODAL: u32 = 16;
    pub const PRESSED: u32 = 20;
    pub const SELECTED: u32 = 23;
    pub const SENSITIVE: u32 = 24;
    pub const STALE: u32 = 27;
    pub const VISIBLE: u32 = 30;
}

#[derive(Debug, thiserror::Error, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Failure {
    #[error("The accessibility connection is unavailable. Reconnect to inspect the desktop.")]
    Unavailable,
    #[error("I couldn't identify one active window.")]
    NoWindow,
    #[error("I couldn't confirm keyboard focus in that window.")]
    NoFocus,
    #[error("A dialog may be blocking that window.")]
    Modal,
    #[error("The desktop changed or a control disappeared. Refresh the choices.")]
    Changed,
    #[error("I couldn't inspect the complete window within the limit.")]
    Limit,
}

fn id(node: &Node) -> String {
    format!("{}{}", node.bus, node.path)
}

#[derive(PartialEq, Eq)]
struct Snapshot {
    epoch: u64,
    scope: Scope,
    candidates: Vec<Candidate>,
}

impl Snapshot {
    fn same_context(&self, other: &Self) -> bool {
        self.epoch == other.epoch
            && self.scope.window == other.scope.window
            && self.scope.focus == other.scope.focus
            && self.scope.modal == other.scope.modal
    }

    fn label(&self, name: &str) -> Option<&str> {
        let mut labels = self
            .candidates
            .iter()
            .filter(|c| c.role == "label" && c.name == name);
        let control = labels.next()?;
        labels.next().is_none().then_some(control.object.as_str())
    }

    fn effect(
        &self,
        after: &Self,
        target: &Candidate,
        expected: Option<&(String, String)>,
    ) -> bool {
        if self.scope.window.bus != after.scope.window.bus {
            return false;
        }
        if let Some((before, next)) = expected {
            return self.scope.window == after.scope.window
                && self.scope.modal == after.scope.modal
                && before != next
                && self
                    .label(before)
                    .is_some_and(|id| after.label(next) == Some(id));
        }
        if self.scope.modal != after.scope.modal {
            return self.scope.modal.is_none() || after.scope.modal.is_none();
        }
        if self.scope.window != after.scope.window {
            return false;
        }
        let states = |snapshot: &Self| {
            snapshot
                .candidates
                .iter()
                .zip(&snapshot.scope.entries)
                .find(|(c, _)| {
                    c.object == target.object && c.role == target.role && c.name == target.name
                })
                .map(|(_, entry)| entry.states)
        };
        let (Some(old), Some(new)) = (states(self), states(after)) else {
            return false;
        };
        [
            state::CHECKED,
            state::EXPANDED,
            state::PRESSED,
            state::SELECTED,
        ]
        .into_iter()
        .any(|bit| old.has(bit) != new.has(bit))
    }
}

pub struct Atspi {
    bus: Bus,
    events: Events,
    identity: Identity,
    session: String,
    generation: u64,
    last: Option<Snapshot>,
    expected: Option<(String, String)>,
}

impl Atspi {
    pub async fn connect() -> Result<Self, Failure> {
        timeout(Duration::from_secs(2), async {
            let conn = AtspiFocus::default()
                .connection()
                .await
                .ok_or(Failure::Unavailable)?;
            let events = Events::listen(&conn).await?;
            Ok(Self {
                bus: Bus(conn),
                events,
                identity: Identity::Desktop,
                session: uuid::Uuid::new_v4().to_string(),
                generation: 0,
                last: None,
                expected: None,
            })
        })
        .await
        .map_err(|_| Failure::Unavailable)?
    }

    /// Only for an isolated test desktop whose toolkit omits ACTIVE or FOCUSED.
    /// Supply the fixture's unique name on the accessibility bus.
    #[cfg(any(test, feature = "test-helpers"))]
    pub async fn fixture(bus: &str) -> Result<Self, Failure> {
        if !bus.starts_with(':') || zbus::names::UniqueName::try_from(bus).is_err() {
            return Err(Failure::NoWindow);
        }
        let mut backend = Self::connect().await?;
        backend.identity = Identity::Fixture(bus.into());
        Ok(backend)
    }

    async fn read(&mut self) -> Result<Snapshot, Failure> {
        let epoch = self.events.generation();
        let scope = tree::scan(&self.bus, &self.identity, Budget::default()).await?;
        let scope = if self.events.reset_if_other(&scope.window.bus) {
            let fresh = tree::scan(&self.bus, &self.identity, Budget::default()).await?;
            if fresh.window != scope.window {
                return Err(Failure::Changed);
            }
            fresh
        } else {
            scope
        };
        let mut candidates = Vec::with_capacity(scope.entries.len());
        let mut buttons = HashSet::new();
        for entry in &scope.entries {
            let mut c = native::describe(&self.bus, entry, scope.modal.as_ref().map(id)).await?;
            // GTK 4 exposes the text inside a button as another actionable
            // object. Keep its label without lending its actions to the button.
            if c.role == "button" {
                buttons.insert(&entry.node);
            } else if c.role == "label" && c.label_for.is_none() {
                c.label_for = entry
                    .parent
                    .as_ref()
                    .filter(|n| buttons.contains(*n))
                    .map(id);
            }
            candidates.push(c);
        }
        self.events.check(&self.bus.0, epoch).await?;
        Ok(Snapshot {
            epoch,
            scope,
            candidates,
        })
    }

    fn qualify(&self, candidate: &Candidate) -> Candidate {
        let handle = |id: &str| format!("{}/{}/{}", self.session, self.generation, id);
        Candidate {
            object: handle(&candidate.object),
            label_for: candidate.label_for.as_deref().map(handle),
            ..candidate.clone()
        }
    }

    pub async fn observe(&mut self) -> Result<(Context, Vec<Candidate>), Failure> {
        self.expected = None;
        let previous = self.last.take();
        // Allow a burst already in flight to settle. Never retry dispatch.
        let snapshot = timeout(Budget::default().time, async {
            let epoch = self.events.generation();
            match self.read().await {
                Err(Failure::Changed) if self.events.generation() != epoch => self.read().await,
                result => result,
            }
        })
        .await
        .map_err(|_| Failure::Limit)??;
        if previous
            .as_ref()
            .is_none_or(|old| !old.same_context(&snapshot))
        {
            self.generation += 1;
        }
        let context = Context {
            session: self.session.clone(),
            window: id(&snapshot.scope.window),
            focus_generation: self.generation,
            modal: snapshot.scope.modal.as_ref().map(id),
        };
        let candidates = snapshot
            .candidates
            .iter()
            .map(|c| self.qualify(c))
            .collect();
        self.last = Some(snapshot);
        Ok((context, candidates))
    }

    /// Bind a known status transition to the next dispatch, after observation.
    /// An unrelated label changing cannot establish the requested effect.
    pub fn expect_label(&mut self, before: &str, after: &str) {
        self.expected = Some((before.into(), after.into()));
    }

    async fn revalidate(
        &mut self,
        old: &Snapshot,
        index: usize,
        verb: &str,
    ) -> Result<i32, Failure> {
        if self.events.generation() != old.epoch || self.read().await? != *old {
            return Err(Failure::Changed);
        }
        let entry = &old.scope.entries[index];
        // Read the requested object last, even if it came first in a large tree.
        if self.bus.states(&entry.node).await != Some(entry.states)
            || native::describe(&self.bus, entry, old.scope.modal.as_ref().map(id)).await?
                != old.candidates[index]
        {
            return Err(Failure::Changed);
        }
        let action = native::resolve(&self.bus, &entry.node, verb).await?;
        self.events.check(&self.bus.0, old.epoch).await?;
        Ok(action)
    }

    pub async fn perform(&mut self, target: &Candidate, verb: &str) -> Evidence {
        let expected = self.expected.take();
        let Some(old) = self.last.take() else {
            return Evidence::Refused;
        };
        let Some(index) = old
            .candidates
            .iter()
            .position(|c| self.qualify(c) == *target)
        else {
            return Evidence::Refused;
        };
        if !target.enabled
            || !target.visible
            || !target.verbs.contains(verb)
            || (target.role == "label" && target.label_for.is_some())
            || expected
                .as_ref()
                .is_some_and(|(from, to)| from == to || old.label(from).is_none())
        {
            return Evidence::Refused;
        }
        let budget = Budget::default().time;
        let Ok(Ok(action)) = timeout(budget, self.revalidate(&old, index, verb)).await else {
            return Evidence::Refused;
        };
        // There is exactly one write. A lost reply or a late effect must never
        // be taken as evidence that it is safe to try again.
        match native::invoke(&self.bus, &old.scope.entries[index].node, action).await {
            Ok(false) => return Evidence::Refused,
            Err(_) => return Evidence::Unknown,
            Ok(true) => {}
        }
        timeout(budget, async {
            loop {
                match self.read().await {
                    Ok(after) if old.effect(&after, &old.candidates[index], expected.as_ref()) => {
                        return Evidence::EffectObserved;
                    }
                    Err(Failure::Unavailable | Failure::Limit) => return Evidence::Unknown,
                    _ => sleep(Duration::from_millis(40)).await,
                }
            }
        })
        .await
        .unwrap_or(Evidence::Unknown)
    }
}
