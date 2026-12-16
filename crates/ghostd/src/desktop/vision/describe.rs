//! Rank current visual evidence for Jev's description question. A rank is
//! only a shortlist. It never authorizes a click.
use pipewire::spa::param::video::VideoFormat;

use super::locate::{Fit, fit, normal};
use crate::desktop::{
    capture::Frame,
    seat::{self, ControlColour, ControlEvidence, View, WindowInfo},
};

const LIMIT: usize = 16;
const FILLER: &[&str] = &[
    "a", "an", "activate", "choose", "click", "control", "it", "one", "open", "please", "press",
    "select", "tap", "the",
];
const ORDINALS: &[&str] = &[
    "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth",
];

#[derive(Debug, PartialEq, Eq)]
pub struct Candidate {
    pub number: u64,
    pub label: String,
    pub kind: String,
    pub colour: String,
    pub position: String,
}

/// The five facts in Jev's description question. Include original label
/// text, measured geometry and colour, and the reading order among boxed
/// controls or among labels in a window without boxes. Text can be a row,
/// heading or link;
/// without accessibility evidence there is no way to assert which.
pub fn candidates(view: &View, reference: &str) -> Vec<Candidate> {
    let name = normal(reference);
    let terms: Vec<_> = name.split_whitespace().collect();
    let words: Vec<_> = terms
        .iter()
        .copied()
        .filter(|w| !FILLER.contains(w))
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    let button = words.contains(&"button");
    let colour = words
        .iter()
        .find_map(|w| colours().iter().find(|&&c| colour_name(c) == *w))
        .copied();
    let ordinal = words
        .iter()
        .find_map(|w| ORDINALS.iter().position(|x| x == w));
    let relation = ["next to ", "beside ", "to the left of ", "to the right of "]
        .iter()
        .find_map(|phrase| name.split_once(phrase).map(|(_, label)| (*phrase, label)));
    let neighbour = relation.and_then(|(_, label)| {
        let mut matching = view
            .labels
            .iter()
            .filter(|l| fit(label.trim_start_matches("the "), &l.words) == Some(Fit::Exact));
        let number = matching.next()?.number;
        if matching.next().is_some() {
            return None;
        }
        view.controls.iter().find(|c| c.number == number)
    });
    let described_position = ["left", "right", "top", "bottom", "middle", "center", "last"]
        .iter()
        .any(|w| words.contains(w));
    let focused = words.contains(&"focus") || words.contains(&"focused");
    let visual_reference = button
        || colour.is_some()
        || ordinal.is_some()
        || relation.is_some()
        || described_position
        || focused;
    let spoken_label = words.join(" ");
    let mut matches = Vec::new();
    for l in &view.labels {
        let control = view.controls.iter().find(|c| c.number == l.number);
        let label = normal(&l.words);
        let mut rank = u32::from(fit(&spoken_label, &l.words) == Some(Fit::Exact)) * 100;
        rank += 8 * label
            .split_whitespace()
            .filter(|w| words.contains(w))
            .count() as u32;
        // Keep near readings as alternatives for Jev, even if another
        // label shares more tokens. No near reading is a unique binding.
        if fit(&spoken_label, &l.words) == Some(Fit::Close) {
            rank += 16;
        }
        let mut position = String::new();
        let mut colour_fact = "";
        let mut kind = "text";
        if let Some(c) = control {
            let order = order(view, c);
            colour_fact = c.colour.map_or("", colour_name);
            kind = if c.boxed { "boxed control" } else { "text" };
            if button && c.boxed {
                rank += 10;
            }
            if colour.is_some() && c.colour == colour {
                rank += 50;
            }
            if let Some((index, total)) = order
                && (ordinal == Some(index) || words.contains(&"last") && index + 1 == total)
            {
                rank += 40;
            }
            let (vertical, horizontal) = location(c);
            if relation.is_none()
                && described_position
                && (words.contains(&vertical) || words.contains(&horizontal))
            {
                rank += 20;
            }
            let window = c
                .window
                .and_then(|id| view.windows.iter().find(|w| w.id == id));
            if let Some(w) = window {
                let (app, title) = (normal(&w.app_id), normal(&w.title));
                rank += 10
                    * words
                        .iter()
                        .filter(|&&term| {
                            app.split_whitespace().any(|w| w == term)
                                || title.split_whitespace().any(|w| w == term)
                        })
                        .count() as u32;
                if focused && w.focused {
                    rank += 30;
                }
            }
            position = format!("{vertical} {horizontal}");
            if let Some((index, total)) = order {
                let group = if c.boxed {
                    "boxed controls"
                } else {
                    "visible labels"
                };
                position.push_str(&format!(", {} of {total} {group}", index + 1));
            }
            if let Some(other) = neighbour.filter(|a| a.output == c.output && a.number != c.number)
            {
                let (x, y) = center(c.rect);
                let (a, b) = center(other.rect);
                let dx = x.abs_diff(a);
                let dy = y.abs_diff(b);
                let close = dx / (c.rect[2] + other.rect[2]).max(1) <= 1
                    && dy / (c.rect[3] + other.rect[3]).max(1) <= 1;
                if close {
                    let side = if dx >= dy {
                        if x < a { "left of" } else { "right of" }
                    } else if y < b {
                        "above"
                    } else {
                        "below"
                    };
                    let side_ok = relation.is_none_or(|(phrase, _)| {
                        !phrase.starts_with("to the") || phrase.contains(side)
                    });
                    if side_ok {
                        rank += 50 - (dx.saturating_add(dy) / 16).min(30);
                    }
                    if let Some((_, label)) = relation {
                        position.push_str(&format!(", {side} {}", clamp(label, 32)));
                    }
                }
            } else if neighbour.is_some_and(|other| other.number == c.number) {
                // The named anchor is not a possible reading of "next to".
                continue;
            }
            if let Some(w) = window {
                let name = display_name(w);
                if !name.is_empty() {
                    position.push_str(&format!(
                        " in {}{}",
                        if w.focused { "focused " } else { "" },
                        clamp(name, 42)
                    ));
                }
            }
        }
        if (rank > 0 || visual_reference && control.is_some_and(|c| c.boxed))
            && l.words.len() <= 128
        {
            matches.push((
                rank,
                Candidate {
                    number: l.number,
                    label: l.words.clone(),
                    kind: kind.into(),
                    colour: colour_fact.into(),
                    position: clamp(&position, 128).into(),
                },
            ));
        }
    }
    matches.sort_by_key(|(rank, candidate)| (std::cmp::Reverse(*rank), candidate.number));
    matches.into_iter().take(LIMIT).map(|(_, c)| c).collect()
}

fn clamp(s: &str, max: usize) -> &str {
    &s[..s.floor_char_boundary(max.min(s.len()))]
}

fn center([x, y, w, h]: [u32; 4]) -> (u32, u32) {
    (x + w / 2, y + h / 2)
}

fn order(view: &View, control: &ControlEvidence) -> Option<(usize, usize)> {
    let same_window =
        |c: &&ControlEvidence| c.window == control.window && c.output == control.output;
    if !control.boxed && view.controls.iter().filter(same_window).any(|c| c.boxed) {
        return None;
    }
    let row = view
        .controls
        .iter()
        .filter(same_window)
        .filter(|c| c.boxed == control.boxed);
    let total = row.clone().count();
    Some((row.clone().position(|c| c.number == control.number)?, total))
}

fn location(c: &ControlEvidence) -> (&'static str, &'static str) {
    let (x, y) = center(c.rect);
    let [a, b, w, h] = c.area;
    let horizontal = if x < a + w / 3 {
        "left"
    } else if x >= a + 2 * w / 3 {
        "right"
    } else {
        "center"
    };
    let vertical = if y < b + h / 3 {
        "top"
    } else if y >= b + 2 * h / 3 {
        "bottom"
    } else {
        "middle"
    };
    (vertical, horizontal)
}

fn display_name(w: &WindowInfo) -> &str {
    if w.title.trim().is_empty() {
        &w.app_id
    } else {
        &w.title
    }
}

/// The frontmost listed window completely covering this window on the same
/// output. Compositor scene order is back to front.
pub fn covering_window(windows: &[WindowInfo], index: usize) -> Option<&WindowInfo> {
    let under = windows.get(index)?;
    let [x, y, w, h] = under.bounds.map(i64::from);
    if under.output == 0 || w <= 0 || h <= 0 {
        return None;
    }
    windows[index + 1..].iter().rev().find(|top| {
        let [a, b, c, d] = top.bounds.map(i64::from);
        top.output == under.output && a <= x && b <= y && a + c >= x + w && b + d >= y + h
    })
}

/// Explain a stack directly when the request names a window, or qualify an
/// older label by the window it was seen on. Never return a hidden target.
pub fn covered(view: &View, reference: &str) -> Option<String> {
    let name = normal(reference);
    let name = name.trim_start_matches("open ");
    let mut matches = view
        .covered
        .iter()
        .filter(|l| fit(name, &l.words) == Some(Fit::Exact));
    if let Some(label) = matches.next() {
        if matches.next().is_some() {
            return None;
        }
        let window = view.windows.iter().find(|w| w.id == label.window)?;
        let top = view.windows.iter().find(|w| w.id == label.covering)?;
        let (window, top) = (display_name(window), display_name(top));
        if !window.is_empty() && !top.is_empty() {
            return Some(format!(
                "I last saw {} in {window}, which is behind {top}.",
                label.words
            ));
        }
    }
    let mut windows = view.windows.iter().enumerate().filter(|(_, w)| {
        w.output != 0
            && seat::exact_window_name(
                name,
                &seat::Candidate {
                    id: w.id,
                    title: &w.title,
                    app_id: &w.app_id,
                    bounds: w.bounds,
                },
            )
    });
    let (index, window) = windows.next()?;
    if windows.next().is_some() {
        return None;
    }
    let top = covering_window(&view.windows, index)?;
    let (window, top) = (display_name(window), display_name(top));
    (!window.is_empty() && !top.is_empty()).then(|| format!("{window} is behind {top}."))
}

/// Dominant fill observed from the clean frame. A mixed or protected crop
/// has no colour fact. Sample inset points to avoid a control's thin border.
pub fn fill_colour(frame: &Frame, rect: [u32; 4], masks: &[[u32; 4]]) -> Option<ControlColour> {
    let [x, y, w, h] = rect;
    let [width, height] = frame.size();
    if w < 5
        || h < 5
        || x.checked_add(w)? > width
        || y.checked_add(h)? > height
        || masks.iter().any(|&m| overlaps(rect, m))
    {
        return None;
    }
    let mut votes = [0u8; 11];
    for row in 1..=5 {
        for col in 1..=5 {
            let i = ((y + h * row / 6) as usize * width as usize + (x + w * col / 6) as usize) * 4;
            let p = frame.pixels().get(i..i + 3)?;
            let [r, g, b] = match frame.format() {
                VideoFormat::BGRx | VideoFormat::BGRA => [p[2], p[1], p[0]],
                VideoFormat::RGBx | VideoFormat::RGBA => [p[0], p[1], p[2]],
                _ => return None,
            };
            votes[classify(r, g, b) as usize] += 1;
        }
    }
    votes.iter().position(|&n| n >= 16).map(|i| colours()[i])
}

pub(super) fn overlaps([x, y, w, h]: [u32; 4], [a, b, c, d]: [u32; 4]) -> bool {
    x < a + c && a < x + w && y < b + d && b < y + h
}

fn colours() -> &'static [ControlColour; 11] {
    use ControlColour::*;
    &[
        Red, Orange, Yellow, Green, Cyan, Blue, Purple, Pink, White, Grey, Black,
    ]
}

fn colour_name(c: ControlColour) -> &'static str {
    use ControlColour::*;
    match c {
        Red => "red",
        Orange => "orange",
        Yellow => "yellow",
        Green => "green",
        Cyan => "cyan",
        Blue => "blue",
        Purple => "purple",
        Pink => "pink",
        White => "white",
        Grey => "grey",
        Black => "black",
    }
}

fn classify(r: u8, g: u8, b: u8) -> ControlColour {
    use ControlColour::*;
    let [r, g, b] = [r, g, b].map(i32::from);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    if max < 34 {
        return Black;
    }
    if delta < 32 || delta * 5 < max {
        return if min > 210 { White } else { Grey };
    }
    let hue = if max == r {
        60 * (g - b) / delta
    } else if max == g {
        120 + 60 * (b - r) / delta
    } else {
        240 + 60 * (r - g) / delta
    };
    match hue.rem_euclid(360) {
        15..=44 => Orange,
        45..=68 => Yellow,
        69..=164 => Green,
        165..=194 => Cyan,
        195..=255 => Blue,
        256..=287 => Purple,
        288..=344 => Pink,
        _ => Red,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::seat::Label;

    #[test]
    fn descriptions_rank_only_numbered_pixel_candidates() {
        let mut view = View::default();
        for (i, (text, x, colour)) in [
            ("Inbox", 10, ControlColour::Grey),
            ("Save", 100, ControlColour::Green),
            ("Preview", 190, ControlColour::Blue),
        ]
        .into_iter()
        .enumerate()
        {
            let number = i as u64 + 1;
            view.labels.push(Label {
                number,
                words: text.into(),
            });
            view.controls.push(ControlEvidence {
                number,
                output: 1,
                rect: [x, 10, 65, 35],
                window: Some(3),
                area: [0, 0, 300, 200],
                boxed: true,
                colour: Some(colour),
            });
        }
        for (query, expected) in [
            ("Open Inbox", Some(1)),
            ("the second one", Some(2)),
            ("the blue button", Some(3)),
            ("the pink one", Some(1)),
            ("the one to the right of Save", Some(3)),
            ("clear drawings", None),
            ("open", None),
        ] {
            let result = candidates(&view, query);
            assert_eq!(
                result.first().map(|c| c.number),
                expected,
                "{query}: {result:?}"
            );
            assert!(result.iter().all(|c| c.position.len() <= 128));
        }
        for control in &mut view.controls {
            control.boxed = false;
        }
        let row = candidates(&view, "the second one");
        assert_eq!(row.first().map(|c| c.number), Some(2), "{row:?}");
    }

    #[test]
    fn a_covered_surface_can_be_named_but_never_offered_as_a_target() {
        let mut view = View {
            windows: vec![
                WindowInfo {
                    id: 1,
                    output: 3,
                    focused: false,
                    bounds: [1, 1, 400, 300],
                    app_id: "mail".into(),
                    title: "Mail".into(),
                },
                WindowInfo {
                    id: 2,
                    output: 3,
                    focused: true,
                    bounds: [1, 1, 400, 300],
                    app_id: "board".into(),
                    title: "Board".into(),
                },
            ],
            covered: vec![seat::CoveredLabel {
                words: "Inbox".into(),
                window: 1,
                covering: 2,
            }],
            ..View::default()
        };
        assert_eq!(
            covered(&view, "Mail").as_deref(),
            Some("Mail is behind Board.")
        );
        assert_eq!(
            covered(&view, "Open Inbox").as_deref(),
            Some("I last saw Inbox in Mail, which is behind Board.")
        );
        assert!(candidates(&view, "Open Inbox").is_empty());
        view.windows[1].output = 4;
        view.covered.clear();
        assert_eq!(covered(&view, "Mail"), None, "different outputs");
    }
}
