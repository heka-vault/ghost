//! The command router: one linked T3 Code thread, by voice and from the tray (ADR 0081, M5).

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use ghost_core::questions::match_choice;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::t3::{
    AnswerMode, AnswerOutcome, LinkSnapshot, PendingQuestionRef, PendingQuestionState,
    ProjectSelector, Reconciliation, RunWaitOutcome, SendMode, SendOutcome, T3Error, T3Transport,
    ThreadDetail, ThreadLink, ThreadMatchResult, ThreadSummary, UncertainDelivery,
    UncertaintyReason, match_threads,
};

use super::parse::{Input, normalize, parse};
use super::speech::{Speech, chunks};

/// How the router finds threads and waits for replies.
#[derive(Debug, Clone)]
pub struct RouterConfig {
    /// Workspace folders to look in when the installed `t3` has no `project list` (v0.1.16
    /// doesn't). Each is passed as `t3 thread list --project <folder>`. With neither, the
    /// operator can still link from the tray by identifiers.
    pub roots: Vec<PathBuf>,
    /// How many numbered choices to offer at once.
    pub max_choices: usize,
    /// How often to read the thread while waiting for its reply (the transport's floor is 50 ms).
    pub poll_interval: Duration,
    /// How long to wait for a reply before saying the thread is still working.
    pub reply_timeout: Duration,
    /// How many characters of a reply to speak before offering "read the rest".
    pub chunk_chars: usize,
}

impl Default for RouterConfig {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            max_choices: 5,
            poll_interval: Duration::from_secs(1),
            reply_timeout: Duration::from_secs(600),
            chunk_chars: 400,
        }
    }
}

/// What happened, for the caller's logic (the words are in [`Outcome::say`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The thread replied; its first piece is in `say`.
    Replied,
    /// A bound question is waiting for the operator's answer.
    Asking,
    /// The thread needs input that Ghost can't bind to its request: answer it in T3 Code.
    NeedsInput,
    /// Numbered choices were offered.
    Choosing,
    /// The link was set or changed.
    Linked,
    /// Nothing was sent; Ghost is holding the instruction until "send it".
    Kept,
    /// Delivery couldn't be confirmed, or went somewhere unintended. Never sent again.
    Uncertain,
    /// The thread's run failed, or Ghost couldn't do what was asked.
    Failed,
    /// Delivered; the thread is still working and Ghost stopped waiting.
    StillWorking,
    /// An answer was delivered.
    Answered,
    /// Anything else: which thread, nothing to repeat, okay.
    Info,
}

/// The router's answer to one input: what to say, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub kind: Kind,
    pub say: Vec<Speech>,
}

impl Outcome {
    fn ghost(kind: Kind, text: impl Into<String>) -> Self {
        Self {
            kind,
            say: vec![Speech::ghost(text)],
        }
    }
}

/// A thread the operator can choose, for the tray's list and the numbered choices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadChoice {
    pub project_id: String,
    /// The project's title, or its folder's name.
    pub project: String,
    pub thread_id: String,
    pub title: String,
}

/// Where the conversation with the router stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Idle,
    Choosing {
        count: usize,
    },
    /// `from_harness`: asked through [`Router::ask`] rather than by the thread itself.
    Question {
        from_harness: bool,
    },
}

/// For the tray: no words, only the link and the state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub link: Option<ThreadLink>,
    /// The linked thread's title, when Ghost has seen it since it started.
    pub title: Option<String>,
    pub mode: Mode,
    /// Ghost is holding an unsent instruction.
    pub holding: bool,
    /// Replies being waited for.
    pub waiting: usize,
}

/// The operator's answer to a question asked through [`Router::ask`].
#[derive(Clone, PartialEq, Eq)]
pub enum AskAnswer {
    /// Their words, as transcribed.
    Answer(String),
    /// One of the offered choices, matched by number or by the fixed rules of
    /// `ghost_core::questions::match_choice`.
    Choice(String),
    /// They said "never mind".
    Cancelled,
}

impl fmt::Debug for AskAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Answer(text) => write!(f, "Answer({} chars)", text.chars().count()),
            Self::Choice(_) => f.write_str("Choice"),
            Self::Cancelled => f.write_str("Cancelled"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AskError {
    #[error("another question or choice is in progress")]
    Busy,
    #[error("the question is empty")]
    Empty,
}

/// Something to say right away while a call is still running ("Queued on …").
pub type Notices = Arc<dyn Fn(Speech) + Send + Sync>;

/// Routes the operator's spoken commands to the one linked T3 Code thread. See the module
/// documentation for the rules. Cheap to share: wrap it in an `Arc`; every method takes `&self`
/// and no lock is held across a call to T3 Code, so the tray and the voice can use it at once.
pub struct Router {
    transport: T3Transport,
    config: RouterConfig,
    state: Mutex<State>,
    notices: Option<Notices>,
}

#[derive(Default)]
struct State {
    stage: Stage,
    unsent: Option<Zeroizing<String>>,
    last: Vec<Speech>,
    rest: VecDeque<String>,
    titles: HashMap<String, String>,
    projects: HashMap<String, String>,
    waiting: usize,
}

#[derive(Default)]
enum Stage {
    #[default]
    Idle,
    Choosing(Choosing),
    Question(Question),
}

struct Choosing {
    choices: Vec<ThreadChoice>,
    /// Persisted link state when these choices were offered; any external switch or clear
    /// (for example via Settings/tray) invalidates them so a stale choice cannot overwrite it.
    link_at_offer: LinkSnapshot,
}

struct Question {
    choices: Vec<String>,
    binding: Binding,
}

/// What an answer is bound to. There is no third kind: words are never an answer to anything
/// else, and an answer is never sent as a new instruction.
enum Binding {
    /// One pending request of the linked thread, by its request ID.
    Thread(PendingQuestionRef),
    /// The one request that asked through [`Router::ask`].
    Harness(oneshot::Sender<AskAnswer>),
}

enum Said {
    Words(Zeroizing<String>),
    Number(usize),
}

struct Candidate {
    choice: ThreadChoice,
    summary: ThreadSummary,
}

impl Router {
    pub fn new(transport: T3Transport, config: RouterConfig) -> Self {
        Self {
            transport,
            config,
            state: Mutex::new(State::default()),
            notices: None,
        }
    }

    /// Say "Queued on …" through `notices` as soon as the receipt arrives, instead of with
    /// the reply.
    pub fn with_notices(mut self, notices: Notices) -> Self {
        self.notices = Some(notices);
        self
    }

    /// Reads a whole utterance with [`parse`] and handles it.
    pub async fn hear(&self, words: &str, cancel: &CancellationToken) -> Outcome {
        self.handle(parse(words), cancel).await
    }

    /// Handles one input. `cancel` stops waiting for a reply (the thread keeps working); it
    /// never interrupts a send, which is bounded by the transport's own timeout.
    pub async fn handle(&self, input: Input, cancel: &CancellationToken) -> Outcome {
        let outcome = match input {
            Input::Repeat => return self.repeat(),
            Input::Command(text) => self.command(Zeroizing::new(text), cancel).await,
            Input::WhichThread => self.which().await,
            Input::SwitchThread { thread, project } => {
                self.switch(&thread, project.as_deref()).await
            }
            Input::Link {
                project_id,
                thread_id,
            } => self.link(project_id, thread_id).await,
            Input::Choose(n) => self.choose(n, cancel).await,
            Input::SendIt => self.send_it(cancel).await,
            Input::ReadTheRest => self.read_rest(),
            Input::NeverMind => self.never_mind(),
        };
        self.lock().last.clone_from(&outcome.say);
        outcome
    }

    /// A question from the bound voice channel (M6): speak `say`, and the operator's next
    /// command is the answer, delivered on the returned receiver and nowhere else. "Never
    /// mind" answers [`AskAnswer::Cancelled`]. One question at a time.
    pub fn ask(
        &self,
        question: &str,
        choices: &[String],
    ) -> Result<(Outcome, oneshot::Receiver<AskAnswer>), AskError> {
        if question.trim().is_empty() {
            return Err(AskError::Empty);
        }
        let current = self.transport.snapshot_link();
        let mut st = self.lock();
        Self::clear_stale_choosing(&mut st, &current);
        if !matches!(st.stage, Stage::Idle) {
            return Err(AskError::Busy);
        }
        let choices = clean_choices(choices.iter().map(String::as_str));
        let (tx, rx) = oneshot::channel();
        let say = question_lines("T3 Code asks:", question, &choices);
        st.stage = Stage::Question(Question {
            choices,
            binding: Binding::Harness(tx),
        });
        st.last.clone_from(&say);
        Ok((
            Outcome {
                kind: Kind::Asking,
                say,
            },
            rx,
        ))
    }

    /// Leaves a harness question whose asker has gone away. Returns what to say when there
    /// was one. The daemon calls it when a channel closes.
    pub fn withdraw_closed(&self) -> Option<Outcome> {
        let mut st = self.lock();
        let closed = matches!(
            &st.stage,
            Stage::Question(Question { binding: Binding::Harness(tx), .. }) if tx.is_closed()
        );
        if !closed {
            return None;
        }
        st.stage = Stage::Idle;
        Some(Outcome::ghost(Kind::Info, "T3 Code withdrew its question."))
    }

    /// The tray's view: no words.
    pub fn status(&self) -> Status {
        let current = self.transport.snapshot_link();
        let link = match &current {
            LinkSnapshot::Present(l) => Some(l.clone()),
            LinkSnapshot::None | LinkSnapshot::Unreadable => None,
        };
        let st = self.lock();
        Status {
            title: link
                .as_ref()
                .and_then(|l| st.titles.get(&l.thread_id).cloned()),
            link,
            mode: match &st.stage {
                Stage::Idle => Mode::Idle,
                Stage::Choosing(c) if c.link_at_offer != current => Mode::Idle,
                Stage::Choosing(c) => Mode::Choosing {
                    count: c.choices.len(),
                },
                Stage::Question(q) => Mode::Question {
                    from_harness: matches!(q.binding, Binding::Harness(_)),
                },
            },
            holding: st.unsent.is_some(),
            waiting: st.waiting,
        }
    }

    /// Every thread the operator could link, for the tray's list. Never picks one.
    pub async fn threads(&self) -> Result<Vec<ThreadChoice>, T3Error> {
        Ok(self
            .discover()
            .await?
            .into_iter()
            .map(|c| c.choice)
            .collect())
    }

    // --- Inputs -----------------------------------------------------------------------------

    async fn command(&self, text: Zeroizing<String>, cancel: &CancellationToken) -> Outcome {
        if text.trim().is_empty() {
            return Outcome::ghost(Kind::Info, "I didn't catch anything to send.");
        }
        enum Next {
            Answer,
            Send,
            Hold(usize),
        }
        let current = self.transport.snapshot_link();
        let next = {
            let mut st = self.lock();
            Self::clear_stale_choosing(&mut st, &current);
            match &st.stage {
                // Keep a thread-bound question in the answer path even if the link switched
                // away in Settings, so a spoken answer can never fall through and become a
                // new turn on the replacement thread.
                Stage::Question(_) => Next::Answer,
                Stage::Choosing(c) => Next::Hold(c.choices.len()),
                Stage::Idle => {
                    // A new instruction replaces the one held.
                    st.unsent = None;
                    Next::Send
                }
            }
        };
        match next {
            Next::Answer => self.answer(Said::Words(text), cancel).await,
            Next::Send => self.deliver(text, cancel).await,
            Next::Hold(n) => {
                self.keep(text);
                Outcome::ghost(
                    Kind::Choosing,
                    format!(
                        "I'm holding that. First pick a thread: say a number from 1 to {n}, or never mind."
                    ),
                )
            }
        }
    }

    async fn send_it(&self, cancel: &CancellationToken) -> Outcome {
        let current = self.transport.snapshot_link();
        let held = {
            let mut st = self.lock();
            Self::clear_stale_choosing(&mut st, &current);
            Self::clear_switched_away_thread_question(&mut st, &current);
            match &st.stage {
                Stage::Question(_) => {
                    return Outcome::ghost(
                        Kind::Asking,
                        "Answer the question first, or say never mind.",
                    );
                }
                Stage::Choosing(c) => {
                    return Outcome::ghost(
                        Kind::Choosing,
                        format!(
                            "Pick a thread first: say a number from 1 to {}, or never mind.",
                            c.choices.len()
                        ),
                    );
                }
                Stage::Idle => st.unsent.take(),
            }
        };
        match held {
            Some(words) => self.deliver(words, cancel).await,
            None => Outcome::ghost(Kind::Info, "There's nothing waiting to send."),
        }
    }

    async fn choose(&self, n: usize, cancel: &CancellationToken) -> Outcome {
        let current = self.transport.snapshot_link();
        let picked = {
            let mut st = self.lock();
            match &st.stage {
                Stage::Question(_) => None,
                Stage::Choosing(c) if c.link_at_offer != current => {
                    st.stage = Stage::Idle;
                    let holding = st.unsent.is_some();
                    return Self::stale_choices_outcome(&current, holding);
                }
                Stage::Choosing(c) => {
                    match n.checked_sub(1).and_then(|i| c.choices.get(i)).cloned() {
                        Some(choice) => {
                            let expected = c.link_at_offer.clone();
                            st.stage = Stage::Idle;
                            Some((choice, expected))
                        }
                        None => {
                            return Outcome::ghost(
                                Kind::Choosing,
                                format!(
                                    "Say a number from 1 to {}, or never mind.",
                                    c.choices.len()
                                ),
                            );
                        }
                    }
                }
                Stage::Idle => {
                    return Outcome::ghost(Kind::Info, "There's nothing to choose right now.");
                }
            }
        };
        match picked {
            Some((choice, expected)) => {
                self.link_if_unchanged(choice.project_id, choice.thread_id, expected)
                    .await
            }
            None => self.answer(Said::Number(n), cancel).await,
        }
    }

    fn never_mind(&self) -> Outcome {
        let current = self.transport.snapshot_link();
        let mut st = self.lock();
        Self::clear_stale_choosing(&mut st, &current);
        let text = match std::mem::take(&mut st.stage) {
            Stage::Question(q) => match q.binding {
                Binding::Harness(tx) => {
                    let _ = tx.send(AskAnswer::Cancelled);
                    "Okay, I declined that question."
                }
                Binding::Thread(_) => "Okay. The question is still waiting in T3 Code.",
            },
            Stage::Choosing(_) => "Okay, the link is unchanged.",
            Stage::Idle => {
                st.rest.clear();
                if st.unsent.take().is_some() {
                    "Okay, I dropped what I was holding."
                } else {
                    "Okay."
                }
            }
        };
        Outcome::ghost(Kind::Info, text)
    }

    fn repeat(&self) -> Outcome {
        let st = self.lock();
        if st.last.is_empty() {
            return Outcome::ghost(Kind::Info, "I haven't said anything yet.");
        }
        Outcome {
            kind: Kind::Info,
            say: st.last.clone(),
        }
    }

    fn read_rest(&self) -> Outcome {
        let mut st = self.lock();
        let Some(next) = st.rest.pop_front() else {
            return Outcome::ghost(Kind::Info, "That was all of it.");
        };
        let mut say = vec![Speech::thread(next)];
        if !st.rest.is_empty() {
            say.push(Speech::ghost("There's more. Say read the rest."));
        }
        Outcome {
            kind: Kind::Replied,
            say,
        }
    }

    async fn which(&self) -> Outcome {
        match self.transport.current_link() {
            Ok(None) => Outcome::ghost(
                Kind::Info,
                "No thread is linked. Say, for example, switch to the docs thread.",
            ),
            Err(e) => Outcome::ghost(
                Kind::Info,
                format!("I can't read the saved link: {}.", reason(&e)),
            ),
            Ok(Some(_)) => match self.transport.inspect_linked(1).await {
                Ok(inspection) => {
                    self.learn(&inspection.snapshot.thread);
                    let mut say = vec![Speech::ghost("Commands go to")];
                    say.push(Speech::thread(self.destination(
                        &inspection.link.thread_id,
                        &inspection.link.project_id,
                    )));
                    if self.lock().unsent.is_some() {
                        say.push(Speech::ghost(
                            "I'm holding an instruction for it. Say send it to send it.",
                        ));
                    }
                    Outcome {
                        kind: Kind::Info,
                        say,
                    }
                }
                Err(e) => Outcome::ghost(
                    Kind::Info,
                    format!(
                        "Commands go to a thread T3 Code can't show right now: {}.",
                        reason(&e)
                    ),
                ),
            },
        }
    }

    async fn switch(&self, query: &str, project: Option<&str>) -> Outcome {
        let before = self.transport.snapshot_link();
        {
            let mut st = self.lock();
            Self::clear_switched_away_thread_question(&mut st, &before);
            if matches!(st.stage, Stage::Question(_)) {
                return Outcome::ghost(
                    Kind::Asking,
                    "Answer the question first, or say never mind.",
                );
            }
        }
        let all = match self.discover().await {
            Ok(all) => all,
            Err(e) => {
                return Outcome::ghost(
                    Kind::Failed,
                    format!("I couldn't list T3 Code's threads: {}.", reason(&e)),
                );
            }
        };
        let pool: Vec<Candidate> = match project {
            Some(p) => {
                let p = normalize(p);
                all.into_iter()
                    .filter(|c| normalize(&c.choice.project).contains(&p))
                    .collect()
            }
            None => all,
        };
        let summaries: Vec<ThreadSummary> = pool.iter().map(|c| c.summary.clone()).collect();
        let by_id = |id: &str| {
            pool.iter()
                .find(|c| c.choice.thread_id == id)
                .map(|c| c.choice.clone())
        };

        match match_threads(&summaries, query, 0) {
            ThreadMatchResult::NoMatch => {
                self.leave_choosing();
                let mut say = vec![Speech::ghost("I couldn't find a thread called")];
                say.push(Speech::ghost(match project {
                    Some(p) => format!("{query}, in {p}."),
                    None => format!("{query}."),
                }));
                Outcome {
                    kind: Kind::Info,
                    say,
                }
            }
            ThreadMatchResult::Unique(s) => match by_id(&s.thread_id) {
                Some(choice) => {
                    self.link_if_unchanged(choice.project_id, choice.thread_id, before)
                        .await
                }
                None => Outcome::ghost(Kind::Failed, "I lost track of that thread."),
            },
            ThreadMatchResult::Ambiguous(found) => {
                let now = self.transport.snapshot_link();
                if now != before {
                    self.leave_choosing();
                    let holding = self.lock().unsent.is_some();
                    return Self::stale_choices_outcome(&now, holding);
                }
                let total = found.len();
                let shown: Vec<ThreadChoice> = found
                    .iter()
                    .filter_map(|s| by_id(&s.thread_id))
                    .take(self.config.max_choices.max(1))
                    .collect();
                let mut say = vec![Speech::ghost(if total > shown.len() {
                    format!(
                        "I found {total} threads. Here are the first {}; if it's none of them, say a longer name.",
                        shown.len()
                    )
                } else {
                    format!("I found {total} threads.")
                })];
                for (i, c) in shown.iter().enumerate() {
                    say.push(Speech::thread(format!(
                        "{}, {}, in {}.",
                        i + 1,
                        c.title,
                        c.project
                    )));
                }
                say.push(Speech::ghost("Say a number, or never mind."));
                self.lock().stage = Stage::Choosing(Choosing {
                    choices: shown,
                    link_at_offer: before,
                });
                Outcome {
                    kind: Kind::Choosing,
                    say,
                }
            }
        }
    }

    async fn link(&self, project_id: String, thread_id: String) -> Outcome {
        let env = self.transport.config().environment_id.clone();
        let target = match ThreadLink::new(env, project_id, thread_id) {
            Ok(t) => t,
            Err(_) => return Outcome::ghost(Kind::Failed, "That isn't a thread I can link."),
        };
        match self.transport.link_thread(target).await {
            Ok(inspection) => self.finish_linked(inspection),
            Err(e) => Outcome::ghost(
                Kind::Failed,
                format!(
                    "I couldn't link that thread: {}. The link is unchanged.",
                    reason(&e)
                ),
            ),
        }
    }

    async fn link_if_unchanged(
        &self,
        project_id: String,
        thread_id: String,
        expected: LinkSnapshot,
    ) -> Outcome {
        let env = self.transport.config().environment_id.clone();
        let target = match ThreadLink::new(env, project_id, thread_id) {
            Ok(t) => t,
            Err(_) => return Outcome::ghost(Kind::Failed, "That isn't a thread I can link."),
        };
        match self
            .transport
            .link_thread_if_unchanged(target, &expected)
            .await
        {
            Ok(inspection) => self.finish_linked(inspection),
            Err(T3Error::LinkChanged {
                current_thread_id, ..
            }) => {
                self.leave_choosing();
                let holding = self.lock().unsent.is_some();
                let current_is_none = current_thread_id.is_none();
                Self::link_changed_during_choice_outcome(current_is_none, holding)
            }
            Err(e) => Outcome::ghost(
                Kind::Failed,
                format!(
                    "I couldn't link that thread: {}. The link is unchanged.",
                    reason(&e)
                ),
            ),
        }
    }

    fn finish_linked(&self, inspection: crate::t3::LinkedThreadInspection) -> Outcome {
        self.learn(&inspection.snapshot.thread);
        let holding = {
            let mut st = self.lock();
            // A question bound to the old thread can't be answered from here.
            if matches!(
                &st.stage,
                Stage::Choosing(_)
                    | Stage::Question(Question {
                        binding: Binding::Thread(_),
                        ..
                    })
            ) {
                st.stage = Stage::Idle;
            }
            st.unsent.is_some()
        };
        let mut say = vec![
            Speech::ghost("Linked. Commands now go to"),
            Speech::thread(
                self.destination(&inspection.link.thread_id, &inspection.link.project_id),
            ),
        ];
        if holding {
            say.push(Speech::ghost(
                "I'm still holding what you said. Say send it to send it there.",
            ));
        }
        Outcome {
            kind: Kind::Linked,
            say,
        }
    }

    // --- Delivery ---------------------------------------------------------------------------

    /// Sends `words` once to the linked thread and follows its run.
    async fn deliver(&self, words: Zeroizing<String>, cancel: &CancellationToken) -> Outcome {
        match self
            .transport
            .send_to_linked(&words, SendMode::Enqueue)
            .await
        {
            Ok(SendOutcome::Dispatched(receipt)) => {
                drop(words);
                self.follow(
                    &receipt.thread_id,
                    &receipt.run_id,
                    receipt.is_confirmed_queued(),
                    cancel,
                )
                .await
            }
            // Not produced by `Enqueue`; handled the same way for safety.
            Ok(SendOutcome::Replied(reply)) => {
                let mut say = Vec::new();
                self.reply_lines(&reply.thread_id, reply.text, &mut say);
                Outcome {
                    kind: Kind::Replied,
                    say,
                }
            }
            Ok(SendOutcome::PendingQuestion {
                thread_id, pending, ..
            }) => self.pending(&thread_id, pending),
            Err(T3Error::PendingQuestionBlocksSend { thread_id, pending }) => {
                self.keep(words);
                let mut outcome = self.pending(&thread_id, *pending);
                if outcome.kind == Kind::Asking {
                    outcome.say.push(Speech::ghost(
                        "I'm holding your instruction. After you answer, say send it.",
                    ));
                } else {
                    outcome = Outcome::ghost(
                        Kind::Kept,
                        format!(
                            "{} is waiting for an answer in T3 Code. I'm holding what you said; say send it once that's answered.",
                            self.title_of(&thread_id)
                        ),
                    );
                }
                outcome
            }
            Err(T3Error::UncertainDelivery(u)) => self.uncertain_send(&u).await,
            Err(T3Error::RunFailed { thread_id, .. }) => Outcome::ghost(
                Kind::Failed,
                format!("{} stopped with an error.", self.title_of(&thread_id)),
            ),
            Err(e) if not_delivered(&e) => {
                self.keep(words);
                self.kept(&e)
            }
            Err(_) => Outcome::ghost(
                Kind::Uncertain,
                "I couldn't tell whether T3 Code got that, so I won't send it again.",
            ),
        }
    }

    /// Waits for `run_id` on `thread_id` to settle.
    async fn follow(
        &self,
        thread_id: &str,
        run_id: &str,
        queued: bool,
        cancel: &CancellationToken,
    ) -> Outcome {
        let title = self.title_of(thread_id);
        let mut say = Vec::new();
        if queued {
            let line = Speech::ghost(format!("Queued on {title}."));
            match &self.notices {
                Some(notify) => notify(line),
                None => say.push(line),
            }
        }

        let _waiting = Waiting::start(&self.state);
        let waited = tokio::select! {
            r = self.transport.wait_for_run(
                thread_id,
                run_id,
                self.config.poll_interval,
                self.config.reply_timeout,
            ) => Some(r),
            () = cancel.cancelled() => None,
        };

        let kind = match waited {
            Some(Ok(RunWaitOutcome::Completed { snapshot, reply })) => {
                self.learn(&snapshot.thread);
                self.reply_lines(thread_id, reply, &mut say);
                Kind::Replied
            }
            Some(Ok(RunWaitOutcome::PendingQuestion { snapshot, pending })) => {
                self.learn(&snapshot.thread);
                let asked = self.pending(thread_id, pending);
                say.extend(asked.say);
                asked.kind
            }
            Some(Ok(RunWaitOutcome::Failed {
                snapshot, status, ..
            })) => {
                self.learn(&snapshot.thread);
                say.push(Speech::ghost(format!(
                    "{} stopped: {status}.",
                    self.title_of(thread_id)
                )));
                Kind::Failed
            }
            Some(Ok(RunWaitOutcome::TimedOut { .. })) | None => {
                say.push(Speech::ghost(format!(
                    "{title} is still working. I stopped waiting; its reply will be in T3 Code."
                )));
                Kind::StillWorking
            }
            Some(Err(_)) => {
                say.push(Speech::ghost(format!(
                    "{title} has it, but I lost track of it. Check T3 Code."
                )));
                Kind::StillWorking
            }
        };
        Outcome { kind, say }
    }

    /// The first piece of a reply, the rest kept for "read the rest". Attributed when the
    /// link has moved since it was sent.
    fn reply_lines(&self, thread_id: &str, reply: Option<String>, say: &mut Vec<Speech>) {
        let title = self.title_of(thread_id);
        let linked_here = self
            .transport
            .current_link()
            .ok()
            .flatten()
            .is_some_and(|l| l.thread_id == thread_id);
        if !linked_here {
            say.push(Speech::ghost("From"));
            say.push(Speech::thread(format!("{title}:")));
        }
        let mut parts: VecDeque<String> =
            chunks(reply.as_deref().unwrap_or(""), self.config.chunk_chars).into();
        match parts.pop_front() {
            Some(first) => say.push(Speech::thread(first)),
            None => say.push(Speech::ghost(format!("{title} finished without a reply."))),
        }
        let more = !parts.is_empty();
        self.lock().rest = parts;
        if more {
            say.push(Speech::ghost("There's more. Say read the rest."));
        }
    }

    /// The thread is waiting for input. It becomes the router's question only when T3 Code
    /// itself names the request and gives its words; a transcript is never read as a question.
    fn pending(&self, thread_id: &str, pending: PendingQuestionState) -> Outcome {
        let title = self.title_of(thread_id);
        if let PendingQuestionState::Single(q) = &pending
            && q.reference.request_id.is_some()
            && let Some(prompt) = q.prompt.as_deref().filter(|p| !p.trim().is_empty())
        {
            let current = self.transport.snapshot_link();
            let linked_here = link_matches_question(&current, &q.reference);
            let mut st = self.lock();
            Self::clear_stale_choosing(&mut st, &current);
            if linked_here && matches!(st.stage, Stage::Idle) {
                let choices = clean_choices(q.choices.iter().map(|c| c.label.as_str()));
                let say = question_lines(&format!("{title} asks:"), prompt, &choices);
                st.stage = Stage::Question(Question {
                    choices,
                    binding: Binding::Thread(q.reference.clone()),
                });
                return Outcome {
                    kind: Kind::Asking,
                    say,
                };
            }
        }
        Outcome::ghost(
            Kind::NeedsInput,
            format!("{title} needs your input in T3 Code."),
        )
    }

    async fn uncertain_send(&self, u: &UncertainDelivery) -> Outcome {
        let title = self.title_of(&u.pre_send.thread_id);
        if let UncertaintyReason::RacedIntoQuestionAnswer { .. } = u.reason {
            return Outcome::ghost(
                Kind::Uncertain,
                format!(
                    "{title} asked a question just as I sent that, and your words went in as its answer. I won't send them again."
                ),
            );
        }
        let mut say = vec![Speech::ghost(
            "I couldn't confirm T3 Code got that, so I won't send it again.",
        )];
        say.push(Speech::ghost(match self.transport.reconcile(u).await {
            Ok(Reconciliation::NoStateChangeObserved { .. }) => format!(
                "Nothing has changed on {title} yet. Check it in T3 Code before you say it again."
            ),
            Ok(Reconciliation::ObservedPendingQuestion { .. }) => {
                format!("{title} is now waiting for an answer in T3 Code.")
            }
            Ok(Reconciliation::ObservedFailed { .. }) => {
                format!("{title}'s latest run stopped with an error.")
            }
            Ok(_) => format!("{title} has changed since, so it probably arrived."),
            Err(_) => format!("I can't see {title} right now."),
        }));
        Outcome {
            kind: Kind::Uncertain,
            say,
        }
    }

    fn keep(&self, words: Zeroizing<String>) {
        self.lock().unsent = Some(words);
    }

    fn kept(&self, e: &T3Error) -> Outcome {
        let text = match e {
            T3Error::NoLinkedThread => {
                "No thread is linked yet. I'm holding what you said. Say, for example, switch to the docs thread, then send it.".to_string()
            }
            T3Error::LinkChanged {
                current_thread_id: Some(_),
                ..
            } => "The linked thread changed before I could send that, so I didn't send it. I'm holding what you said; say send it to send it to the new thread.".to_string(),
            T3Error::LinkChanged {
                current_thread_id: None,
                ..
            } => "The thread link was cleared before I could send that, so I didn't send it. I'm holding what you said. Link a thread, then say send it.".to_string(),
            T3Error::ThreadNotFound { .. }
            | T3Error::ThreadArchived { .. }
            | T3Error::ThreadReadOnly { .. }
            | T3Error::LinkProjectMismatch { .. }
            | T3Error::EnvironmentMismatch { .. }
            | T3Error::InvalidLinkState { .. }
            | T3Error::LinkStoreIo(_) => format!(
                "The linked thread isn't available: {}. I'm holding what you said. Switch to another thread, then say send it.",
                reason(e)
            ),
            _ => format!(
                "T3 Code didn't take that: {}. I'm holding what you said; say send it to try again.",
                reason(e)
            ),
        };
        Outcome::ghost(Kind::Kept, text)
    }

    // --- Answers ----------------------------------------------------------------------------

    async fn answer(&self, said: Said, cancel: &CancellationToken) -> Outcome {
        let question = {
            let mut st = self.lock();
            match std::mem::take(&mut st.stage) {
                Stage::Question(q) => q,
                other => {
                    st.stage = other;
                    return Outcome::ghost(Kind::Info, "There's no question waiting.");
                }
            }
        };
        // If a thread-bound question was switched away from or unlinked via Settings, drop the
        // spoken answer before matching choices or sending: never re-arm the stale question,
        // never hold an answer for "send it", and never let it become a new turn.
        if let Binding::Thread(ref reference) = question.binding {
            match self.transport.current_link() {
                Ok(Some(current))
                    if current.environment_id == reference.environment_id
                        && current.project_id == reference.project_id
                        && current.thread_id == reference.thread_id => {}
                Ok(Some(_)) => {
                    let title = self.title_of(&reference.thread_id);
                    return Outcome::ghost(
                        Kind::Info,
                        format!(
                            "The linked thread changed away from {title}, so I didn't send your answer. If that question is still waiting, answer it in T3 Code."
                        ),
                    );
                }
                Ok(None) => {
                    let title = self.title_of(&reference.thread_id);
                    return Outcome::ghost(
                        Kind::Info,
                        format!(
                            "The thread link was cleared, so I didn't send your answer to {title}. If that question is still waiting, answer it in T3 Code."
                        ),
                    );
                }
                Err(e) => {
                    return Outcome::ghost(
                        Kind::Failed,
                        format!(
                            "I couldn't send your answer: {}. The question is still waiting in T3 Code.",
                            reason(&e)
                        ),
                    );
                }
            }
        }
        let (answer, is_choice) = match said {
            Said::Number(n) if question.choices.is_empty() => {
                (Zeroizing::new(n.to_string()), false)
            }
            Said::Number(n) => match n.checked_sub(1).and_then(|i| question.choices.get(i)) {
                Some(c) => (Zeroizing::new(c.clone()), true),
                None => {
                    let count = question.choices.len();
                    self.lock().stage = Stage::Question(question);
                    return Outcome::ghost(
                        Kind::Asking,
                        format!("Say a number from 1 to {count}, or never mind."),
                    );
                }
            },
            Said::Words(words) => match match_choice(&words, &question.choices) {
                Some(c) => (Zeroizing::new(c), true),
                None => (words, false),
            },
        };
        match question.binding {
            Binding::Harness(tx) => {
                let answer = answer.to_string();
                let sent = tx.send(if is_choice {
                    AskAnswer::Choice(answer)
                } else {
                    AskAnswer::Answer(answer)
                });
                match sent {
                    Ok(()) => Outcome::ghost(Kind::Answered, "Okay, I passed that on."),
                    Err(_) => Outcome::ghost(
                        Kind::Info,
                        "That question was withdrawn, so I didn't pass it on.",
                    ),
                }
            }
            Binding::Thread(reference) => self.answer_thread(reference, answer, cancel).await,
        }
    }

    async fn answer_thread(
        &self,
        reference: PendingQuestionRef,
        answer: Zeroizing<String>,
        cancel: &CancellationToken,
    ) -> Outcome {
        let title = self.title_of(&reference.thread_id);
        let result = self
            .transport
            .answer_pending_question(&reference, &answer, AnswerMode::Submit)
            .await;
        drop(answer);
        match result {
            Ok(AnswerOutcome::Answered(receipt)) => match &reference.run_id {
                Some(run) => self.follow(&receipt.thread_id, run, false, cancel).await,
                None => Outcome::ghost(Kind::Answered, format!("Sent your answer to {title}.")),
            },
            Ok(AnswerOutcome::Replied(reply)) => {
                let mut say = Vec::new();
                self.reply_lines(&reply.thread_id, reply.text, &mut say);
                Outcome {
                    kind: Kind::Replied,
                    say,
                }
            }
            Ok(AnswerOutcome::PendingQuestion {
                thread_id, pending, ..
            }) => self.pending(&thread_id, pending),
            Err(T3Error::QuestionNoLongerPending { .. }) => Outcome::ghost(
                Kind::Info,
                "That question was already answered, so I didn't send yours.",
            ),
            Err(
                T3Error::LinkChanged {
                    current_thread_id: Some(_),
                    ..
                }
                | T3Error::QuestionThreadMismatch { .. },
            ) => Outcome::ghost(
                Kind::Info,
                format!(
                    "The linked thread changed away from {title} before I could send your answer, so I didn't send it. If that question is still waiting, answer it in T3 Code."
                ),
            ),
            Err(
                T3Error::LinkChanged {
                    current_thread_id: None,
                    ..
                }
                | T3Error::NoLinkedThread,
            ) => Outcome::ghost(
                Kind::Info,
                format!(
                    "The thread link was cleared before I could send your answer to {title}, so I didn't send it. If that question is still waiting, answer it in T3 Code."
                ),
            ),
            Err(
                T3Error::QuestionChanged { .. }
                | T3Error::QuestionIdentityUnverifiable { .. }
                | T3Error::MultiplePendingQuestions { .. },
            ) => Outcome::ghost(
                Kind::NeedsInput,
                format!(
                    "The question on {title} changed, so I didn't send your answer. It's waiting in T3 Code."
                ),
            ),
            Err(T3Error::AnswerRacedToNewTurn { .. }) => Outcome::ghost(
                Kind::Uncertain,
                format!(
                    "That question was answered elsewhere first, and your answer reached {title} as a new message. I won't send it again."
                ),
            ),
            Err(T3Error::AnsweredDifferentRequest { .. }) => Outcome::ghost(
                Kind::Uncertain,
                format!(
                    "Your answer reached a different question on {title}. I won't send it again; check T3 Code."
                ),
            ),
            Err(T3Error::UncertainDelivery(u)) => {
                let mut say = vec![Speech::ghost(
                    "I couldn't confirm your answer arrived, so I won't send it again.",
                )];
                say.push(Speech::ghost(match self.transport.reconcile(&u).await {
                    Ok(Reconciliation::QuestionStillPending { .. }) => {
                        "The question still shows as waiting in T3 Code."
                    }
                    Ok(Reconciliation::QuestionNoLongerPending { .. }) => {
                        "The question no longer shows as waiting."
                    }
                    _ => "Check the thread in T3 Code.",
                }));
                Outcome {
                    kind: Kind::Uncertain,
                    say,
                }
            }
            Err(e) if not_delivered(&e) => Outcome::ghost(
                Kind::Failed,
                format!(
                    "I couldn't send your answer: {}. The question is still waiting in T3 Code.",
                    reason(&e)
                ),
            ),
            Err(_) => Outcome::ghost(
                Kind::Uncertain,
                "I couldn't tell whether your answer arrived, so I won't send it again.",
            ),
        }
    }

    // --- Discovery and names ----------------------------------------------------------------

    async fn discover(&self) -> Result<Vec<Candidate>, T3Error> {
        let mut found: Vec<(ThreadSummary, String)> = Vec::new();
        match self.transport.list_projects().await {
            Ok(projects) => {
                for p in projects {
                    match self
                        .transport
                        .list_threads(&ProjectSelector::Id(p.id.clone()))
                        .await
                    {
                        Ok(threads) => {
                            found.extend(threads.into_iter().map(|t| (t, p.title.clone())))
                        }
                        Err(T3Error::ProjectNotFound) => {}
                        Err(e) => return Err(e),
                    }
                }
            }
            Err(T3Error::UnsupportedCliSubcommand { .. }) if !self.config.roots.is_empty() => {
                for project in self
                    .transport
                    .list_projects_from_roots(&self.config.roots)
                    .await?
                {
                    let label = project
                        .workspace_root
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| project.workspace_root.display().to_string());
                    found.extend(project.threads.into_iter().map(|t| (t, label.clone())));
                }
            }
            Err(e) => return Err(e),
        }

        let mut seen = HashSet::new();
        let candidates: Vec<Candidate> = found
            .into_iter()
            .filter(|(t, _)| !t.read_only && seen.insert(t.thread_id.clone()))
            .map(|(summary, project)| Candidate {
                choice: ThreadChoice {
                    project_id: summary.project_id.clone(),
                    project,
                    thread_id: summary.thread_id.clone(),
                    title: summary.title.clone(),
                },
                summary,
            })
            .collect();
        let mut st = self.lock();
        for c in &candidates {
            st.titles
                .insert(c.choice.thread_id.clone(), c.choice.title.clone());
            st.projects
                .insert(c.choice.project_id.clone(), c.choice.project.clone());
        }
        Ok(candidates)
    }

    fn learn(&self, thread: &ThreadDetail) {
        if !thread.title.trim().is_empty() {
            self.lock()
                .titles
                .insert(thread.thread_id.clone(), thread.title.clone());
        }
    }

    fn title_of(&self, thread_id: &str) -> String {
        self.lock()
            .titles
            .get(thread_id)
            .cloned()
            .unwrap_or_else(|| "the thread".to_string())
    }

    /// "<title>, in <project>." or "<title>." when the project's name isn't known yet.
    fn destination(&self, thread_id: &str, project_id: &str) -> String {
        let title = self.title_of(thread_id);
        match self.lock().projects.get(project_id) {
            Some(project) => format!("{title}, in {project}."),
            None => format!("{title}."),
        }
    }

    fn leave_choosing(&self) {
        let mut st = self.lock();
        if matches!(st.stage, Stage::Choosing(_)) {
            st.stage = Stage::Idle;
        }
    }

    fn clear_stale_choosing(st: &mut State, current: &LinkSnapshot) {
        if matches!(&st.stage, Stage::Choosing(c) if &c.link_at_offer != current) {
            st.stage = Stage::Idle;
        }
    }

    fn clear_switched_away_thread_question(st: &mut State, current: &LinkSnapshot) {
        if matches!(
            &st.stage,
            Stage::Question(Question {
                binding: Binding::Thread(r),
                ..
            }) if !link_matches_question(current, r)
        ) {
            st.stage = Stage::Idle;
        }
    }

    fn stale_choices_outcome(current: &LinkSnapshot, holding: bool) -> Outcome {
        Self::link_changed_during_choice_outcome(matches!(current, LinkSnapshot::None), holding)
    }

    fn link_changed_during_choice_outcome(current_is_none: bool, holding: bool) -> Outcome {
        let text = match (current_is_none, holding) {
            (true, true) => {
                "The thread link was cleared, so those choices are no longer active. I'm still holding what you said. Link a thread, then say send it."
            }
            (true, false) => "The thread link was cleared, so those choices are no longer active.",
            (false, true) => {
                "The linked thread already changed, so I didn't overwrite it. I'm still holding what you said; say send it to send it there."
            }
            (false, false) => "The linked thread already changed, so I didn't overwrite it.",
        };
        Outcome::ghost(Kind::Info, text)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn link_matches_question(current: &LinkSnapshot, reference: &PendingQuestionRef) -> bool {
    matches!(
        current,
        LinkSnapshot::Present(l)
            if l.environment_id == reference.environment_id
                && l.project_id == reference.project_id
                && l.thread_id == reference.thread_id
    )
}

/// Counts a reply being waited for, for [`Status::waiting`].
struct Waiting<'a>(&'a Mutex<State>);

impl<'a> Waiting<'a> {
    fn start(state: &'a Mutex<State>) -> Self {
        state.lock().unwrap_or_else(|p| p.into_inner()).waiting += 1;
        Self(state)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let mut st = self.0.lock().unwrap_or_else(|p| p.into_inner());
        st.waiting = st.waiting.saturating_sub(1);
    }
}

fn clean_choices<'a>(choices: impl Iterator<Item = &'a str>) -> Vec<String> {
    choices
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(String::from)
        .collect()
}

fn question_lines(intro: &str, prompt: &str, choices: &[String]) -> Vec<Speech> {
    let mut say = vec![Speech::ghost(intro), Speech::thread(prompt.trim())];
    for (i, c) in choices.iter().enumerate() {
        say.push(Speech::thread(format!("{}, {c}.", i + 1)));
    }
    say.push(Speech::ghost("Answer, or say never mind."));
    say
}

/// Nothing reached T3 Code. Besides the transport's own definite errors, a read error can only
/// come from the checks `send_to_linked` and `answer_pending_question` make before sending:
/// each maps a failure of the send itself to [`T3Error::UncertainDelivery`].
fn not_delivered(e: &T3Error) -> bool {
    e.is_definite_non_delivery()
        || matches!(
            e,
            T3Error::ServerUnreachable
                | T3Error::CliTimeout { .. }
                | T3Error::CliOutputLimitExceeded { .. }
                | T3Error::CliFailed { .. }
                | T3Error::ProtocolError { .. }
        )
}

/// A short reason to say. Never the error's own text, which carries identifiers.
fn reason(e: &T3Error) -> &'static str {
    match e {
        T3Error::NoLinkedThread => "no thread is linked",
        T3Error::ServerNotRunning => "T3 Code isn't running",
        T3Error::ServerUnreachable => "T3 Code isn't answering",
        T3Error::CliNotFound => "the t3 program isn't installed",
        T3Error::ThreadNotFound { .. } => "the thread no longer exists",
        T3Error::ThreadArchived { .. } => "the thread is archived",
        T3Error::ThreadReadOnly { .. } => "the thread is read only",
        T3Error::LinkChanged {
            current_thread_id: Some(_),
            ..
        } => "the linked thread changed",
        T3Error::LinkChanged {
            current_thread_id: None,
            ..
        } => "the thread link was cleared",
        T3Error::LinkProjectMismatch { .. } => "the thread is in another project now",
        T3Error::EnvironmentMismatch { .. } => "the link is for another T3 Code",
        T3Error::InvalidLinkState { .. } | T3Error::LinkStoreIo(_) => {
            "the saved link can't be read"
        }
        T3Error::UnsupportedCliSubcommand { .. } => {
            "this t3 can't list projects, and no project folders are set"
        }
        T3Error::ProjectNotFound => "the project isn't in T3 Code",
        T3Error::CliTimeout { .. } => "T3 Code took too long",
        T3Error::MultiplePendingQuestions { .. } => "it's waiting on several questions",
        _ => "T3 Code refused it",
    }
}
