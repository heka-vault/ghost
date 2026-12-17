//! Arguments for checked seat actions. IDs and buffer pixels refer to one
//! observed view. Window names come from the operator's request.
use serde::{Deserialize, Serialize};

use super::{Placement, TypedText};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowTarget {
    Focused,
    /// The last window successfully acted on in this seat generation.
    Referenced,
    Named(String),
    /// A window by the model's id (`world::Win::id`, a candidate's `id`):
    /// the compositor's surface identity, checked again before acting.
    Id(u64),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowAction {
    Place(WindowTarget, Placement),
    /// First on the left, second on the right of the first window's output.
    Pair(WindowTarget, WindowTarget),
    /// Refuse unless exactly two windows are visible on the focused output.
    PairVisible,
    /// True workspace fullscreen, including the panel area. False exits it.
    Fullscreen(WindowTarget, bool),
    Close(WindowTarget),
}

/// A pointer binding on an observed clean frame. Coordinates in this
/// operation are physical buffer pixels of that output, including at 2×.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Viewport {
    pub output: u32,
    pub surface: u64,
    /// generation, structural epoch and sample time from the observed frame.
    pub generation: u64,
    pub epoch: u64,
    pub frame_ns: u64,
    pub rect: [u16; 4],
}

/// One current window surface, with OCR labels scoped to its visible region.
#[derive(Debug, Serialize, Deserialize)]
pub struct ActionView {
    pub viewport: Viewport,
    /// Surface origin in signed output buffer pixels, for projecting
    /// annotations into surface-local logical units.
    pub surface_origin: [i32; 2],
    pub scale_milli: u32,
    pub labels: Vec<ActionLabel>,
    #[serde(default)]
    pub note_space: Option<crate::desktop::vision::annotation::Space>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActionLabel {
    pub text: TypedText,
    pub rect: [u16; 4],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DragAction {
    pub view: Viewport,
    /// First position is the press. Last is the drop. Intermediate points
    /// constrain the route. Each position must hit the same surface.
    pub path: Vec<[u16; 2]>,
    pub hold_ms: u16,
    /// An exact visible label that is expected to relocate after the drop.
    pub label: String,
    pub effect: DragEffect,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DragEffect {
    /// The subject's new centre must be inside this rectangle.
    Inside([u16; 4]),
    /// The subject must be above/below the uniquely visible anchor in the
    /// same column, and the requested relationship must change.
    Above(String),
    Below(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScrollDirection {
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrollPage {
    pub view: Viewport,
    /// The scrollable region in output buffer pixels, wholly in view.rect.
    pub region: [u16; 4],
    /// Where the real wheel will land. Must be inside view.rect.
    pub pointer: [u16; 2],
    pub direction: ScrollDirection,
    /// Wheel detents calibrated for one viewport in the current app.
    pub detents: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarkAction {
    /// Add marks to the chosen window, in surface-local logical pixels.
    Add(WindowTarget, Vec<Annotation>),
    /// A note with a clean-frame placement and an after-render proof.
    PlaceNote(WindowTarget, crate::desktop::vision::annotation::Placement),
    /// Remove all Ghost annotations. This sends no input to any window.
    Clear,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Annotation {
    /// A note placed beside the rectangle if there is room.
    Note([[u16; 2]; 2], TypedText),
    /// A caption at a verified free origin, in surface-local coordinates.
    PlacedNote([u16; 2], TypedText),
    /// Centre and a point on the ring.
    Ring([[u16; 2]; 2]),
    /// Tail and tip.
    Arrow([[u16; 2]; 2]),
    /// Centre and visible badge number, from 1 to 255.
    Number([u16; 2], u8),
}

/// Closing requires all meaningful name words on one candidate. The
/// application aliases used for other window requests still apply.
pub fn exact_window_name(phrase: &str, candidate: &super::Candidate<'_>) -> bool {
    let app = super::tokens(candidate.app_id);
    let title = super::tokens(candidate.title);
    let words = super::tokens(phrase);
    let mut terms = words
        .iter()
        .filter(|w| !["the", "a", "an", "my", "window", "app", "application"].contains(&w.as_str()))
        .peekable();
    terms.peek().is_some()
        && terms.all(|term| {
            title.contains(term)
                || app.contains(term)
                || super::KINDS.iter().any(|(noun, aliases)| {
                    *noun == term.as_str()
                        && aliases
                            .iter()
                            .any(|alias| app.iter().any(|w| w.as_str() == *alias))
                })
        })
}
