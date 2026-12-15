//! Four-tier anchor selection and deterministic reacquisition (ADR 0082, issue #238).
//!
//! Preference order when anchoring a new note:
//! 1. [`NoteAnchor::DocumentRange`] — text span with surrounding context.
//! 2. [`NoteAnchor::SemanticControl`] — accessible role, name, path, and app.
//! 3. [`NoteAnchor::WindowRegion`] — named normalized region relative to window frame.
//! 4. [`NoteAnchor::WorkspaceLocation`] — fixed workspace and monitor location.
//!
//! Reacquisition never silently reattaches to a different control or guesses
//! among duplicate text occurrences. Any anchor that cannot be proven with
//! confidence goes on the spoken unresolved list.

use std::fmt;

use ghost_core::desktop_notes::{
    AnchorKind, CONTEXT_CHARS, DesktopNote, MAX_SPAN_BYTES, NoteAnchor, TreeStep,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroize;

use super::spoken::PinTarget;

const DOC_SINGLE_THRESHOLD: f64 = 0.45;
const DOC_DUPLICATE_MIN_SCORE: f64 = 0.75;
const DOC_DUPLICATE_MARGIN: f64 = 0.35;
const MIN_DUPLICATE_CONTEXT_CHARS: usize = 6;

const CONTROL_SINGLE_PATH_THRESHOLD: f64 = 0.50;
const CONTROL_AMBIGUOUS_MIN_SCORE: f64 = 0.85;
const CONTROL_AMBIGUOUS_MARGIN: f64 = 0.35;

const MAX_REGION_ASPECT_DRIFT: f64 = 0.50;

/// Logical monitor geometry from GNOME Shell.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MonitorSnapshot {
    pub index: u32,
    pub frame: [i32; 4],
    pub scale: f64,
}

/// Optional bounding box for a Unicode character range inside a document control,
/// in window-relative logical coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextRangeRect {
    pub char_start: usize,
    pub char_end: usize,
    pub window_rect: [i32; 4],
}

/// Live text container inside an open window.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentSnapshot {
    pub control_role: String,
    pub control_name: String,
    pub accessible_path: Vec<TreeStep>,
    pub text: String,
    pub masked: bool,
    /// Visible viewport inside the window in window-relative logical coordinates.
    pub viewport_rect: Option<[i32; 4]>,
    pub range_rects: Vec<TextRangeRect>,
}

impl fmt::Debug for DocumentSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DocumentSnapshot")
            .field("control_role", &self.control_role)
            .field("masked", &self.masked)
            .field("path_len", &self.accessible_path.len())
            .field("range_rects", &self.range_rects.len())
            .finish()
    }
}

impl Drop for DocumentSnapshot {
    fn drop(&mut self) {
        self.control_role.zeroize();
        self.control_name.zeroize();
        self.text.zeroize();
    }
}

/// Live semantic accessible control inside an open window.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlSnapshot {
    /// Current spoken choice number if presented by the control overlay.
    pub choice_number: Option<u64>,
    pub role: String,
    pub name: String,
    pub accessible_path: Vec<TreeStep>,
    pub sibling_index: usize,
    pub relations: Vec<String>,
    /// Window-relative logical coordinates when available from AT-SPI.
    pub window_rect: Option<[i32; 4]>,
    pub visible: bool,
    pub enabled: bool,
    pub focused: bool,
    pub masked: bool,
}

impl fmt::Debug for ControlSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ControlSnapshot")
            .field("choice_number", &self.choice_number)
            .field("role", &self.role)
            .field("visible", &self.visible)
            .field("focused", &self.focused)
            .field("masked", &self.masked)
            .finish()
    }
}

impl Drop for ControlSnapshot {
    fn drop(&mut self) {
        self.role.zeroize();
        self.name.zeroize();
        for r in &mut self.relations {
            r.zeroize();
        }
    }
}

/// Optional live visual region observation for fingerprint verification.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionSnapshot {
    pub region_name: String,
    pub window_rect: [i32; 4],
    pub visual_fingerprint: Option<[u8; 32]>,
}

impl fmt::Debug for RegionSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegionSnapshot")
            .field("window_rect", &self.window_rect)
            .field("has_fingerprint", &self.visual_fingerprint.is_some())
            .finish()
    }
}

impl Drop for RegionSnapshot {
    fn drop(&mut self) {
        self.region_name.zeroize();
        if let Some(fp) = &mut self.visual_fingerprint {
            fp.zeroize();
        }
    }
}

/// Live window state combined from GNOME Shell and AT-SPI.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSnapshot {
    pub handle: String,
    pub app_id: String,
    pub window_role: String,
    pub document_id: Option<String>,
    pub title: String,
    /// Stage logical frame `[x, y, width, height]`.
    pub frame: [i32; 4],
    pub workspace: Option<u32>,
    pub monitor: Option<u32>,
    pub focused: bool,
    pub showing: bool,
    pub modal: bool,
    pub controls: Vec<ControlSnapshot>,
    pub documents: Vec<DocumentSnapshot>,
    pub regions: Vec<RegionSnapshot>,
}

impl fmt::Debug for WindowSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WindowSnapshot")
            .field("handle", &self.handle)
            .field("app_id", &self.app_id)
            .field("workspace", &self.workspace)
            .field("monitor", &self.monitor)
            .field("focused", &self.focused)
            .field("showing", &self.showing)
            .field("controls", &self.controls.len())
            .field("documents", &self.documents.len())
            .finish()
    }
}

impl Drop for WindowSnapshot {
    fn drop(&mut self) {
        if let Some(doc_id) = &mut self.document_id {
            doc_id.zeroize();
        }
        self.title.zeroize();
    }
}

/// Complete live desktop snapshot used for anchor reacquisition.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DesktopSnapshot {
    pub workspace: Option<u32>,
    pub monitors: Vec<MonitorSnapshot>,
    pub windows: Vec<WindowSnapshot>,
}

impl fmt::Debug for DesktopSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DesktopSnapshot")
            .field("workspace", &self.workspace)
            .field("monitors", &self.monitors.len())
            .field("windows", &self.windows.len())
            .finish()
    }
}

/// Focused/selected document span candidate for anchoring a new note.
#[derive(Clone)]
pub struct DocumentRangeCandidate {
    pub app_id: String,
    pub document_id: Option<String>,
    pub window_title: String,
    pub control_role: String,
    pub control_name: String,
    pub accessible_path: Vec<TreeStep>,
    pub document_text: String,
    pub char_start: usize,
    pub char_end: usize,
    pub masked: bool,
}

impl fmt::Debug for DocumentRangeCandidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DocumentRangeCandidate")
            .field("app_id", &self.app_id)
            .field("control_role", &self.control_role)
            .field("masked", &self.masked)
            .finish()
    }
}

impl Drop for DocumentRangeCandidate {
    fn drop(&mut self) {
        if let Some(id) = &mut self.document_id {
            id.zeroize();
        }
        self.window_title.zeroize();
        self.control_name.zeroize();
        self.document_text.zeroize();
    }
}

/// Candidate semantic control for anchoring a new note.
#[derive(Clone)]
pub struct ControlCandidate {
    pub app_id: String,
    pub window_role: String,
    pub window_title: String,
    pub control: ControlSnapshot,
}

impl fmt::Debug for ControlCandidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ControlCandidate")
            .field("app_id", &self.app_id)
            .field("control", &self.control)
            .finish()
    }
}

impl Drop for ControlCandidate {
    fn drop(&mut self) {
        self.window_title.zeroize();
    }
}

/// Candidate relative window region for anchoring a new note.
#[derive(Clone)]
pub struct WindowRegionCandidate {
    pub app_id: String,
    pub window_title: String,
    pub window_frame: [i32; 4],
    pub region_name: String,
    pub window_rect: [i32; 4],
    pub visual_fingerprint: Option<[u8; 32]>,
}

impl fmt::Debug for WindowRegionCandidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WindowRegionCandidate")
            .field("app_id", &self.app_id)
            .field("window_frame", &self.window_frame)
            .field("window_rect", &self.window_rect)
            .finish()
    }
}

impl Drop for WindowRegionCandidate {
    fn drop(&mut self) {
        self.window_title.zeroize();
        self.region_name.zeroize();
        if let Some(fp) = &mut self.visual_fingerprint {
            fp.zeroize();
        }
    }
}

/// Candidate fixed workspace location for a sticky note.
#[derive(Clone, Debug)]
pub struct WorkspaceLocationCandidate {
    pub workspace: u32,
    pub monitor_index: u32,
    pub monitor_frame: [i32; 4],
    pub offset_x: i32,
    pub offset_y: i32,
    pub width: i32,
    pub height: i32,
}

/// Current live candidates observed by the worker when pinning or moving a note.
#[derive(Clone, Default)]
pub struct AnchorContext {
    pub document_range: Option<DocumentRangeCandidate>,
    pub focused_control: Option<ControlCandidate>,
    pub numbered_controls: Vec<ControlCandidate>,
    pub window_region: Option<WindowRegionCandidate>,
    pub workspace_location: Option<WorkspaceLocationCandidate>,
}

impl fmt::Debug for AnchorContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnchorContext")
            .field("has_document_range", &self.document_range.is_some())
            .field("has_focused_control", &self.focused_control.is_some())
            .field("numbered_controls", &self.numbered_controls.len())
            .field("has_window_region", &self.window_region.is_some())
            .field("has_workspace_location", &self.workspace_location.is_some())
            .finish()
    }
}

/// Confidence level for a proven anchor reacquisition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    Exact,
    High(u8),
}

/// Visual visibility state for a logically proven anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Visibility {
    Visible { stage_rect: [i32; 4] },
    Offscreen,
    Obscured,
    OtherWorkspace { workspace: u32 },
    GeometryUnavailable,
}

/// Why an anchor could not be proven and was placed on the spoken unresolved list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum UnresolvedReason {
    AppClosed { app_id: String },
    DocumentNotOpen,
    WindowNotFound,
    AmbiguousWindow { matches: usize },
    ControlNotFound,
    ControlChanged,
    AmbiguousControl { matches: usize },
    TextUnavailable,
    RangeDisappeared,
    DuplicateText { occurrences: usize },
    LowConfidence,
    RegionLayoutChanged,
    RegionContentChanged,
    MonitorUnavailable,
    LocationOutOfBounds,
}

impl UnresolvedReason {
    /// Human-readable spoken explanation for the unresolved list.
    pub fn spoken(&self) -> String {
        match self {
            Self::AppClosed { app_id } => {
                let app = short_app_name(app_id);
                format!("{app} is not open.")
            }
            Self::DocumentNotOpen => "Its document is not open.".into(),
            Self::WindowNotFound => "Its window is not open.".into(),
            Self::AmbiguousWindow { matches } => {
                format!("{matches} matching windows are open, so I did not guess.")
            }
            Self::ControlNotFound => "Its control is no longer present.".into(),
            Self::ControlChanged => "Its control changed.".into(),
            Self::AmbiguousControl { matches } => {
                format!("{matches} similar controls match, so I did not guess.")
            }
            Self::TextUnavailable => "The document text is unavailable or protected.".into(),
            Self::RangeDisappeared => {
                "The anchored text changed or disappeared. Keep this note in the margin or attach it again?"
                    .into()
            }
            Self::DuplicateText { occurrences } => format!(
                "The anchored text now appears {occurrences} times with similar context, so I did not guess."
            ),
            Self::LowConfidence => {
                "The surrounding text changed too much to reattach safely.".into()
            }
            Self::RegionLayoutChanged => {
                "The window layout changed too much to track this region reliably.".into()
            }
            Self::RegionContentChanged => {
                "The region content no longer matches what was pinned.".into()
            }
            Self::MonitorUnavailable => "Its monitor is not connected.".into(),
            Self::LocationOutOfBounds => {
                "Its saved workspace position is outside the current monitor.".into()
            }
        }
    }
}

/// Result of attempting to reacquire one note's anchor against a live snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Resolution {
    Attached {
        confidence: Confidence,
        visibility: Visibility,
        live_window_handle: Option<String>,
        live_char_range: Option<(usize, usize)>,
    },
    Unresolved(UnresolvedReason),
}

/// Reacquisition projection for one stored note (contains no private text).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectedNote {
    pub note_id: String,
    pub seq: u64,
    pub anchor_kind: AnchorKind,
    pub hidden: bool,
    pub resolution: Resolution,
}

/// Entry on the spoken unresolved list for an anchor that cannot be proven.
#[derive(Clone, PartialEq, Eq)]
pub struct UnresolvedEntry {
    pub note_id: String,
    pub seq: u64,
    pub name: String,
    pub anchor_kind: AnchorKind,
    pub reason: UnresolvedReason,
}

impl fmt::Debug for UnresolvedEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UnresolvedEntry")
            .field("note_id", &self.note_id)
            .field("seq", &self.seq)
            .field("anchor_kind", &self.anchor_kind)
            .field("reason", &self.reason)
            .finish()
    }
}

impl Drop for UnresolvedEntry {
    fn drop(&mut self) {
        self.name.zeroize();
    }
}

impl UnresolvedEntry {
    pub fn spoken_summary(&self) -> String {
        format!("Note {}, {}. {}", self.seq, self.name, self.reason.spoken())
    }
}

/// Build the strongest available anchor from `context` according to `target`
/// and strict preference order: DocumentRange > SemanticControl > WindowRegion
/// > WorkspaceLocation. Returns `(anchor, accessible_description)`.
pub fn choose_anchor(context: &AnchorContext, target: PinTarget) -> Option<(NoteAnchor, String)> {
    match target {
        PinTarget::Workspace => context
            .workspace_location
            .as_ref()
            .and_then(build_workspace_anchor),
        PinTarget::ControlNumber(n) => context
            .numbered_controls
            .iter()
            .find(|c| c.control.choice_number == Some(n))
            .and_then(build_control_anchor),
        PinTarget::Here => context
            .document_range
            .as_ref()
            .and_then(build_document_anchor)
            .or_else(|| {
                context
                    .focused_control
                    .as_ref()
                    .and_then(build_control_anchor)
            })
            .or_else(|| {
                context
                    .window_region
                    .as_ref()
                    .and_then(build_window_region_anchor)
            })
            .or_else(|| {
                context
                    .workspace_location
                    .as_ref()
                    .and_then(build_workspace_anchor)
            }),
    }
}

/// Build a margin region anchor on the currently active window (for
/// `"move note N to the margin"` or `"keep this note in the margin"`).
pub fn choose_margin_anchor(context: &AnchorContext) -> Option<(NoteAnchor, String)> {
    let (app_id, window_title, window_frame) = if let Some(r) = &context.window_region {
        (&r.app_id, &r.window_title, r.window_frame)
    } else if let Some(d) = &context.document_range {
        (&d.app_id, &d.window_title, [0, 0, 1000, 800])
    } else if let Some(c) = &context.focused_control {
        (&c.app_id, &c.window_title, [0, 0, 1000, 800])
    } else {
        return None;
    };
    let [_, _, fw, fh] = window_frame;
    if app_id.trim().is_empty() || fw <= 0 || fh <= 0 {
        return None;
    }
    let anchor = NoteAnchor::WindowRegion {
        app_id: app_id.clone(),
        window_title: window_title.clone(),
        region_name: "margin".into(),
        rel_x: 0.78,
        rel_y: 0.12,
        rel_w: 0.20,
        rel_h: 0.12,
        reference_aspect: f64::from(fw) / f64::from(fh),
        visual_fingerprint: None,
    };
    anchor.validate().ok()?;
    let desc = format!("Margin of {}", short_app_name(app_id));
    Some((anchor, desc))
}

fn byte_at_char(text: &str, char_idx: usize) -> Option<usize> {
    if char_idx == 0 {
        return Some(0);
    }
    text.char_indices()
        .map(|(b, _)| b)
        .chain([text.len()])
        .nth(char_idx)
}

fn build_document_anchor(cand: &DocumentRangeCandidate) -> Option<(NoteAnchor, String)> {
    if cand.masked || cand.app_id.trim().is_empty() || cand.control_role.trim().is_empty() {
        return None;
    }
    let total_chars = cand.document_text.chars().count();
    if cand.char_end <= cand.char_start || cand.char_end > total_chars {
        return None;
    }
    let b_start = byte_at_char(&cand.document_text, cand.char_start)?;
    let b_end = byte_at_char(&cand.document_text, cand.char_end)?;
    let selected_text = cand.document_text.get(b_start..b_end)?;
    if selected_text.trim().is_empty() || selected_text.len() > MAX_SPAN_BYTES {
        return None;
    }
    let prefix_start_char = cand.char_start.saturating_sub(CONTEXT_CHARS);
    let suffix_end_char = (cand.char_end + CONTEXT_CHARS).min(total_chars);
    let prefix_b = byte_at_char(&cand.document_text, prefix_start_char)?;
    let suffix_b = byte_at_char(&cand.document_text, suffix_end_char)?;
    let prefix_context = cand.document_text[prefix_b..b_start].to_owned();
    let suffix_context = cand.document_text[b_end..suffix_b].to_owned();
    let digest: [u8; 32] = Sha256::digest(cand.document_text.as_bytes()).into();

    let anchor = NoteAnchor::DocumentRange {
        app_id: cand.app_id.clone(),
        document_id: cand.document_id.clone(),
        window_title: cand.window_title.clone(),
        control_role: cand.control_role.clone(),
        control_name: cand.control_name.clone(),
        accessible_path: cand.accessible_path.clone(),
        selected_text: selected_text.to_owned(),
        prefix_context,
        suffix_context,
        char_start: cand.char_start,
        char_end: cand.char_end,
        document_digest: Some(digest),
    };
    anchor.validate().ok()?;
    let snippet: String = selected_text.chars().take(48).collect();
    let desc = format!(
        "Document text \"{snippet}\" in {}",
        short_app_name(&cand.app_id)
    );
    Some((anchor, desc))
}

fn build_control_anchor(cand: &ControlCandidate) -> Option<(NoteAnchor, String)> {
    let ctrl = &cand.control;
    if ctrl.masked || cand.app_id.trim().is_empty() || ctrl.role.trim().is_empty() {
        return None;
    }
    let anchor = NoteAnchor::SemanticControl {
        app_id: cand.app_id.clone(),
        window_role: cand.window_role.clone(),
        window_title: cand.window_title.clone(),
        role: ctrl.role.clone(),
        name: ctrl.name.clone(),
        accessible_path: ctrl.accessible_path.clone(),
        sibling_index: ctrl.sibling_index,
        relations: ctrl.relations.clone(),
    };
    anchor.validate().ok()?;
    let label = if ctrl.name.trim().is_empty() {
        ctrl.relations.first().map_or("control", String::as_str)
    } else {
        ctrl.name.as_str()
    };
    let label: String = label.chars().take(48).collect();
    let desc = format!("{label} {} in {}", ctrl.role, short_app_name(&cand.app_id));
    Some((anchor, desc))
}

fn build_window_region_anchor(cand: &WindowRegionCandidate) -> Option<(NoteAnchor, String)> {
    let [_, _, fw, fh] = cand.window_frame;
    let [rx, ry, rw, rh] = cand.window_rect;
    if cand.app_id.trim().is_empty()
        || fw <= 0
        || fh <= 0
        || rw <= 0
        || rh <= 0
        || rx < 0
        || ry < 0
        || rx.checked_add(rw)? > fw
        || ry.checked_add(rh)? > fh
    {
        return None;
    }
    let rel_x = f64::from(rx) / f64::from(fw);
    let rel_y = f64::from(ry) / f64::from(fh);
    let rel_w = f64::from(rw) / f64::from(fw);
    let rel_h = f64::from(rh) / f64::from(fh);
    let reference_aspect = f64::from(fw) / f64::from(fh);
    let region_name = if cand.region_name.trim().is_empty() {
        "region".into()
    } else {
        cand.region_name.clone()
    };
    let anchor = NoteAnchor::WindowRegion {
        app_id: cand.app_id.clone(),
        window_title: cand.window_title.clone(),
        region_name: region_name.clone(),
        rel_x,
        rel_y,
        rel_w,
        rel_h,
        reference_aspect,
        visual_fingerprint: cand.visual_fingerprint,
    };
    anchor.validate().ok()?;
    let desc = format!("Region {region_name} in {}", short_app_name(&cand.app_id));
    Some((anchor, desc))
}

fn build_workspace_anchor(cand: &WorkspaceLocationCandidate) -> Option<(NoteAnchor, String)> {
    let anchor = NoteAnchor::WorkspaceLocation {
        workspace: cand.workspace,
        monitor_index: cand.monitor_index,
        monitor_frame: cand.monitor_frame,
        offset_x: cand.offset_x,
        offset_y: cand.offset_y,
        width: cand.width,
        height: cand.height,
    };
    anchor.validate().ok()?;
    let desc = format!(
        "Workspace {}, monitor {}",
        cand.workspace.saturating_add(1),
        cand.monitor_index.saturating_add(1)
    );
    Some((anchor, desc))
}

/// Reacquire one note against a live [`DesktopSnapshot`].
pub fn reacquire(note: &DesktopNote, snapshot: &DesktopSnapshot) -> Resolution {
    match &note.anchor {
        NoteAnchor::DocumentRange {
            app_id,
            document_id,
            window_title,
            control_role,
            control_name,
            accessible_path,
            selected_text,
            prefix_context,
            suffix_context,
            char_start,
            char_end,
            document_digest,
        } => reacquire_document_range(
            snapshot,
            app_id,
            document_id.as_deref(),
            window_title,
            control_role,
            control_name,
            accessible_path,
            selected_text,
            prefix_context,
            suffix_context,
            *char_start,
            *char_end,
            *document_digest,
        ),
        NoteAnchor::SemanticControl {
            app_id,
            window_title,
            role,
            name,
            accessible_path,
            sibling_index,
            relations,
            ..
        } => reacquire_semantic_control(
            snapshot,
            app_id,
            window_title,
            role,
            name,
            accessible_path,
            *sibling_index,
            relations,
        ),
        NoteAnchor::WindowRegion {
            app_id,
            window_title,
            region_name,
            rel_x,
            rel_y,
            rel_w,
            rel_h,
            reference_aspect,
            visual_fingerprint,
        } => reacquire_window_region(
            snapshot,
            app_id,
            window_title,
            region_name,
            *rel_x,
            *rel_y,
            *rel_w,
            *rel_h,
            *reference_aspect,
            *visual_fingerprint,
        ),
        NoteAnchor::WorkspaceLocation {
            workspace,
            monitor_index,
            offset_x,
            offset_y,
            width,
            height,
            ..
        } => reacquire_workspace_location(
            snapshot,
            *workspace,
            *monitor_index,
            *offset_x,
            *offset_y,
            *width,
            *height,
        ),
    }
}

/// Reacquire every note in `notes` against `snapshot`.
pub fn reacquire_all(notes: &[DesktopNote], snapshot: &DesktopSnapshot) -> Vec<ProjectedNote> {
    notes
        .iter()
        .map(|note| ProjectedNote {
            note_id: note.id.clone(),
            seq: note.seq,
            anchor_kind: note.anchor.kind(),
            hidden: note.hidden,
            resolution: reacquire(note, snapshot),
        })
        .collect()
}

pub(crate) fn short_app_name(app_id: &str) -> String {
    let trimmed = app_id.trim();
    let label = trimmed
        .strip_suffix(".desktop")
        .unwrap_or(trimmed)
        .rsplit('.')
        .next()
        .unwrap_or("App");
    match label {
        "TextEditor" => "Text Editor".into(),
        "Nautilus" => "Files".into(),
        "" => "App".into(),
        other => other.chars().take(48).collect(),
    }
}

fn normalize_id(s: &str) -> String {
    s.trim().to_ascii_lowercase()
}

fn normalize_title(title: &str) -> String {
    let mut s = title.trim();
    for prefix in ["• ", "● ", "* ", "*"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim_start();
            break;
        }
    }
    let lower = s.to_lowercase();
    let lower = lower
        .strip_suffix(" (modified)")
        .or_else(|| lower.strip_suffix(" - modified"))
        .or_else(|| lower.strip_suffix(" *"))
        .unwrap_or(&lower);
    lower.trim().to_owned()
}

fn normalize_label(s: &str) -> String {
    s.trim().to_lowercase()
}

fn project_window_rect(window_frame: [i32; 4], rect: [i32; 4]) -> Option<[i32; 4]> {
    let [wx, wy, ww, wh] = window_frame;
    let [rx, ry, rw, rh] = rect;
    if ww <= 0 || wh <= 0 || rw <= 0 || rh <= 0 {
        return None;
    }
    if rx < 0 || ry < 0 || rx.checked_add(rw)? > ww || ry.checked_add(rh)? > wh {
        return None;
    }
    Some([wx.checked_add(rx)?, wy.checked_add(ry)?, rw, rh])
}

fn rects_intersect(a: [i32; 4], b: [i32; 4]) -> bool {
    let [ax, ay, aw, ah] = a;
    let [bx, by, bw, bh] = b;
    if aw <= 0 || ah <= 0 || bw <= 0 || bh <= 0 {
        return false;
    }
    let Some(ax2) = ax.checked_add(aw) else {
        return false;
    };
    let Some(ay2) = ay.checked_add(ah) else {
        return false;
    };
    let Some(bx2) = bx.checked_add(bw) else {
        return false;
    };
    let Some(by2) = by.checked_add(bh) else {
        return false;
    };
    ax < bx2 && bx < ax2 && ay < by2 && by < ay2
}

/// Bigram Jaccard similarity on Unicode scalar chars, in `[0.0, 1.0]`.
fn bigram_similarity(a: &[char], b: &[char]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a.len() == 1 || b.len() == 1 {
        let matches = a.iter().filter(|c| b.contains(c)).count();
        return matches as f64 / a.len().max(b.len()) as f64;
    }
    let mut a_grams: Vec<(char, char)> = a.windows(2).map(|w| (w[0], w[1])).collect();
    let mut b_grams: Vec<(char, char)> = b.windows(2).map(|w| (w[0], w[1])).collect();
    a_grams.sort_unstable();
    b_grams.sort_unstable();
    let (mut i, mut j, mut inter) = (0usize, 0usize, 0usize);
    while i < a_grams.len() && j < b_grams.len() {
        match a_grams[i].cmp(&b_grams[j]) {
            std::cmp::Ordering::Equal => {
                inter += 1;
                i += 1;
                j += 1;
            }
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
        }
    }
    let union = a_grams.len() + b_grams.len() - inter;
    if union == 0 {
        0.0
    } else {
        inter as f64 / union as f64
    }
}

/// Similarity between expected context and observed context immediately adjacent
/// to a candidate span. `from_right` is `true` for prefix context and `false`
/// for suffix context.
fn context_side_score(expected: &str, observed: &str, from_right: bool) -> f64 {
    let exp: Vec<char> = expected.chars().collect();
    if exp.is_empty() {
        return 1.0;
    }
    let obs_all: Vec<char> = observed.chars().collect();
    let obs: &[char] = if from_right {
        let start = obs_all.len().saturating_sub(exp.len());
        &obs_all[start..]
    } else {
        let end = obs_all.len().min(exp.len());
        &obs_all[..end]
    };
    if obs.is_empty() {
        return 0.0;
    }
    let contiguous = if from_right {
        exp.iter()
            .rev()
            .zip(obs.iter().rev())
            .take_while(|(a, b)| a == b)
            .count()
    } else {
        exp.iter()
            .zip(obs.iter())
            .take_while(|(a, b)| a == b)
            .count()
    };
    let contiguous_frac = contiguous as f64 / exp.len() as f64;
    let bigram = bigram_similarity(&exp, obs);
    0.65 * contiguous_frac + 0.35 * bigram
}

fn combined_context_score(
    expected_prefix: &str,
    expected_suffix: &str,
    live_before: &str,
    live_after: &str,
) -> f64 {
    let wp = expected_prefix.chars().count().min(24) as f64;
    let ws = expected_suffix.chars().count().min(24) as f64;
    if wp == 0.0 && ws == 0.0 {
        return 0.0;
    }
    let sp = if wp > 0.0 {
        context_side_score(expected_prefix, live_before, true)
    } else {
        0.0
    };
    let ss = if ws > 0.0 {
        context_side_score(expected_suffix, live_after, false)
    } else {
        0.0
    };
    (wp * sp + ws * ss) / (wp + ws)
}

#[allow(clippy::too_many_arguments)]
fn reacquire_document_range(
    snapshot: &DesktopSnapshot,
    app_id: &str,
    document_id: Option<&str>,
    window_title: &str,
    control_role: &str,
    control_name: &str,
    accessible_path: &[TreeStep],
    selected_text: &str,
    prefix_context: &str,
    suffix_context: &str,
    char_start: usize,
    char_end: usize,
    document_digest: Option<[u8; 32]>,
) -> Resolution {
    let wanted_app = normalize_id(app_id);
    let app_windows: Vec<&WindowSnapshot> = snapshot
        .windows
        .iter()
        .filter(|w| normalize_id(&w.app_id) == wanted_app)
        .collect();
    if app_windows.is_empty() {
        return Resolution::Unresolved(UnresolvedReason::AppClosed {
            app_id: app_id.to_owned(),
        });
    }

    let wanted_title = normalize_title(window_title);
    let matching_windows: Vec<&WindowSnapshot> = app_windows
        .into_iter()
        .filter(|w| {
            if let (Some(want_doc), Some(live_doc)) = (document_id, w.document_id.as_deref()) {
                return want_doc == live_doc;
            }
            if !wanted_title.is_empty() {
                return normalize_title(&w.title) == wanted_title;
            }
            true
        })
        .collect();

    if matching_windows.is_empty() {
        return Resolution::Unresolved(UnresolvedReason::DocumentNotOpen);
    }
    if matching_windows.len() > 1 {
        return Resolution::Unresolved(UnresolvedReason::AmbiguousWindow {
            matches: matching_windows.len(),
        });
    }
    let window = matching_windows[0];

    let wanted_role = normalize_label(control_role);
    let wanted_name = normalize_label(control_name);
    let mut doc_matches: Vec<&DocumentSnapshot> = window
        .documents
        .iter()
        .filter(|d| {
            normalize_label(&d.control_role) == wanted_role
                && (wanted_name.is_empty() || normalize_label(&d.control_name) == wanted_name)
        })
        .collect();

    if doc_matches.len() > 1 && !accessible_path.is_empty() {
        let exact: Vec<&DocumentSnapshot> = doc_matches
            .iter()
            .copied()
            .filter(|d| d.accessible_path == accessible_path)
            .collect();
        if exact.len() == 1 {
            doc_matches = exact;
        }
    }

    if doc_matches.is_empty() {
        return Resolution::Unresolved(UnresolvedReason::ControlNotFound);
    }
    if doc_matches.len() > 1 {
        return Resolution::Unresolved(UnresolvedReason::AmbiguousControl {
            matches: doc_matches.len(),
        });
    }
    let doc = doc_matches[0];
    if doc.masked {
        return Resolution::Unresolved(UnresolvedReason::TextUnavailable);
    }
    if selected_text.is_empty() {
        return Resolution::Unresolved(UnresolvedReason::RangeDisappeared);
    }

    let span_chars = selected_text.chars().count();
    let occurrences: Vec<(usize, usize, usize, usize)> = doc
        .text
        .match_indices(selected_text)
        .map(|(b_start, matched)| {
            let b_end = b_start + matched.len();
            let c_start = doc.text[..b_start].chars().count();
            let c_end = c_start + span_chars;
            (b_start, b_end, c_start, c_end)
        })
        .collect();

    if occurrences.is_empty() {
        return Resolution::Unresolved(UnresolvedReason::RangeDisappeared);
    }

    let live_digest: [u8; 32] = Sha256::digest(doc.text.as_bytes()).into();
    let (chosen_start, chosen_end, confidence) = if occurrences.len() == 1 {
        let (b_start, b_end, c_start, c_end) = occurrences[0];
        if document_digest == Some(live_digest) && c_start == char_start && c_end == char_end {
            (c_start, c_end, Confidence::Exact)
        } else if prefix_context.is_empty() && suffix_context.is_empty() {
            if doc.text == selected_text {
                (c_start, c_end, Confidence::Exact)
            } else if doc.text.chars().count() <= span_chars + 64 {
                (c_start, c_end, Confidence::High(80))
            } else {
                return Resolution::Unresolved(UnresolvedReason::LowConfidence);
            }
        } else {
            let score = combined_context_score(
                prefix_context,
                suffix_context,
                &doc.text[..b_start],
                &doc.text[b_end..],
            );
            if score >= DOC_SINGLE_THRESHOLD {
                let pct = (score * 100.0).round().clamp(0.0, 100.0) as u8;
                (c_start, c_end, Confidence::High(pct))
            } else {
                return Resolution::Unresolved(UnresolvedReason::LowConfidence);
            }
        }
    } else {
        // Multiple occurrences: never guess. Prove unique context superiority.
        let total_ctx = prefix_context.chars().count() + suffix_context.chars().count();
        if total_ctx < MIN_DUPLICATE_CONTEXT_CHARS {
            return Resolution::Unresolved(UnresolvedReason::DuplicateText {
                occurrences: occurrences.len(),
            });
        }
        let mut scored: Vec<(f64, usize, usize)> = occurrences
            .iter()
            .map(|&(b_start, b_end, c_start, c_end)| {
                let s = combined_context_score(
                    prefix_context,
                    suffix_context,
                    &doc.text[..b_start],
                    &doc.text[b_end..],
                );
                (s, c_start, c_end)
            })
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        let (best_score, best_start, best_end) = scored[0];
        let second_score = scored[1].0;
        if best_score >= DOC_DUPLICATE_MIN_SCORE
            && (best_score - second_score) >= DOC_DUPLICATE_MARGIN
        {
            let pct = (best_score * 100.0).round().clamp(0.0, 100.0) as u8;
            (best_start, best_end, Confidence::High(pct))
        } else {
            return Resolution::Unresolved(UnresolvedReason::DuplicateText {
                occurrences: occurrences.len(),
            });
        }
    };

    let visibility = document_visibility(snapshot, window, doc, chosen_start, chosen_end);
    Resolution::Attached {
        confidence,
        visibility,
        live_window_handle: Some(window.handle.clone()),
        live_char_range: Some((chosen_start, chosen_end)),
    }
}

fn document_visibility(
    snapshot: &DesktopSnapshot,
    window: &WindowSnapshot,
    doc: &DocumentSnapshot,
    char_start: usize,
    char_end: usize,
) -> Visibility {
    if let (Some(active_ws), Some(win_ws)) = (snapshot.workspace, window.workspace)
        && active_ws != win_ws
    {
        return Visibility::OtherWorkspace { workspace: win_ws };
    }
    if !window.showing {
        return Visibility::Obscured;
    }
    let range_rect = doc
        .range_rects
        .iter()
        .find(|r| r.char_start == char_start && r.char_end == char_end)
        .or_else(|| {
            doc.range_rects
                .iter()
                .find(|r| r.char_start <= char_start && r.char_end >= char_end)
        });
    let Some(rect) = range_rect else {
        return Visibility::GeometryUnavailable;
    };
    if let Some(viewport) = doc.viewport_rect
        && !rects_intersect(rect.window_rect, viewport)
    {
        return Visibility::Offscreen;
    }
    match project_window_rect(window.frame, rect.window_rect) {
        Some(stage_rect) => Visibility::Visible { stage_rect },
        None => Visibility::Offscreen,
    }
}

fn path_similarity(expected: &[TreeStep], observed: &[TreeStep]) -> f64 {
    if expected.is_empty() && observed.is_empty() {
        return 1.0;
    }
    if expected.is_empty() || observed.is_empty() {
        return 0.0;
    }
    if expected == observed {
        return 1.0;
    }
    // Compare semantic (role, normalized_name) steps from leaf upward so
    // layout insertions at one level do not erase matching ancestors.
    let max_len = expected.len().max(observed.len()) as f64;
    let mut score = 0.0;
    for (e, o) in expected.iter().rev().zip(observed.iter().rev()) {
        if normalize_label(&e.role) == normalize_label(&o.role) {
            let name_match = normalize_label(&e.name) == normalize_label(&o.name);
            let idx_match = e.index_in_parent == o.index_in_parent;
            score += match (name_match, idx_match) {
                (true, true) => 1.0,
                (true, false) => 0.85,
                (false, true) if e.name.is_empty() && o.name.is_empty() => 1.0,
                _ => 0.25,
            };
        }
    }
    (score / max_len).clamp(0.0, 1.0)
}

#[allow(clippy::too_many_arguments)]
fn reacquire_semantic_control(
    snapshot: &DesktopSnapshot,
    app_id: &str,
    window_title: &str,
    role: &str,
    name: &str,
    accessible_path: &[TreeStep],
    sibling_index: usize,
    relations: &[String],
) -> Resolution {
    let wanted_app = normalize_id(app_id);
    let app_windows: Vec<&WindowSnapshot> = snapshot
        .windows
        .iter()
        .filter(|w| normalize_id(&w.app_id) == wanted_app)
        .collect();
    if app_windows.is_empty() {
        return Resolution::Unresolved(UnresolvedReason::AppClosed {
            app_id: app_id.to_owned(),
        });
    }

    let wanted_role = normalize_label(role);
    let wanted_name = normalize_label(name);
    let wanted_title = normalize_title(window_title);
    let wanted_relations: Vec<String> = relations
        .iter()
        .map(|r| normalize_label(r))
        .filter(|r| !r.is_empty())
        .collect();

    let mut candidates: Vec<(&WindowSnapshot, &ControlSnapshot, f64, bool)> = Vec::new();
    for window in app_windows {
        let title_matches =
            !wanted_title.is_empty() && normalize_title(&window.title) == wanted_title;
        for ctrl in &window.controls {
            if ctrl.masked || normalize_label(&ctrl.role) != wanted_role {
                continue;
            }
            let ctrl_name = normalize_label(&ctrl.name);
            let ctrl_rels: Vec<String> = ctrl
                .relations
                .iter()
                .map(|r| normalize_label(r))
                .filter(|r| !r.is_empty())
                .collect();

            if !wanted_name.is_empty() {
                let name_matches =
                    ctrl_name == wanted_name || ctrl_rels.iter().any(|r| r == &wanted_name);
                if !name_matches {
                    continue;
                }
            } else if !wanted_relations.is_empty() {
                let rel_matches = wanted_relations
                    .iter()
                    .any(|wr| ctrl_name == *wr || ctrl_rels.iter().any(|r| r == wr));
                if !rel_matches {
                    continue;
                }
            } else {
                // Unnamed control: require exact accessible path AND matching window title.
                if accessible_path.is_empty()
                    || ctrl.accessible_path != accessible_path
                    || ctrl.sibling_index != sibling_index
                    || !title_matches
                {
                    continue;
                }
            }

            let exact_path = !accessible_path.is_empty()
                && ctrl.accessible_path == accessible_path
                && ctrl.sibling_index == sibling_index;
            let p_sim = if accessible_path.is_empty() {
                0.75
            } else {
                path_similarity(accessible_path, &ctrl.accessible_path)
            };
            let sibling_bonus = if ctrl.sibling_index == sibling_index {
                0.08
            } else {
                0.0
            };
            let title_bonus = if title_matches { 0.07 } else { 0.0 };
            let total = (p_sim * 0.85 + sibling_bonus + title_bonus).clamp(0.0, 1.0);
            candidates.push((window, ctrl, total, exact_path));
        }
    }

    if candidates.is_empty() {
        return Resolution::Unresolved(UnresolvedReason::ControlNotFound);
    }

    candidates.sort_by(|a, b| b.2.total_cmp(&a.2));
    let (window, ctrl, confidence) = if candidates.len() == 1 {
        let (w, c, score, exact_path) = candidates[0];
        if exact_path {
            (w, c, Confidence::Exact)
        } else if accessible_path.is_empty()
            || path_similarity(accessible_path, &c.accessible_path) >= CONTROL_SINGLE_PATH_THRESHOLD
        {
            let pct = (score * 100.0).round().clamp(0.0, 100.0) as u8;
            (w, c, Confidence::High(pct))
        } else {
            return Resolution::Unresolved(UnresolvedReason::ControlChanged);
        }
    } else {
        let (w, c, best_score, exact_path) = candidates[0];
        let second_score = candidates[1].2;
        let second_exact = candidates[1].3;
        if exact_path && !second_exact && (best_score - second_score) >= 0.15 {
            (w, c, Confidence::Exact)
        } else if best_score >= CONTROL_AMBIGUOUS_MIN_SCORE
            && (best_score - second_score) >= CONTROL_AMBIGUOUS_MARGIN
        {
            let pct = (best_score * 100.0).round().clamp(0.0, 100.0) as u8;
            (w, c, Confidence::High(pct))
        } else {
            return Resolution::Unresolved(UnresolvedReason::AmbiguousControl {
                matches: candidates.len(),
            });
        }
    };

    let visibility = control_visibility(snapshot, window, ctrl);
    Resolution::Attached {
        confidence,
        visibility,
        live_window_handle: Some(window.handle.clone()),
        live_char_range: None,
    }
}

fn control_visibility(
    snapshot: &DesktopSnapshot,
    window: &WindowSnapshot,
    ctrl: &ControlSnapshot,
) -> Visibility {
    if let (Some(active_ws), Some(win_ws)) = (snapshot.workspace, window.workspace)
        && active_ws != win_ws
    {
        return Visibility::OtherWorkspace { workspace: win_ws };
    }
    if !window.showing {
        return Visibility::Obscured;
    }
    if !ctrl.visible {
        return Visibility::Offscreen;
    }
    match ctrl.window_rect {
        None => Visibility::GeometryUnavailable,
        Some(rect) => match project_window_rect(window.frame, rect) {
            Some(stage_rect) => Visibility::Visible { stage_rect },
            None => Visibility::Offscreen,
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn reacquire_window_region(
    snapshot: &DesktopSnapshot,
    app_id: &str,
    window_title: &str,
    region_name: &str,
    rel_x: f64,
    rel_y: f64,
    rel_w: f64,
    rel_h: f64,
    reference_aspect: f64,
    visual_fingerprint: Option<[u8; 32]>,
) -> Resolution {
    let wanted_app = normalize_id(app_id);
    let app_windows: Vec<&WindowSnapshot> = snapshot
        .windows
        .iter()
        .filter(|w| normalize_id(&w.app_id) == wanted_app)
        .collect();
    if app_windows.is_empty() {
        return Resolution::Unresolved(UnresolvedReason::AppClosed {
            app_id: app_id.to_owned(),
        });
    }

    let wanted_title = normalize_title(window_title);
    let matching_windows: Vec<&WindowSnapshot> = app_windows
        .into_iter()
        .filter(|w| wanted_title.is_empty() || normalize_title(&w.title) == wanted_title)
        .collect();
    if matching_windows.is_empty() {
        return Resolution::Unresolved(UnresolvedReason::WindowNotFound);
    }
    if matching_windows.len() > 1 {
        return Resolution::Unresolved(UnresolvedReason::AmbiguousWindow {
            matches: matching_windows.len(),
        });
    }
    let window = matching_windows[0];
    let [_, _, ww, wh] = window.frame;
    if ww <= 0 || wh <= 0 {
        return Resolution::Unresolved(UnresolvedReason::RegionLayoutChanged);
    }

    let mut fingerprint_matched = false;
    if let Some(expected_fp) = visual_fingerprint
        && let Some(live_region) = window
            .regions
            .iter()
            .find(|r| normalize_label(&r.region_name) == normalize_label(region_name))
        && let Some(live_fp) = live_region.visual_fingerprint
    {
        if live_fp != expected_fp {
            return Resolution::Unresolved(UnresolvedReason::RegionContentChanged);
        }
        fingerprint_matched = true;
    }

    let live_aspect = f64::from(ww) / f64::from(wh);
    let aspect_drift = ((live_aspect / reference_aspect) - 1.0).abs();
    if !fingerprint_matched && aspect_drift > MAX_REGION_ASPECT_DRIFT {
        return Resolution::Unresolved(UnresolvedReason::RegionLayoutChanged);
    }

    let rx = (rel_x * f64::from(ww))
        .round()
        .clamp(0.0, f64::from(ww - 1)) as i32;
    let ry = (rel_y * f64::from(wh))
        .round()
        .clamp(0.0, f64::from(wh - 1)) as i32;
    let rw = ((rel_w * f64::from(ww)).round() as i32).clamp(1, ww - rx);
    let rh = ((rel_h * f64::from(wh)).round() as i32).clamp(1, wh - ry);
    let Some(stage_rect) = project_window_rect(window.frame, [rx, ry, rw, rh]) else {
        return Resolution::Unresolved(UnresolvedReason::RegionLayoutChanged);
    };

    let visibility = if let (Some(active_ws), Some(win_ws)) = (snapshot.workspace, window.workspace)
        && active_ws != win_ws
    {
        Visibility::OtherWorkspace { workspace: win_ws }
    } else if !window.showing {
        Visibility::Obscured
    } else {
        Visibility::Visible { stage_rect }
    };

    let confidence = if fingerprint_matched || aspect_drift < 0.05 {
        Confidence::Exact
    } else {
        let pct = ((1.0 - aspect_drift) * 100.0).round().clamp(50.0, 99.0) as u8;
        Confidence::High(pct)
    };

    Resolution::Attached {
        confidence,
        visibility,
        live_window_handle: Some(window.handle.clone()),
        live_char_range: None,
    }
}

fn reacquire_workspace_location(
    snapshot: &DesktopSnapshot,
    workspace: u32,
    monitor_index: u32,
    offset_x: i32,
    offset_y: i32,
    width: i32,
    height: i32,
) -> Resolution {
    let Some(monitor) = snapshot.monitors.iter().find(|m| m.index == monitor_index) else {
        return Resolution::Unresolved(UnresolvedReason::MonitorUnavailable);
    };
    let [mx, my, mw, mh] = monitor.frame;
    if mw <= 0
        || mh <= 0
        || width <= 0
        || height <= 0
        || offset_x < 0
        || offset_y < 0
        || offset_x.checked_add(width).is_none_or(|end| end > mw)
        || offset_y.checked_add(height).is_none_or(|end| end > mh)
    {
        return Resolution::Unresolved(UnresolvedReason::LocationOutOfBounds);
    }
    let (Some(sx), Some(sy)) = (mx.checked_add(offset_x), my.checked_add(offset_y)) else {
        return Resolution::Unresolved(UnresolvedReason::LocationOutOfBounds);
    };
    let visibility = if snapshot.workspace.is_some_and(|active| active != workspace) {
        Visibility::OtherWorkspace { workspace }
    } else {
        Visibility::Visible {
            stage_rect: [sx, sy, width, height],
        }
    };
    Resolution::Attached {
        confidence: Confidence::Exact,
        visibility,
        live_window_handle: None,
        live_char_range: None,
    }
}
