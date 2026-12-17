//! Shapes from pixels alone: connected components against a flat
//! background, containment and line alignment. No accessibility data, no
//! model, no enabled flag. A box with a label inside is a hypothesis that
//! it is a control, nothing more.
//!
//! Every result depends only on the pixels of its own component and one
//! pixel around it, so a rebuild of a changed area yields exactly what a
//! rebuild of the whole image would, unless a component crosses the area's
//! edge. detect() reports that instead of returning a fragment.

use super::tiles::{Rect, contains, overlaps, union};

/// Luma distance that separates ink from its background.
const INK: u8 = 24;
const MAX_INNER_DEPTH: u8 = 2;
/// Farthest a glyph can be from the next one on its line (48 px glyphs).
const REACH: u32 = 48;
/// How far past a clipped component the next attempt looks.
const GROW: u32 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A large filled box: panel, menu, dialog or window body.
    Surface,
    /// A filled box of control size, possibly with a label line inside.
    Control,
    /// A line of glyph-sized components.
    Text,
    /// Anything else with ink: icons, rules, a cursor sprite.
    Mark,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shape {
    pub kind: Kind,
    pub rect: Rect,
    /// Union of the text lines inside a control.
    pub label: Option<Rect>,
    /// The surface this shape sits on, if any.
    pub parent: Option<Rect>,
}

fn luma(p: &[u8]) -> u8 {
    // Channel order differs between BGRx and RGBx; an unweighted mean of
    // the three colour bytes does not depend on it.
    ((u16::from(p[0]) + u16::from(p[1]) + u16::from(p[2])) / 3) as u8
}

/// The most common luma on a sparse grid: the background for this epoch.
pub fn background(pixels: &[u8], width: u32, height: u32) -> u8 {
    let mut counts = [0u32; 256];
    for y in (0..height).step_by(4) {
        for x in (0..width).step_by(4) {
            let i = (y as usize * width as usize + x as usize) * 4;
            counts[luma(&pixels[i..i + 4]) as usize] += 1;
        }
    }
    (0..256).max_by_key(|&v| (counts[v], v)).unwrap_or(0) as u8
}

/// Luma of one area, row-major.
struct Plane {
    rect: Rect,
    luma: Vec<u8>,
}

impl Plane {
    fn new(pixels: &[u8], width: u32, rect: Rect) -> Self {
        let [x, y, w, h] = rect;
        let mut luma_values = Vec::with_capacity((w * h) as usize);
        for row in y..y + h {
            let start = (row as usize * width as usize + x as usize) * 4;
            luma_values.extend(
                pixels[start..start + w as usize * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| luma(p)),
            );
        }
        Self {
            rect,
            luma: luma_values,
        }
    }

    fn at(&self, x: u32, y: u32) -> u8 {
        self.luma[((y - self.rect[1]) * self.rect[2] + (x - self.rect[0])) as usize]
    }

    fn mode(&self, [x, y, w, h]: Rect) -> u8 {
        let mut counts = [0u32; 256];
        for row in y..y + h {
            for col in x..x + w {
                counts[self.at(col, row) as usize] += 1;
            }
        }
        (0..256).max_by_key(|&v| (counts[v], v)).unwrap_or(0) as u8
    }
}

struct Component {
    rect: Rect,
    count: u32,
    /// Reaches the edge of the area where the area is not the image edge.
    clipped: bool,
}

/// 4-connected components of ink inside `area`.
fn components(plane: &Plane, area: Rect, bg: u8, image: [u32; 2]) -> Vec<Component> {
    let [ax, ay, aw, ah] = area;
    let mut seen = vec![false; (aw * ah) as usize];
    let ink = |x: u32, y: u32| plane.at(x, y).abs_diff(bg) > INK;
    let mut found = Vec::new();
    let mut stack = Vec::new();
    for sy in ay..ay + ah {
        for sx in ax..ax + aw {
            let start = ((sy - ay) * aw + (sx - ax)) as usize;
            if seen[start] || !ink(sx, sy) {
                continue;
            }
            seen[start] = true;
            stack.push((sx, sy));
            let (mut left, mut top, mut right, mut bottom) = (sx, sy, sx, sy);
            let mut count = 0;
            while let Some((x, y)) = stack.pop() {
                count += 1;
                left = left.min(x);
                right = right.max(x);
                top = top.min(y);
                bottom = bottom.max(y);
                let mut visit = |nx: u32, ny: u32| {
                    let i = ((ny - ay) * aw + (nx - ax)) as usize;
                    if !seen[i] && ink(nx, ny) {
                        seen[i] = true;
                        stack.push((nx, ny));
                    }
                };
                if x > ax {
                    visit(x - 1, y);
                }
                if x + 1 < ax + aw {
                    visit(x + 1, y);
                }
                if y > ay {
                    visit(x, y - 1);
                }
                if y + 1 < ay + ah {
                    visit(x, y + 1);
                }
            }
            let clipped = (left == ax && ax > 0)
                || (top == ay && ay > 0)
                || (right + 1 == ax + aw && ax + aw < image[0])
                || (bottom + 1 == ay + ah && ay + ah < image[1]);
            found.push(Component {
                rect: [left, top, right - left + 1, bottom - top + 1],
                count,
                clipped,
            });
        }
    }
    found
}

/// A box: an inked outline on every side and mostly inked inside. Label
/// glyphs in the background's own colour leave holes, so the fill bound is
/// loose and the outline carries the weight.
fn boxy(plane: &Plane, c: &Component, bg: u8) -> bool {
    let [x, y, w, h] = c.rect;
    if w < 16 || h < 12 || u64::from(c.count) * 100 < u64::from(w) * u64::from(h) * 60 {
        return false;
    }
    let ink = |px: u32, py: u32| plane.at(px, py).abs_diff(bg) > INK;
    let mut edge = 0u32;
    for px in x..x + w {
        edge += u32::from(ink(px, y)) + u32::from(ink(px, y + h - 1));
    }
    for py in y + 1..y + h - 1 {
        edge += u32::from(ink(x, py)) + u32::from(ink(x + w - 1, py));
    }
    edge * 100 >= (2 * w + 2 * h - 4) * 95
}

fn glyph(c: &Component, boxed: bool) -> bool {
    let [_, _, w, h] = c.rect;
    w <= 48 && h <= 48 && c.count >= 2 && !boxed
}

/// Group glyphs into lines: vertical overlap of at least half the smaller
/// height and a horizontal gap of at most about one glyph height.
fn lines(glyphs: &[Rect]) -> Vec<Rect> {
    let mut sorted: Vec<Rect> = glyphs.to_vec();
    sorted.sort_by_key(|r| (r[0], r[1]));
    let mut parent: Vec<usize> = (0..sorted.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for (i, &[x, y, w, h]) in sorted.iter().enumerate() {
        for (j, &[a, b, _, d]) in sorted.iter().enumerate().skip(i + 1) {
            let reach = 4.max(h.max(d) * 9 / 10);
            if a > x + w + reach {
                break;
            }
            let overlap = (y + h).min(b + d).saturating_sub(y.max(b));
            if overlap * 2 >= h.min(d) {
                let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
                parent[ri.max(rj)] = ri.min(rj);
            }
        }
    }
    let mut groups: Vec<(usize, Rect)> = Vec::new();
    for (i, &glyph_rect) in sorted.iter().enumerate() {
        let r = root(&mut parent, i);
        match groups.iter_mut().find(|(g, _)| *g == r) {
            Some((_, rect)) => *rect = union(*rect, glyph_rect),
            None => groups.push((r, glyph_rect)),
        }
    }
    groups.into_iter().map(|(_, rect)| rect).collect()
}

fn inset([x, y, w, h]: Rect, by: u32) -> Option<Rect> {
    (w > 2 * by && h > 2 * by).then(|| [x + by, y + by, w - 2 * by, h - 2 * by])
}

/// Shapes inside one area. Components touching the inner edge are the
/// container's own border and are skipped.
fn shapes_in(
    plane: &Plane,
    area: Rect,
    bg: u8,
    image: [u32; 2],
    parent: Option<Rect>,
    depth: u8,
    out: &mut Vec<Shape>,
) -> Result<(), Rect> {
    let found = components(plane, area, bg, image);
    if depth == 0 {
        let mut grow: Option<Rect> = None;
        for c in found.iter().filter(|c| c.clipped) {
            // Reach a tile past the clip so the next attempt can see more.
            let [x, y, w, h] = c.rect;
            let left = x.saturating_sub(GROW);
            let top = y.saturating_sub(GROW);
            let wider = [
                left,
                top,
                (x + w + GROW).min(image[0]) - left,
                (y + h + GROW).min(image[1]) - top,
            ];
            grow = Some(grow.map_or(wider, |g| union(g, wider)));
        }
        if let Some(grow) = grow {
            return Err(union(area, grow));
        }
    }
    let mut glyphs = Vec::new();
    for c in &found {
        if depth > 0 && c.clipped {
            continue;
        }
        let [_, _, w, h] = c.rect;
        let boxed = boxy(plane, c, bg);
        if glyph(c, boxed) {
            glyphs.push(c.rect);
        } else if boxed {
            let kind = if w >= 100 && h >= 100 {
                Kind::Surface
            } else {
                Kind::Control
            };
            let mut label = None;
            if depth < MAX_INNER_DEPTH
                && let Some(interior) = inset(c.rect, 2)
            {
                let fill = plane.mode(interior);
                let mut inner = Vec::new();
                let parent_rect = (kind == Kind::Surface).then_some(c.rect);
                // Interior shapes are complete: the whole component is in
                // the area, and the inner edge is clipped on purpose.
                let _ = shapes_in(
                    plane,
                    interior,
                    fill,
                    [u32::MAX, u32::MAX],
                    parent_rect,
                    depth + 1,
                    &mut inner,
                );
                if kind == Kind::Control {
                    label = inner
                        .iter()
                        .filter(|s| s.kind == Kind::Text)
                        .map(|s| s.rect)
                        .reduce(union);
                } else {
                    out.extend(inner);
                }
            }
            out.push(Shape {
                kind,
                rect: c.rect,
                label,
                parent,
            });
        } else {
            // A large outline that is not one box (windows stacked with an
            // offset, a dialog over its parent's edge) still holds controls:
            // look inside it as inside a surface.
            if w >= 100
                && h >= 100
                && depth < MAX_INNER_DEPTH
                && let Some(interior) = inset(c.rect, 2)
            {
                let fill = plane.mode(interior);
                let _ = shapes_in(
                    plane,
                    interior,
                    fill,
                    [u32::MAX, u32::MAX],
                    Some(c.rect),
                    depth + 1,
                    out,
                );
            }
            out.push(Shape {
                kind: Kind::Mark,
                rect: c.rect,
                label: None,
                parent,
            });
        }
    }
    let found_lines = lines(&glyphs);
    if depth == 0 {
        // A line can link glyphs across the area's edge. Grow instead of
        // publishing half a line.
        let [ax, ay, aw, ah] = area;
        let near = |[x, y, w, h]: Rect| {
            (ax > 0 && x < ax + REACH)
                || (ay > 0 && y < ay + REACH)
                || (ax + aw < image[0] && x + w + REACH > ax + aw)
                || (ay + ah < image[1] && y + h + REACH > ay + ah)
        };
        if let Some(grow) = found_lines
            .iter()
            .copied()
            .filter(|&r| near(r))
            .reduce(union)
        {
            let [x, y, w, h] = grow;
            let left = x.saturating_sub(REACH);
            let top = y.saturating_sub(REACH);
            let padded = [
                left,
                top,
                (x + w + REACH).min(image[0]) - left,
                (y + h + REACH).min(image[1]) - top,
            ];
            let bigger = union(area, padded);
            if bigger != area {
                return Err(bigger);
            }
        }
    }
    out.extend(found_lines.into_iter().map(|rect| Shape {
        kind: Kind::Text,
        rect,
        label: None,
        parent,
    }));
    Ok(())
}

/// Every top-level shape wholly inside `area`, with their contents, or the
/// larger area needed to see a component that crosses its edge.
pub fn detect(
    pixels: &[u8],
    width: u32,
    height: u32,
    area: Rect,
    bg: u8,
) -> Result<Vec<Shape>, Rect> {
    let plane = Plane::new(pixels, width, area);
    let mut out = Vec::new();
    shapes_in(&plane, area, bg, [width, height], None, 0, &mut out)?;
    let mut out = split_touching(pixels, [width, height], out);
    sort(&mut out);
    // An area looked into from two containers (a surface and an outline
    // around it) yields the same shapes twice: one control, never twins.
    out.dedup_by(|a, b| a.kind == b.kind && a.rect == b.rect);
    Ok(out)
}

/// A text area and the button touching it are one component: one box, or
/// an outline that is not one box. When the outlined boxes inside it are
/// two or more, apart from each other, and fill most of it, they are the
/// controls instead, each with the part of the label inside it.
fn split_touching(pixels: &[u8], [width, height]: [u32; 2], shapes: Vec<Shape>) -> Vec<Shape> {
    let mut out = Vec::with_capacity(shapes.len());
    for s in shapes {
        let [x, y, w, h] = s.rect;
        // A control, or an outline of a control's size that is not one box.
        let sized = (30..=640).contains(&w) && (20..=120).contains(&h);
        if !(s.kind == Kind::Control || s.kind == Kind::Mark && sized) {
            out.push(s);
            continue;
        }
        let (left, top) = (x.saturating_sub(4), y.saturating_sub(4));
        let around = [
            left,
            top,
            (x + w + 4).min(width) - left,
            (y + h + 4).min(height) - top,
        ];
        let within = [x.saturating_sub(1), y.saturating_sub(1), w + 2, h + 2];
        let parts: Vec<Rect> = crate::desktop::vision::field::outlined(pixels, width, around)
            .into_iter()
            .filter(|&p| contains(within, p) && p[2] * p[3] < w * h * 9 / 10)
            .collect();
        let apart = parts
            .iter()
            .enumerate()
            .all(|(i, a)| parts[i + 1..].iter().all(|b| !overlaps(*a, *b)));
        let filled: u32 = parts.iter().map(|p| p[2] * p[3]).sum();
        if parts.len() < 2 || !apart || filled < w * h * 7 / 10 {
            out.push(s);
            continue;
        }
        out.extend(parts.into_iter().map(|p| Shape {
            kind: Kind::Control,
            rect: p,
            label: s.label.and_then(|l| intersect(l, p)),
            parent: s.parent,
        }));
    }
    out
}

fn intersect([x, y, w, h]: Rect, [a, b, c, d]: Rect) -> Option<Rect> {
    let (left, top) = (x.max(a), y.max(b));
    let (right, bottom) = ((x + w).min(a + c), (y + h).min(b + d));
    (right > left && bottom > top).then(|| [left, top, right - left, bottom - top])
}

pub fn sort(shapes: &mut [Shape]) {
    shapes.sort_by_key(|s| (s.rect[1], s.rect[0], s.rect[2], s.rect[3], s.kind));
}

/// The top-level rectangle a shape belongs to: itself or its surface.
pub fn outer(shape: &Shape) -> Rect {
    shape.parent.unwrap_or(shape.rect)
}
