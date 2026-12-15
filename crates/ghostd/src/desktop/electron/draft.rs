//! The unsent message Ghost holds for each linked T3 thread.
//!
//! The draft lives in Ghost's memory, never in T3's composer, the clipboard,
//! the store or a log. Every edit is the verified editing model of
//! [`crate::desktop::edit`]: the draft is one more [`Editor`], whose target
//! names the thread and whose epoch is the draft's revision. A command names
//! no thread of its own. It is bound to the thread linked when it runs, and a
//! different link starts a fresh history, so an edit made for one thread can
//! never be undone, read back or sent in another, even when both drafts read
//! the same.

use std::ops::Range;

use zeroize::Zeroizing;

use crate::desktop::edit::{Command, Editor, History, Outcome, Snapshot, Step, Target};
use crate::dictation::focus::Node;
use crate::t3::types::ThreadLink;

/// Drafts kept at once. The oldest untouched one is dropped past this.
pub const MAX_DRAFTS: usize = 8;
const SESSION: &str = "t3-draft";
const ROLE_TEXT: u32 = 61;

/// The thread a draft belongs to: the link's three stable identifiers.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ThreadKey {
    pub environment_id: String,
    pub project_id: String,
    pub thread_id: String,
}

impl std::fmt::Debug for ThreadKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ThreadKey({})", self.thread_id)
    }
}

impl From<&ThreadLink> for ThreadKey {
    fn from(link: &ThreadLink) -> Self {
        Self {
            environment_id: link.environment_id.clone(),
            project_id: link.project_id.clone(),
            thread_id: link.thread_id.clone(),
        }
    }
}

impl ThreadKey {
    pub fn matches(&self, link: &ThreadLink) -> bool {
        self.environment_id == link.environment_id
            && self.project_id == link.project_id
            && self.thread_id == link.thread_id
    }

    fn window(&self) -> String {
        format!(
            "t3:{}/{}/{}",
            self.environment_id, self.project_id, self.thread_id
        )
    }
}

/// Why the draft can't be edited now. The draft is always kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// No thread is linked. Link one by voice or from the tray.
    NoLink,
    /// A send of this draft is in flight or its delivery is not settled.
    Sending,
}

impl Held {
    pub fn sentence(self) -> &'static str {
        match self {
            Self::NoLink => "No T3 thread is linked, so nothing was written. Link a thread first.",
            Self::Sending => "That draft is being sent, so I left it as it is. Say check the send.",
        }
    }
}

/// What an edit command came to.
#[derive(Clone, PartialEq, Eq)]
pub enum DraftOutcome {
    Edited(Outcome),
    /// The link moved since the last edit. That edit can no longer be undone
    /// or read back. Both drafts are kept.
    ThreadChanged,
    Held(Held),
}

impl std::fmt::Debug for DraftOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Edited(_) => f.write_str("Edited(..)"),
            Self::ThreadChanged => f.write_str("ThreadChanged"),
            Self::Held(held) => write!(f, "Held({held:?})"),
        }
    }
}

pub(super) struct Draft {
    pub key: ThreadKey,
    pub text: Zeroizing<String>,
    pub caret: usize,
    pub revision: u64,
    /// The ticket of a send that has not settled. The draft is frozen.
    pub sending: Option<u64>,
    touched: u64,
}

/// Every linked thread's unsent draft and one edit history.
#[derive(Default)]
pub struct Drafts {
    pub(super) drafts: Vec<Draft>,
    history: History,
    /// The thread `history` belongs to and whether it holds an edit.
    bound: Option<(ThreadKey, bool)>,
    clock: u64,
}

impl Drafts {
    /// Runs one spoken edit against the draft of the thread linked now.
    pub async fn edit(&mut self, link: Option<&ThreadLink>, command: Command) -> DraftOutcome {
        let Some(link) = link else {
            return DraftOutcome::Held(Held::NoLink);
        };
        let key = ThreadKey::from(link);
        let looks_back = matches!(command, Command::Undo | Command::ReadBack);
        if self.bound.as_ref().is_some_and(|(k, _)| *k != key) {
            let had_edit = self.bound.take().is_some_and(|(_, e)| e);
            self.history = History::default();
            if had_edit && looks_back {
                self.bound = Some((key, false));
                return DraftOutcome::ThreadChanged;
            }
        }
        let index = self.slot(&key);
        if self.drafts[index].sending.is_some() && command != Command::Instructions {
            return DraftOutcome::Held(Held::Sending);
        }
        // A spoken draft has no visible caret: new words go at the end,
        // wherever the last correction left it.
        if matches!(command, Command::Insert(_)) {
            let draft = &mut self.drafts[index];
            draft.caret = draft.text.chars().count();
        }
        let mut editor = DraftEditor {
            draft: &mut self.drafts[index],
        };
        let outcome = self.history.run(&mut editor, command).await;
        let edited = match outcome {
            Outcome::Done => true,
            Outcome::ReadBack(_) | Outcome::Ambiguous(_) | Outcome::Instructions => {
                self.bound.as_ref().is_some_and(|(_, e)| *e)
            }
            _ => false,
        };
        self.bound = Some((key, edited));
        DraftOutcome::Edited(outcome)
    }

    /// The whole draft of the linked thread and its revision, to read aloud.
    /// The revision is what a later send must name.
    pub fn read(&self, link: &ThreadLink) -> Option<(Zeroizing<String>, u64)> {
        self.drafts
            .iter()
            .find(|d| d.key.matches(link))
            .map(|d| (d.text.clone(), d.revision))
    }

    /// Forgets a draft on the operator's explicit word. Never on a send.
    pub fn discard(&mut self, link: &ThreadLink) -> bool {
        let before = self.drafts.len();
        self.drafts
            .retain(|d| !d.key.matches(link) || d.sending.is_some());
        if self.bound.as_ref().is_some_and(|(k, _)| k.matches(link)) {
            self.bound = None;
            self.history = History::default();
        }
        self.drafts.len() != before
    }

    pub(super) fn find_mut(&mut self, key: &ThreadKey) -> Option<&mut Draft> {
        self.drafts.iter_mut().find(|d| d.key == *key)
    }

    /// A delivered draft leaves Ghost. Its history goes with it.
    pub(super) fn remove(&mut self, key: &ThreadKey) {
        self.drafts.retain(|d| d.key != *key);
        if self.bound.as_ref().is_some_and(|(k, _)| k == key) {
            self.bound = None;
            self.history = History::default();
        }
    }

    fn slot(&mut self, key: &ThreadKey) -> usize {
        self.clock += 1;
        if let Some(i) = self.drafts.iter().position(|d| d.key == *key) {
            self.drafts[i].touched = self.clock;
            return i;
        }
        if self.drafts.len() >= MAX_DRAFTS
            && let Some(oldest) = self
                .drafts
                .iter()
                .enumerate()
                .filter(|(_, d)| d.sending.is_none())
                .min_by_key(|(_, d)| d.touched)
                .map(|(i, _)| i)
        {
            self.drafts.remove(oldest);
        }
        self.drafts.push(Draft {
            key: key.clone(),
            text: Zeroizing::new(String::new()),
            caret: 0,
            revision: 1,
            sending: None,
            touched: self.clock,
        });
        self.drafts.len() - 1
    }
}

fn byte(text: &str, offset: usize) -> usize {
    text.char_indices()
        .nth(offset)
        .map_or(text.len(), |(i, _)| i)
}

/// One draft as an [`Editor`]. Its target names the thread; its epoch is the
/// revision, so any change in between fails the history's exact checks.
pub(super) struct DraftEditor<'a> {
    pub draft: &'a mut Draft,
}

impl DraftEditor<'_> {
    fn target(&self) -> Target {
        Target {
            session: SESSION.into(),
            window: self.draft.key.window(),
            modal: None,
            object: Node {
                bus: SESSION.into(),
                path: "/draft".into(),
            },
            role: ROLE_TEXT,
            multiline: true,
        }
    }

    fn replace(&mut self, range: Range<usize>, text: &str) {
        let draft = &mut *self.draft;
        let bytes = byte(&draft.text, range.start)..byte(&draft.text, range.end);
        let mut next = Zeroizing::new(draft.text.as_str().to_owned());
        next.replace_range(bytes, text);
        draft.text = next;
        let added = text.chars().count();
        // A text view's marks: after the change they move with it, inside it
        // they land at its end.
        if draft.caret > range.end || (draft.caret == range.end && !range.is_empty()) {
            draft.caret = draft.caret - range.len() + added;
        } else if draft.caret >= range.start {
            draft.caret = range.start + added;
        }
    }
}

impl Editor for DraftEditor<'_> {
    async fn snapshot(&mut self, expected: Option<&Target>) -> Result<Snapshot, Outcome> {
        let target = self.target();
        if expected.is_some_and(|e| *e != target) {
            return Err(Outcome::Changed);
        }
        if self.draft.sending.is_some() {
            return Err(Outcome::Blocked);
        }
        Ok(Snapshot {
            target,
            epoch: self.draft.revision,
            text: self.draft.text.clone(),
            caret: self.draft.caret,
            selection: None,
        })
    }

    async fn apply(&mut self, before: &Snapshot, step: &Step<'_>) -> bool {
        if before.epoch != self.draft.revision
            || before.target != self.target()
            || self.draft.sending.is_some()
        {
            return false;
        }
        let count = self.draft.text.chars().count();
        match step {
            Step::Insert(at, text) if *at <= count => self.replace(*at..*at, text),
            Step::Delete(range) if range.start <= range.end && range.end <= count => {
                self.replace(range.clone(), "")
            }
            Step::Caret(at) if *at <= count => self.draft.caret = *at,
            _ => return false,
        }
        self.draft.revision += 1;
        true
    }
}
