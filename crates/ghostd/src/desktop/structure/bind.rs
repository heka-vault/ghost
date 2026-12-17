//! What a read keeps, and the pure rules that bind it to the compositor's
//! window: which frame is the window, which nodes lie inside it, and where
//! they are in the output's pixels.

/// The compositor's facts about one window: the only identity a read trusts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    /// The process that owns the window's surface.
    pub pid: u32,
    /// The window's toplevel surface (or, without one, its model bounds):
    /// left, top, width, height in layout (logical) coordinates.
    pub bounds: [i32; 4],
    /// Other rectangles tried, in order, when the surface does not match a
    /// frame: the compositor's content box (GTK 4 measures from its window
    /// geometry, inside its shadow), then the window's model bounds.
    pub alt: [Option<[i32; 4]>; 2],
    /// The compositor says this window has keyboard focus.
    pub focused: bool,
    /// The window's output: left, top, width, height in layout coordinates.
    pub output: [i32; 4],
    pub scale_milli: u32,
}

/// Application text from the tree: kept in memory to tell controls apart,
/// bounded, never printed, logged or sent anywhere as an instruction.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Name(pub(super) String);

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Name({} chars)", self.0.chars().count())
    }
}

impl Name {
    /// The longest name kept, in characters.
    pub const MOST: usize = 120;

    pub(super) fn bounded(s: &str) -> Self {
        Self(s.chars().take(Self::MOST).collect())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A place to type: editable and not read-only. The outermost one only;
    /// a paragraph inside an editable area is part of it.
    Editable { multi_line: bool },
    /// A password field: its bounds only, never its name or text.
    Protected,
    /// Something to press or choose: a button, toggle, link, menu item, tab.
    Control,
    /// A row or item of a list, table or tree.
    Row,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    /// The toolkit's role name ("push button", "entry").
    pub role: String,
    /// The nearest ancestor's role, to tell same-labelled controls apart.
    pub parent: String,
    /// Window-relative logical pixels: left, top, width, height.
    pub rect: [i32; 4],
    pub name: Name,
    pub focused: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Structure {
    /// The facts the tree was bound to, with `bounds` the rectangle its
    /// window-relative coordinates are measured from.
    pub bound: Option<Facts>,
    pub items: Vec<Item>,
    /// A dialog or alert is open inside the window.
    pub dialog: bool,
    /// Nodes visited, and items dropped for lying outside the window.
    pub nodes: usize,
    pub dropped: usize,
}

/// How far a frame's size may differ from the compositor's (a toolkit may
/// round a fractional scale).
const SLACK: i32 = 2;

/// A top-level frame of the window's process, as the tree reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Frame {
    pub index: usize,
    pub size: [i32; 2],
    pub active: bool,
    pub showing: bool,
}

/// The one frame that is the compositor's window, or None. Same size; when
/// the compositor says the window has focus, the frame the toolkit calls
/// active if there is one; when it does not, never an active frame (that is
/// another window of the same process). More than one left is no answer.
pub(super) fn frame(frames: &[Frame], facts: &Facts) -> Option<usize> {
    let [_, _, w, h] = facts.bounds;
    let sized: Vec<&Frame> = frames
        .iter()
        .filter(|f| f.showing && (f.size[0] - w).abs() <= SLACK && (f.size[1] - h).abs() <= SLACK)
        .collect();
    let pick = |list: Vec<&Frame>| (list.len() == 1).then(|| list[0].index);
    if facts.focused {
        let active: Vec<&Frame> = sized.iter().copied().filter(|f| f.active).collect();
        if !active.is_empty() {
            return pick(active);
        }
        pick(sized)
    } else {
        pick(sized.into_iter().filter(|f| !f.active).collect())
    }
}

/// The output's scale when a rectangle fits the window only once divided by
/// it, in thousandths; whole and half steps only.
pub(super) fn device_scale(rect: [i32; 4], facts: &Facts) -> Option<u32> {
    let s = facts.scale_milli;
    (s > 1000 && s.is_multiple_of(500) && !inside(rect, facts) && inside(unscale(rect, s), facts))
        .then_some(s)
}

pub(super) fn unscale(rect: [i32; 4], milli: u32) -> [i32; 4] {
    let m = i64::from(milli.max(1));
    rect.map(|v| (i64::from(v) * 1000 / m) as i32)
}

/// A node's window-relative rectangle lies inside the window and has area.
pub(super) fn inside(rect: [i32; 4], facts: &Facts) -> bool {
    let [x, y, w, h] = rect;
    let [_, _, ww, wh] = facts.bounds;
    w > 0 && h > 0 && x >= -SLACK && y >= -SLACK && x + w <= ww + SLACK && y + h <= wh + SLACK
}

/// A window-relative logical rectangle in its output's buffer pixels,
/// clipped to the window.
pub fn to_output(rect: [i32; 4], facts: &Facts) -> Option<[u32; 4]> {
    let [wx, wy, ww, wh] = facts.bounds;
    let [ox, oy, _, _] = facts.output;
    let [x, y, w, h] = rect;
    let (x0, y0) = (x.clamp(0, ww), y.clamp(0, wh));
    let (x1, y1) = ((x + w).clamp(0, ww), (y + h).clamp(0, wh));
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let s = i64::from(facts.scale_milli.max(1));
    let px = |v: i32| -> Option<u32> { u32::try_from(i64::from(v) * s / 1000).ok() };
    let (left, top) = (px(wx - ox + x0)?, px(wy - oy + y0)?);
    Some([left, top, px(x1 - x0)?.max(1), px(y1 - y0)?.max(1)])
}

/// A window-relative logical rectangle in global layout coordinates,
/// clipped to the window.
pub fn to_layout(rect: [i32; 4], facts: &Facts) -> Option<[i32; 4]> {
    let [wx, wy, ww, wh] = facts.bounds;
    let [x, y, w, h] = rect;
    let (x0, y0) = (x.clamp(0, ww), y.clamp(0, wh));
    let (x1, y1) = ((x + w).clamp(0, ww), (y + h).clamp(0, wh));
    (x1 > x0 && y1 > y0).then(|| [wx + x0, wy + y0, x1 - x0, y1 - y0])
}

/// The editable areas in layout coordinates, largest first; never a
/// password field.
pub(super) fn editable_areas(s: &Structure) -> Vec<super::Area> {
    let Some(facts) = s.bound.as_ref() else {
        return Vec::new();
    };
    let mut areas: Vec<super::Area> = s
        .items
        .iter()
        .filter(|i| matches!(i.kind, Kind::Editable { .. }) && i.enabled)
        .filter_map(|i| {
            Some(super::Area {
                bounds: to_layout(i.rect, facts)?,
                label: i.name.clone(),
            })
        })
        .collect();
    areas.sort_by_key(|a| std::cmp::Reverse(i64::from(a.bounds[2]) * i64::from(a.bounds[3])));
    areas
}

/// What the tree says is pressed, never typed into: buttons, links, menu
/// items, toggles, in layout coordinates.
pub(super) fn pressed(s: &Structure) -> Vec<[i32; 4]> {
    let Some(facts) = s.bound.as_ref() else {
        return Vec::new();
    };
    s.items
        .iter()
        .filter(|i| i.kind == Kind::Control)
        .filter_map(|i| to_layout(i.rect, facts))
        .collect()
}

fn area(r: [i32; 4]) -> i64 {
    i64::from(r[2].max(0)) * i64::from(r[3].max(0))
}

fn shared_area(a: [i32; 4], b: [i32; 4]) -> i64 {
    let w = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let h = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    if w <= 0 || h <= 0 {
        0
    } else {
        i64::from(w) * i64::from(h)
    }
}

/// A pixel candidate for a place to type (layout coordinates) that the
/// tree says is a button: most of it (60%) lies on something pressed and
/// no editable area covers most of it.
pub fn vetoed(candidate: [i32; 4], pressed: &[[i32; 4]], editable: &[[i32; 4]]) -> bool {
    let a = area(candidate).max(1);
    let most = |r: &[i32; 4]| shared_area(candidate, *r) * 10 >= a * 6;
    pressed.iter().any(most) && !editable.iter().any(most)
}

/// Roles that are something to press or choose.
pub(super) fn control(role: &str) -> bool {
    matches!(
        role,
        "push button"
            | "button"
            | "toggle button"
            | "check box"
            | "radio button"
            | "menu item"
            | "check menu item"
            | "radio menu item"
            | "link"
            | "combo box"
            | "page tab"
            | "spin button"
            | "slider"
            | "switch"
    )
}

pub(super) fn row(role: &str) -> bool {
    matches!(
        role,
        "list item" | "table row" | "tree item" | "table cell" | "row"
    )
}

pub(super) fn dialog(role: &str) -> bool {
    matches!(role, "dialog" | "alert" | "file chooser")
}

/// A page inside a window. Its own bounds decide how its nodes are read:
/// inside the window as given; inside only once divided by the output's
/// scale (Chromium reports a page in device pixels on a scaled output), then
/// every node in it is divided the same way; neither, then nothing in it is
/// kept.
pub(super) fn document(role: &str) -> bool {
    matches!(role, "document web" | "document frame" | "embedded")
}

pub(super) fn protected(role: &str) -> bool {
    role == "password text"
}
