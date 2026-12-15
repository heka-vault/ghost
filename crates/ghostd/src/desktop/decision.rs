//! Local execution decisions. Only an explicit activation request enters
//! this selector. Labels can identify a control, never supply the action.
//! Keep the entire View for stable aliases and validation across refreshes.
use super::targets::Choice;

pub(super) const ACTIVATE: [&str; 3] = ["click", "press", "activate"];

// Keep digits and non-English words. Dropping either can convert a longer
// utterance into a command, or lose a choice transcribed as a digit.
pub(super) fn normalize(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn matches<'a>(choices: &'a [Choice], name: &'a str) -> impl Iterator<Item = &'a Choice> {
    choices.iter().filter(move |choice| {
        let target = &choice.target;
        !name.is_empty()
            && target.enabled
            && target.visible
            && ACTIVATE.iter().any(|v| target.verbs.contains(*v))
            && std::iter::once(&target.name)
                .chain(&choice.labels)
                .any(|label| normalize(label) == name)
    })
}

/// Zero matches means abstain, one permits a ticket, and several become
/// a numbered offer. A second match arriving before dispatch revokes it.
pub(super) struct Selection {
    name: String,
    pub choices: Vec<Choice>,
}

impl Selection {
    pub fn new(choices: &[Choice], words: &str) -> Self {
        let name = normalize(words);
        let choices = matches(choices, &name).cloned().collect();
        Self { name, choices }
    }

    pub fn allows(&self, number: u64, verb: &str, fresh: &[Choice]) -> bool {
        ACTIVATE.contains(&verb)
            && self.choices.iter().any(|c| c.number == number)
            && matches(fresh, &self.name).eq(&self.choices)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::targets::{Candidate, Context, View};

    fn item(n: usize, name: &str) -> Candidate {
        Candidate {
            object: n.to_string(),
            modal: None,
            name: name.into(),
            role: "button".into(),
            verbs: ["click".into()].into(),
            visible: true,
            enabled: true,
            label_for: None,
        }
    }

    #[test]
    fn only_an_explicit_current_target_can_run() {
        let context = Context {
            session: "worker".into(),
            window: "editor".into(),
            ..Default::default()
        };
        let mut view = View::new(context.clone());
        let mut controls = vec![
            item(1, "Click Send"),
            item(2, "Send later"),
            Candidate {
                enabled: false,
                ..item(3, "Send")
            },
            Candidate {
                verbs: ["copy".into()].into(),
                ..item(4, "Send")
            },
            Candidate {
                modal: Some("other".into()),
                ..item(5, "Send")
            },
            item(6, ""),
            Candidate {
                role: "label".into(),
                label_for: Some("6".into()),
                ..item(7, "Café 東京")
            },
        ];
        view.refresh(context.clone(), controls.clone());
        let choices = view.choices();
        for miss in ["Send", "stop", "Café", ""] {
            assert!(Selection::new(choices, miss).choices.is_empty(), "{miss}");
        }
        let selected = Selection::new(choices, "CAFÉ 東京!");
        let number = selected.choices[0].number;
        assert!(selected.allows(number, "click", choices));
        assert!(!selected.allows(number, "copy", choices));
        assert!(!selected.allows(choices[0].number, "click", choices));
        controls.push(item(8, "Café 東京"));
        view.refresh(context, controls);
        assert!(!selected.allows(number, "click", view.choices()));
        let repeated = Selection::new(view.choices(), "Café 東京");
        assert_eq!(repeated.choices.len(), 2);
    }

    #[test]
    #[ignore = "CPU measurement on 200 synthetic controls"]
    fn lookup_time() {
        use std::time::Instant;
        let context = Context {
            session: "worker".into(),
            window: "editor".into(),
            ..Default::default()
        };
        let mut view = View::new(context.clone());
        view.refresh(
            context,
            (0..200)
                .map(|i| item(i, &format!("Review draft {i}")))
                .collect(),
        );
        let mut times = Vec::new();
        for i in 0..2000 {
            let query = format!("review draft {}", i % 200);
            let start = Instant::now();
            let result = Selection::new(view.choices(), &query);
            times.push(start.elapsed());
            assert_eq!(result.choices.len(), 1);
            assert_eq!(result.choices[0].number, (i % 200 + 1) as u64);
        }
        times.sort();
        eprintln!(
            "2,000 exact selections over 200 controls, p50 {:?}, p95 {:?}",
            times[999], times[1899]
        );
    }
}
