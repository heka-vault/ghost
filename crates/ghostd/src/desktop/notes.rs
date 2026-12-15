//! Anchored voice notes attached to documents, controls, regions, and workspaces
//! (ADR 0082, issue #238).
//!
//! Separate from both the tray's in-memory draft ("take a note", "write this down")
//! and dictation ("dictate this"): dictated words never reach this store by any
//! path other than an explicit anchored-note command parsed by [`parse`].
//!
//! Private local data: [`Command`], [`Outcome`], [`UnresolvedEntry`], and every
//! stored note redact their [`std::fmt::Debug`] output. Events and logs carry
//! only note ids, sequence numbers, and anchor kinds.

pub mod anchor;
pub mod manager;
pub mod spoken;
#[cfg(test)]
mod tests;

pub use anchor::{
    AnchorContext, Confidence, ControlCandidate, ControlSnapshot, DesktopSnapshot,
    DocumentRangeCandidate, DocumentSnapshot, MonitorSnapshot, ProjectedNote, RegionSnapshot,
    Resolution, TextRangeRect, UnresolvedEntry, UnresolvedReason, Visibility,
    WindowRegionCandidate, WindowSnapshot, WorkspaceLocationCandidate, choose_anchor,
    choose_margin_anchor, reacquire, reacquire_all,
};
pub use manager::{NoteAction, NoteEvent, NotesManager, Outcome, VisibleNoteMark};
pub use spoken::{Command, HELP, ListFilter, MoveDestination, NoteRef, PinTarget, parse};
