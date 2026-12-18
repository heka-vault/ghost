//! Read-only evidence for a complete observation. Never add a guessed label
//! to View, a ticket or a command. Drop the whole map on invalidation.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use super::perception::Rect;
use ghost_desktop_core::decision::normalize;
use ghost_desktop_core::targets::Choice;

#[cfg(test)]
mod tests;

/// Window-relative logical coordinates, half-open.
pub type Bounds = [i32; 4];
const TTL: Duration = Duration::from_millis(750);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    /// Worker-local serial. Advance on any frame, context or AT-SPI change.
    pub epoch: u64,
    /// Monotonic time of observation, never the time a result came back.
    pub at: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Name,
    Relation,
    Optical,
    Inference,
    Uncertain,
}

pub struct Label {
    pub source: Source,
    pub text: String,
    pub observed: Stamp,
}

pub struct Control {
    pub number: u64,
    pub role: String,
    pub bounds: Bounds,
    pub labels: Vec<Label>,
    /// A comparison envelope can contain unchanged pixels. This is a
    /// scheduling hint only. Index::changes supplies actual reading deltas.
    pub intersects_damage: bool,
}

pub struct Map {
    stamp: Stamp,
    controls: Vec<Control>,
    aliases: BTreeMap<String, Vec<usize>>,
}

// Both inputs are bounded by the validated capture crop.
fn intersects([x, y, w, h]: Rect, [a, b, c, d]: Rect) -> bool {
    x < a + c && y < b + d && a < x + w && b < y + h
}

fn edges([x, y, w, h]: Bounds) -> Option<Bounds> {
    if x < 0 || y < 0 || w <= 0 || h <= 0 {
        return None;
    }
    Some([x, y, x.checked_add(w)?, y.checked_add(h)?])
}

fn bounded(text: &str) -> bool {
    text.len() <= 192 && !text.trim().is_empty() && !text.chars().any(char::is_control)
}

impl Map {
    /// Pass *all* choices and their checked window-relative extents. Missing
    /// geometry could hide a second owner. Never accept just a menu page.
    pub fn new(stamp: Stamp, choices: &[Choice], geometry: &[(u64, Bounds)]) -> Option<Self> {
        if choices.len() > 512 || choices.len() != geometry.len() {
            return None;
        }
        let mut rects: HashMap<_, _> = geometry.iter().copied().collect();
        let mut controls = Vec::new();
        let mut aliases = BTreeMap::<String, Vec<usize>>::new();
        for choice in choices {
            let bounds = rects.remove(&choice.number)?;
            edges(bounds)?;
            let t = &choice.target;
            if !t.visible || !t.enabled || !bounded(&t.role) || choice.labels.len() > 16 {
                return None;
            }
            let mut labels = Vec::new();
            let mut seen = HashSet::new();
            for (source, text) in std::iter::once((Source::Name, &t.name))
                .chain(choice.labels.iter().map(|s| (Source::Relation, s)))
            {
                if text.is_empty() {
                    continue;
                }
                if !bounded(text) {
                    return None;
                }
                let key = normalize(text);
                if !key.is_empty() && seen.insert(key.clone()) {
                    aliases.entry(key).or_default().push(controls.len());
                }
                labels.push(Label {
                    source,
                    text: text.clone(),
                    observed: stamp,
                });
            }
            controls.push(Control {
                number: choice.number,
                role: t.role.clone(),
                bounds,
                labels,
                intersects_damage: false,
            });
        }
        Some(Self {
            stamp,
            controls,
            aliases,
        })
    }

    fn current(&self, now: Stamp) -> bool {
        self.stamp.epoch == now.epoch
            && now
                .at
                .checked_sub(self.stamp.at)
                .is_some_and(|age| age < TTL)
    }

    pub fn controls(&self, now: Stamp) -> Option<&[Control]> {
        self.current(now).then_some(&self.controls)
    }

    /// Prepared semantic aliases only. A partial transcript may prefetch
    /// these descriptions. Only a final user request goes to Selection.
    pub fn preview(&self, now: Stamp, words: &str) -> Vec<u64> {
        if !self.current(now) || !bounded(words) {
            return vec![];
        }
        self.aliases
            .get(&normalize(words))
            .into_iter()
            .flatten()
            .map(|&i| self.controls[i].number)
            .collect()
    }

    /// Predict at most one object for geometry prefetch while speech is
    /// unfinished. A longer alias or second control can revoke the prediction.
    /// Do not use this number as a selection or menu answer.
    pub fn speculate(&self, now: Stamp, partial: &str) -> Option<u64> {
        if !self.current(now) || !bounded(partial) {
            return None;
        }
        let prefix = normalize(partial);
        if prefix.chars().count() < 3 {
            return None;
        }
        let mut hits = self
            .aliases
            .range(prefix.clone()..)
            .take_while(|(name, _)| name.starts_with(&prefix))
            .flat_map(|(_, ids)| ids);
        let first = *hits.next()?;
        hits.all(|&i| i == first)
            .then_some(self.controls[first].number)
    }

    pub fn mark_damage(&mut self, boxes: &[Rect], dirty: Rect) {
        for (control, &rect) in self.controls.iter_mut().zip(boxes) {
            control.intersects_damage = intersects(rect, dirty);
        }
    }

    /// A line touching two controls, crossing a boundary, or sharing a
    /// control with a second line is never a unique printed name.
    pub fn attach(&mut self, boxes: &[Rect], bounds: Rect, label: Label) {
        if label.observed != self.stamp || boxes.len() != self.controls.len() {
            return;
        }
        let [x, y, w, h] = bounds;
        let mut hits = boxes
            .iter()
            .enumerate()
            .filter(|&(_, &rect)| intersects(rect, bounds));
        let Some((first, &[a, b, width, height])) = hits.next() else {
            return;
        };
        let second = hits.next();
        let control = &mut self.controls[first];
        if second.is_none()
            && x >= a
            && y >= b
            && x + w <= a + width
            && y + h <= b + height
            && control.labels.is_empty()
            && bounded(&label.text)
        {
            control.labels.push(label);
            return;
        }
        for i in std::iter::once(first).chain(second.into_iter().chain(hits).map(|(i, _)| i)) {
            let c = &mut self.controls[i];
            if c.labels
                .first()
                .is_none_or(|l| matches!(l.source, Source::Optical | Source::Inference))
            {
                c.labels = vec![Label {
                    observed: self.stamp,
                    source: Source::Uncertain,
                    text: String::new(),
                }];
            }
        }
    }

    pub fn speak(&self, now: Stamp, number: u64) -> Option<String> {
        let c = self.controls(now)?.iter().find(|c| c.number == number)?;
        let role = &c.role;
        Some(match c.labels.first() {
            Some(l) if l.observed.at > now.at => return None,
            Some(l) => match l.source {
                Source::Name => format!("{role}, named {}.", l.text),
                Source::Relation => format!("{role}, labelled {}.", l.text),
                Source::Optical => {
                    format!("Printed text in the {role} appears to read {}.", l.text)
                }
                Source::Inference => format!("The {role} may mean {}.", l.text),
                Source::Uncertain => format!("I can’t identify this {role}."),
            },
            None => format!("I can’t identify this {role}."),
        })
    }
}
