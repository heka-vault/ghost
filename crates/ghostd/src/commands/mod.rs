//! Spoken commands to the one linked T3 Code thread (ADR 0081; `docs/design/ghost-voice-refactor.md`,
//! M5). The daemon and the tray call [`Router`]; it talks to T3 Code only through
//! [`crate::t3::T3Transport`], so the `t3` program is the only way out.
//!
//! # The rules
//!
//! - **One destination.** Every instruction goes to the thread in the persisted link
//!   (`t3-link.json`, [`crate::t3::LinkStore`]). The link changes only by the operator's
//!   "switch to the … thread" with its numbered choice, or the tray's [`Input::Link`]. Ghost
//!   never picks the newest thread, another thread or another model when the link is broken.
//! - **First use needs no project ID.** Threads are found through `t3 project list` where the
//!   installed `t3` has it, otherwise through the folders in [`RouterConfig::roots`], each
//!   passed as `t3 thread list --project <folder>`. A name that matches more than one thread
//!   is offered as numbered choices; nothing is linked until one is chosen. Linking says the
//!   thread and project by name.
//! - **Nothing is lost when the link is unavailable.** An instruction that definitely did not
//!   reach T3 Code (no link, a thread that's gone, archived or read only, T3 Code not running)
//!   is held in memory, never on disk, and sent only when the operator says "send it", once.
//!   A newer instruction replaces it; "never mind" drops it.
//! - **An uncertain send is never sent again.** A timeout, a lost connection or output that
//!   doesn't parse is reconciled against the thread's state and reported; the words are not
//!   held for "send it".
//! - **A thread's words are only spoken.** Replies, questions and titles come back as
//!   [`Speech`] marked [`Voice::Thread`]. The router never reads them as an instruction, a
//!   control or an answer. A long reply is spoken a piece at a time ("read the rest"); "repeat
//!   that" says the last outcome again.
//! - **An answer is bound to its exact request.** The router is in a question only when (a) a
//!   harness asked through [`Router::ask`] (the bound voice channel of M6: the answer returns
//!   on that request and is never posted as a turn), or (b) T3 Code itself reported one pending
//!   question with its request ID and its words. Then the operator's next command is the answer,
//!   matched to a choice by number or by `ghost_core::questions::match_choice`, else verbatim,
//!   and nothing else; "never mind" leaves the question. Any other input T3 Code waits for,
//!   including every question from `t3` v0.1.16, which reports no question text, is "needs
//!   your input in T3 Code": Ghost never infers a question from the transcript, and a command
//!   spoken meanwhile is held, not sent, because `t3 thread send` would deliver it as the answer.
//!
//! # Remaining races
//!
//! The `t3` CLI checks and sends in two steps, and its `send` answers whatever question is
//! pending at that moment. The transport re-checks `t3-link.json` immediately after `thread
//! show` before invoking `t3 thread send` (closing the async verification window against
//! Settings/tray switches and unlinks), and detects server-side question races from the
//! receipt after delivery:
//!
//! - A question appearing between the router's check and its send turns the instruction into
//!   that question's answer (`delivery: "answered"`). The router says so and never resends.
//! - A question answered elsewhere between the check and an answer turns the answer into a new
//!   turn ([`crate::t3::T3Error::AnswerRacedToNewTurn`]). The router says so and never resends.
//! - A Settings/tray link switch or unlink occurring *after* the post-preflight `t3-link.json`
//!   check and *before/during* `t3 thread send` (or between `load` and `rename` when saving a
//!   choice) is not atomic because `t3-link.json` is unlocked and `t3 thread show`/`send` are
//!   separate CLI subprocesses.
//!
//! Server-side send races cannot be prevented through the CLI; the bound `ask` channel has no
//! such window. Replies are followed with `t3 thread show` polling after a non-waiting send,
//! because only that receipt says whether a turn was queued; "Queued" is said only for
//! `delivery: "queued"`.
//!
//! # Not here
//!
//! Dictation and the wake classifier run before the router. Speaking, ducking, deferring a
//! reply during dictation, "stop speaking" and the 60-second deduplication against `say` are
//! the daemon's and M6's.

mod parse;
mod router;
mod speech;

#[cfg(test)]
mod tests;

pub use parse::{Input, parse};
pub use router::{
    AskAnswer, AskError, Kind, Mode, Notices, Outcome, Router, RouterConfig, Status, ThreadChoice,
};
pub use speech::{Speech, Voice};
