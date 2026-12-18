//! Pure hands-free desktop access logic and types (ADR 0082).
//!
//! No compositor, PipeWire, DBus, EIS, voice, or daemon dependencies live here.

pub mod anticipate;
pub mod cleanup;
pub mod decision;
pub mod effort;
pub mod hold;
pub mod skills;
pub mod state;
pub mod targets;
pub mod terminal;
pub mod understand;
