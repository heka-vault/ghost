//! The batch 5 command families behind the coordinator: anchored notes, the
//! terminal draft, the spoken pointer, Ghost's T3 draft and the browser's
//! spoken lines. Each answers in a fixed local sentence. None of them runs a
//! model, and none of their words is logged here.

use std::sync::Arc;

use ghost_core::Store;
use tokio::sync::Mutex;
#[cfg(test)]
use tokio::time::Instant;

use super::{Menu, Reply};
use crate::desktop::{browser, edit, electron, notes, pointer, terminal};
use crate::t3::T3Transport;

pub(super) const NOTES_OFF: &str = "Anchored notes aren't available right now.";
pub(super) const POINTER_OFF: &str = "Pointer control isn't connected, so nothing moved. Say check desktop access, or show choices to use controls by number.";
pub(super) const T3_OFF: &str = "The T3 draft isn't available here.";
pub(super) const T3_FIRST: &str = "Say T3 draft first, then work on the draft.";
pub(super) const EXPLAIN_NONE: &str = "I can't tell what that control does from the screen. Say show choices, then describe a number.";

/// What the operator asked of Ghost's own draft for the linked T3 thread.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Draft {
    /// "T3 draft": edits and the draft phrases go to the draft until left.
    Address,
    Leave,
    Read,
    /// The revision the operator just heard read, if the last reply was it.
    Send(Option<u64>),
    Check,
    Keep,
    Discard,
    Edit(edit::Command),
}

impl Draft {
    /// The draft's own phrases. Edits arrive through `edit::parse` instead.
    pub(super) fn parse(core: &str) -> Option<Self> {
        Some(match core {
            "t3 draft" | "the t3 draft" | "write to t3" | "edit the t3 draft"
            | "open the t3 draft" => Self::Address,
            "leave the draft" | "done with the draft" | "close the draft" => Self::Leave,
            "read the draft" | "read draft" | "read the t3 draft" => Self::Read,
            "send" | "send it" | "send the draft" => Self::Send(None),
            "check the send" | "check send" => Self::Check,
            "keep editing" => Self::Keep,
            "discard the draft" | "discard draft" => Self::Discard,
            _ => return None,
        })
    }

    /// Only these work before the draft is addressed.
    pub(super) fn opens(&self) -> bool {
        matches!(self, Self::Address | Self::Leave)
    }
}

/// Ghost's unsent drafts for linked T3 threads. A send runs in its own task,
/// so Stop can't drop a call T3 may already have taken: its result is still
/// recorded, and "check the send" reconciles anything left unconfirmed.
pub(super) struct T3 {
    transport: T3Transport,
    held: Arc<Mutex<(electron::Drafts, electron::Ledger)>>,
    pub(super) addressed: bool,
}

impl T3 {
    pub(super) fn new(transport: T3Transport) -> Self {
        Self {
            transport,
            held: Arc::default(),
            addressed: false,
        }
    }

    pub(super) async fn run(&mut self, command: Draft) -> Reply {
        let Ok(link) = self.transport.current_link() else {
            return Reply::note("I couldn't read which T3 thread is linked. Your draft is kept.");
        };
        let Some(link) = link else {
            if command == Draft::Leave {
                self.addressed = false;
                return Reply::receipt("Back to the desktop.");
            }
            return Reply::note(electron::Held::NoLink.sentence());
        };
        let mut held = self.held.lock().await;
        let (drafts, ledger) = &mut *held;
        match command {
            Draft::Address => {
                self.addressed = true;
                Reply::receipt(
                    "Editing the T3 draft. Say write this and your words, read the draft, send, or leave the draft.",
                )
            }
            Draft::Leave => {
                self.addressed = false;
                Reply::receipt("Back to the desktop. The T3 draft is kept.")
            }
            Draft::Edit(command) => match drafts.edit(Some(&link), command).await {
                electron::DraftOutcome::Edited(outcome) => Reply::edited(&outcome),
                electron::DraftOutcome::ThreadChanged => Reply::note(
                    "The linked thread changed, so that edit can't be undone or read back here. Both drafts are kept.",
                ),
                electron::DraftOutcome::Held(why) => Reply::note(why.sentence()),
            },
            Draft::Read => match drafts.read(&link) {
                Some((text, _)) if text.trim().is_empty() => Reply::answer("The draft is empty."),
                Some((text, revision)) => Reply {
                    kind: super::Kind::Answer,
                    line: format!("The draft says: {}. Say send to send it.", text.as_str()),
                    menu: Some(Menu::Draft(revision)),
                },
                None => Reply::note(electron::Delivery::Empty.sentence()),
            },
            Draft::Send(None) => Reply::note("Say read the draft first, then send."),
            Draft::Send(Some(revision)) => {
                let ticket = match drafts.begin_send(ledger, Some(&link), revision) {
                    Ok(ticket) => ticket,
                    Err(delivery) => return Reply::note(delivery.sentence()),
                };
                drop(held);
                let transport = self.transport.clone();
                let state = self.held.clone();
                let task = tokio::spawn(async move {
                    let attempt = electron::deliver(&transport, ticket).await;
                    let mut held = state.lock().await;
                    let (drafts, ledger) = &mut *held;
                    drafts.finish(ledger, attempt)
                });
                let result = task.await.unwrap_or(electron::Delivery::Uncertain);
                if matches!(
                    result,
                    electron::Delivery::Sent(_) | electron::Delivery::AlreadySent(_)
                ) {
                    Reply::receipt(result.sentence())
                } else {
                    Reply::note(result.sentence())
                }
            }
            Draft::Check => Reply::answer(
                drafts
                    .check(ledger, &self.transport, Some(&link))
                    .await
                    .sentence(),
            ),
            Draft::Keep => Reply::receipt(if drafts.release(ledger, &link) {
                "The draft is yours to edit again. Nothing was sent."
            } else {
                "There's no unsettled send for this draft."
            }),
            Draft::Discard => Reply::receipt(if drafts.discard(&link) {
                "Discarded the draft."
            } else {
                "There's no draft to discard."
            }),
        }
    }
}

/// The pointer's input owner over a seat that refuses everything: the fake
/// the routing tests speak to. The live owner is the worker's
/// (`desktop::hands`), over the EIS connection of the granted session.
#[cfg(test)]
pub(super) struct Pointer {
    owner: pointer::Owner<Unwired>,
    next: u64,
    origin: Instant,
}

#[cfg(test)]
impl Default for Pointer {
    fn default() -> Self {
        Self {
            owner: pointer::Owner::new(Unwired),
            next: 0,
            origin: Instant::now(),
        }
    }
}

#[cfg(test)]
pub(super) struct Unwired;

#[cfg(test)]
impl pointer::Seat for Unwired {
    fn capabilities(&self, _: pointer::Target) -> pointer::Capabilities {
        pointer::Capabilities::default()
    }

    fn send(
        &mut self,
        _: pointer::Target,
        _: bool,
        _: &[pointer::Input],
    ) -> Result<(), pointer::Failure> {
        Err(pointer::Failure::Unavailable)
    }

    fn release(&mut self, _: &[pointer::Input]) -> Result<(), pointer::Failure> {
        Ok(())
    }

    fn close(&mut self) {}
}

#[cfg(test)]
impl Pointer {
    pub(super) fn command(
        &mut self,
        command: pointer::Command,
    ) -> Result<pointer::Event, pointer::Failure> {
        self.next += 1;
        // No compositor scene without the input connection: nothing is
        // current, so every movement refuses and Stop still releases.
        let scene = pointer::Scene {
            revision: 0,
            canvas: pointer::Rect([0; 4]),
            regions: Vec::new(),
            pointer: None,
        };
        self.owner
            .command(self.next, command, &scene, self.origin.elapsed())
    }
}

pub(super) fn pointer_line(result: &Result<pointer::Event, pointer::Failure>) -> String {
    use pointer::{Event, Failure, Outcome};
    match result {
        Ok(Event::Outcome(outcome)) => match outcome {
            Outcome::Ready => "Pointer ready.",
            Outcome::Moving => "Moving the pointer.",
            Outcome::Pending => "Waiting for the pointer.",
            Outcome::Sent => "Sent.",
            Outcome::DragArmed => "Drag started. Say drag to there.",
            Outcome::Released => "Released.",
            Outcome::DragOutcomeUnknown => "I couldn't verify the drag. Check the screen.",
        }
        .into(),
        Ok(Event::Grid(marks)) if marks.is_empty() => "No grid to show here.".into(),
        Ok(Event::Grid(marks)) => {
            format!("Grid with {} cells. Say cell and a number.", marks.len())
        }
        Ok(Event::Position { cell, landmark, .. }) => match (cell, landmark) {
            (_, Some(n)) => format!("The pointer is on landmark {n}."),
            (Some(n), None) => format!("The pointer is in cell {n}."),
            (None, None) => "The pointer is outside the grid.".into(),
        },
        Err(Failure::Unavailable) => POINTER_OFF.into(),
        Err(Failure::Changed) => "That moved. Say show grid again.".into(),
        Err(Failure::Busy) => "The pointer is still moving.".into(),
        Err(Failure::Duplicate) => "That was already done.".into(),
        Err(Failure::Uncertain) => {
            "I couldn't verify the pointer input. Check the screen before trying again.".into()
        }
    }
}

/// State for the families that keep any. Held by the live controls only.
#[derive(Default)]
pub(super) struct Modules {
    pub(super) notes: Option<notes::NotesManager>,
    pub(super) terminal: terminal::Session,
    #[cfg(test)]
    pub(super) pointer: Pointer,
    pub(super) t3: Option<T3>,
}

impl Modules {
    pub(super) fn new(store: Option<Arc<Store>>, t3: Option<T3Transport>) -> Self {
        Self {
            notes: store.map(notes::NotesManager::new),
            t3: t3.map(T3::new),
            ..Default::default()
        }
    }

    /// Notes are voice-only: there is no Shell call yet to draw a note's
    /// mark, and no observed anchor context, so a pin says it found nothing
    /// to attach to while list, read, search, rename and remove work.
    pub(super) fn notes(&mut self, command: notes::Command) -> String {
        match &mut self.notes {
            Some(manager) => manager
                .execute(command, None, &notes::DesktopSnapshot::default(), None)
                .spoken()
                .to_owned(),
            None => NOTES_OFF.into(),
        }
    }

    /// No production launcher enrolls a shell yet, so the session runs with
    /// none and explains itself: a draft is kept locally, nothing is typed.
    pub(super) fn terminal(&mut self, command: terminal::Command) -> terminal::Outcome {
        self.terminal.handle(None, command, &|| false)
    }
}

pub(super) fn browser_reply(outcome: &browser::Outcome) -> Reply {
    use browser::Outcome::*;
    let kind = match outcome {
        Spoken(_) => super::Kind::Answer,
        Ambiguous { .. } => super::Kind::Question,
        Edited(edit) => return Reply::edited(edit),
        Focused { .. } | Activated(_) | Submitted(_) => super::Kind::VisibleSuccess,
        _ => super::Kind::Note,
    };
    Reply::classified(outcome.spoken(), kind)
}
