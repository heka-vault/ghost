//! Sending a draft is its own explicit instruction, never part of an edit.
//!
//! It goes through T3's existing thread tools (the `t3` CLI behind
//! [`T3Transport`]): `thread show` to verify the linked thread, then one
//! `thread send <thread> - --json` with the text on stdin. A send is three
//! steps so nothing holds the drafts across the call:
//!
//! 1. [`Drafts::begin_send`] checks the thread and the revision the operator
//!    heard, freezes that draft and returns a [`Ticket`].
//! 2. [`deliver`] makes the one call. It never retries.
//! 3. [`Drafts::finish`] records what T3 answered. A confirmed receipt
//!    removes the draft. A definite refusal unfreezes it. Anything else leaves
//!    it frozen until [`Drafts::check`] reconciles it with the thread.
//!
//! A second send while the first is out, however long T3 takes, answers
//! [`Delivery::Sending`] and calls nothing. A receipt is recorded once per
//! ticket. A ticket that is not the draft's current one changes nothing.

use zeroize::Zeroizing;

use super::draft::{Drafts, ThreadKey};
use crate::t3::T3Transport;
use crate::t3::types::{
    DeliveryKind, Reconciliation, SendMode, SendOutcome, T3Error, ThreadLink, UncertainDelivery,
};

/// Receipts remembered after their drafts left, to answer a repeated send.
const RECEIPTS: usize = 16;

/// T3's existing tools, as far as sending a draft needs them.
#[allow(
    async_fn_in_trait,
    reason = "implemented in this crate only; callers get the concrete future"
)]
pub trait ThreadPort {
    /// The thread linked now (`t3-link.json`).
    fn current_link(&self) -> Result<Option<ThreadLink>, T3Error>;
    /// `T3Transport::send_to(link, text, SendMode::Enqueue)`: refused unless `link`
    /// is still the linked thread.
    async fn send(&self, link: &ThreadLink, text: &str) -> Result<SendOutcome, T3Error>;
    /// `T3Transport::reconcile`.
    async fn reconcile(&self, uncertain: &UncertainDelivery) -> Result<Reconciliation, T3Error>;
}

impl ThreadPort for T3Transport {
    fn current_link(&self) -> Result<Option<ThreadLink>, T3Error> {
        T3Transport::current_link(self)
    }

    async fn send(&self, link: &ThreadLink, text: &str) -> Result<SendOutcome, T3Error> {
        self.send_to(link, text, SendMode::Enqueue).await
    }

    async fn reconcile(&self, uncertain: &UncertainDelivery) -> Result<Reconciliation, T3Error> {
        T3Transport::reconcile(self, uncertain).await
    }
}

/// What T3 confirmed. Identifiers only, never the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub thread: ThreadKey,
    pub revision: u64,
    pub message_id: Option<String>,
    pub run_id: Option<String>,
    /// `started`, `queued`, `steered` or `restarted` as T3 said, or
    /// `observed` when only reconciliation saw the thread move.
    pub kind: &'static str,
}

/// One frozen draft on its way to T3. Not `Clone`: one ticket, one call.
pub struct Ticket {
    id: u64,
    thread: ThreadKey,
    revision: u64,
    text: Zeroizing<String>,
}

impl std::fmt::Debug for Ticket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Ticket({}, {:?}, r{})",
            self.id, self.thread, self.revision
        )
    }
}

/// The one call's result, carried back to [`Drafts::finish`].
pub struct Attempt {
    ticket: u64,
    result: Attempted,
}

#[cfg(test)]
impl Attempt {
    /// A confirmation for ticket `id`, as a late reply would carry it.
    pub(super) fn confirmed_for_test(id: u64) -> Self {
        Self {
            ticket: id,
            result: Attempted::Confirmed {
                message_id: Some("late".into()),
                run_id: None,
                kind: "started",
            },
        }
    }
}

enum Attempted {
    Confirmed {
        message_id: Option<String>,
        run_id: Option<String>,
        kind: &'static str,
    },
    /// T3 says it went to another thread. Reported, never repeated.
    Misdirected,
    Refused(Unavailable),
    Uncertain(Option<UncertainDelivery>),
}

/// Why T3 definitely did not take the draft. The draft is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    NoLink,
    LinkChanged,
    ThreadReadOnly,
    ThreadArchived,
    ThreadMissing,
    QuestionWaiting,
    T3NotRunning,
    T3Missing,
    Refused,
}

impl Unavailable {
    pub fn sentence(self) -> &'static str {
        match self {
            Self::NoLink => "No T3 thread is linked. Your draft is kept.",
            Self::LinkChanged => {
                "The linked thread changed, so I didn't send. Your draft is kept for its own thread."
            }
            Self::ThreadReadOnly => "That T3 thread is read only. Your draft is kept.",
            Self::ThreadArchived => "That T3 thread is archived. Your draft is kept.",
            Self::ThreadMissing => "T3 can't find that thread any more. Your draft is kept.",
            Self::QuestionWaiting => {
                "The thread is waiting for your answer to its question, so I didn't send. Your draft is kept."
            }
            Self::T3NotRunning => "T3 Code isn't running. Your draft is kept.",
            Self::T3Missing => "I can't find the t3 command. Your draft is kept.",
            Self::Refused => "T3 refused the message. Your draft is kept.",
        }
    }

    fn from_error(error: &T3Error) -> Self {
        match error {
            T3Error::NoLinkedThread => Self::NoLink,
            T3Error::LinkChanged { .. }
            | T3Error::LinkProjectMismatch { .. }
            | T3Error::EnvironmentMismatch { .. } => Self::LinkChanged,
            T3Error::ThreadReadOnly { .. } => Self::ThreadReadOnly,
            T3Error::ThreadArchived { .. } => Self::ThreadArchived,
            T3Error::ThreadNotFound { .. } | T3Error::ProjectNotFound => Self::ThreadMissing,
            T3Error::PendingQuestionBlocksSend { .. }
            | T3Error::MultiplePendingQuestions { .. } => Self::QuestionWaiting,
            T3Error::ServerNotRunning => Self::T3NotRunning,
            T3Error::CliNotFound => Self::T3Missing,
            _ => Self::Refused,
        }
    }
}

/// What a send or a check came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    /// T3 confirmed it. The draft left Ghost.
    Sent(Receipt),
    /// This exact revision was already sent. Nothing was posted again.
    AlreadySent(Receipt),
    /// A send of this draft is out. Nothing was posted again.
    Sending,
    /// Not confirmed. The draft is frozen until a check settles it.
    Uncertain,
    /// A check saw no sign of it in the thread. The draft is editable and
    /// a new, explicit send may follow. Ghost never resends by itself.
    NotObserved,
    /// T3 delivered it to a thread other than the draft's. Never repeated.
    Misdirected,
    /// The draft changed after the revision the operator heard.
    DraftChanged,
    /// No draft, or an empty one, for this thread.
    Empty,
    /// Definitely not delivered. The draft is kept and editable.
    Unavailable(Unavailable),
    /// Nothing to check.
    Settled,
}

impl Delivery {
    pub fn sentence(&self) -> &'static str {
        match self {
            Self::Sent(_) => "Sent to the linked T3 thread.",
            Self::AlreadySent(_) => "That draft was already sent. I didn't send it again.",
            Self::Sending => "It's still sending. I won't send it twice.",
            Self::Uncertain => {
                "T3 didn't confirm the send. I kept the draft and won't send it again until I check the thread. Say check the send."
            }
            Self::NotObserved => {
                "The thread shows no sign of that message. Your draft is kept. Say send to try once more."
            }
            Self::Misdirected => {
                "T3 reports that the message went to a different thread. I won't send it again. Check T3, then say keep editing."
            }
            Self::DraftChanged => "The draft changed since you heard it. Say read the draft first.",
            Self::Empty => "There's no draft for this thread.",
            Self::Unavailable(why) => why.sentence(),
            Self::Settled => "There's no send to check.",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Pending {
    InFlight,
    Uncertain(Option<UncertainDelivery>),
}

/// The send side of [`Drafts`]: tickets out and receipts kept.
#[derive(Default)]
pub struct Ledger {
    next: u64,
    pending: Vec<(u64, ThreadKey, u64, Pending)>,
    receipts: Vec<Receipt>,
}

impl Drafts {
    /// The operator asked to send the draft they heard at `revision`.
    #[allow(
        clippy::result_large_err,
        reason = "once per spoken send; the refusal carries the receipt it names"
    )]
    pub fn begin_send(
        &mut self,
        ledger: &mut Ledger,
        link: Option<&ThreadLink>,
        revision: u64,
    ) -> Result<Ticket, Delivery> {
        let link = link.ok_or(Delivery::Unavailable(Unavailable::NoLink))?;
        let key = ThreadKey::from(link);
        if let Some(receipt) = ledger
            .receipts
            .iter()
            .find(|r| r.thread == key && r.revision == revision)
        {
            return Err(Delivery::AlreadySent(receipt.clone()));
        }
        let draft = self.find_mut(&key).ok_or(Delivery::Empty)?;
        if draft.sending.is_some() {
            return Err(match ledger.state(&key) {
                Some(Pending::InFlight) | None => Delivery::Sending,
                Some(Pending::Uncertain(_)) => Delivery::Uncertain,
            });
        }
        if draft.revision != revision {
            return Err(Delivery::DraftChanged);
        }
        if draft.text.trim().is_empty() {
            return Err(Delivery::Empty);
        }
        ledger.next += 1;
        let id = ledger.next;
        draft.sending = Some(id);
        ledger
            .pending
            .push((id, key.clone(), revision, Pending::InFlight));
        Ok(Ticket {
            id,
            thread: key,
            revision,
            text: draft.text.clone(),
        })
    }

    /// Records the one call's result. A stale attempt changes nothing.
    pub fn finish(&mut self, ledger: &mut Ledger, attempt: Attempt) -> Delivery {
        let Some(i) = ledger
            .pending
            .iter()
            .position(|(id, _, _, state)| *id == attempt.ticket && *state == Pending::InFlight)
        else {
            return Delivery::Settled;
        };
        let (id, key, revision, _) = ledger.pending[i].clone();
        match attempt.result {
            Attempted::Confirmed {
                message_id,
                run_id,
                kind,
            } => {
                ledger.pending.remove(i);
                self.sent(ledger, key, revision, message_id, run_id, kind)
            }
            Attempted::Refused(why) => {
                ledger.pending.remove(i);
                if let Some(draft) = self.find_mut(&key)
                    && draft.sending == Some(id)
                {
                    draft.sending = None;
                }
                Delivery::Unavailable(why)
            }
            Attempted::Misdirected => {
                ledger.pending[i].3 = Pending::Uncertain(None);
                Delivery::Misdirected
            }
            Attempted::Uncertain(context) => {
                ledger.pending[i].3 = Pending::Uncertain(context);
                Delivery::Uncertain
            }
        }
    }

    /// "Check the send": reconcile an unconfirmed send with the thread.
    pub async fn check(
        &mut self,
        ledger: &mut Ledger,
        port: &impl ThreadPort,
        link: Option<&ThreadLink>,
    ) -> Delivery {
        let Some(key) = link.map(ThreadKey::from) else {
            return Delivery::Unavailable(Unavailable::NoLink);
        };
        let Some(i) = ledger.pending.iter().position(|p| p.1 == key) else {
            return Delivery::Settled;
        };
        let (id, _, revision, state) = ledger.pending[i].clone();
        let context = match state {
            Pending::Uncertain(Some(context)) => context,
            Pending::InFlight => return Delivery::Sending,
            Pending::Uncertain(None) => return Delivery::Uncertain,
        };
        let observed = match port.reconcile(&context).await {
            Ok(Reconciliation::NoStateChangeObserved { .. }) => false,
            Ok(_) => true,
            Err(_) => return Delivery::Uncertain,
        };
        // The ledger may have moved while T3 answered.
        let Some(i) = ledger.pending.iter().position(|p| p.0 == id) else {
            return Delivery::Settled;
        };
        ledger.pending.remove(i);
        if observed {
            return self.sent(ledger, key, revision, None, None, "observed");
        }
        if let Some(draft) = self.find_mut(&key)
            && draft.sending == Some(id)
        {
            draft.sending = None;
        }
        Delivery::NotObserved
    }

    /// "Keep editing": the operator, having checked T3 themselves, takes an
    /// unsettled draft back. Nothing is sent. A later send is a new request.
    pub fn release(&mut self, ledger: &mut Ledger, link: &ThreadLink) -> bool {
        let key = ThreadKey::from(link);
        let Some(i) = ledger
            .pending
            .iter()
            .position(|p| p.1 == key && p.3 != Pending::InFlight)
        else {
            return false;
        };
        let (id, ..) = ledger.pending.remove(i);
        if let Some(draft) = self.find_mut(&key)
            && draft.sending == Some(id)
        {
            draft.sending = None;
        }
        true
    }

    fn sent(
        &mut self,
        ledger: &mut Ledger,
        key: ThreadKey,
        revision: u64,
        message_id: Option<String>,
        run_id: Option<String>,
        kind: &'static str,
    ) -> Delivery {
        self.remove(&key);
        let receipt = Receipt {
            thread: key,
            revision,
            message_id,
            run_id,
            kind,
        };
        if ledger.receipts.len() >= RECEIPTS {
            ledger.receipts.remove(0);
        }
        ledger.receipts.push(receipt.clone());
        Delivery::Sent(receipt)
    }
}

impl Ledger {
    fn state(&self, key: &ThreadKey) -> Option<&Pending> {
        self.pending.iter().find(|p| p.1 == *key).map(|p| &p.3)
    }

    /// How many receipts this ledger holds, for tests and status.
    pub fn receipts(&self) -> &[Receipt] {
        &self.receipts
    }
}

/// The one call to T3 for a ticket. Never retried here or by the caller.
pub async fn deliver(port: &impl ThreadPort, ticket: Ticket) -> Attempt {
    let result = match port.current_link() {
        Ok(Some(link)) if ticket.thread.matches(&link) => {
            match port.send(&link, &ticket.text).await {
                Ok(SendOutcome::Dispatched(receipt)) => {
                    if receipt.thread_id != ticket.thread.thread_id
                        || receipt.project_id != ticket.thread.project_id
                    {
                        Attempted::Misdirected
                    } else {
                        Attempted::Confirmed {
                            message_id: Some(receipt.message_id),
                            run_id: Some(receipt.run_id),
                            kind: kind(receipt.delivery),
                        }
                    }
                }
                // Enqueue mode doesn't wait, but either answer means T3 took it.
                Ok(SendOutcome::Replied(reply)) => Attempted::Confirmed {
                    message_id: None,
                    run_id: reply.run_id,
                    kind: "replied",
                },
                Ok(SendOutcome::PendingQuestion { run_id, .. }) => Attempted::Confirmed {
                    message_id: None,
                    run_id,
                    kind: "waiting",
                },
                Err(error) if error.is_definite_non_delivery() => {
                    Attempted::Refused(Unavailable::from_error(&error))
                }
                Err(error) => Attempted::Uncertain(error.as_uncertain_delivery().cloned()),
            }
        }
        Ok(Some(_)) => Attempted::Refused(Unavailable::LinkChanged),
        Ok(None) => Attempted::Refused(Unavailable::NoLink),
        Err(error) => Attempted::Refused(Unavailable::from_error(&error)),
    };
    Attempt {
        ticket: ticket.id,
        result,
    }
}

fn kind(delivery: DeliveryKind) -> &'static str {
    match delivery {
        DeliveryKind::Started => "started",
        DeliveryKind::Queued => "queued",
        DeliveryKind::Steered => "steered",
        DeliveryKind::Restarted => "restarted",
        DeliveryKind::Answered => "answered",
        DeliveryKind::Unknown => "accepted",
    }
}
