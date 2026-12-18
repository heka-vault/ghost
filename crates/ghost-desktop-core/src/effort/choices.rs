use super::{Id, MAX_CHOICES, View};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Button,
    Link,
    MenuItem,
    Tab,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Answer {
    Pane(u8),
    Row(u8),
    Side(Side),
    Role(Role),
    Number(u64),
}

fn ordinal(core: &str) -> Option<u8> {
    let n = match core {
        "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        digits if digits.bytes().all(|b| b.is_ascii_digit()) => digits.parse().ok()?,
        _ => return None,
    };
    (n != 0).then_some(n)
}

pub(super) fn parse_answer(core: &str) -> Option<Answer> {
    Some(match core {
        "left" => Answer::Side(Side::Left),
        "right" => Answer::Side(Side::Right),
        "button" => Answer::Role(Role::Button),
        "link" => Answer::Role(Role::Link),
        "menu item" => Answer::Role(Role::MenuItem),
        "tab" => Answer::Role(Role::Tab),
        text if text.starts_with("pane ") => Answer::Pane(ordinal(text.strip_prefix("pane ")?)?),
        text if text.starts_with("row ") => Answer::Row(ordinal(text.strip_prefix("row ")?)?),
        text => Answer::Number(u64::from(ordinal(
            text.strip_prefix("number ").unwrap_or(text),
        )?)),
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Candidate {
    pub id: Id,
    /// Existing full-view slot, even if filtered.
    pub number: u64,
    pub pane: Option<u8>,
    pub row: Option<u8>,
    pub side: Option<Side>,
    pub role: Option<Role>,
    /// Coordinator's predicted relevance. Zero means no prediction.
    pub relevance: u8,
}

pub(super) fn valid(items: &[Candidate]) -> bool {
    !items.is_empty()
        && items.len() <= MAX_CHOICES
        && items.iter().enumerate().all(|(i, item)| {
            (1..=255).contains(&item.number)
                && !items[..i]
                    .iter()
                    .any(|previous| previous.id == item.id || previous.number == item.number)
        })
}

#[derive(Debug, Eq, PartialEq)]
pub enum Other {
    Highlight(Id),
    Offer(Vec<Id>),
    Refresh,
    None,
}

/// Only repairs a delivered offer. Even a single alternative is a preview.
pub fn other(
    command: Option<super::Command>,
    delivered: View,
    current: View,
    unconsumed: bool,
    items: &[Candidate],
    highlighted: Option<Id>,
) -> Other {
    if command != Some(super::Command::Other) {
        return Other::None;
    }
    if delivered != current || !unconsumed || !valid(items) {
        return Other::Refresh;
    }
    let Some(highlighted) = highlighted.filter(|id| items.iter().any(|item| item.id == *id)) else {
        return Other::Refresh;
    };
    let alternatives: Vec<_> = items
        .iter()
        .filter(|item| item.id != highlighted)
        .map(|item| item.id)
        .collect();
    match alternatives.as_slice() {
        [] => Other::Refresh,
        [only] => Other::Highlight(*only),
        _ => Other::Offer(alternatives),
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct Shortlist {
    pub slots: Vec<u64>,
    pub omitted: usize,
}

impl Shortlist {
    pub fn disclosure(&self) -> String {
        format!("{} more. Say all for every choice.", self.omitted)
    }
}

/// None delegates to the ordinary full menu, including when requested by
/// “all”, when no prediction is available or when everything already fits.
pub fn shortlist(items: &[Candidate], all: bool) -> Option<Shortlist> {
    if all || items.len() <= 5 || !valid(items) || items.iter().all(|item| item.relevance == 0) {
        return None;
    }
    let mut picked: Vec<&Candidate> = Vec::with_capacity(5);
    for _ in 0..5 {
        let item = items
            .iter()
            .filter(|item| !picked.contains(item))
            .max_by_key(|item| {
                let novel_role = item.role.is_some() && !picked.iter().any(|p| p.role == item.role);
                (item.relevance, novel_role, std::cmp::Reverse(item.number))
            })?;
        picked.push(item);
    }
    Some(Shortlist {
        slots: picked.iter().map(|item| item.number).collect(),
        omitted: items.len() - picked.len(),
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dimension {
    Pane,
    Row,
    Side,
    Role,
    Number,
}

impl Dimension {
    fn answer(self, item: &Candidate) -> Option<Answer> {
        Some(match self {
            Self::Pane => Answer::Pane(item.pane.filter(|n| *n != 0)?),
            Self::Row => Answer::Row(item.row.filter(|n| *n != 0)?),
            Self::Side => Answer::Side(item.side?),
            Self::Role => Answer::Role(item.role?),
            Self::Number => Answer::Number(item.number),
        })
    }

    fn label(self) -> &'static str {
        match self {
            Self::Pane => "pane",
            Self::Row => "row",
            Self::Side => "side",
            Self::Role => "role",
            Self::Number => "number",
        }
    }
}

impl Answer {
    fn phrase(self) -> String {
        match self {
            Self::Pane(n) => format!("pane {n}"),
            Self::Row(n) => format!("row {n}"),
            Self::Number(n) => n.to_string(),
            Self::Side(Side::Left) => "left".into(),
            Self::Side(Side::Right) => "right".into(),
            Self::Role(Role::Button) => "button".into(),
            Self::Role(Role::Link) => "link".into(),
            Self::Role(Role::MenuItem) => "menu item".into(),
            Self::Role(Role::Tab) => "tab".into(),
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct Question {
    view: View,
    pub dimension: Dimension,
    groups: Vec<(Answer, Vec<Id>)>,
}

impl Question {
    pub fn phrase(&self) -> String {
        let options = self
            .groups
            .iter()
            .map(|(answer, _)| answer.phrase())
            .collect::<Vec<_>>();
        format!("Which {}? {}", self.dimension.label(), options.join(", "))
    }

    /// Returns a reviewable subset, never an activation. A stale answer or
    /// word outside this delivered question returns None.
    pub fn resolve(&self, current: View, answer: Answer) -> Option<&[Id]> {
        if current != self.view {
            return None;
        }
        self.groups
            .iter()
            .find(|(a, _)| *a == answer)
            .map(|(_, ids)| ids.as_slice())
    }
}

/// Candidates are the full duplicate-name set. Costs are in word-equivalent
/// units for each option, including local recognition/repetition penalties.
/// A missing cost rules out that split. Uniform prior over eligible candidates.
pub fn question(
    view: View,
    items: &[Candidate],
    cost: impl Fn(Answer) -> Option<u16>,
) -> Option<Question> {
    if items.len() < 2 || !valid(items) {
        return None;
    }
    [
        Dimension::Pane,
        Dimension::Row,
        Dimension::Side,
        Dimension::Role,
        Dimension::Number,
    ]
    .into_iter()
    .filter_map(|dimension| {
        let mut groups: Vec<(Answer, Vec<Id>)> = Vec::new();
        for item in items {
            let answer = dimension.answer(item)?;
            if let Some((_, ids)) = groups.iter_mut().find(|(a, _)| *a == answer) {
                ids.push(item.id);
            } else {
                groups.push((answer, vec![item.id]));
            }
        }
        if groups.len() < 2 {
            return None;
        }
        // Multiply expected survivors by the candidate count to avoid
        // rounding; every listed option contributes to spoken cost.
        let mut score = 0;
        for (answer, ids) in &groups {
            score += ids.len().pow(2) + items.len() * usize::from(cost(*answer)?);
        }
        Some((
            score,
            Question {
                view,
                dimension,
                groups,
            },
        ))
    })
    .min_by_key(|(score, _)| *score)
    .map(|(_, question)| question)
}

#[cfg(test)]
mod tests {
    use super::super::Command;
    use super::*;

    fn items(n: u8) -> Vec<Candidate> {
        (1..=n)
            .map(|i| Candidate {
                id: u64::from(i),
                number: u64::from(i),
                pane: Some(1 + i % 2),
                row: None,
                side: Some(if i % 2 == 0 { Side::Left } else { Side::Right }),
                role: Some(Role::Button),
                relevance: i,
            })
            .collect()
    }

    #[test]
    fn repair_never_dispatches_and_checks_delivery() {
        for (n, view, unconsumed, highlight, expected) in [
            (2, View(1), true, Some(1), Other::Highlight(2)),
            (3, View(1), true, Some(2), Other::Offer(vec![1, 3])),
            (2, View(2), true, Some(1), Other::Refresh),
            (2, View(1), false, Some(1), Other::Refresh),
            (2, View(1), true, None, Other::Refresh),
            (2, View(1), true, Some(99), Other::Refresh),
        ] {
            assert_eq!(
                other(
                    Some(Command::Other),
                    View(1),
                    view,
                    unconsumed,
                    &items(n),
                    highlight
                ),
                expected,
                "{n} {view:?} {unconsumed} {highlight:?}"
            );
        }
    }

    #[test]
    fn shortlist_keeps_full_slots() {
        for (count, all, expected) in [
            (5, false, None),
            (6, true, None),
            (
                7,
                false,
                Some(Shortlist {
                    slots: vec![7, 6, 5, 4, 3],
                    omitted: 2,
                }),
            ),
        ] {
            assert_eq!(shortlist(&items(count), all), expected, "{count} {all}");
        }
    }

    #[test]
    fn split_accounts_for_cost_and_view() {
        for (count, side_cost, expected) in [
            (6, 1, Dimension::Side),
            (6, 20, Dimension::Pane),
            (2, 20, Dimension::Number),
        ] {
            let question = question(View(1), &items(count), |answer| {
                Some(match answer {
                    Answer::Side(_) => side_cost,
                    Answer::Pane(_) => 2,
                    _ => 1,
                })
            })
            .expect("complete fixture");
            assert_eq!(question.dimension, expected, "{count} {side_cost}");
            assert!(question.phrase().starts_with("Which "));
            assert_eq!(
                question.resolve(View(2), Answer::Side(Side::Left)),
                None,
                "{count} {side_cost}"
            );
            if expected == Dimension::Side {
                assert_eq!(
                    question.resolve(View(1), parse_answer("left").unwrap()),
                    Some(&[2, 4, 6][..])
                );
            }
        }
    }
}
