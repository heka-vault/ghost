//! Geometry for placing a note in a clean part of the observed window.
use serde::{Deserialize, Serialize};

use crate::desktop::{
    capture::Frame,
    evidence::tiles::{contains, overlaps},
    perception::{self, Rect},
    seat::{self, ActionLabel, ActionView, Annotation, TypedText, Viewport},
};

const TILE: u32 = 8;
const MAX_REGIONS: usize = 48;
const INSET: u16 = 10;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Space {
    // Indexed by ActionView::labels. A label alone is not a subject outline.
    subjects: Vec<Option<Rect>>,
    free: Vec<Rect>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    pub view: Viewport,
    pub note: Annotation,
    pub position: Position,
    subject: Rect,
    label: Rect,
    footprint: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Position {
    Beside,
    Below,
    Above,
}

/// Derive empty, flat rectangles and subject outlines from the clean frame.
/// Only the rectangles leave the worker. Protected pixels are never sampled.
pub fn space(frame: &Frame, view: Viewport, labels: &[ActionLabel]) -> Option<Space> {
    let window = view.rect.map(u32::from);
    let [width, height] = frame.size();
    if frame.transform() != 0 || !contains([0, 0, width, height], window) {
        return None;
    }
    let mut masks = perception::masks(frame, window);
    masks.extend(
        labels
            .iter()
            .filter(|l| perception::protect::labels_secret(&l.text.0))
            .flat_map(|l| {
                perception::protect::label_areas(l.rect.map(u32::from), [0, 0, width, height])
            }),
    );
    let plane = Plane {
        frame,
        window,
        masks: &masks,
    };
    let subjects = labels
        .iter()
        .map(|l| plane.subject(l.rect.map(u32::from)))
        .collect();
    let free = plane.free_regions();
    Some(Space { subjects, free })
}

struct Plane<'a> {
    frame: &'a Frame,
    window: Rect,
    masks: &'a [Rect],
}

impl Plane<'_> {
    fn colour(&self, x: u32, y: u32) -> Option<&[u8]> {
        if !contains(self.window, [x, y, 1, 1])
            || self.masks.iter().any(|&m| overlaps(m, [x, y, 1, 1]))
        {
            return None;
        }
        let i = (y as usize * self.frame.size()[0] as usize + x as usize) * 4;
        self.frame.pixels().get(i..i + 3)
    }

    /// Read a panel boundary on two lines clear of its label. Two agreeing
    /// edges on each axis are needed to use the panel as a subject outline.
    fn subject(&self, [x, y, w, h]: Rect) -> Option<Rect> {
        let colour = self.colour(x.checked_sub(3)?, y.checked_sub(3)?)?;
        let same = |x, y| self.colour(x, y) == Some(colour);
        let [a, b, c, d] = self.window;
        let horizontal = |row| {
            let left = (a..x).rev().take_while(|&i| same(i, row)).count() as u32;
            let right = (x..a + c).take_while(|&i| same(i, row)).count() as u32;
            (x - left, x + right)
        };
        let vertical = |col| {
            let top = (b..y).rev().take_while(|&i| same(col, i)).count() as u32;
            let bottom = (y..b + d).take_while(|&i| same(col, i)).count() as u32;
            (y - top, y + bottom)
        };
        let (left, right) = horizontal(y.checked_sub(3)?);
        let (top, bottom) = vertical(x.checked_sub(3)?);
        let rect = [
            left,
            top,
            right.checked_sub(left)?,
            bottom.checked_sub(top)?,
        ];
        let same_edges = horizontal(y.checked_sub(5)?) == (left, right)
            && vertical(x.checked_sub(5)?) == (top, bottom);
        (same_edges
            && rect != self.window
            && contains(rect, [x, y, w, h])
            && right > x + w + 3
            && bottom > y + h + 3
            && left + 3 <= x
            && top + 3 <= y
            && !self.masks.iter().any(|&m| overlaps(rect, m)))
        .then_some(rect)
    }

    /// A solid fill must be uniform throughout, including between tile
    /// sample points. Combining adjacent tiles is safe only for equal fills.
    fn flat(&self, rect: Rect) -> Option<[u8; 3]> {
        if self.masks.iter().any(|&m| overlaps(m, rect)) || !contains(self.window, rect) {
            return None;
        }
        let [x, y, w, h] = rect;
        let stride = self.frame.size()[0] as usize * 4;
        let pixel: [u8; 3] = self.colour(x, y)?.try_into().ok()?;
        (y..y + h)
            .all(|row| {
                let at = row as usize * stride + x as usize * 4;
                self.frame.pixels()[at..at + w as usize * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| p[..3] == pixel)
            })
            .then_some(pixel)
    }

    fn free_regions(&self) -> Vec<Rect> {
        let [x, y, w, h] = self.window;
        // Check only whole tiles inside the window. End horizontal runs at
        // occupied tiles, and extend them down through matching runs.
        let mut active: Vec<(Rect, [u8; 3])> = Vec::new();
        let mut regions = Vec::new();
        for row in 0..h / TILE {
            let row = y + row * TILE;
            let mut runs = Vec::<(Rect, [u8; 3])>::new();
            for col in 0..w / TILE {
                let col = x + col * TILE;
                let rect = [col, row, TILE, TILE];
                let Some(colour) = self.flat(rect) else {
                    continue;
                };
                match runs.last_mut() {
                    Some((r, fill)) if *fill == colour && r[0] + r[2] == col => r[2] += TILE,
                    _ => runs.push((rect, colour)),
                }
            }
            for (rect, colour) in &mut runs {
                if let Some(i) = active
                    .iter()
                    .position(|(r, fill)| r[0] == rect[0] && r[2] == rect[2] && *fill == *colour)
                {
                    let (prior, _) = active.swap_remove(i);
                    rect[1] = prior[1];
                    rect[3] += prior[3];
                }
            }
            regions.extend(
                active
                    .drain(..)
                    .map(|r| r.0)
                    .filter(|r| r[2] >= 32 && r[3] >= 24),
            );
            active = runs;
        }
        regions.extend(
            active
                .into_iter()
                .map(|r| r.0)
                .filter(|r| r[2] >= 32 && r[3] >= 24),
        );
        regions.sort_by_key(|r| std::cmp::Reverse(r[2] * r[3]));
        regions.truncate(MAX_REGIONS);
        regions
    }
}

/// Prefer a blank patch beside the subject, then below or above it.
/// An explicit origin uses the renderer's existing literal Label brush.
pub fn place(view: &ActionView, label_index: usize, text: &str) -> Option<Placement> {
    let geometry = view.note_space.as_ref()?;
    let subject = *geometry.subjects.get(label_index)?.as_ref()?;
    let label = view.labels.get(label_index)?.rect.map(u32::from);
    let text = seat::literal(text)?;
    let scale = view.scale_milli;
    let [sx, sy, sw, sh] = subject;
    geometry
        .free
        .iter()
        .filter_map(|&free| {
            let [x, y, w, h] = free;
            let logical = |px: u32| px.checked_mul(1000)?.checked_div(scale);
            let px = |n: u32| n.checked_mul(scale).map(|px| px.div_ceil(1000));
            let padding = 2 * u32::from(INSET);
            let max_width = logical(w)?.checked_sub(padding)?;
            let (text, width, height) = wrap(&text.0, max_width)?;
            let note_w = px(width + padding)?;
            let note_h = px(height + padding)?;
            if note_w > w || note_h > h {
                return None;
            }
            let right = x + w;
            let bottom = y + h;
            let aligned_x = sx.clamp(x, right - note_w);
            let aligned_y = sy.clamp(y, bottom - note_h);
            let alongside = y < sy + sh && bottom > sy;
            let aligned = x < sx + sw && right > sx;
            let (position, gap, note_x, note_y) = if alongside && x >= sx + sw + TILE {
                (Position::Beside, x - (sx + sw), x, aligned_y)
            } else if alongside && right + TILE <= sx {
                (Position::Beside, sx - right, right - note_w, aligned_y)
            } else if aligned && y >= sy + sh + TILE {
                (Position::Below, y - (sy + sh), aligned_x, y)
            } else if aligned && bottom + TILE <= sy {
                (Position::Above, sy - bottom, aligned_x, bottom - note_h)
            } else {
                return None;
            };
            let inset = px(u32::from(INSET))?;
            let point = [note_x + inset, note_y + inset];
            let logical_point = std::array::from_fn(|i| {
                let offset = i64::from(point[i]) - i64::from(view.surface_origin[i]);
                u16::try_from((offset * 1000 + i64::from(scale) / 2) / i64::from(scale)).ok()
            });
            let [Some(a), Some(b)] = logical_point else {
                return None;
            };
            let footprint = [note_x, note_y, note_w, note_h];
            Some((
                gap + note_y.abs_diff(sy),
                Placement {
                    view: view.viewport,
                    note: Annotation::PlacedNote([a, b], TypedText(text)),
                    position,
                    subject,
                    label,
                    footprint,
                },
            ))
        })
        .min_by_key(|(gap, placement)| (placement.position, *gap))
        .map(|(_, p)| p)
}

/// Pango paints Sans Bold 16 logical pixels and a 7 by 5 border around its
/// layout. Budget a full em for ASCII, two for other characters and 23
/// pixels per line. Proof checks the actual paired render after submission.
fn wrap(text: &str, width: u32) -> Option<(String, u32, u32)> {
    let mut wrapped = String::new();
    let mut line = 0;
    let mut lines = 1;
    let mut longest = 0;
    for word in text.split_whitespace() {
        let word_width = line_width(word);
        if word_width > width {
            return None;
        }
        if line > 0 && line + 16 + word_width > width {
            wrapped.push('\n');
            longest = longest.max(line);
            line = 0;
            lines += 1;
        }
        if line > 0 {
            wrapped.push(' ');
            line += 16;
        }
        wrapped.push_str(word);
        line += word_width;
    }
    (!wrapped.is_empty() && wrapped.len() <= 255).then_some((
        wrapped,
        longest.max(line),
        lines * 23,
    ))
}

fn line_width(text: &str) -> u32 {
    text.chars()
        .map(|c| match c {
            'W' | 'M' | '@' => 18,
            ' '..='~' => 16,
            _ => 32,
        })
        .sum()
}

/// Check the live clean frame again before drawing.
pub fn ready(before: &Frame, current: &Frame, placement: &Placement, origin: [i32; 2]) -> bool {
    fits(before, current, placement, origin) && label_unchanged(before, current, placement.label)
}

fn paired_mapping(before: &Frame, after: &Frame, p: &Placement) -> bool {
    before.plain()
        && after.plain()
        && before.format() == after.format()
        && before.stamp().zip(after.stamp()).is_some_and(|(a, b)| {
            a.generation == b.generation
                && a.generation == p.view.generation
                && a.epoch == b.epoch
                && a.epoch == p.view.epoch
                && a.output == b.output
                && a.output == u64::from(p.view.output)
                && a.scale_milli == b.scale_milli
                && a.origin == b.origin
                && a.size == b.size
                && a.transform == 0
                && b.transform == 0
        })
        && !before
            .protected()
            .iter()
            .chain(after.protected())
            .any(|&m| overlaps(p.subject, m) || overlaps(p.footprint, m))
}

fn label_unchanged(before: &Frame, current: &Frame, [x, y, w, h]: Rect) -> bool {
    let stride = before.size()[0] as usize * 4;
    (y..y + h).all(|row| {
        let start = row as usize * stride + x as usize * 4;
        let range = start..start + w as usize * 4;
        before.pixels().get(range.clone()) == current.pixels().get(range)
    })
}

/// Before input, leave enough room for the renderer's conservative text extent.
fn fits(before: &Frame, after: &Frame, placement: &Placement, origin: [i32; 2]) -> bool {
    if !paired_mapping(before, after, placement) {
        return false;
    }
    let Annotation::PlacedNote(point, text) = &placement.note else {
        return false;
    };
    if text.0.is_empty() || text.0.len() > 255 {
        return false;
    }
    let scale = u64::from(after.stamp().unwrap().scale_milli);
    let px = |n: u32| (u64::from(n) * scale).div_ceil(1000) as u32;
    let projected = std::array::from_fn(|i| {
        let offset = (u64::from(point[i]) * scale / 1000) as i64 + i64::from(origin[i]);
        u32::try_from(offset).ok()
    });
    let [Some(x), Some(y)] = projected else {
        return false;
    };
    // Cairo draws a seven pixel horizontal and five pixel vertical border
    // including its stroke. Include a pixel for fractional rounding.
    let (Some(x), Some(y)) = (x.checked_sub(px(8)), y.checked_sub(px(6))) else {
        return false;
    };
    let envelope = [
        x,
        y,
        px(text.0.lines().map(line_width).max().unwrap_or(0) + 16),
        px(text.0.lines().count() as u32 * 23 + 12),
    ];
    let window = placement.view.rect.map(u32::from);
    let protected = perception::masks(after, window);
    let plane = Plane {
        frame: after,
        window,
        masks: &protected,
    };
    contains(placement.footprint, envelope)
        && !overlaps(placement.subject, envelope)
        && plane.subject(placement.label) == Some(placement.subject)
        && plane.flat(placement.footprint).is_some()
}

/// Confirm the actual ink from the compositor on the paired export with
/// the same mapping and subject. The plain pixels still show the space
/// occupied by the annotation, prior to compositing it.
pub fn verify(before: &Frame, after: &Frame, placement: &Placement, ink: [u32; 4]) -> bool {
    if !paired_mapping(before, after, placement)
        || !contains(placement.footprint, ink)
        || overlaps(placement.subject, ink)
    {
        return false;
    }
    let window = placement.view.rect.map(u32::from);
    let protected = perception::masks(after, window);
    let plane = Plane {
        frame: after,
        window,
        masks: &protected,
    };
    label_unchanged(before, after, placement.label)
        && plane.subject(placement.label) == Some(placement.subject)
        && plane.flat(ink).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_space_beside_the_subject_then_below() {
        let subject = [100, 100, 120, 70];
        let beside = [240, 110, 120, 70];
        let below = [100, 190, 120, 70];
        for (free, expected) in [
            (vec![below, beside], Some(Position::Beside)),
            (vec![below], Some(Position::Below)),
            (vec![[220, 100, 50, 40], subject], None),
        ] {
            let view = ActionView {
                viewport: Viewport {
                    output: 1,
                    surface: 1,
                    generation: 1,
                    epoch: 1,
                    frame_ns: 1,
                    rect: [0, 0, 500, 400],
                },
                surface_origin: [0, 0],
                scale_milli: 1000,
                labels: vec![ActionLabel {
                    text: TypedText("Speaker".into()),
                    rect: [110, 110, 50, 12],
                }],
                note_space: Some(Space {
                    subjects: vec![Some(subject)],
                    free: free.clone(),
                }),
            };
            let placed = place(&view, 0, "Note");
            assert_eq!(placed.as_ref().map(|p| p.position), expected, "{free:?}");
            assert!(placed.is_none_or(|p| !overlaps(subject, p.footprint)));
        }
    }
}
