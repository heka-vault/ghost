//! A spoken request on Ghost's own session, the whole loop: hear (partial
//! words and the final), decide (Jev through `desktop::decide`), see (the
//! seat worker's evidence map, from pixels), act (the compositor seat),
//! verify (a fresh export and Jev's effect question), say and remember.
//!
//! Local and first, before any judgment: Stop, the explicit dictation
//! openings, pause, exit. Jev answers only closed questions and is bound to
//! the observation it was asked about; an answer for another view, step or
//! revision is dropped. Nothing is dispatched before the final words.

mod adapter;
mod calendar;
mod dictation;
mod gestures;
pub(super) mod journal;
mod proof;
mod queue;
#[cfg(test)]
mod recovery_tests;
mod resume;
mod windows;
use super::understand;
use crate::desktop::vision::describe;
use std::sync::Arc;
use std::time::Duration;

use ghost_core::jev::Jev;
use serde::Serialize;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::super::anticipate::{Context, Mode as Heard};
use super::super::decide::{
    self, Answer, Candidate, Crop, Observation, Pending, Privacy, Question,
};
use super::super::seat::{
    self, Done, Outcome, Placement, Reply as SeatReply, Request, Task, View, now_ns,
};
use super::{Action, Controls, Feedback, Mode, Reply, navigate, route};
use crate::daemon::Daemon;
use crate::wake::{PartialWatch, PassiveWake, Utterance};

/// A view this old is looked at again before a target is chosen from it.
/// The worker still revalidates the target on a fresh export before input.
const VIEW_FOR: Duration = Duration::from_millis(4000);
/// Gather only natural commands across short pauses.
const CONTINUE: Duration = Duration::from_millis(900);
/// How long a held click waits for the operator's yes.
const HOLD: Duration = Duration::from_secs(8);

/// Stage times for one spoken request, monotonic nanoseconds. Kinds and
/// numbers only: no words that were said or typed.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Trace {
    pub kind: &'static str,
    pub outcome: Option<Outcome>,
    /// Jev's effect answer: Some(true) observed, Some(false) absent.
    pub effect: Option<bool>,
    pub count: u32,
    /// The view came from speech onset or partial words, before the final.
    pub early_view: bool,
    pub early_target: bool,
    /// The VAD's stop (the recognizer's speech end).
    pub endpoint_ns: u64,
    /// The final words reached the coordinator.
    pub final_ns: u64,
    pub view_ns: u64,
    /// When Jev's answers arrived, and what they were.
    pub jev_speech_ns: u64,
    /// Wall time of the concurrent partition and procedure decisions.
    pub understand_ns: u64,
    pub questions: u32,
    pub jev_target_ns: u64,
    pub jev_risk_ns: u64,
    pub jev_effect_ns: u64,
    pub jev: Vec<String>,
    pub evidence_ns: u64,
    pub permit_ns: u64,
    pub motion_ns: u64,
    pub input_ns: u64,
    pub fresh_ns: u64,
    pub verified_ns: u64,
    /// The outcome was ready for feedback, including silent successes.
    pub feedback_ns: u64,
    /// Live dictation bubbles drawn at the pointer before the final words.
    pub bubbles: u32,
    /// Outcome for the trace, even when the visible change speaks for itself.
    pub said: String,
}

/// A click held for the operator's yes: the task, until when a yes may
/// confirm it, and the view and number it was chosen from.
type Held = (Task, Instant, Option<(View, u64, String)>);

/// What was prepared from the newest read while the person was speaking.
#[derive(Default)]
struct Early {
    view: Option<(View, Instant)>,
    /// The words a target was prepared for, the view and Jev's number.
    target: Option<(String, u64, u64)>,
    speech: Option<(String, Answer, u64)>,
    /// A held confirmation keeps the reviewed expected result with its view.
    receipt: String,
    /// The view was just looked at for these final words: no second look.
    fresh: bool,
}

pub(crate) struct Desk {
    pub(crate) jev: Option<Arc<dyn Jev>>,
    pub(crate) traces: Option<mpsc::UnboundedSender<Trace>>,
    turn: u64,
    step: u64,
    epoch: u64,
    early: Early,
    warmed: bool,
    /// A dictation bubble is showing.
    bubbling: bool,
    bubbles: u32,
    /// A click Ghost held for a consequence, until when the operator's
    /// spoken yes may confirm it, and the view and number it was chosen
    /// from, kept so the confirmed press need not look again.
    held: Option<Held>,
    closing: Option<windows::Closing>,
    /// The operator confirmed this click by voice: no consequences gate.
    confirmed: bool,
    /// Never read an unrelated OCR line back as the last edit.
    readback: Option<[u8; 32]>,
    draft: Option<dictation::Draft>,
    before_edit: std::collections::HashSet<[u8; 32]>,
    /// A prior save receipt can identify a show control, never authorize a save.
    saved: Option<[u8; 32]>,
    mark: Option<gestures::Anchor>,
    /// An incomplete draft request can accept a spoken destination only.
    draft_until: Option<Instant>,
    /// The last natural request did not end in a verified window change, so
    /// "that one" no longer names a window the person just pointed at.
    reference_unsettled: bool,
}

impl Desk {
    pub(crate) fn new(jev: Option<Arc<dyn Jev>>) -> Self {
        Self {
            jev,
            traces: None,
            turn: 0,
            step: 0,
            epoch: 1,
            early: Early::default(),
            warmed: false,
            bubbling: false,
            bubbles: 0,
            held: None,
            closing: None,
            confirmed: false,
            readback: None,
            draft: None,
            before_edit: Default::default(),
            saved: None,
            mark: None,
            draft_until: None,
            reference_unsettled: false,
        }
    }

    fn stopped(
        &mut self,
        controls: &mut dyn Controls,
        heard: &Utterance,
        interrupted: bool,
    ) -> Reply {
        controls.cancel();
        self.epoch += 1;
        self.held = None;
        self.closing = None;
        self.confirmed = false;
        self.draft_until = None;
        self.readback = None;
        self.draft = None;
        self.before_edit.clear();
        self.early = Early::default();
        let line = if interrupted {
            "Stopped. I cancelled the rest. The last change is unconfirmed."
        } else {
            "Stopped. I cancelled pending actions."
        };
        if let Some(tx) = &self.traces {
            let _ = tx.send(Trace {
                kind: "stop",
                endpoint_ns: mono(heard.endpoint),
                final_ns: mono(heard.recognized),
                feedback_ns: now_ns(),
                said: line.into(),
                ..Default::default()
            });
        }
        Reply::say(line)
    }

    fn context(&self, revision: u64) -> Context {
        Context {
            session: 1,
            turn: self.turn,
            mode: Heard::Desktop,
            epoch: self.epoch,
            revision,
        }
    }

    fn observation(&self, generation: u64, revision: u64) -> Observation {
        Observation {
            context: self.context(revision),
            generation,
            step: self.step,
        }
    }

    /// Ask one closed question bound to `observation`, then take the
    /// answer only for that same observation.
    async fn ask(
        &self,
        observation: Observation,
        question: Question<'_>,
        privacy: Privacy,
    ) -> Option<Answer> {
        let jev = self.jev.as_deref()?;
        let pending = Pending::new(
            observation,
            question,
            true,
            privacy,
            Instant::now() + Duration::from_millis(600),
            CancellationToken::new(),
        )?;
        pending.ask(jev).await?.take(observation)
    }

    /// One cheap question at the start, so the first real one is warm, and
    /// the seat's map read once, so the first request finds text.
    pub(super) async fn warm(&mut self, controls: &mut dyn Controls) {
        if self.warmed {
            return;
        }
        self.warmed = true;
        let end = Instant::now() + Duration::from_secs(6);
        while Instant::now() < end {
            match controls.seat(Request::Look).await {
                Some(SeatReply::Look(Some(v))) if !v.labels.is_empty() => break,
                Some(_) => tokio::time::sleep(Duration::from_millis(200)).await,
                None => break,
            }
        }
        let o = self.observation(0, 0);
        let question = Question::Speech {
            words: "show choices",
            labels: &[],
        };
        let _ = self.ask(o, question, Privacy::Clear).await;
    }

    /// Prepare from the newest read: an onset (no words) or stable words.
    /// Never an action; only a view and Jev's hints for the final to use.
    async fn prepare(&mut self, controls: &mut dyn Controls, words: &str, revision: u64) {
        // While a click waits for its yes, its view stays the worker's
        // announced one: a Look now would replace it.
        if self.held.is_some() {
            return;
        }
        let stale = self
            .early
            .view
            .as_ref()
            .is_none_or(|(_, at)| at.elapsed() > Duration::from_millis(400));
        if words.is_empty() {
            if stale && let Some(SeatReply::Look(Some(view))) = controls.seat(Request::Look).await {
                self.early.view = Some((view, Instant::now()));
            }
            return;
        }
        if let Some(text) = dictation::opening(words) {
            self.bubble(controls, text).await;
            return;
        }
        if let Some(Task::Type(text)) = fast(words) {
            self.bubble(controls, &text.0).await;
            return;
        }
        if fast(words).is_none()
            && let Some(p) = understand::propose(words)
        {
            // Partial decisions only warm the proposals. Final words
            // get a fresh observation even if the transcript is identical.
            let _ = self.select(&p, revision).await;
            return;
        }
        let label = match seat_task(words) {
            Some(Task::Click(label)) => label,
            _ => {
                let o = self.observation(0, revision);
                let question = Question::Speech { words, labels: &[] };
                if let Some(a) = self.ask(o, question, Privacy::Clear).await {
                    self.early.speech = Some((normal(words), a, now_ns()));
                }
                return;
            }
        };
        if stale && let Some(SeatReply::Look(Some(view))) = controls.seat(Request::Look).await {
            self.early.view = Some((view, Instant::now()));
        }
        let Some((view, _)) = &self.early.view else {
            return;
        };
        let (mut candidates, exact) = choices(view, &label);
        if self.draft.is_some() {
            candidates.retain(|(n, _)| exact.contains(n));
        }
        if exact.len() != 1 {
            return;
        }
        let o = self.observation(view.view, revision);
        let names: Vec<Candidate<'_>> = candidates
            .iter()
            .map(|(n, w)| Candidate {
                number: *n,
                label: w,
            })
            .collect();
        let labels: Vec<&str> = candidates
            .iter()
            .map(|(_, w)| w.as_str())
            .take(16)
            .collect();
        let target = Question::Target {
            reference: &label,
            candidates: &names,
            pointed: None,
            highlighted: None,
        };
        let speech = Question::Speech {
            words,
            labels: &labels,
        };
        let (target, speech) = tokio::join!(
            self.ask(o, target, Privacy::Clear),
            self.ask(self.observation(0, revision), speech, Privacy::Clear),
        );
        let view_id = view.view;
        if let Some(Answer::Target(n)) = target {
            self.early.target = Some((normal(&label), view_id, n));
        }
        if let Some(a) = speech {
            self.early.speech = Some((normal(words), a, now_ns()));
        }
    }

    /// The operator's own yes for a held click: press it once, on the view
    /// and number it was held on. The worker still checks the target is
    /// current before input, and a changed screen looks again; an unchanged
    /// one saves the Look (about 0.7 s).
    fn confirm(&mut self, task: &Task, kept: Option<(View, u64, String)>) {
        self.confirmed = true;
        let label = match task {
            Task::Send => "send",
            Task::Click(label) => label.as_str(),
            _ => return,
        };
        if let Some((view, number, receipt)) = kept {
            self.early = Early {
                target: Some((normal(label), view.view, number)),
                receipt,
                view: Some((view, Instant::now())),
                fresh: true,
                ..Early::default()
            };
        }
    }

    /// The observer supplies the numbered controls. A description can
    /// narrow that set but can never turn a line of reading into a button.
    async fn described(
        &self,
        view: &View,
        reference: &str,
        trace: &mut Trace,
    ) -> Option<(u64, bool)> {
        let observed = describe::candidates(view, reference);
        if observed.is_empty() {
            return None;
        }
        let candidates = observed
            .iter()
            .map(|c| decide::Described {
                number: c.number,
                label: &c.label,
                kind: &c.kind,
                colour: &c.colour,
                position: &c.position,
            })
            .collect::<Vec<_>>();
        let question = Question::Description {
            reference,
            candidates: &candidates,
        };
        let answer = self
            .ask(
                self.observation(view.view, u64::MAX),
                question,
                Privacy::Clear,
            )
            .await;
        trace.jev_target_ns = now_ns();
        trace.jev.push(format!("description={answer:?}"));
        if let Some(Answer::Target(n)) = answer {
            return Some((n, false));
        }
        // On abstention only the leading boxed control with a live ticket
        // may be considered. Its actual label still goes through Risk.
        let first = observed.first()?;
        view.controls
            .iter()
            .any(|c| c.number == first.number && c.boxed)
            .then_some((first.number, true))
    }

    /// Choose the one control the final words name, with Jev's target,
    /// risk and (unless prepared) addressed answers, then click it once.
    #[allow(clippy::too_many_arguments)]
    async fn click(
        &mut self,
        controls: &mut dyn Controls,
        label: &str,
        words: &str,
        early: Early,
        speech: Option<Answer>,
        trace: &mut Trace,
        sending: bool,
    ) -> Result<(Done, String), Box<(String, Option<Done>)>> {
        let looked = early.fresh;
        // A confirmed press keeps the view it was held on: the worker's
        // evidence check, not the clock, decides whether it is current.
        let fresh = early
            .view
            .filter(|(_, at)| self.confirmed || at.elapsed() < VIEW_FOR);
        trace.early_view = fresh.is_some() && !looked;
        let view = match fresh {
            Some((v, _)) => Some(v),
            None => match controls.seat(Request::Look).await {
                Some(SeatReply::Look(v)) => v,
                _ => None,
            },
        };
        let Some(view) = view else {
            return Err(Box::new((
                "I can't see the screen. I didn't click.".into(),
                Some(Done::refused(Outcome::Unavailable)),
            )));
        };
        trace.view_ns = view.ready_ns;
        let (mut candidates, mut exact) = if sending {
            // A draft can have exactly one submission control. Never use
            // fuzzy matching or a control in another window for this.
            let names = view
                .labels
                .iter()
                .filter(|l| matches!(normal(&l.words).as_str(), "send" | "submit"))
                .map(|l| (l.number, l.words.clone()))
                .collect::<Vec<_>>();
            let numbers = names.iter().map(|(n, _)| *n).collect();
            (names, numbers)
        } else {
            choices(&view, label)
        };
        if self.draft.is_some() {
            candidates.retain(|(n, _)| exact.contains(n));
        }
        // A view from speech onset may predate the text: never conclude
        // absence from it. Look again.
        if exact.is_empty() && trace.early_view {
            trace.early_view = false;
            if let Some(SeatReply::Look(Some(v))) = controls.seat(Request::Look).await {
                trace.view_ns = v.ready_ns;
                let again = Early {
                    view: Some((v, Instant::now())),
                    fresh: true,
                    ..Early::default()
                };
                return Box::pin(self.click(controls, label, words, again, None, trace, sending))
                    .await;
            }
        }
        let refused = || Some(Done::refused(Outcome::Refused));
        #[cfg(test)]
        if self.draft.is_none() && exact.is_empty() && std::env::var_os("GHOST_E2E_OUT").is_some() {
            let seen: Vec<&str> = view.labels.iter().map(|l| l.words.as_str()).collect();
            eprintln!("e2e labels: {seen:?}");
        }
        // A masked editor can keep the Look partial indefinitely. Missing
        // text proves nothing, but an observed button still has its ticket.
        if view.partial && exact.is_empty() {
            return Err(Box::new((
                "The screen is still loading. I didn't click.".into(),
                refused(),
            )));
        }
        // A covered exact match is stronger evidence than a similar
        // label on the front window. Never click through an occlusion.
        if exact.is_empty()
            && let Some(line) = describe::covered(&view, label)
        {
            return Err(Box::new((
                format!("{line} Say which window to bring forward."),
                refused(),
            )));
        }
        let described = exact.is_empty() && !sending && !self.confirmed;
        let mut alternative = false;
        if described && let Some((n, fallback)) = self.described(&view, label, trace).await {
            exact.push(n);
            alternative = fallback;
        }
        match exact.len() {
            0 => {
                use crate::desktop::vision::locate;
                // A dialog in front: nothing behind it is offered, so say
                // what is in front instead of only what is missing.
                let line = match locate::in_front(&view.windows) {
                    Some(_) => {
                        let on: Vec<&str> = view
                            .labels
                            .iter()
                            .filter(|l| l.words.len() <= 32)
                            .map(|l| l.words.as_str())
                            .take(4)
                            .collect();
                        if on.is_empty() {
                            format!("A dialog is in front, so I won't press {label} behind it.")
                        } else {
                            format!(
                                "A dialog is in front, so I won't press {label} behind it. It shows {}.",
                                on.join(", ")
                            )
                        }
                    }
                    None => format!("I don't see {label}. I didn't click."),
                };
                return Err(Box::new((line, refused())));
            }
            1 => {}
            n => {
                let n = crate::desktop::vision::locate::count_word(n);
                let line = format!("I see {n} called {label}. I didn't click. Say which one.");
                return Err(Box::new((line, refused())));
            }
        }
        let number = exact[0];
        let o = self.observation(view.view, u64::MAX);
        let names: Vec<Candidate<'_>> = candidates
            .iter()
            .map(|(n, w)| Candidate {
                number: *n,
                label: w,
            })
            .collect();
        let labels: Vec<&str> = candidates
            .iter()
            .map(|(_, w)| w.as_str())
            .take(16)
            .collect();
        // Ghost presses the words on screen. When they are not literally
        // the spoken name (a close reading, a longer label, a dialog's own
        // dismissal), Jev binds and judges those words, never the spoken
        // ones: "click No thanks", not "click Dismiss".
        let mut found = view.labels.iter().filter(|l| l.number == number);
        let Some(control) = found.next().filter(|_| found.next().is_none()) else {
            return Err(Box::new((
                "That control changed. I didn't click.".into(),
                refused(),
            )));
        };
        let seen = control.words.as_str();
        let reference = seen;
        let sends = sending || is_submission(label) || is_submission(seen);
        if sends
            && (described
                || !self
                    .draft
                    .as_ref()
                    .is_some_and(|draft| draft.bound(&view, number)))
        {
            return Err(Box::new((
                "I don't have a verified draft to send. I didn't click.".into(),
                refused(),
            )));
        }
        let action = format!("click {seen}");
        let prepared = early
            .target
            .filter(|(l, v, n)| *l == normal(label) && *v == view.view && *n == number);
        trace.early_target = prepared.is_some();
        // A confirming yes was judged already; it is not a request to ask about.
        let need_speech = speech.is_none() && !self.confirmed;
        let target_q = async {
            if prepared.is_some() || described {
                return (Some(Answer::Target(number)), now_ns());
            }
            let q = Question::Target {
                reference,
                candidates: &names,
                pointed: None,
                highlighted: None,
            };
            (self.ask(o, q, Privacy::Clear).await, now_ns())
        };
        let risk_q = async {
            let q = Question::Risk { action: &action };
            (self.ask(o, q, Privacy::Clear).await, now_ns())
        };
        let speech_q = async {
            if !need_speech {
                return (None, 0);
            }
            let q = Question::Speech {
                words,
                labels: &labels,
            };
            let at = self.observation(0, u64::MAX);
            (self.ask(at, q, Privacy::Clear).await, now_ns())
        };
        let (target, risk, late) = tokio::join!(target_q, risk_q, speech_q);
        if !described {
            trace.jev_target_ns = target.1;
        }
        trace.jev_risk_ns = risk.1;
        trace.jev.push(format!("target={:?}", target.0));
        trace.jev.push(format!("risk={:?}", risk.0));
        let speech = if need_speech {
            trace.jev_speech_ns = late.1;
            late.0
        } else {
            speech
        };
        trace.jev.push(format!("speech={speech:?}"));
        if matches!(
            speech,
            Some(Answer::Speech {
                addressed: Some(false),
                ..
            })
        ) {
            return Err(Box::new((String::new(), None)));
        }
        if matches!(
            speech,
            Some(Answer::Speech {
                complete: Some(false),
                ..
            })
        ) {
            return Err(Box::new(("What comes next?".into(), refused())));
        }
        // The unique checked caption is already a binding. An unanswered
        // model question cannot invalidate it, or supply a missing pointer.
        if !described && !names_its_target(label) && target.0 != Some(Answer::Target(number)) {
            return Err(Box::new(("Which control? Say it again.".into(), refused())));
        }
        if !self.confirmed {
            use decide::Risk;
            // A direct send of this verified draft or an explicitly scoped
            // share supplies consent for that operation only.
            let share = normal(seen).strip_prefix("share with ").is_some_and(|app| {
                let request = normal(words);
                ["that", "the"]
                    .iter()
                    .any(|which| request == format!("yes share {which} address with {app}"))
            });
            // Choosing a method only changes the payment row. The reviewed
            // skill forbids ordering, and no nearby alternative inherits it.
            let method =
                early.receipt == "payment" && !described && normal(seen) == "pay on delivery";
            let irreversible = match risk.0 {
                Some(Answer::Risk(Risk::Pay)) if method => false,
                Some(Answer::Risk(Risk::Send)) => !sending && !share,
                Some(Answer::Risk(Risk::Delete | Risk::Pay | Risk::Credentials)) => true,
                _ => false,
            } || (!sending && !method && consequence(seen).is_some())
                || (normal(seen) == "close" && unsaved(&view));
            if irreversible {
                let task = if sending {
                    Task::Send
                } else {
                    Task::Click(seen.to_owned())
                };
                self.held = Some((
                    task,
                    Instant::now() + HOLD,
                    Some((view.clone(), number, early.receipt)),
                ));
                return Err(Box::new((format!("{seen}? Say yes."), refused())));
            }
            if alternative && risk.0 != Some(Answer::Risk(Risk::Ordinary)) {
                return Err(Box::new(("Which control should I use?".into(), refused())));
            }
        }
        // Consumed before dispatch, including if the worker never replies.
        let request = match self.draft.take().filter(|_| sends) {
            Some(draft) => Request::ClickIf {
                view: view.view,
                number,
                typed: draft.typed,
            },
            None => Request::Click {
                view: view.view,
                number,
            },
        };
        let done = journal::dispatch(controls, request, Some(seen))
            .await
            .map_err(|line| Box::new((line.to_owned(), refused())))?;
        #[cfg(test)]
        if std::env::var_os("GHOST_E2E_OUT").is_some() {
            eprintln!(
                "e2e click attempt on view {}: {:?}",
                view.view, done.outcome
            );
        }
        Ok((done, seen.to_owned()))
    }

    /// The final words of one request: decide, act once, verify, say.
    async fn run(
        &mut self,
        controls: &mut dyn Controls,
        task: Task,
        heard: &Utterance,
    ) -> (Reply, Trace) {
        self.run_reviewed(controls, task, heard, None).await
    }

    async fn run_reviewed(
        &mut self,
        controls: &mut dyn Controls,
        task: Task,
        heard: &Utterance,
        step: Option<&queue::Bound>,
    ) -> (Reply, Trace) {
        self.turn += 1;
        self.step += 1;
        let words: &str = &heard.words;
        let mut trace = Trace {
            kind: kind(&task),
            endpoint_ns: mono(heard.endpoint),
            final_ns: mono(heard.recognized),
            ..Default::default()
        };
        let mut early = std::mem::take(&mut self.early);
        // Addressed: the answer prepared for these exact words, if any.
        let spoken_words = normal(words);
        let speech = match early.speech.take() {
            Some((w, a, at)) if w == spoken_words => {
                trace.jev_speech_ns = at;
                Some(a)
            }
            _ => None,
        };
        let started = Instant::now();
        let submitting =
            matches!(task, Task::Send) || matches!(&task,Task::Click(name) if is_submission(name));
        if submitting && self.draft.is_none() {
            return self.finish(
                controls,
                &task,
                trace,
                "I don't have a verified draft to send.".into(),
                Some(Done::refused(Outcome::Refused)),
                None,
                started,
            );
        }
        let receipt = std::mem::take(&mut early.receipt);
        let marker = match &task {
            Task::Send => "receipts",
            Task::Click(name) if is_submission(name) && step.is_none() && receipt.is_empty() => {
                "receipts"
            }
            _ => step.map_or(receipt.as_str(), |b| b.contains.as_str()),
        };
        let prior = if self.confirmed && !submitting && !marker.is_empty() {
            early.view.as_ref().map(|(v, _)| v.clone())
        } else if submitting || !marker.is_empty() || matches!(task, Task::Launch(_)) {
            let Some(view) = self.inspect(controls).await else {
                return self.finish(
                    controls,
                    &task,
                    trace,
                    "I can't see the starting screen. I didn't act.".into(),
                    Some(Done::refused(Outcome::Refused)),
                    None,
                    started,
                );
            };
            if matches!(task, Task::Click(_) | Task::Send) {
                early = Early {
                    view: Some((view.clone(), Instant::now())),
                    receipt: marker.to_owned(),
                    fresh: true,
                    ..Early::default()
                };
            }
            Some(view)
        } else {
            None
        };
        if matches!(&task, Task::Click(label) if normal(label)=="save") {
            self.saved = None;
        }
        let (result, label) = match &task {
            Task::Click(label) => {
                let first = self
                    .click(controls, label, words, early, speech, &mut trace, false)
                    .await;
                // The view from speech onset was out of date: nothing was
                // sent, so look again and decide once more.
                let first = match first {
                    Ok((done, ref seen))
                        if !is_submission(seen)
                            && done.outcome == Outcome::Changed
                            && marker.is_empty()
                            && !self.confirmed =>
                    {
                        self.click(
                            controls,
                            label,
                            words,
                            Early::default(),
                            None,
                            &mut trace,
                            false,
                        )
                        .await
                    }
                    other => other,
                };
                match first {
                    Ok((done, seen)) => (Ok(done), Some(seen)),
                    Err(held) => {
                        let (line, done) = *held;
                        return self.finish(controls, &task, trace, line, done, None, started);
                    }
                }
            }
            Task::Send => {
                match self
                    .click(controls, "send", words, early, speech, &mut trace, true)
                    .await
                {
                    Ok((done, seen)) => (Ok(done), Some(seen)),
                    Err(held) => {
                        let (line, done) = *held;
                        return self.finish(controls, &task, trace, line, done, None, started);
                    }
                }
            }
            Task::Type(text) => {
                let request = match step {
                    Some(b) if !b.destination.is_empty() => {
                        Request::Type(text.clone(), Some(b.destination.clone()))
                    }
                    Some(_) => Request::Type(text.clone(), None),
                    None if dictation::finish(words) => Request::Type(text.clone(), None),
                    None => seat::typed_request(text, words),
                };
                (act(controls, request).await, None)
            }
            Task::Window(Placement::Full) if spoken_words == "make this full screen" => (
                act(
                    controls,
                    Request::ManageWindow(seat::WindowAction::Fullscreen(
                        seat::WindowTarget::Focused,
                        true,
                    )),
                )
                .await,
                None,
            ),
            Task::Window(place) => (act(controls, Request::Window(*place)).await, None),
            Task::Launch(name) => (
                act(controls, Request::Launch(name.clone())).await,
                Some(name.clone()),
            ),
            Task::Find(w) => (
                act(controls, Request::Find(w.clone())).await,
                Some(w.clone()),
            ),
        };
        let mut done = match result {
            Ok(done) => done,
            Err(line) => {
                return self.finish(
                    controls,
                    &task,
                    trace,
                    line.into(),
                    Some(Done::refused(Outcome::Refused)),
                    None,
                    started,
                );
            }
        };
        // Risk, verification, feedback and memory name the same control.
        let task = match (&task, &label) {
            (Task::Click(_), Some(name)) => Task::Click(name.clone()),
            _ => task,
        };
        let effect = self
            .verify(
                controls,
                &task,
                &mut done,
                &mut trace,
                prior.as_ref(),
                marker,
            )
            .await;
        if std::mem::take(&mut self.bubbling) {
            let _ = controls.seat(Request::Bubble(None)).await;
        }
        let line = if marker == "saved"
            && matches!(done.outcome, Outcome::Unavailable | Outcome::Uncertain)
            && let Some(old) = prior.as_ref()
            && let Some(line) = self
                .reconcile_save(controls, old, done.times.input_ns)
                .await
        {
            line
        } else {
            spoken(&task, label.as_deref(), &done, effect)
        };
        self.finish(controls, &task, trace, line, Some(done), effect, started)
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(
        &mut self,
        controls: &mut dyn Controls,
        task: &Task,
        mut trace: Trace,
        line: String,
        done: Option<Done>,
        effect: Option<bool>,
        started: Instant,
    ) -> (Reply, Trace) {
        // Whatever happened, the screen may have changed: no old view.
        self.epoch += 1;
        self.confirmed = false;
        if let Some(done) = &done {
            trace.record(done);
            if let Some(m) = controls.memory() {
                let record = super::super::memory::record::seat(
                    task,
                    done.outcome,
                    effect == Some(true),
                    started.elapsed(),
                );
                m.record(None, record);
            }
        }
        let before = std::mem::take(&mut self.before_edit);
        if self.held.is_none() {
            self.draft = match task {
                Task::Type(text)
                    if !text.0.trim().is_empty()
                        && trace.outcome == Some(Outcome::Verified)
                        && effect != Some(false) =>
                {
                    done.as_ref()
                        .and_then(|d| d.typed)
                        .filter(|typed| {
                            typed.nonempty && !typed.field.protected && typed.field.surface != 0
                        })
                        .map(|typed| {
                            let mut draft = dictation::Draft::new(typed, &text.0);
                            draft.before = before;
                            draft
                        })
                }
                _ => None,
            };
        }
        self.readback = match task {
            Task::Type(text)
                if trace.outcome == Some(Outcome::Verified) && effect != Some(false) =>
            {
                Some(fingerprint(&text.0))
            }
            _ => None,
        };
        trace.effect = effect;
        trace.bubbles = std::mem::take(&mut self.bubbles);
        trace.said = line.clone();
        (Reply::say(line), trace)
    }
}

async fn act(controls: &mut dyn Controls, request: Request) -> Result<Done, &'static str> {
    journal::dispatch(controls, request, None).await
}

fn kind(task: &Task) -> &'static str {
    match task {
        Task::Click(_) => "click",
        Task::Type(_) => "type",
        Task::Window(Placement::OtherMonitor) => "move",
        Task::Window(_) => "tile",
        Task::Launch(_) => "open",
        Task::Find(_) => "find",
        Task::Send => "send",
    }
}

fn expectation(task: &Task) -> String {
    match task {
        Task::Click(label) => format!(
            "The result of activating {label} is newly visible. A pointer, hover or focus change alone is insufficient."
        ),
        Task::Type(_) => "new text appeared in the focused text field".into(),
        Task::Window(Placement::OtherMonitor) => {
            "the window appears on this monitor after the move".into()
        }
        Task::Window(p) => format!("the window now occupies {}", p.spoken()),
        Task::Launch(_) => "a newly opened application window is visible".into(),
        Task::Find(_) => "the matching text is highlighted".into(),
        Task::Send => "the message left the message box and the window confirms it was sent".into(),
    }
}

/// Ghost's sentence for an outcome. Never repeats what was typed.
impl Trace {
    /// A placed note stays on screen even if the independent rendering
    /// proof expires. Preserve the seat's actual outcome in the trace.
    fn completed(&self) -> bool {
        self.effect != Some(false)
            && (self.outcome == Some(Outcome::Verified)
                || self.kind == "note"
                    && self.input_ns != 0
                    && self.outcome == Some(Outcome::Unverified))
    }
}

/// Filter only the corresponding step in the ordered reply. Identical
/// text in a requested reading, a question or the suffix stays audible.
fn feedback(mut line: &str, traces: &[Trace]) -> String {
    let mut parts = Vec::new();
    for trace in traces {
        let Some(rest) = line.strip_prefix(&trace.said) else {
            break;
        };
        let visible = trace.completed()
            && match trace.kind {
                "click" | "open" | "move" | "tile" | "type" | "send" | "window" | "draw"
                | "drag" | "note" | "check" => true,
                "scroll" => trace.count != 0,
                _ => false,
            };
        if !visible && !trace.said.is_empty() {
            parts.push(trace.said.as_str());
        }
        line = rest.trim_start();
    }
    if !line.is_empty() {
        parts.push(line);
    }
    parts.join(" ")
}

fn spoken(task: &Task, label: Option<&str>, done: &Done, effect: Option<bool>) -> String {
    if let Some(reason) = &done.reason {
        return match reason {
            seat::Reason::NoField(_) | seat::Reason::SeveralWindows(..)
                if matches!(task, Task::Type(_)) =>
            {
                format!("{} I didn't type anything.", reason.spoken())
            }
            _ => reason.spoken(),
        };
    }
    let seen = done.outcome == Outcome::Verified && effect != Some(false);
    match done.outcome {
        Outcome::Verified | Outcome::Unverified if !seen => match task {
            Task::Click(l) => format!("I clicked {l} once. I couldn't confirm the result."),
            Task::Type(_) => {
                "I typed it, but I couldn't confirm it landed. Check the field.".into()
            }
            Task::Window(_) => "I asked for that, but the window didn't end up there.".into(),
            Task::Launch(n) => format!("I asked to open {n}, but I couldn't confirm its window."),
            Task::Find(w) => format!("I don't see {w} on screen."),
            Task::Send => {
                format!(
                    "I pressed {}, but I couldn't see it go. Check before sending again.",
                    label.unwrap_or("Send")
                )
            }
        },
        Outcome::Verified | Outcome::Unverified => match task {
            Task::Click(l) => format!("Clicked {l}."),
            Task::Type(_) => "Typed.".into(),
            Task::Window(p) => format!("Moved it to {}.", p.spoken()),
            Task::Launch(n) => format!("Opened {n}."),
            Task::Find(w) => match done.count {
                1 => format!("One place mentions {w}. It's marked one."),
                n => format!("{n} places mention {w}. They're numbered."),
            },
            Task::Send => "Sent.".into(),
        },
        Outcome::Changed => "The screen changed. I didn't act.".into(),
        Outcome::Refused => match task {
            Task::Type(_) => "There's no text field in focus. I didn't type.".into(),
            Task::Launch(n) => format!("I don't know an app called {n}. I didn't open anything."),
            Task::Window(_) => "There's no window in focus. I didn't move anything.".into(),
            _ => format!(
                "I couldn't do that{}.",
                label.map(|l| format!(" with {l}")).unwrap_or_default()
            ),
        },
        Outcome::Unavailable => {
            "The desktop session isn't available. I couldn't confirm the action.".into()
        }
        Outcome::Uncertain => "I'm not sure that went through. Check before trying again.".into(),
    }
}

/// A request that names its target ("click Save draft", "press the Review
/// button"), as opposed to one that points ("click this", "press that").
fn names_its_target(label: &str) -> bool {
    let n = normal(label);
    !n.is_empty()
        && !matches!(
            n.as_str(),
            "this"
                | "that"
                | "it"
                | "here"
                | "there"
                | "them"
                | "this one"
                | "that one"
                | "the other one"
                | "other one"
                | "button"
                | "the button"
        )
}

fn unsaved(view: &View) -> bool {
    rows(view).any(|row| normal(row).split_whitespace().any(|word| word == "unsaved"))
}

fn is_submission(label: &str) -> bool {
    consequences(&normal(label)).any(|kind| kind == "send")
}

/// What a control's own label says it would do, when that is a consequence
/// to confirm. The operator's instruction stays separate from the label.
fn consequence(label: &str) -> Option<&'static str> {
    consequences(&normal(label)).next()
}

fn consequences(n: &str) -> impl Iterator<Item = &'static str> {
    const WORDS: &[(&str, &str)] = &[
        ("send", "send"),
        ("submit", "send"),
        ("publish", "send"),
        ("post", "send"),
        ("forward", "send"),
        ("invite", "send"),
        ("delete", "delete"),
        ("remove", "delete"),
        ("erase", "delete"),
        ("discard", "delete"),
        ("overwrite", "overwrite"),
        ("wipe", "delete"),
        ("trash", "delete"),
        ("uninstall", "delete"),
        ("pay", "pay"),
        ("buy", "pay"),
        ("order", "pay"),
        ("purchase", "pay"),
        ("checkout", "pay"),
        ("transfer", "pay"),
        ("donate", "pay"),
        ("subscribe", "pay"),
        ("password", "use a secret"),
        ("passphrase", "use a secret"),
        ("pin", "use a secret"),
        ("secret", "use a secret"),
        ("otp", "use a secret"),
        ("token", "use a secret"),
        ("credentials", "use a secret"),
    ];
    let moving = n.split_whitespace().next().is_some_and(|w| {
        matches!(
            w,
            "flip" | "move" | "step" | "go" | "scroll" | "jump" | "skip" | "rotate" | "bring"
        )
    });
    let discard = n.contains("without saving") || n == "don t save";
    discard
        .then_some("discard")
        .into_iter()
        .chain(n.split_whitespace().filter_map(move |w| {
            if moving && w == "forward" && n.ends_with(" forward") {
                return None;
            }
            WORDS
                .iter()
                .find(|(k, _)| w == *k || w.strip_suffix('s') == Some(k))
                .map(|(_, what)| *what)
        }))
}

/// Lowercase words only, for comparing a spoken name with screen text.
fn normal(s: &str) -> String {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Up to sixteen numbered labels for Jev (the matching ones first, then
/// those sharing a word), and the numbers the spoken name can mean
/// (`vision::locate`: the same words or a dialog's own
/// dismissing control).
fn choices(view: &View, label: &str) -> (Vec<(u64, String)>, Vec<u64>) {
    let wanted = normal(label);
    let exact: Vec<u64> = crate::desktop::vision::locate::locate(view, label).numbers;
    let words: Vec<&str> = wanted.split(' ').collect();
    let mut out: Vec<(u64, String)> = view
        .labels
        .iter()
        .filter(|l| exact.contains(&l.number))
        .map(|l| (l.number, l.words.clone()))
        .collect();
    for l in &view.labels {
        if out.len() >= 16 {
            break;
        }
        let n = normal(&l.words);
        if !exact.contains(&l.number)
            && n.split(' ').any(|w| words.contains(&w))
            && l.words.len() <= 128
        {
            out.push((l.number, l.words.clone()));
        }
    }
    (out, exact)
}

/// Text evidence has no ticket and never supplies a candidate to click.
fn rows(view: &View) -> impl Iterator<Item = &str> {
    view.readings.iter().map(String::as_str).chain(
        view.labels
            .iter()
            .filter(|_| view.readings.is_empty())
            .map(|l| l.words.as_str()),
    )
}

const PARTIAL: &str = "I only read part of the screen. It's still loading.";

fn fingerprint(text: &str) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes()).into()
}

fn mono(at: Instant) -> u64 {
    now_ns().saturating_sub(at.elapsed().as_nanos() as u64)
}

/// The seat's reading of final words: the local controls first (route),
/// then the seat's operations for the families it owns here.
pub(super) fn seat_task(words: &str) -> Option<Task> {
    // "Write this." with the recognizer's punctuation after the opening:
    // the rest is literal text, whatever it says.
    let plain = strip_address(words);
    if let Some(text) = dictation::opening(words) {
        return seat::literal(text).map(Task::Type);
    }
    if matches!(
        normal(&plain).as_str(),
        "submit" | "submit it" | "submit this" | "submit the message"
    ) {
        return Some(Task::Send);
    }
    match route(words, None) {
        Action::Named(label) => Some(Task::Click(label)),
        Action::Edit(crate::desktop::edit::Command::Insert(ref text)) => {
            seat::literal(text).map(Task::Type)
        }
        Action::Stop(_)
        | Action::Quiet
        | Action::Off
        | Action::Pause
        | Action::Resume
        | Action::Exit
        | Action::Note(..) => None,
        _ => seat::parse(&super::normalize(&strip_address(words))),
    }
}

fn strip_address(words: &str) -> String {
    static ADDRESS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^\s*(?:(?:hey|okay|ok)\W+)?ghost\b\W*").unwrap()
    });
    ADDRESS.replace(words, "").into_owned()
}

/// What the end-to-end proof's recognizer heard, for its failure ledger:
/// fixture speech in a test build only.
#[cfg(test)]
pub(super) static HEARD: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The listen loop on Ghost's own session. Partial words and onsets
/// prepare; the final words decide; Stop cuts across everything.
pub(super) async fn listen(
    d: &Daemon,
    mode: &mut Mode,
    controls: &mut dyn Controls,
    output: &mut dyn Feedback,
    rx: &mut mpsc::Receiver<Utterance>,
    mut partials: Option<PartialWatch>,
    desk: &mut Desk,
) -> Option<PassiveWake> {
    desk.warm(controls).await;
    let mut last: Option<(u64, u32)> = None;
    let mut deferred = None;
    let mut recording = None;
    // No prior session may leave an actionable consent or draft.
    desk.held = None;
    desk.closing = None;
    desk.readback = None;
    desk.draft = None;
    desk.before_edit.clear();
    desk.confirmed = false;
    desk.early = Early::default();
    loop {
        let mut heard = tokio::select! {
            biased;
            u = async {
                match deferred.take(){
                    Some(next)=>Some(next),
                    None=>rx.recv().await,
                }
            } => u?,
            changed = async {
                match partials.as_mut() {
                    Some(w) => w.changed().await,
                    None => std::future::pending().await,
                }
            } => {
                if changed.is_err() {
                    partials = None;
                    continue;
                }
                let newest = partials.as_mut().and_then(|w| w.borrow_and_update().clone());
                if *mode != Mode::Navigation {
                    continue;
                }
                if let Some(p) = newest
                    && !p.is_final
                    && last != Some((p.utterance, p.revision))
                {
                    last = Some((p.utterance, p.revision));
                    // The bubble shows the newest read; anything decided
                    // uses only the stable words.
                    if recording.is_some(){
                        desk.bubble(controls,&p.text()).await;
                    } else {
                        desk.prepare(controls,&p.stable_text(),u64::from(p.revision)).await;
                    }
                }
                continue;
            }
        };
        if d.mic.is_off() || d.stop.is_cancelled() {
            return None;
        }
        #[cfg(test)]
        if std::env::var_os("GHOST_E2E_OUT").is_some() {
            // The proof's fixture speech only; never in a build.
            eprintln!("e2e heard: {:?}", heard.words.as_str());
            HEARD.lock().unwrap().push(heard.words.to_string());
        }
        // Intercept even command-shaped sentences before the router,
        // confirmation classifier, clause gatherer or a remote question.
        let literal = if *mode == Mode::Navigation {
            match desk.capture(controls, &mut recording, &heard).await {
                Some(dictation::Piece::More) => continue,
                Some(dictation::Piece::End(line)) => {
                    desk.bubbles = 0;
                    output.say(line, d, &d.stop.child_token()).await;
                    continue;
                }
                Some(dictation::Piece::Insert(task)) => Some(task),
                None => None,
            }
        } else {
            None
        };
        let local = matches!(
            route(&heard.words, None),
            Action::Stop(_) | Action::Off | Action::Exit | Action::Pause
        );
        let typing = literal.is_some() || matches!(fast(&heard.words), Some(Task::Type(_)));
        if let Some(until) = desk.draft_until.take()
            && heard.began <= until
            && !local
            && !typing
            && let Some(completed) = understand::complete_draft(&heard.words)
        {
            *heard.words = completed;
        }
        // A held click: the operator's own yes presses it once; anything
        // else lets it go.
        let close = desk
            .closing
            .take()
            .filter(|pending| !local && !typing && pending.accepts(&heard.words));
        let mut confirmed = None;
        if let Some((task, until, kept)) = desk.held.take()
            && !local
            && Instant::now() < until
        {
            use ghost_core::confirmation::{Verdict, classify_confirmation};
            match classify_confirmation(&heard.words) {
                Verdict::Affirmative => {
                    desk.confirm(&task, kept);
                    confirmed = Some(task);
                }
                Verdict::Negative => {
                    desk.draft = None;
                    let cancel = d.stop.child_token();
                    output.say("I cancelled that click.", d, &cancel).await;
                    continue;
                }
                _ => {
                    desk.draft = None;
                }
            }
        }
        if *mode == Mode::Navigation
            && !local
            && !typing
            && close.is_none()
            && confirmed.is_none()
            && fast(&heard.words).is_none()
        {
            deferred = gather(&mut heard, rx, &mut partials).await;
            // An explicit opener interrupts an unfinished natural request.
            // Start protecting its continuations before awaiting any work.
            if deferred
                .as_ref()
                .is_some_and(|u| dictation::opening(&u.words).is_some())
            {
                continue;
            }
        }
        let reply = match route(&heard.words, None) {
            Action::Stop(_) => {
                let reply = desk.stopped(controls, &heard, false);
                if let Some(b) = d.late.voice_bridge.get() {
                    b.silence();
                }
                reply
            }
            Action::Exit => return None,
            Action::Off => {
                controls.cancel();
                if d.mic.off(None).is_ok() {
                    return None;
                }
                Reply::say("I couldn't turn off the microphone.")
            }
            Action::Pause => {
                *mode = Mode::Paused;
                Reply::say("Commands paused. Say resume commands to continue.")
            }
            Action::Resume => {
                *mode = Mode::Navigation;
                Reply::say("Desktop commands are on.")
            }
            _ if *mode == Mode::Paused => continue,
            Action::Note(kind, first) if first.trim().is_empty() && literal.is_none() => {
                return Some(PassiveWake::Note(kind, first));
            }
            other => {
                let fast = confirmed.or(literal).or_else(|| fast(&heard.words));
                if close.is_none()
                    && fast.is_none()
                    && matches!(
                        other,
                        Action::Memory(_)
                            | Action::Help
                            | Action::Quiet
                            | Action::Setup
                            | Action::Access
                            | Action::Notes(_)
                            | Action::Terminal(_)
                    )
                {
                    let reply = navigate(controls, other, None).await;
                    if reply.line == super::HELP
                        && !matches!(route(&heard.words, None), Action::Help)
                    {
                        Reply::say(super::skills::clarify(&[], None))
                    } else {
                        reply
                    }
                } else {
                    let finished = {
                        let work = async {
                            if let Some(pending) = close {
                                let t = pending.confirm(controls, &heard).await;
                                (Reply::say(t.said.clone()), vec![t])
                            } else if let Some(task) = fast {
                                let (reply, trace) = desk.run(controls, task, &heard).await;
                                (reply, vec![trace])
                            } else {
                                desk.natural(controls, &heard).await
                            }
                        };
                        tokio::pin!(work);
                        loop {
                            tokio::select! {
                                biased;
                                u=rx.recv()=>{
                                    let u=u?;
                                    // An opener must never disappear while a prior
                                    // action is in flight. Cancel pending work and
                                    // hand this endpoint back to the literal reader.
                                    if dictation::opening(&u.words).is_some() {
                                        deferred=Some(u);
                                        break Err(None);
                                    }
                                    // A Stop during input bypasses the outer receive
                                    // loop. Preserve the heard words for the proof.
                                    #[cfg(test)]
                                    if std::env::var_os("GHOST_E2E_OUT").is_some() {
                                        HEARD.lock().unwrap().push(u.words.to_string());
                                    }
                                    if matches!(route(&u.words,None),Action::Stop(_)){break Err(Some(u));}
                                }
                                r=&mut work=>break Ok(r),
                            }
                        }
                    };
                    match finished {
                        Ok((mut reply, traces)) => {
                            reply.line = feedback(&reply.line, &traces);
                            if let Some(t) = &desk.traces {
                                for mut trace in traces {
                                    trace.feedback_ns = now_ns();
                                    let _ = t.send(trace);
                                }
                            }
                            reply
                        }
                        Err(None) => desk.stopped(controls, &heard, true),
                        Err(Some(stop)) => {
                            deferred = None;
                            let reply = desk.stopped(controls, &stop, true);
                            if let Some(b) = d.late.voice_bridge.get() {
                                b.silence();
                            }
                            reply
                        }
                    }
                }
            }
        };
        if !reply.line.is_empty() {
            let cancel = d.stop.child_token();
            output.say(&reply.line, d, &cancel).await;
        }
    }
}

/// The old parser intentionally accepts a long tail after open/write.
/// Keep direct commands fast, but a named draft is not a focused write,
/// and a visible page or new draft is not an installed application.
fn fast(words: &str) -> Option<Task> {
    let plain = strip_address(words);
    let lower = plain.to_ascii_lowercase();
    if lower.starts_with("type ")
        && !lower.starts_with("type this ")
        && !lower.starts_with("type command ")
    {
        let value = plain[5..].trim();
        return (!value.is_empty() && value.len() <= 4000 && !value.chars().any(char::is_control))
            .then(|| Task::Type(seat::TypedText(value.into())));
    }
    if understand::needs_destination(&plain) {
        return None;
    }
    let task = seat_task(words)?;
    match &task {
        Task::Type(_)
            if lower.starts_with("write ")
                && !lower.starts_with("write this")
                && (lower.contains(" in the ")
                    || lower.contains(" into ")
                    || lower.contains(" next to ")
                    || lower.contains(" beside ")) =>
        {
            None
        }
        Task::Type(_) => Some(task),
        _ if understand::compound(&plain) => None,
        Task::Launch(_) | Task::Click(_)
            if super::skills::offers(&plain)
                .iter()
                .any(|c| c.skill.family == "window") =>
        {
            None
        }
        Task::Launch(app) if app.contains(' ') || lower.starts_with("start ") && app == "draft" => {
            None
        }
        _ => Some(task),
    }
}

/// Wait across a short VAD boundary only on the natural request path.
/// A new speech onset extends the wait to its final. Stop cuts through
/// both waits. Neither partial words nor a timer can authorize input.
async fn gather(
    heard: &mut Utterance,
    rx: &mut mpsc::Receiver<Utterance>,
    partials: &mut Option<PartialWatch>,
) -> Option<Utterance> {
    let until = Instant::now() + Duration::from_secs(15);
    for _ in 0..7 {
        let plain = strip_address(&heard.words);
        let gap = if understand::needs_destination(&plain)
            || understand::pending_duration(&plain).is_some()
        {
            Duration::from_secs(3)
        } else {
            CONTINUE
        };
        let mut deadline = heard.recognized + gap;
        let next = loop {
            tokio::select! {
                biased;
                u=rx.recv()=>break u,
                changed=async{
                    match partials.as_mut(){
                        Some(w)=>w.changed().await,
                        None=>std::future::pending().await,
                    }
                }=>{
                    if changed.is_err(){*partials=None;continue}
                    if partials.as_mut().and_then(|w|w.borrow_and_update().clone()).is_some_and(|p|!p.is_final){
                        deadline=until;
                    }
                }
                _=tokio::time::sleep_until(deadline.min(until))=>{
                    // Never act on a prefix if a continuation timed out.
                    if deadline>=until {heard.words.clear();}
                    return None
                },
            }
        };
        let next = next?;
        if dictation::opening(&next.words).is_some() {
            return Some(next);
        }
        if next.began > heard.endpoint + gap
            && !matches!(
                route(&next.words, None),
                Action::Stop(_) | Action::Exit | Action::Off | Action::Pause
            )
        {
            return Some(next);
        }
        #[cfg(test)]
        if std::env::var_os("GHOST_E2E_OUT").is_some() {
            HEARD.lock().unwrap().push(next.words.to_string());
        }
        if matches!(
            route(&next.words, None),
            Action::Stop(_) | Action::Exit | Action::Off | Action::Pause
        ) {
            *heard = next;
            return None;
        }
        heard.words.push(' ');
        heard.words.push_str(&next.words);
        heard.endpoint = next.endpoint;
        heard.recognized = next.recognized;
        if heard.words.len() > 512 {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use ghost_core::jev::JevError;
    use serde_json::{Map, Value, json};
    use std::sync::Mutex;

    /// Jev with one consequences answer (or none), confident elsewhere.
    pub(super) struct Judge(pub(super) Option<(&'static str, f64)>);

    #[async_trait]
    impl Jev for Judge {
        async fn ask(
            &self,
            state: Value,
            questions: Map<String, Value>,
        ) -> Result<Value, JevError> {
            let text = state[0].as_str().unwrap_or_default();
            let state: Value = serde_json::from_str(text).unwrap_or_default();
            let choice = |name: &str, p: f64| json!({"type":"choice","choice":name,"confidence":p,"probabilities":{name:p}});
            let mut answers = Map::new();
            for key in questions.keys() {
                let row = match key.as_str() {
                    "partition" | "skill" => choice("1", 0.99),
                    "family" => choice(state["options"][0]["operation"].as_str().unwrap(), 0.99),
                    "addressed" => json!({"type":"noul","noul":0.95}),
                    "complete" => choice("finished", 0.99),
                    "cut" => json!({"type":"noul","noul":0.05}),
                    "mode" => choice("command", 0.99),
                    "supported" => json!({"type":"noul","noul":0.95}),
                    "target" => {
                        let reference = state["reference"].as_str().unwrap_or_default();
                        let n = state["candidates"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .find(|c| {
                                c["label"].as_str().is_some_and(|l| {
                                    l.eq_ignore_ascii_case(reference)
                                        || c["colour"] == "blue" && reference == "the blue button"
                                })
                            })
                            .and_then(|c| c["number"].as_u64())
                            .unwrap_or(0);
                        choice(&n.to_string(), 0.99)
                    }
                    "effect" => choice("observed", 0.99),
                    "risk" => match self.0 {
                        Some((name, p)) => choice(name, p),
                        None => return Err(JevError::Status(503)),
                    },
                    _ => return Err(JevError::Status(400)),
                };
                answers.insert(key.clone(), row);
            }
            Ok(json!({"answers": answers}))
        }
        fn model(&self) -> &str {
            "judge"
        }
    }

    /// A seat that shows one label and presses what it is asked to.
    #[derive(Default)]
    pub(super) struct Seat {
        pub(super) script: std::collections::VecDeque<Option<SeatReply>>,
        pub(super) cancels: usize,
        label: String,
        memory: Option<crate::desktop::memory::Memory>,
        typed: Vec<String>,
        pub(super) inputs: usize,
        received: Vec<seat::Typed>,
        hang: bool,
        pub(super) looks: usize,
        pub(super) presses: Arc<Mutex<Vec<(u64, u64)>>>,
    }

    #[async_trait]
    impl Controls for Seat {
        async fn reading(
            &mut self,
        ) -> Result<super::super::reader::Document, super::super::atspi::Failure> {
            Err(super::super::atspi::Failure::Unavailable)
        }
        async fn edit(&mut self, _c: super::super::edit::Command) -> super::super::edit::Outcome {
            super::super::edit::Outcome::Uncertain
        }
        async fn present(
            &mut self,
            _o: super::super::ObservationId,
            _c: super::super::Mark,
        ) -> Result<super::super::overlay::Page, super::super::overlay::Failure> {
            Err(super::super::overlay::Failure::Changed)
        }
        async fn observe(
            &mut self,
            _n: Option<&str>,
        ) -> Result<super::super::Observation, super::super::Failure> {
            Err(super::super::Failure::Lost)
        }
        async fn perform(
            &mut self,
            _i: super::super::ObservationId,
            _n: u64,
            _v: &str,
        ) -> super::super::Outcome {
            super::super::Outcome::Blocked
        }
        fn cancel(&mut self) {
            self.cancels += 1;
        }
        fn seat_mode(&self) -> bool {
            true
        }
        fn memory(&mut self) -> Option<&mut crate::desktop::memory::Memory> {
            Some(self.memory.get_or_insert_with(|| {
                crate::desktop::memory::Memory::new(Some(Arc::new(
                    ghost_core::store::Store::in_memory().unwrap(),
                )))
            }))
        }
        async fn seat(&mut self, request: Request) -> Option<SeatReply> {
            if !matches!(
                request,
                Request::Look | Request::ActionView(_) | Request::Bubble(_)
            ) {
                self.inputs += 1;
            }
            if let Some(reply) = self.script.pop_front() {
                match request {
                    Request::Type(text, _) => self.typed.push(text.0.clone()),
                    Request::ClickIf {
                        view,
                        number,
                        typed,
                    } => {
                        self.received.push(typed);
                        self.presses.lock().unwrap().push((view, number))
                    }
                    Request::Click { view, number } => {
                        self.presses.lock().unwrap().push((view, number))
                    }
                    Request::Look => self.looks += 1,
                    Request::ActionView(_) => {}
                    other => panic!("Unexpected request {other:?}"),
                }
                return reply;
            }
            Some(match request {
                Request::Look => {
                    self.looks += 1;
                    SeatReply::Look(Some(View {
                        view: self.looks as u64,
                        labels: vec![
                            seat::Label {
                                number: 1,
                                words: "Cancel".into(),
                            },
                            seat::Label {
                                number: 2,
                                words: self.label.clone(),
                            },
                        ],
                        windows: vec![seat::WindowInfo {
                            id: 1,
                            output: 1,
                            focused: true,
                            bounds: [0, 0, 400, 300],
                            app_id: "editor".into(),
                            title: String::new(),
                        }],
                        frame_ns: now_ns(),
                        ready_ns: now_ns(),
                        focused_field: Some(receipt().field),
                        controls: vec![button(2)],
                        readings: if self.label == "Send" {
                            vec!["Visible message".into()]
                        } else {
                            vec![]
                        },
                        ..View::default()
                    }))
                }
                Request::Click { view, number } | Request::ClickIf { view, number, .. } => {
                    self.presses.lock().unwrap().push((view, number));
                    if self.hang {
                        std::future::pending::<()>().await;
                    }
                    let mut done = Done::refused(Outcome::Verified);
                    done.times = seat::Times {
                        evidence_ns: now_ns(),
                        input_ns: now_ns() + 1,
                        fresh_ns: now_ns() + 2,
                        verified_ns: now_ns() + 3,
                        ..Default::default()
                    };
                    let png = b"\x89PNG\r\n\x1a\nabcdefgh\x00\x00\x01\x20\x00\x00\x01\x20";
                    done.crops = Some(seat::Crops::new(
                        png,
                        &[png.as_slice(), b"changed"].concat(),
                    ));
                    SeatReply::Done(done)
                }
                Request::Type(text, into) => {
                    assert!(into.is_none(), "literal must not name a window");
                    self.typed.push(text.0.clone());
                    SeatReply::Done(Done::refused(Outcome::Refused))
                }
                _ => SeatReply::Done(Done::refused(Outcome::Unavailable)),
            })
        }
    }

    pub(super) fn heard(words: &str) -> Utterance {
        let now = Instant::now();
        Utterance {
            words: zeroize::Zeroizing::new(words.to_owned()),
            began: now,
            endpoint: now,
            recognized: now,
        }
    }

    /// The operator's own request that names its target is the yes; a
    /// flagged consequence, a consequential label or an unnamed target is
    /// held, and the operator's yes presses it once on the view it was held
    /// on, with no second Look.
    #[tokio::test]
    async fn a_named_click_needs_no_question_unless_a_consequence_is_flagged() {
        for (said, label, task, risk, held) in [
            (
                "click Save draft",
                "Save draft",
                Task::Click("save draft".into()),
                Some(("unknown", 0.8)),
                None,
            ),
            (
                "click Save draft",
                "Save draft",
                Task::Click("save draft".into()),
                Some(("ordinary", 0.99)),
                None,
            ),
            (
                "click Save draft",
                "Save draft",
                Task::Click("save draft".into()),
                None,
                None,
            ),
            (
                "click Save draft",
                "Save draft",
                Task::Click("save draft".into()),
                Some(("send", 0.6)),
                Some("Save draft?"),
            ),
            (
                "click Save draft",
                "Save draft",
                Task::Click("save draft".into()),
                Some(("credentials", 0.9)),
                Some("Save draft?"),
            ),
            (
                "click Save draft",
                "Save draft",
                Task::Click("save draft".into()),
                Some(("send", 0.45)),
                None,
            ),
            (
                "click Delete account",
                "Delete account",
                Task::Click("delete account".into()),
                Some(("unknown", 0.8)),
                Some("Delete account?"),
            ),
            (
                "press the Pay now button",
                "Pay now",
                Task::Click("pay now".into()),
                Some(("ordinary", 0.99)),
                Some("Pay now?"),
            ),
            // A pointed reference binds only to what the pointer marks; with
            // nothing marked it is refused before any consequence is asked.
            (
                "click this",
                "this",
                Task::Click("this".into()),
                Some(("ordinary", 0.99)),
                Some("Say it again"),
            ),
            ("send it", "Send", Task::Send, Some(("send", 0.99)), None),
            ("send it", "Send", Task::Send, Some(("unknown", 0.8)), None),
            (
                "send it",
                "Send",
                Task::Send,
                Some(("delete", 0.9)),
                Some("Send?"),
            ),
        ] {
            let presses = Arc::new(Mutex::new(Vec::new()));
            let mut seat = Seat {
                label: label.into(),
                looks: 0,
                presses: presses.clone(),
                ..Default::default()
            };
            let mut desk = Desk::new(Some(Arc::new(Judge(risk))));
            if matches!(task, Task::Send) {
                desk.draft = Some(dictation::Draft::new(receipt(), "Visible message"));
            }
            let (reply, _) = desk.run(&mut seat, task.clone(), &heard(said)).await;
            let case = format!("said {said:?}, risk {risk:?}");
            match held {
                None => {
                    assert_eq!(
                        presses.lock().unwrap().len(),
                        1,
                        "{case}: pressed once, said {:?}",
                        reply.line
                    );
                    assert!(desk.held.is_none(), "{case}");
                }
                Some(line) if line == "Say it again" => {
                    assert!(
                        presses.lock().unwrap().is_empty(),
                        "{case}: nothing pressed"
                    );
                    assert!(reply.line.contains(line), "{case}: said {:?}", reply.line);
                    assert!(desk.held.is_none(), "{case}: not held for a yes");
                }
                Some(line) => {
                    assert!(
                        presses.lock().unwrap().is_empty(),
                        "{case}: nothing pressed"
                    );
                    assert!(
                        reply.line.contains(line) && reply.line.contains("Say yes"),
                        "{case}: said {:?}",
                        reply.line
                    );
                    // The operator's yes presses it once, on the view it was held on.
                    let (task, _, kept) = desk.held.take().expect("held");
                    let looks = seat.looks;
                    desk.confirm(&task, kept);
                    let _ = desk.run(&mut seat, task, &heard("yes")).await;
                    let pressed = presses.lock().unwrap().clone();
                    assert_eq!(pressed.len(), 1, "{case}: one press after yes");
                    assert_eq!(
                        pressed[0],
                        ((looks + usize::from(label == "Send")) as u64, 2),
                        "{case}: recheck the draft on yes"
                    );
                    // A send also reads the response after pressing.
                    assert_eq!(
                        seat.looks,
                        looks + 2 * usize::from(label == "Send"),
                        "{case}: only submission needs a fresh draft check and receipt"
                    );
                }
            }
        }
    }

    #[test]
    fn a_label_names_its_consequence_and_a_pointer_names_nothing() {
        for (label, consequence, named) in [
            ("save draft", None, true),
            ("review", None, true),
            ("send", Some("send"), true),
            ("delete account", Some("delete"), true),
            ("move to trash", Some("delete"), true),
            ("place order", Some("pay"), true),
            ("fill pin", Some("use a secret"), true),
            ("this", None, false),
            ("the other one", None, false),
            ("ordered list", None, true),
        ] {
            assert_eq!(super::consequence(label), consequence, "label {label:?}");
            assert_eq!(super::names_its_target(label), named, "label {label:?}");
        }
    }

    #[test]
    fn a_bare_opening_makes_the_next_utterance_literal() {
        for (said, bare) in [
            ("Write this.", true),
            ("Write this down for me.", true),
            ("Ghost, take a note.", true),
            ("Write this. Hello", false),
            ("Click write this", false),
        ] {
            assert_eq!(dictation::opening(said) == Some(""), bare, "said {said:?}");
        }
    }

    #[test]
    fn final_words_reach_the_seat_task_they_name() {
        let typed = |t: &str| Some(Task::Type(seat::literal(t).unwrap()));
        for (said, expected) in [
            ("Click Save draft.", Some(Task::Click("save draft".into()))),
            (
                "Ghost, click Save draft",
                Some(Task::Click("save draft".into())),
            ),
            (
                "Write this. I'm trying this by voice, smiley face.",
                typed("I'm trying this by voice 🙂"),
            ),
            (
                "Write this, I'm trying this by voice smiley face",
                typed("I'm trying this by voice 🙂"),
            ),
            (
                "Tile this to the left half.",
                Some(Task::Window(Placement::Left)),
            ),
            (
                "Move this to the other monitor.",
                Some(Task::Window(Placement::OtherMonitor)),
            ),
            (
                "Find all the comments that mention ghost.",
                Some(Task::Find("ghost".into())),
            ),
            (
                "Open the calculator.",
                Some(Task::Launch("calculator".into())),
            ),
            ("Stop.", None),
            (
                "Tile this to the left half of the screen.",
                Some(Task::Window(Placement::Left)),
            ),
            ("Take a note, buy milk", typed("buy milk")),
            (
                "Write this down for me. The bubble follows the pointer. Keep it short.",
                typed("The bubble follows the pointer. Keep it short."),
            ),
            ("Send it.", Some(Task::Send)),
            ("Open the sidebar.", Some(Task::Click("sidebar".into()))),
            (
                "Switch to the thread about release notes.",
                Some(Task::Click("release notes".into())),
            ),
        ] {
            assert_eq!(seat_task(said), expected, "said {said:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_queue_rebinds_and_drops_the_suffix_on_hold_or_failure() {
        for (words, actions, held) in [
            ("Click Review. Then click Review.", 2, false),
            ("Click Missing. Then click Review.", 0, false),
            (
                "Click Review. Then click Missing. Then click Review.",
                1,
                false,
            ),
            ("Click Place order. Stop before ordering.", 0, false),
            ("Click Delete. Then click Delete.", 0, true),
        ] {
            let presses = Arc::new(Mutex::new(Vec::new()));
            let label = if held {
                "Delete"
            } else if words.contains("Place order") {
                "Place order"
            } else {
                "Review"
            };
            let mut seat = Seat {
                label: label.into(),
                looks: 0,
                presses: presses.clone(),
                ..Default::default()
            };
            let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
            let (reply, _) = desk.natural(&mut seat, &heard(words)).await;
            let sent = presses.lock().unwrap();
            assert_eq!(sent.len(), actions, "{words:?} {}", reply.line);
            assert_eq!(desk.held.is_some(), held, "{words:?} {}", reply.line);
            if actions == 2 {
                assert_ne!(sent[0].0, sent[1].0, "{words:?}");
            }
        }
    }

    fn receipt() -> seat::Typed {
        seat::Typed {
            field: seat::FieldRef {
                surface: 1,
                protected: false,
            },
            serial: 42,
            nonempty: true,
            generation: 9,
        }
    }

    fn button(number: u64) -> seat::ControlEvidence {
        seat::ControlEvidence {
            number,
            output: 1,
            rect: [25, 25, 70, 20],
            window: Some(1),
            area: [0, 0, 400, 300],
            boxed: true,
            colour: None,
        }
    }

    mod flow;
}
