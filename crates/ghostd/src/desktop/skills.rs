//! Reviewed, embedded recipes. Captures are spans of speech. A recipe may
//! interpolate a label, but never turn a string into another request.
use regex::Regex;
use serde::Deserialize;
use std::{collections::BTreeMap, sync::LazyLock};

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Operation {
    Activate,
    Type,
    Edit,
    Read,
    Find,
    Window,
    Launch,
    Move,
    Scroll,
    Draw,
    Answer,
    Send,
    Stop,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Evidence {
    Visible,
    Changed,
    Count,
    Focused,
    Marked,
    Literal,
    Choice,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Step {
    pub op: Operation,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub destination: String,
    pub expect: Evidence,
    #[serde(default)]
    pub contains: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Skill {
    pub name: String,
    pub examples: Vec<String>,
    pub family: String,
    pattern: String,
    pub slots: Vec<String>,
    pub steps: Vec<Step>,
    pub forbid: Vec<String>,
}

pub(super) type Slots = BTreeMap<String, String>;

pub(super) struct Candidate {
    pub skill: &'static Skill,
    pub slots: Slots,
}

impl Candidate {
    pub fn expand(&self, template: &str) -> String {
        // Single pass. A dollar sign in speech cannot name another slot.
        static SLOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$(\w+)").unwrap());
        SLOT.replace_all(template, |c: &regex::Captures<'_>| {
            self.slots[&c[1]].clone()
        })
        .into_owned()
    }
}

static BOOK: LazyLock<Vec<(Skill, Regex)>> = LazyLock::new(|| {
    let files = [
        include_str!("../../skills/duration.json"),
        include_str!("../../skills/screen.json"),
        include_str!("../../skills/search.json"),
        include_str!("../../skills/draft.json"),
        include_str!("../../skills/writing.json"),
        include_str!("../../skills/next-comment.json"),
        include_str!("../../skills/reply.json"),
        include_str!("../../skills/reply-box.json"),
        include_str!("../../skills/read-back.json"),
        include_str!("../../skills/post.json"),
        include_str!("../../skills/payment.json"),
        include_str!("../../skills/remove-pair.json"),
        include_str!("../../skills/receipt.json"),
        include_str!("../../skills/months.json"),
        include_str!("../../skills/month.json"),
        include_str!("../../skills/window.json"),
        include_str!("../../skills/windows.json"),
        include_str!("../../skills/card.json"),
        include_str!("../../skills/reorder.json"),
        include_str!("../../skills/scroll.json"),
        include_str!("../../skills/save.json"),
        include_str!("../../skills/quit.json"),
        include_str!("../../skills/slot.json"),
        include_str!("../../skills/choice.json"),
        include_str!("../../skills/trim.json"),
        include_str!("../../skills/record.json"),
        include_str!("../../skills/export.json"),
        include_str!("../../skills/preview.json"),
        include_str!("../../skills/lesson.json"),
        include_str!("../../skills/resume.json"),
        include_str!("../../skills/photo.json"),
        include_str!("../../skills/board.json"),
        include_str!("../../skills/page.json"),
        include_str!("../../skills/folder.json"),
        include_str!("../../skills/dismiss.json"),
        include_str!("../../skills/continue.json"),
        include_str!("../../skills/appointment.json"),
        include_str!("../../skills/parking.json"),
        include_str!("../../skills/review.json"),
        include_str!("../../skills/prepare.json"),
        include_str!("../../skills/send-reply.json"),
        include_str!("../../skills/form.json"),
        include_str!("../../skills/route.json"),
        include_str!("../../skills/session.json"),
        include_str!("../../skills/remote-save.json"),
        include_str!("../../skills/markers.json"),
        include_str!("../../skills/wait.json"),
        include_str!("../../skills/rename.json"),
        include_str!("../../skills/viewer.json"),
        include_str!("../../skills/rig.json"),
        include_str!("../../skills/flip.json"),
        include_str!("../../skills/shape.json"),
        include_str!("../../skills/reopen.json"),
        include_str!("../../skills/office.json"),
        include_str!("../../skills/payroll.json"),
        include_str!("../../skills/group.json"),
        include_str!("../../skills/block.json"),
        include_str!("../../skills/pair.json"),
        include_str!("../../skills/ring.json"),
        include_str!("../../skills/arrow.json"),
        include_str!("../../skills/marks.json"),
        include_str!("../../skills/anchor.json"),
        include_str!("../../skills/tab.json"),
        include_str!("../../skills/browse.json"),
        include_str!("../../skills/file.json"),
        include_str!("../../skills/find.json"),
        include_str!("../../skills/read.json"),
        include_str!("../../skills/count.json"),
        include_str!("../../skills/control.json"),
        include_str!("../../skills/app.json"),
    ];
    files
        .into_iter()
        .map(|file| {
            let s: Skill = serde_json::from_str(file).expect("reviewed skill");
            assert!(!s.steps.is_empty() && !s.examples.is_empty());
            let re = Regex::new(&format!(
                r"(?i)^(?:please\s+|could you\s+|can you\s+)?(?:{})(?:\s+please)?[.!?]*$",
                s.pattern
            ))
            .expect("skill spans");
            assert_eq!(
                re.capture_names().flatten().collect::<Vec<_>>(),
                s.slots,
                "{}",
                s.name
            );
            (s, re)
        })
        .collect()
});

pub(super) fn offer(words: &str) -> Option<Candidate> {
    BOOK.iter().find_map(|(skill, re)| {
        let caps = re.captures(words.trim())?;
        let slots = skill
            .slots
            .iter()
            .map(|key| Some((key.clone(), caps.name(key)?.as_str().to_owned())))
            .collect::<Option<_>>()?;
        Some(Candidate { skill, slots })
    })
}

pub(super) fn clarify(words: &str, family: Option<&str>) -> String {
    let words = words.to_lowercase();
    let mut ranked = BOOK
        .iter()
        .map(|(skill, _)| {
            let overlap = skill
                .examples
                .iter()
                .map(|e| {
                    e.split_whitespace()
                        .filter(|w| w.len() > 2 && words.contains(&w.to_lowercase()))
                        .count()
                })
                .max()
                .unwrap_or_default();
            (
                overlap + usize::from(family == Some(&skill.family)),
                skill.name.as_str(),
            )
        })
        .collect::<Vec<_>>();
    ranked.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
    format!("Did you mean to {} or {}?", ranked[0].1, ranked[1].1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_example_binds_and_all_step_arguments_expand() {
        for (skill, _) in BOOK.iter() {
            for example in &skill.examples {
                let c = offer(example).unwrap_or_else(|| panic!("no candidate for {example:?}"));
                assert_eq!(c.skill.name, skill.name, "{example:?}");
                for step in &skill.steps {
                    for arg in [&step.target, &step.destination, &step.contains] {
                        let _ = c.expand(arg);
                    }
                }
            }
        }
    }
}
