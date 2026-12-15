//! Portal v5 supplies monitor rectangles in stage coordinates. A window
//! source's opaque id is not a Shell window handle. Never join by size alone.

use serde::Deserialize;

use super::super::{portal::Source, windows};
use super::Image;

type Rect = [i32; 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Screen {
    pub node: u32,
    pub rect: Rect,
}

fn valid([x, y, w, h]: Rect) -> bool {
    w > 0 && h > 0 && x.checked_add(w).is_some() && y.checked_add(h).is_some()
}

pub(super) fn screens(sources: &[Source]) -> Option<Vec<Screen>> {
    // Bound total retained image memory. Never truncate a list that could
    // contain an alias for a source we have already accepted.
    if sources.len() > 2 {
        return None;
    }
    let mut screens = Vec::new();
    for (index, s) in sources.iter().enumerate() {
        if s.node == 0
            || s.node == u32::MAX
            || sources[..index].iter().any(|other| {
                other.node == s.node
                    || (s.mapping_id.is_some() && s.mapping_id == other.mapping_id)
                    || (s.id.is_some() && s.id == other.id)
            })
        {
            return None;
        }
        if s.source_type != Some(1) {
            continue;
        }
        let (x, y) = s.position?;
        let (w, h) = s.size?;
        let rect = [x, y, w, h];
        if !valid(rect) || screens.iter().any(|other: &Screen| other.rect == rect) {
            return None;
        }
        screens.push(Screen { node: s.node, rect });
    }
    (!screens.is_empty()).then_some(screens)
}

// Only retain geometry and identity, never the Shell window list.
#[derive(Deserialize)]
struct Reply {
    version: u32,
    revision: String,
    session: String,
    display_generation: u64,
    workspace_generation: u64,
    focus_generation: u64,
    overlay_visible: bool,
    overlay_generation: u64,
    monitors: Vec<windows::Monitor>,
    focus: Option<windows::Focus>,
    windows: Vec<windows::Place>,
}

#[derive(PartialEq)]
pub(super) struct Scene {
    session: String,
    display: u64,
    monitors: Vec<(Rect, f64)>,
    // The Shell revision also covers the workspace and modal chain.
    revision: String,
    workspace: u64,
    focus_generation: u64,
    overlay_generation: u64,
    pub overlay_visible: bool,
    focus: Option<(String, Rect, usize)>,
}

impl Scene {
    pub fn parse(json: &str) -> Option<Self> {
        let r: Reply = serde_json::from_str(json).ok()?;
        if r.version != 1 || r.session.is_empty() || r.revision.is_empty() || r.monitors.is_empty()
        {
            return None;
        }
        let mut monitors: Vec<(Rect, f64)> = Vec::new();
        for m in r.monitors {
            let rect = m.frame?;
            let scale = m.scale?;
            if !valid(rect) || !scale.is_finite() || scale <= 0.0 {
                return None;
            }
            // Mirrored or overlapping stages cannot prove a unique monitor.
            let [x, y, w, h] = rect;
            if monitors
                .iter()
                .any(|&([a, b, c, d], _)| x < a + c && a < x + w && y < b + d && b < y + h)
            {
                return None;
            }
            monitors.push((rect, scale));
        }
        let focus = r.focus.and_then(|f| {
            let mut focused = r.windows.iter().filter(|w| w.focused);
            let target = focused.next()?.target.as_ref()?;
            let rect = f.frame?;
            let monitor = f.monitor? as usize;
            (focused.next().is_none()
                && f.showing == Some(true)
                && !f.handle.is_empty()
                && *target == f.handle
                && valid(rect)
                && monitor < monitors.len())
            .then_some((f.handle, rect, monitor))
        });
        Some(Self {
            session: r.session,
            display: r.display_generation,
            monitors,
            revision: r.revision,
            workspace: r.workspace_generation,
            focus_generation: r.focus_generation,
            overlay_generation: r.overlay_generation,
            overlay_visible: r.overlay_visible,
            focus,
        })
    }

    pub fn same_displays(&self, other: &Self) -> bool {
        self.session == other.session
            && self.display == other.display
            && self.monitors == other.monitors
    }

    pub fn focused_monitor(&self, screen: Screen) -> bool {
        self.focus.as_ref().is_some_and(|(_, _, monitor)| {
            self.monitors
                .get(*monitor)
                .is_some_and(|(rect, _)| *rect == screen.rect)
        })
    }

    pub fn matches(&self, screen: Screen, image: Image) -> bool {
        let Some(&([_, _, w, h], scale)) = self.monitors.iter().find(|m| m.0 == screen.rect) else {
            return false;
        };
        let [_, _, mut width, mut height] = image.crop;
        if image.transform & 1 != 0 {
            std::mem::swap(&mut width, &mut height);
        }
        // Logical monitor sizes can be rounded at fractional scale.
        (f64::from(width) - f64::from(w) * scale).abs() <= 1.0
            && (f64::from(height) - f64::from(h) * scale).abs() <= 1.0
    }

    pub fn project(&self, screen: Screen, image: Image, [x, y]: [u32; 2]) -> Option<Point> {
        if self.overlay_visible || !image.valid() || !self.matches(screen, image) {
            return None;
        }
        let (handle, [fx, fy, fw, fh], monitor) = self.focus.as_ref()?;
        let [left, top, w, h] = screen.rect;
        if self.monitors.get(*monitor)?.0 != screen.rect {
            return None;
        }
        let [_, _, width, height] = image.crop;
        if x >= width || y >= height {
            return None;
        }
        // Input is an index into the tightly cropped image. Undo the SPA
        // transform applied to the buffer, then scale once into logical space.
        let (mut a, b, cols, rows) = match image.transform & 3 {
            0 => (x, y, width, height),
            1 => (height - 1 - y, x, height, width),
            2 => (width - 1 - x, height - 1 - y, width, height),
            _ => (y, width - 1 - x, height, width),
        };
        if image.transform & 4 != 0 {
            a = cols - 1 - a;
        }
        let sx = f64::from(a) * f64::from(w) / f64::from(cols);
        let sy = f64::from(b) * f64::from(h) / f64::from(rows);
        let tx = sx + f64::from(left);
        let ty = sy + f64::from(top);
        let wx = tx - f64::from(*fx);
        let wy = ty - f64::from(*fy);
        (wx >= 0. && wy >= 0. && wx < f64::from(*fw) && wy < f64::from(*fh)).then(|| Point {
            node: screen.node,
            stream: [sx, sy],
            stage: [tx, ty],
            window: handle.clone(),
            window_frame: [wx, wy],
        })
    }
}

/// A point on the current focused window. The window frame includes
/// decorations. No content inset or EIS device mapping has been inferred.
#[derive(Debug, PartialEq)]
pub struct Point {
    pub node: u32,
    pub stream: [f64; 2],
    pub stage: [f64; 2],
    pub window: String,
    pub window_frame: [f64; 2],
}
