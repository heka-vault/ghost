//! Writing to a T3 Code thread hands-free (#230).
//!
//! The primary route never touches T3's window. Ghost holds the unsent
//! message itself ([`Drafts`]): dictation, corrections and readback run on
//! that draft through the verified editing model, bound to the linked thread
//! and the draft's revision. Send is a separate instruction that names the
//! revision the operator heard. It goes once through T3's existing thread
//! tools (`t3 thread show` and `t3 thread send` behind
//! [`crate::t3::T3Transport`]) and counts one receipt, however late.
//!
//! The visible Electron composer is the secondary path, for text already in
//! it. [`composer`] records what Chromium exposes over AT-SPI: it can be read
//! and its selection set, but it has no EditableText and never says which
//! thread it shows. It is never written and never sent from.

pub mod composer;
pub mod draft;
pub mod send;
#[cfg(test)]
mod tests;

pub use draft::{DraftOutcome, Drafts, Held, ThreadKey};
pub use send::{Attempt, Delivery, Ledger, Receipt, ThreadPort, Ticket, Unavailable, deliver};
