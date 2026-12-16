//! Reviewed, embedded recipes. Captures are spans of speech. A recipe may
//! interpolate a label, but never turn a string into another request.
use regex::Regex;
use serde::Deserialize;
use std::{collections::BTreeMap, sync::LazyLock};

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Operation {
    Activate,
    ShowSave,
    Type,
    Edit,
    Read,
    Find,
    Window,
    Pair,
    Launch,
    Move,
    Scroll,
    Above,
    Below,
    Into,
    Ring,
    Rings,
    Number,
    Note,
    Captions,
    Arrow,
    Clear,
    Anchor,
    Answer,
    Send,
    Stop,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Evidence {
    Visible,
    Saved,
    Attachments,
    Calendar,
    Messages,
    Order,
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
    /// A broad label or topic, eligible only without a more specific binding.
    #[serde(default)]
    fallback: bool,
    /// Explicitly describes several clauses as one procedure.
    #[serde(default)]
    pub compound: bool,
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
        include_str!("../../skills/messages.json"),
        include_str!("../../skills/list-order.json"),
        include_str!("../../skills/column-order.json"),
        include_str!("../../skills/months.json"),
        include_str!("../../skills/month.json"),
        include_str!("../../skills/return-month.json"),
        include_str!("../../skills/window.json"),
        include_str!("../../skills/windows.json"),
        include_str!("../../skills/card.json"),
        include_str!("../../skills/reorder.json"),
        include_str!("../../skills/scroll.json"),
        include_str!("../../skills/save.json"),
        include_str!("../../skills/quit.json"),
        include_str!("../../skills/slot.json"),
        include_str!("../../skills/show-save.json"),
        include_str!("../../skills/confirm-files.json"),
        include_str!("../../skills/confirm-save.json"),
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
        include_str!("../../skills/pair-named.json"),
        include_str!("../../skills/focus.json"),
        include_str!("../../skills/fullscreen.json"),
        include_str!("../../skills/exit-fullscreen.json"),
        include_str!("../../skills/close-window.json"),
        include_str!("../../skills/ring.json"),
        include_str!("../../skills/below.json"),
        include_str!("../../skills/arrow.json"),
        include_str!("../../skills/scroll-up.json"),
        include_str!("../../skills/captions.json"),
        include_str!("../../skills/note.json"),
        include_str!("../../skills/number.json"),
        include_str!("../../skills/rings.json"),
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

pub(super) fn offers(words: &str) -> Vec<Candidate> {
    let mut offers: Vec<_> = BOOK
        .iter()
        .filter_map(|(skill, re)| {
            let caps = re.captures(words.trim())?;
            let slots = skill
                .slots
                .iter()
                .map(|key| Some((key.clone(), caps.name(key)?.as_str().to_owned())))
                .collect::<Option<_>>()?;
            Some(Candidate { skill, slots })
        })
        .collect();
    if offers.iter().any(|c| !c.skill.fallback) {
        offers.retain(|c| !c.skill.fallback);
    }
    offers
}

/// An abstention is not evidence for a second interpretation.
pub(super) fn clarify(options: &[Candidate], family: Option<&str>) -> String {
    match options {
        [a, b] => format!(
            "I didn't act. Did you mean to {} or {}?",
            a.skill.name, b.skill.name
        ),
        [one] => format!(
            "I didn't act. Could you rephrase the request to {}?",
            one.skill.name
        ),
        _ => match family {
            Some("activate") => "I didn't click anything. Which control should I use?".into(),
            Some("send") => "I didn't send anything. What should I send, and where?".into(),
            Some("draw") => "I didn't draw anything. What should I mark?".into(),
            Some("window") => "I didn't move anything. Which window and where?".into(),
            Some("move") => "I didn't move anything. Which item and where?".into(),
            Some("read" | "find" | "answer") => {
                "I couldn't tell what to look for. What should I check?".into()
            }
            Some("type") => "I didn't type anything. Which field should I use?".into(),
            _ => "I didn't act. Please say one request at a time.".into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_example_binds_and_all_step_arguments_expand() {
        for (skill, _) in BOOK.iter() {
            for example in &skill.examples {
                let c = offers(example)
                    .into_iter()
                    .find(|c| c.skill.name == skill.name)
                    .unwrap_or_else(|| panic!("no candidate for {example:?}"));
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
