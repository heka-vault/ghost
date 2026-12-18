//! Short-lived spoken choices for a single desktop worker (ADR 0082).
//! Keep one [`View`] through focus changes. Give [`View::refresh`] a complete,
//! current observation in reading order, never a filtered page or a delta.

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

/// Change the session on worker or Shell restart. Window handles must be
/// unique for the window's lifetime. Advance the generation even on a
/// focus change away and back to the same window.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    pub session: String,
    pub window: String,
    pub focus_generation: u64,
    pub modal: Option<String>,
}

/// An object in the observed window. The worker qualifies each object ID
/// with its application and incarnation, e.g. when a toolkit reuses paths.
/// Role and verb names are canonical platform identifiers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub object: String,
    pub modal: Option<String>,
    pub name: String,
    pub role: String,
    pub verbs: BTreeSet<String>,
    pub visible: bool,
    pub enabled: bool,
    /// Explicit relation from a label to the control it describes.
    pub label_for: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub number: u64,
    pub target: Candidate,
    pub labels: BTreeSet<String>,
}

pub struct View {
    context: Context,
    choices: Vec<Choice>,
    last_number: u64,
    revision: u64,
}

impl View {
    pub fn new(context: Context) -> Self {
        Self {
            context,
            choices: Vec::new(),
            last_number: 0,
            revision: 0,
        }
    }

    /// Retire a number permanently if its object disappears or changes
    /// meaning. A change of context retires every outstanding number.
    pub fn refresh(&mut self, context: Context, candidates: Vec<Candidate>) {
        self.revision += 1;
        // A missing Shell or worker identity cannot identify a live target.
        if context.session.is_empty()
            || context.window.is_empty()
            || context.modal.as_deref() == Some("")
        {
            self.choices.clear();
            self.context = context;
            return;
        }
        let previous: HashMap<_, _> = self
            .choices
            .drain(..)
            .map(|c| (c.target.object.clone(), c))
            .collect();
        let mut counts = HashMap::new();
        let mut labels = HashMap::<_, BTreeSet<_>>::new();
        for c in &candidates {
            *counts.entry(c.object.clone()).or_insert(0) += 1;
        }
        let unique = |c: &Candidate| !c.object.is_empty() && counts[&c.object] == 1;
        for c in &candidates {
            if unique(c)
                && c.visible
                && c.modal == context.modal
                && c.role == "label"
                && let Some(control) = &c.label_for
            {
                labels
                    .entry(control.clone())
                    .or_default()
                    .insert(c.name.clone());
            }
        }
        for target in candidates {
            if !target.visible
                || !target.enabled
                || target.modal != context.modal
                || target.verbs.is_empty()
                || !unique(&target)
                || (target.role == "label" && target.label_for.is_some())
            {
                continue;
            }
            let labels = labels.remove(&target.object).unwrap_or_default();
            let number = match previous.get(&target.object) {
                Some(old)
                    if context == self.context && old.target == target && old.labels == labels =>
                {
                    old.number
                }
                _ => {
                    self.last_number += 1;
                    self.last_number
                }
            };
            self.choices.push(Choice {
                number,
                target,
                labels,
            });
        }
        self.context = context;
    }

    pub fn choices(&self) -> &[Choice] {
        &self.choices
    }

    /// Offer all matches for disambiguation. Label text can name its
    /// control, but the role and requested action must belong to the control.
    pub fn named(&self, name: &str, role: &str, verb: &str) -> Vec<&Choice> {
        let name = name.trim().to_lowercase();
        self.choices
            .iter()
            .filter(|c| {
                !name.is_empty()
                    && c.target.role == role
                    && c.target.verbs.contains(verb)
                    && std::iter::once(&c.target.name)
                        .chain(&c.labels)
                        .any(|s| s.trim().to_lowercase() == name)
            })
            .collect()
    }

    /// Issue only for a new user instruction. A number from an earlier
    /// worker must be discarded when the worker's session ends.
    pub fn ticket(&self, number: u64, verb: &str) -> Result<Ticket, Outcome> {
        let choice = self
            .choices
            .iter()
            .find(|c| c.number == number)
            .ok_or(Outcome::TargetChanged)?;
        if !choice.target.verbs.contains(verb) {
            return Err(Outcome::Blocked);
        }
        Ok(Ticket {
            context: self.context.clone(),
            revision: self.revision,
            choice: choice.clone(),
            verb: verb.to_owned(),
        })
    }
}

/// Evidence returned by the backend after checking the requested effect.
/// A successful transport acknowledgement alone is [`Evidence::Unknown`].
pub enum Evidence {
    EffectObserved,
    ConfirmedUnchanged,
    Refused,
    Unknown,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[must_use]
pub enum Outcome {
    Done,
    Unchanged,
    TargetChanged,
    Blocked,
    Uncertain,
}

/// Single use. Refresh from the live desktop immediately before dispatch.
/// On uncertain delivery inspect the destination instead of trying again.
pub struct Ticket {
    context: Context,
    revision: u64,
    choice: Choice,
    verb: String,
}

impl Ticket {
    pub async fn dispatch(
        self,
        fresh: &View,
        perform: impl AsyncFnOnce(&Candidate, &str) -> Evidence,
    ) -> Outcome {
        if fresh.context != self.context || !fresh.choices.contains(&self.choice) {
            return Outcome::TargetChanged;
        }
        if fresh.revision <= self.revision {
            return Outcome::Blocked;
        }
        match perform(&self.choice.target, &self.verb).await {
            Evidence::EffectObserved => Outcome::Done,
            Evidence::ConfirmedUnchanged => Outcome::Unchanged,
            Evidence::Refused => Outcome::Blocked,
            Evidence::Unknown => Outcome::Uncertain,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> Context {
        Context {
            session: "worker".into(),
            window: "editor".into(),
            focus_generation: 1,
            modal: None,
        }
    }

    fn save(id: &str) -> Candidate {
        Candidate {
            object: id.into(),
            name: "Save".into(),
            role: "button".into(),
            verbs: BTreeSet::from(["click".into()]),
            visible: true,
            enabled: true,
            modal: None,
            label_for: None,
        }
    }

    #[test]
    fn only_a_related_label_names_its_control_and_never_lends_it_actions() {
        let mut view = View::new(context());
        let label = Candidate {
            role: "label".into(),
            name: "Save draft".into(),
            label_for: Some("a".into()),
            verbs: BTreeSet::from(["copy".into()]),
            ..save("child")
        };
        let other = Candidate {
            role: "label".into(),
            ..save("other")
        };
        let invalid = |id: &str| Candidate {
            object: id.into(),
            name: "Wrong".into(),
            ..label.clone()
        };
        view.refresh(
            context(),
            vec![
                invalid(""),
                invalid("dup"),
                invalid("dup"),
                label,
                save("a"),
                other,
                save("b"),
            ],
        );
        assert_eq!(view.choices().len(), 3);
        for (name, role, verb, expected) in [
            ("save", "button", "click", vec!["a", "b"]),
            ("Save draft", "button", "click", vec!["a"]),
            ("Save draft", "button", "copy", vec![]),
            ("Wrong", "button", "click", vec![]),
            ("Save", "label", "click", vec!["other"]),
        ] {
            let ids: Vec<_> = view
                .named(name, role, verb)
                .into_iter()
                .map(|c| c.target.object.as_str())
                .collect();
            assert_eq!(ids, expected, "{name} {role} {verb}");
        }
    }

    #[test]
    fn refresh_preserves_numbers_across_reordering_and_retires_removed_choices() {
        let mut view = View::new(context());
        for (objects, expected) in [
            (["a", "b"], [1, 2]),
            (["b", "a"], [2, 1]),
            (["b", "c"], [2, 3]),
            (["a", "b"], [4, 2]),
        ] {
            view.refresh(context(), objects.map(save).into());
            let numbers: Vec<_> = view.choices().iter().map(|c| c.number).collect();
            assert_eq!(numbers, expected, "{objects:?}");
        }
        assert!(matches!(
            view.ticket(1, "click"),
            Err(Outcome::TargetChanged)
        ));
        assert!(matches!(view.ticket(2, "copy"), Err(Outcome::Blocked)));
    }

    #[tokio::test]
    async fn only_a_fresh_unchanged_target_can_receive_an_action() {
        let mut view = View::new(context());
        for change in [
            "session",
            "window",
            "missing session",
            "missing window",
            "focus",
            "modal",
            "disabled",
            "hidden",
            "role",
            "name",
            "verb",
            "duplicate",
            "no refresh",
        ] {
            view.refresh(context(), vec![save("a")]);
            let ticket = view.ticket(view.choices()[0].number, "click").unwrap();
            let mut scope = context();
            let mut target = save("a");
            match change {
                "session" => scope.session = "restarted".into(),
                "window" => scope.window = "other".into(),
                "missing session" => scope.session.clear(),
                "missing window" => scope.window.clear(),
                "focus" => scope.focus_generation += 1,
                "modal" => scope.modal = Some("dialog".into()),
                "disabled" => target.enabled = false,
                "hidden" => target.visible = false,
                "role" => target.role = "label".into(),
                "name" => target.name = "Delete".into(),
                "verb" => target.verbs = BTreeSet::from(["copy".into()]),
                _ => {}
            }
            let expected = if change == "no refresh" {
                Outcome::Blocked
            } else {
                let mut targets = vec![target];
                if change == "duplicate" {
                    targets.push(save("a"));
                }
                view.refresh(scope, targets);
                if change.starts_with("missing") {
                    assert!(view.choices().is_empty(), "{change}");
                }
                Outcome::TargetChanged
            };
            let result = ticket
                .dispatch(&view, async |_, _| panic!("dispatched after {change}"))
                .await;
            assert_eq!(result, expected, "{change}");
        }
    }

    #[tokio::test]
    async fn one_dispatch_per_instruction_even_when_the_effect_is_unknown() {
        let mut view = View::new(context());
        view.refresh(context(), vec![save("a")]);
        for (evidence, expected) in [
            (Evidence::Unknown, Outcome::Uncertain),
            (Evidence::EffectObserved, Outcome::Done),
            (Evidence::ConfirmedUnchanged, Outcome::Unchanged),
            (Evidence::Refused, Outcome::Blocked),
        ] {
            let ticket = view.ticket(1, "click").unwrap();
            view.refresh(context(), vec![save("a")]);
            let mut calls = 0;
            let outcome = ticket
                .dispatch(&view, async |target, verb| {
                    assert_eq!((target.object.as_str(), verb), ("a", "click"));
                    calls += 1;
                    evidence
                })
                .await;
            assert_eq!(outcome, expected);
            assert_eq!(calls, 1);
        }
    }
}
