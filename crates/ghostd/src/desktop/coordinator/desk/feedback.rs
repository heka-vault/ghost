//! Report the requested result. Geometry belongs to a focused surface, never
//! the whole monitor or another window that happens to occupy its old place.
use super::*;
use crate::desktop::output::Kind;
type Rect = [[u16; 2]; 2];

pub(super) fn bounds(view: &View, number: u64) -> Option<Rect> {
    let c = view.controls.iter().find(|c| c.number == number)?;
    let w = view
        .windows
        .iter()
        .find(|w| w.focused && Some(w.id) == c.window)?;
    let [left, top, width, height] = c.area;
    let [x, y, rw, rh] = c.rect;
    let convert = |value: u32, offset: u32, size: u32, logical: i32| {
        let local = value.checked_sub(offset)?;
        if local > size || logical <= 0 {
            return None;
        }
        u16::try_from((u64::from(local) * logical as u64).checked_div(u64::from(size))?).ok()
    };
    let point = |x, y| {
        Some([
            convert(x, left, width, w.bounds[2])?,
            convert(y, top, height, w.bounds[3])?,
        ])
    };
    Some([point(x, y)?, point(x.checked_add(rw)?, y.checked_add(rh)?)?])
}

impl Reply {
    pub(super) fn result(line: impl Into<String>, traces: &[Trace]) -> Self {
        let line = line.into();
        let visible = feedback(&line, traces);
        let kind = match traces.last() {
            Some(last)
                if last.needs_name
                    || last.kind == "question"
                    || last.kind == "compare" && !last.completed() =>
            {
                Kind::Question
            }
            Some(last) if !last.completed() && !last.visible_delivery && !visible.is_empty() => {
                Kind::Note
            }
            Some(last) if last.kind == "applications" => Kind::Applications,
            Some(last)
                if last.kind == "count"
                    && !last.items.is_empty()
                    && last.items.len() == last.count as usize =>
            {
                Kind::Items(last.items.clone())
            }
            Some(last)
                if last.kind == "point"
                    && visible.is_empty()
                    && let [rect] = last.items.as_slice() =>
            {
                let [[x, y], [x2, y2]] = *rect;
                Kind::Point([
                    [x.saturating_sub(24), y.saturating_sub(24)],
                    [x.midpoint(x2), y.midpoint(y2)],
                ])
            }
            _ if visible.is_empty() => Kind::VisibleSuccess,
            _ if traces.iter().any(|t| {
                matches!(t.kind, "read" | "count" | "windows" | "find" | "compare") && t.completed()
            }) =>
            {
                Kind::Answer
            }
            _ => Kind::Receipt,
        };
        Self::classified(line, kind)
    }
}

#[derive(Clone)]
pub(super) struct Options {
    pub label: String,
    positions: Vec<(Option<u64>, [u32; 4])>,
    pub chosen: Option<usize>,
}

impl Options {
    fn positions(view: &View, exact: &[u64]) -> Option<Vec<(Option<u64>, [u32; 4])>> {
        exact
            .iter()
            .map(|n| {
                view.controls
                    .iter()
                    .find(|c| c.number == *n)
                    .map(|c| (c.window, c.rect))
            })
            .collect()
    }
    pub fn resolve(&mut self, words: &str) -> Option<String> {
        let i = match normal(words)
            .trim_start_matches("the ")
            .trim_end_matches(" one")
        {
            "first" | "one" | "top" => 0,
            "second" | "two" => 1,
            "third" | "three" => 2,
            "last" | "bottom" => self.positions.len().checked_sub(1)?,
            s => s
                .trim_start_matches("number ")
                .parse::<usize>()
                .ok()?
                .checked_sub(1)?,
        };
        self.positions.get(i)?;
        self.chosen = Some(i);
        Some(self.label.clone())
    }
}

impl Desk {
    /// Pointing is a read. The matching label never acquires a click ticket.
    pub(super) async fn point(
        &mut self,
        controls: &mut dyn Controls,
        words: &str,
        heard: &Utterance,
    ) -> Option<(Reply, Vec<Trace>)> {
        let plain = normal(words);
        let label = plain
            .trim_start_matches("please ")
            .strip_prefix("point to ")
            .or_else(|| plain.strip_prefix("show me where "))?
            .trim_start_matches("the ")
            .trim_end_matches(" is")
            .trim_end_matches(" button");
        if label.is_empty() || understand::compound(words) || !intent::addressed(words) {
            return None;
        }
        let mut trace = Trace {
            kind: "point",
            endpoint_ns: mono(heard.endpoint),
            final_ns: mono(heard.recognized),
            outcome: Some(Outcome::Refused),
            ..Default::default()
        };
        if let Some(view) = observe(controls, Scope::Focused).await
            && let [number] = choices(&view, label).1.as_slice()
            && let Some(rect) = bounds(&view, *number)
        {
            trace.outcome = Some(Outcome::Verified);
            trace.items.push(rect);
            trace.view_ns = view.ready_ns;
            trace.verified_ns = now_ns();
        } else {
            trace.said = format!("I couldn't locate a single {label} to point to.");
        }
        let reply = Reply::result(trace.said.clone(), std::slice::from_ref(&trace));
        Some((reply, vec![trace]))
    }

    pub(super) fn disambiguate(
        &mut self,
        view: &View,
        label: &str,
        exact: &mut Vec<u64>,
    ) -> Option<String> {
        if exact.len() <= 1
            && self
                .controls_choice
                .as_ref()
                .is_none_or(|p| p.chosen.is_none())
        {
            return None;
        }
        let previous = self.controls_choice.take();
        exact.sort_by_key(|n| {
            view.controls
                .iter()
                .find(|c| c.number == *n)
                .map(|c| (c.window, c.rect[1], c.rect[0]))
        });
        let positions = Options::positions(view, exact);
        if let Some(choice) = previous
            && let Some(i) = choice.chosen
        {
            if label == choice.label && positions.as_ref() == Some(&choice.positions) {
                *exact = vec![exact[i]];
                return None;
            }
            return Some("Those choices changed. Which control do you want now?".into());
        }
        let positions = positions?;
        let focused = view.windows.iter().find(|w| w.focused).map(|w| w.id);
        if focused.is_some() && positions.iter().filter(|(id, _)| *id == focused).count() == 1 {
            exact.retain(|n| {
                view.controls
                    .iter()
                    .any(|c| c.number == *n && c.window == focused)
            });
            return None;
        }
        let names = positions
            .iter()
            .enumerate()
            .map(|(i, (id, _))| {
                let title = view
                    .windows
                    .iter()
                    .find(|w| Some(w.id) == *id)
                    .map_or("", |w| w.title.as_str());
                format!("{} {title}", i + 1)
            })
            .collect::<Vec<_>>()
            .join(", ");
        let hint = if positions.windows(2).all(|p| p[0].0 == p[1].0) {
            "Counting from the top left, which one?".into()
        } else {
            format!("Which one? {names}.")
        };
        self.controls_choice = Some(Options {
            label: label.to_owned(),
            positions,
            chosen: None,
        });
        let count = match exact.len() {
            2 => "two".into(),
            n => n.to_string(),
        };
        Some(format!("I see {count} controls named {label}. {hint}"))
    }
}
