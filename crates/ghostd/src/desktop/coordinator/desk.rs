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
mod apps;
mod feedback;
use crate::desktop::output::Kind;
use crate::desktop::state::State;
mod calendar;
mod control;
mod dictation;
mod gestures;
mod hear;
mod intent;
mod meeting;
mod snapshot;
pub(super) mod trace;
mod unheard;
/// How the trial trace's reader tells a drawn "did not understand" apart.
const UNHEARD_WHY: &str = crate::desktop::trial::show::DID_NOT_UNDERSTAND;
use crate::desktop::output as answers;
use crate::desktop::world;
#[cfg(test)]
pub(super) use control::fixture_answer as fixture_writing;
#[cfg(test)]
pub(super) use control::fixture_opening;
use intent::Scope;
#[cfg(test)]
pub(super) use intent::{fixture_intent, intent_key};
pub(super) mod journal;
mod passage;
mod proof;
mod queue;
#[cfg(test)]
mod recovery_tests;
#[cfg(test)]
mod replay;
mod resume;
mod review;
#[cfg(test)]
mod silence_tests;
#[cfg(test)]
mod tier15_tests;
mod windows;
mod work;
use super::understand;
use crate::desktop::vision::{describe, locate};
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
/// How long a pending choice of duration or destination stays current.
const HOLD: Duration = Duration::from_secs(8);

/// Stage times for one spoken request, monotonic nanoseconds. Kinds and
/// numbers only: no words that were said or typed.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Trace {
    pub kind: &'static str,
    pub outcome: Option<Outcome>,
    /// Jev's effect answer: Some(true) observed, Some(false) absent.
    pub effect: Option<bool>,
    /// What proved the outcome without Jev: the compositor's model
    /// (`evidence::model`), by kind only.
    pub proof: Option<crate::desktop::evidence::model::ModelProof>,
    /// FocusField's pressed place: pixels, offered, or both agreeing.
    pub field_source: Option<crate::desktop::vision::field::FieldSource>,
    /// The seat saw a visible effect of a delivered non-submission action.
    pub visible_delivery: bool,
    pub count: u32,
    #[serde(skip)]
    pub items: Vec<[[u16; 2]; 2]>,
    /// The view came from speech onset or partial words, before the final.
    pub early_view: bool,
    pub early_target: bool,
    /// A save reached a filename dialog, so no document has been saved yet.
    pub needs_name: bool,
    /// The VAD's stop (the recognizer's speech end).
    pub endpoint_ns: u64,
    /// The final words reached the coordinator.
    pub final_ns: u64,
    pub view_ns: u64,
    /// When Jev's answers arrived, and what they were.
    pub jev_speech_ns: u64,
    /// Wall time of the single batched intent decision.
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

/// What was prepared from the newest read while the person was speaking.
#[derive(Default)]
struct Early {
    view: Option<(View, Instant)>,
    geometry: Option<(seat::WindowTarget, seat::ActionView)>,
    speech: Option<(String, Answer, u64)>,
    /// The view was just looked at for these final words: no second look.
    fresh: bool,
    global: bool,
    /// A batch already chose this operation. Do not ask about the same words again.
    planned: bool,
    risk: Option<(u64, u64, decide::Risk)>,
}

pub(crate) struct Desk {
    pub(crate) jev: Option<Arc<dyn Jev>>,
    pub(crate) traces: Option<mpsc::UnboundedSender<Trace>>,
    /// The operator's trial trace (`desktop::trial`); inert unless it is on.
    pub(crate) trial: trace::Recorder,
    /// The drawn state (`desktop::state`); inert outside Ghost's own session.
    pub(crate) state: Arc<crate::desktop::state::Mark>,
    turn: u64,
    step: u64,
    epoch: u64,
    early: Early,
    warmed: bool,
    /// A dictation bubble is showing.
    bubbling: bool,
    bubbles: u32,
    /// Never read an unrelated OCR line back as the last edit.
    readback: Option<[u8; 32]>,
    draft: Option<dictation::Draft>,
    pending: Option<work::Work>,
    passage: Option<passage::Passage>,
    app_choice: Option<apps::Choice>,
    controls_choice: Option<feedback::Options>,
    before_edit: std::collections::HashSet<[u8; 32]>,
    /// A prior save receipt can identify a show control, never authorize a save.
    saved: Option<[u8; 32]>,
    saved_document: Option<intent::keys::SavedDocument>,
    mark: Option<gestures::Anchor>,
    search: Option<gestures::Search>,
    dragged: Option<gestures::Anchor>,
    /// An incomplete draft request can accept a spoken destination only.
    draft_until: Option<Instant>,
    naming: Option<intent::keys::Dialog>,
    durations: Option<(u32, u32, Instant)>,
    meeting: Option<meeting::Meeting>,
    /// An answer setting spoken with the wake word also works at entry.
    opening_answer: Option<Utterance>,
    /// The last natural request did not end in a verified window change, so
    /// "that one" no longer names a window the person just pointed at.
    reference_unsettled: bool,
    /// The last decision taken while writing, for its trace only.
    decided: Option<control::Decided>,
}

impl Desk {
    pub(super) fn open_with_answer_control(&mut self, words: &str) {
        let now = Instant::now();
        self.opening_answer = Some(Utterance {
            words: zeroize::Zeroizing::new(words.into()),
            began: now,
            endpoint: now,
            recognized: now,
        });
    }

    pub(crate) fn new(jev: Option<Arc<dyn Jev>>) -> Self {
        Self {
            jev,
            traces: None,
            trial: trace::Recorder::default(),
            state: Arc::new(crate::desktop::state::Mark::default()),
            turn: 0,
            step: 0,
            epoch: 1,
            early: Early::default(),
            warmed: false,
            bubbling: false,
            bubbles: 0,
            readback: None,
            draft: None,
            pending: None,
            passage: None,
            app_choice: None,
            controls_choice: None,
            before_edit: Default::default(),
            saved: None,
            saved_document: None,
            mark: None,
            search: None,
            dragged: None,
            draft_until: None,
            naming: None,
            durations: None,
            meeting: None,
            opening_answer: None,
            reference_unsettled: false,
            decided: None,
        }
    }

    fn stopped(
        &mut self,
        controls: &mut dyn Controls,
        heard: &Utterance,
        interrupted: bool,
    ) -> Reply {
        if matches!(route(&heard.words, None), Action::Stop(_)) {
            controls.spoken_stop();
        } else {
            controls.cancel();
        }
        self.epoch += 1;
        self.pending = None;
        self.saved_document = None;
        self.search = None;
        self.passage = None;
        self.app_choice = None;
        self.controls_choice = None;
        self.draft_until = None;
        self.naming = None;
        self.durations = None;
        self.meeting = None;
        self.readback = None;
        self.draft = None;
        self.before_edit.clear();
        self.dragged = None;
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
        Reply::classified(
            line,
            if interrupted {
                Kind::Note
            } else {
                Kind::Receipt
            },
        )
    }

    /// The pause: the work Ghost holds is dropped as Stop drops it; an unsent
    /// draft stays as it is (ADR 0082 as amended 2026-12-17). Nothing is in
    /// flight at the seat here (the loop takes one request at a time; a pause
    /// during an action goes through Stop itself), so the compositor's Stop,
    /// which would also wipe the pause's own receipt, is not signalled.
    fn paused(&mut self) -> Reply {
        self.epoch += 1;
        self.pending = None;
        self.search = None;
        self.app_choice = None;
        self.controls_choice = None;
        self.draft_until = None;
        self.naming = None;
        self.durations = None;
        self.meeting = None;
        self.early = Early::default();
        Reply::classified(PAUSED, Kind::Receipt)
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

    /// Warm the decision service without capturing any pixels.
    pub(super) async fn warm(&mut self, _controls: &mut dyn Controls) {
        if self.warmed {
            return;
        }
        self.warmed = true;
        let o = self.observation(0, 0);
        let question = Question::Speech {
            words: "show choices",
            labels: &[],
        };
        let _ = self.ask(o, question, Privacy::Clear).await;
    }

    fn follow_up(&self, desktop: Option<&world::Desktop>) -> Scope {
        if !self.reference_unsettled
            && let Some(d) = desktop
            && let Some(id) = d.referenced
            && d.focused == Some(id)
        {
            Scope::Window(id)
        } else {
            Scope::Focused
        }
    }

    /// Stable partial words may prepare a view or a private preview.
    async fn prepare(&mut self, controls: &mut dyn Controls, words: &str, _revision: u64) {
        if words.trim().is_empty() {
            return;
        }
        if let Some(text) = dictation::opening(words) {
            self.bubble(controls, text).await;
        } else if let Some(Task::Type(text)) = fast(words) {
            self.bubble(controls, &text.0).await;
        }
        // A partial can warm a focused optical observation but never
        // authorize a request or acquire pixels for a window operation.
        if matches!(fast(words), Some(Task::Click(ref name)) if !is_submission(name))
            && self.early.view.is_none()
        {
            let scope = self.follow_up(controls.world().as_deref());
            self.early.view = observe(controls, scope).await.map(|v| (v, Instant::now()));
        }
    }

    /// The observer supplies the numbered controls. A description can
    /// narrow that set but can never turn a line of reading into a button.
    async fn described(&self, view: &View, reference: &str, trace: &mut Trace) -> Option<u64> {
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
            return Some(n);
        }
        // On abstention only the leading boxed control with a live ticket
        // may be considered. Its actual label still goes through Risk.
        let first = observed.first()?;
        view.controls
            .iter()
            .any(|c| c.number == first.number && c.boxed)
            .then_some(first.number)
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
    ) -> Result<(Done, String, View), Box<(String, Option<Done>)>> {
        let looked = early.fresh;
        let fresh = early.view.filter(|(_, at)| at.elapsed() < VIEW_FOR);
        trace.early_view = fresh.is_some() && !looked;
        let view = match fresh {
            Some((v, _)) => Some(v),
            None => observe(controls, Scope::Focused).await,
        };
        let Some(mut view) = view else {
            return Err(Box::new((
                "I can't see the screen. I didn't click.".into(),
                Some(Done::refused(Outcome::Unavailable)),
            )));
        };
        trace.view_ns = view.ready_ns;
        let refused = || Some(Done::refused(Outcome::Refused));
        let dismiss = locate::dismissal(label)
            && (locate::in_front(&view.windows).is_some() || normal(label) == "dismiss");
        if dismiss && choices(&view, label).1.is_empty() {
            // An unreadable dialog can improve on a fresh frame. Never
            // widen to the parent or carry a vote over to another dialog.
            let dialog = locate::in_front(&view.windows).map(|w| w.id);
            let unreadable = || {
                Box::new((
                    "I couldn't read a button to dismiss the dialog. I didn't click.".into(),
                    refused(),
                ))
            };
            let Some(id) = dialog else {
                return Err(unreadable());
            };
            let Some(SeatReply::Look(Some(next))) = controls.seat(Request::LookWindow(id)).await
            else {
                return Err(unreadable());
            };
            if locate::in_front(&next.windows).map(|w| w.id) != dialog
                || choices(&next, label).1.is_empty()
            {
                return Err(unreadable());
            }
            trace.early_view = false;
            trace.view_ns = next.ready_ns;
            view = next;
        }
        let (mut candidates, mut exact) = if sending {
            // A draft can have exactly one submission control. Never use
            // fuzzy matching or a control in another window for this.
            let names = view
                .labels
                .iter()
                .filter(|l| matches!(normal(&l.words).as_str(), "send" | "submit" | "send reply"))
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
        #[cfg(test)]
        if self.draft.is_none() && exact.is_empty() && std::env::var_os("GHOST_E2E_OUT").is_some() {
            let seen: Vec<&str> = view.labels.iter().map(|l| l.words.as_str()).collect();
            eprintln!("e2e labels: {seen:?}");
        }
        // A covered exact match is stronger evidence than a similar
        // label on the front window. Never click through an occlusion.
        if exact.is_empty() && describe::covered(&view, label).is_some() {
            return Err(Box::new((String::new(), refused())));
        }
        let described = exact.is_empty() && !sending && visual_reference(&view, label);
        if described && let Some(n) = self.described(&view, label, trace).await {
            exact.push(n);
        }
        // A visible dialog or an unchanged set of equally plausible
        // controls needs no narration. A unique observed ticket may proceed.
        // A scoped miss, even on a partial view, may widen. Nothing
        // from the old candidates or the previous answer crosses views.
        if exact.is_empty() && !sending && !early.global {
            trace.early_view = false;
            if let Some(v) = observe(controls, Scope::AcrossWindows).await {
                trace.view_ns = v.ready_ns;
                let again = Early {
                    global: true,
                    planned: early.planned,
                    view: Some((v, Instant::now())),
                    fresh: true,
                    ..Early::default()
                };
                return Box::pin(self.click(controls, label, words, again, None, trace, sending))
                    .await;
            }
        }
        // A masked editor can keep the Look partial indefinitely. Missing
        // text proves nothing, but an observed button still has its ticket.
        if view.partial && exact.is_empty() {
            return Err(Box::new((
                "The screen is still loading. I didn't click.".into(),
                refused(),
            )));
        }
        if let Some(line) = self.disambiguate(&view, label, &mut exact) {
            trace.kind = "question";
            return Err(Box::new((line, refused())));
        }
        let [number] = exact.as_slice() else {
            let line = match exact.len() {
                0 => format!("I couldn't find {label}."),
                2 => {
                    trace.kind = "question";
                    "I see two matches. Which one?".into()
                }
                n => {
                    trace.kind = "question";
                    format!("I see {n} matches. Which one?")
                }
            };
            return Err(Box::new((line, refused())));
        };
        let number = *number;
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
        if let Some(question) = intent::dependency::ambiguous_file(&view, seen, words) {
            trace.kind = "question";
            return Err(Box::new((question, refused())));
        }
        let reference = seen;
        let sends = sending || is_submission(label) || is_submission(seen);
        let desktop = if sends {
            snapshot::get(controls).await
        } else {
            None
        };
        if sends
            && (described
                || !self
                    .draft
                    .as_ref()
                    .is_some_and(|draft| draft.bound(&view, number, desktop.as_deref())))
        {
            return Err(Box::new((
                "I don't have a verified draft to send. I didn't click.".into(),
                refused(),
            )));
        }
        let action = format!("click {seen}");
        let batched = early
            .risk
            .filter(|(v, n, _)| (*v, *n) == (view.view, number));
        let batched_target = batched.is_some();
        trace.early_target = batched_target;
        let need_speech = speech.is_none() && !early.planned;
        let target_q = async {
            if described || batched_target {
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
        let selected = batched.map(|(_, _, risk)| risk);
        let risk_q = async {
            if let Some(risk) = selected {
                return (Some(Answer::Risk(risk)), now_ns());
            }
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
            return Err(Box::new((String::new(), refused())));
        }
        // The unique checked caption is already a binding. An unanswered
        // model question cannot invalidate it, or supply a missing pointer.
        if !described && !names_its_target(label) && target.0 != Some(Answer::Target(number)) {
            return Err(Box::new((String::new(), refused())));
        }
        // Risk is recorded above. The request authorizes the observed target.
        // Consumed before dispatch, including if the worker never replies.
        let request = if sends {
            let Some(draft) = self.draft.take() else {
                return Err(Box::new((
                    "I don't have a verified draft to send.".into(),
                    refused(),
                )));
            };
            Request::ClickIf {
                view: view.view,
                number,
                typed: draft.typed,
            }
        } else {
            Request::Click {
                view: view.view,
                number,
            }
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
        Ok((done, seen.to_owned(), view))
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
        if submitting && let Some(draft) = &self.draft {
            match draft.recheck(controls).await {
                Ok(true) => {
                    early = Early {
                        planned: early.planned,
                        ..Default::default()
                    }
                }
                Ok(false) => (),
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
            }
        }
        let marker = match &task {
            Task::Send => "receipts",
            Task::Click(name) if is_submission(name) && step.is_none() => "receipts",
            _ => step.map_or("", |b| b.contains.as_str()),
        };
        let mut prior = if submitting || !marker.is_empty() {
            let observed = match early
                .view
                .take()
                .filter(|(_, at)| early.fresh && at.elapsed() < VIEW_FOR)
            {
                Some((v, _)) => Some(v),

                None if submitting => {
                    let owner = self
                        .draft
                        .as_ref()
                        .and_then(|d| d.owner(controls.world().as_deref()));
                    submission_view(controls, owner).await
                }
                None => self.inspect(controls).await,
            };
            let Some(view) = observed else {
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
                    fresh: true,
                    risk: early.risk,
                    global: early.global,
                    planned: early.planned,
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
                    Ok((done, ref seen, _))
                        if !is_submission(seen)
                            && done.outcome == Outcome::Changed
                            && marker.is_empty() =>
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
                    Ok((done, seen, pressed)) => {
                        // If a scoped miss widened the search, it is the
                        // actual ticket's view that precedes this change.
                        if prior.is_some() {
                            prior = Some(pressed);
                        }
                        (Ok(done), Some(seen))
                    }
                    Err(failure) => {
                        let (line, done) = *failure;
                        return self.finish(controls, &task, trace, line, done, None, started);
                    }
                }
            }
            Task::Send => {
                match self
                    .click(controls, "send", words, early, speech, &mut trace, true)
                    .await
                {
                    Ok((done, seen, pressed)) => {
                        // If a scoped miss widened the search, it is the
                        // actual ticket's view that precedes this change.
                        if prior.is_some() {
                            prior = Some(pressed);
                        }
                        (Ok(done), Some(seen))
                    }
                    Err(failure) => {
                        let (line, done) = *failure;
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
                let near = match step.and_then(|s| s.binding.as_ref()) {
                    Some(snapshot::Binding::Address) => Some("address"),
                    Some(snapshot::Binding::PlanTurn) => Some("message"),
                    _ if self.draft.is_some() => Some("draft"),
                    _ => None,
                };
                if let Request::Type(_, into) = &request
                    && let Err(line) = work::field_near(controls, into.as_deref(), near).await
                {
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
        // A button changing is insufficient evidence of a payment or deletion.
        if matches!(&task,Task::Click(label) if consequence(label).is_some()) {
            trace.visible_delivery = false;
        }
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
        if let Task::Find(query) = task {
            self.search = controls.world().and_then(|d| {
                (trace.completed() && trace.count > 0).then_some(gestures::Search {
                    query: query.clone(),
                    surface: d.focused?,
                    generation: d.generation,
                    epoch: d.epoch,
                })
            });
        }
        let before = std::mem::take(&mut self.before_edit);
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
                        draft.window = draft.owner(controls.world().as_deref());
                        draft.before = before;
                        draft
                    })
            }
            Task::Find(_) | Task::Window(_) | Task::Launch(_) => self.draft.take(),
            _ => None,
        };
        self.readback = match task {
            Task::Type(text)
                if trace.outcome == Some(Outcome::Verified) && effect != Some(false) =>
            {
                Some(fingerprint(&text.0))
            }
            Task::Find(_) | Task::Window(_) | Task::Launch(_) => self.readback,
            _ => None,
        };
        trace.effect = effect;
        trace.bubbles = std::mem::take(&mut self.bubbles);
        trace.said = line.clone();
        (Reply::result(line, std::slice::from_ref(&trace)), trace)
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
                | "applications" | "drag" | "note" | "check" => true,
                "scroll" => trace.count != 0,
                _ => false,
            };
        // Only proof may mark an ordinary action as visibly delivered.
        // Never infer this from an input timestamp or from a failure line.
        let delivered = trace.visible_delivery && trace.outcome == Some(Outcome::Unverified);
        if !visible && !delivered && !trace.said.is_empty() {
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

/// A measured colour or position can name a control even when
/// none of the words are present in its caption. A similar spelling
/// alone must not turn a named control into a visual description.
fn visual_reference(view: &View, label: &str) -> bool {
    let words = normal(label);
    describe::candidates(view, label).iter().any(|c| {
        words.split_whitespace().any(|word| {
            word == c.colour
                || (matches!(
                    word,
                    "left"
                        | "right"
                        | "top"
                        | "bottom"
                        | "middle"
                        | "center"
                        | "last"
                        | "first"
                        | "second"
                        | "third"
                        | "beside"
                ) && !c.position.is_empty())
        })
    })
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

fn is_submission(label: &str) -> bool {
    consequences(&normal(label)).any(|kind| kind == "send")
}

/// What a control's own label says it would do, when that is a consequence
/// to verify. The operator's instruction stays separate from the label.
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
    let mut exact = locate::locate(view, label).numbers;
    if locate::dismissal(label)
        && let Some(dialog) = locate::in_front(&view.windows)
    {
        exact.retain(|n| {
            view.labels
                .iter()
                .any(|l| l.number == *n && locate::dismissive(&l.words).is_some())
                && view
                    .controls
                    .iter()
                    .any(|c| c.number == *n && c.window == Some(dialog.id))
        });
    }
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

pub(super) fn strip_address(words: &str) -> String {
    static ADDRESS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^\s*(?:(?:hey|okay|ok)\W+)?ghost\b\W*").unwrap()
    });
    ADDRESS.replace(words, "").into_owned()
}

/// The most the session waits for the desktop model at its start.
const READY: Duration = Duration::from_secs(5);

/// What the end-to-end proof's recognizer heard, for its failure ledger:
/// fixture speech in a test build only.
#[cfg(test)]
pub(super) static HEARD: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub(super) const PAUSED: &str =
    "Paused. I'll listen only for \u{201c}Ghost, I\u{2019}m back\u{201d}.";
pub(super) const RESUMED: &str = "I'm back. Listening.";
pub(super) const MIC_OFF: &str = "Microphone off. I can't hear you until it is turned back on. To pause instead, say \u{201c}stop listening\u{201d}.";

/// What the drawn state says while the loop waits for the next words.
fn idle(mode: &Mode, writing: bool) -> State {
    match mode {
        Mode::Paused => State::Paused,
        _ if writing => State::Writing,
        _ => State::Listening,
    }
}

/// The loop owns the microphone only while it runs: on any way out the mark
/// stops saying Listening, and the pause's hold on debug lines is let go.
struct Leaving<'a> {
    mark: Arc<crate::desktop::state::Mark>,
    d: &'a Daemon,
    lost: bool,
}

impl Drop for Leaving<'_> {
    fn drop(&mut self) {
        ghost_voice::debug::withhold(false);
        self.mark.set(if self.d.mic.is_off() {
            State::MicOff
        } else if self.lost {
            State::NoMic
        } else {
            State::Away
        });
    }
}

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
    // The trial trace records every seat request while its switch is on.
    let rec = desk.trial.clone();
    // Leaving desktop mode closes nothing half-said into the trace.
    let _close = rec.closing();
    let mut traced;
    let controls: &mut dyn Controls = if rec.enabled() {
        traced = trace::Traced {
            inner: controls,
            rec: rec.clone(),
        };
        &mut traced
    } else {
        controls
    };
    let mut switch = tokio::time::interval(Duration::from_secs(2));
    switch.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // The microphone can be turned off from elsewhere (the tray, a command):
    // look once a second so the mark never says Listening on a closed mic.
    let mut mic = tokio::time::interval(Duration::from_secs(1));
    mic.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mark = desk.state.clone();
    let mut leaving = Leaving {
        mark: mark.clone(),
        d,
        lost: false,
    };
    // Only speech that began after Ghost came back from a pause is eligible.
    let mut resumed_at: Option<Instant> = None;
    ghost_voice::debug::withhold(*mode == Mode::Paused);
    // Words said while Ghost gets ready are held, not lost: not Listening yet.
    mark.set(if *mode == Mode::Paused {
        State::Paused
    } else {
        State::Starting
    });
    desk.warm(controls).await;
    // A trace already on is followed from the first word, not the first tick.
    if rec.enabled() {
        follow(desk, controls).await;
    }
    // The first request needs the desktop model (focus, a text field). In
    // Ghost's session the seat worker starts now, not on that request.
    let _ = controls.ready(READY).await;
    let mut last: Option<(u64, u32)> = None;
    let mut deferred = std::collections::VecDeque::from_iter(desk.opening_answer.take());
    let mut recording = None;
    let mut answers = answers::Session::default();
    let mut moved_at = None;
    // No prior session may leave an actionable consent or draft.
    desk.passage = None;
    desk.pending = None;
    desk.readback = None;
    desk.draft = None;
    desk.before_edit.clear();
    desk.early = Early::default();
    // Speech has begun and its words are not final yet.
    let mut hearing = false;
    loop {
        let writing = recording.is_some() || desk.passage.is_some();
        mark.set(match idle(mode, writing) {
            State::Listening if hearing => State::Hearing,
            state => state,
        });
        let mut heard = tokio::select! {
            biased;
            u = async {
                match deferred.pop_front(){
                    Some(next)=>Some(next),
                    None=>rx.recv().await,
                }
            } => match u {
                Some(u) => u,
                None => {
                    // The capture stream ended under the loop: the
                    // microphone is lost, not listening.
                    leaving.lost = true;
                    return None;
                }
            },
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
                if newest.as_ref().is_some_and(|p| !p.is_final) {
                    hearing = true;
                    mark.set(if recording.is_some() || desk.passage.is_some() {
                        State::Writing
                    } else {
                        State::Hearing
                    });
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
                    } else if !desk.passage_partial(controls,&p.stable_text(),&p.uncertain.join(" ")).await {
                        desk.prepare(controls,&p.stable_text(),u64::from(p.revision)).await;
                    }
                }
                continue;
            }
            _ = switch.tick(), if rec.enabled() => {
                follow(desk, controls).await;
                continue;
            }
            _ = mic.tick() => {
                if d.mic.is_off() || d.stop.is_cancelled() {
                    return None;
                }
                continue;
            }
            _ = tokio::time::sleep(Duration::from_millis(100)), if desk.passage.is_some() => {
                if let Some((when, reply)) = desk.retire_moved_passage(controls).await {
                    moved_at = Some(when);
                    let playback = d.stop.child_token();
                    let _cancel_on_drop = playback.clone().drop_guard();
                    let delivery = answers.deliver(reply, answers::Turn::Reply, controls, output, d, &playback);
                    answers::finish(delivery, rx, &mut deferred, Some(&playback)).await;
                }
                continue;
            }
        };
        // The segment is final: speech no longer in progress.
        hearing = false;
        // A late final from the interrupted passage remains content even
        // if it sounds like a command. Always let the local stop through.
        if moved_at.is_some_and(|when| heard.began <= when) && !hear::immediate(&heard.words) {
            continue;
        }
        if d.mic.is_off() || d.stop.is_cancelled() {
            return None;
        }
        // The pause (ADR 0082 as amended 2026-12-17): the microphone is on
        // only to hear the person come back. Decided here, on this machine;
        // nothing heard is shown, sent, traced, logged or kept, and the
        // resume utterance itself is dropped with the rest.
        if *mode == Mode::Paused {
            let mut back = crate::desktop::hold::resumes(&heard.words);
            // A bare name is deliberate only when silence follows it: the
            // recogniser splits "Ghost, read me the letter" at the comma.
            if back && crate::desktop::hold::bare_name(&heard.words) {
                back = deliberate(rx, &mut partials).await;
            }
            drop(heard);
            if back {
                *mode = Mode::Navigation;
                ghost_voice::debug::withhold(false);
                mark.set(State::Listening);
                resumed_at = Some(Instant::now());
                let playback = d.stop.child_token();
                let _cancel_on_drop = playback.clone().drop_guard();
                let delivery = answers.deliver(
                    Reply::classified(RESUMED, Kind::Receipt),
                    answers::Turn::Reply,
                    controls,
                    output,
                    d,
                    &playback,
                );
                answers::finish(delivery, rx, &mut deferred, Some(&playback)).await;
            }
            continue;
        }
        // Speech that began before Ghost came back belongs to the pause.
        if resumed_at.is_some_and(|at| heard.began < at) {
            continue;
        }
        #[cfg(test)]
        if std::env::var_os("GHOST_E2E_OUT").is_some() {
            // The proof's fixture speech only; never in a build.
            eprintln!("e2e heard: {:?}", heard.words.as_str());
            HEARD.lock().unwrap().push(heard.words.to_string());
        }
        // Nothing heard while commands are paused is kept: that is hold.
        // The switch itself is followed by the tick above, off this path.
        if rec.enabled() && *mode == Mode::Navigation {
            rec.begin(&heard, controls.world().as_deref());
        }
        // Intercept even command-shaped sentences before the router,
        // confirmation classifier, clause gatherer or a remote question.
        let mut literal_end = None;
        if *mode == Mode::Navigation && recording.is_none() {
            match journal::with_focus_traces(
                desk.traces.clone(),
                &heard,
                desk.passage_endpoint(controls, &heard),
            )
            .await
            {
                Ok(passage::Endpoint::Consumed) => {
                    desk.passage_progress(&heard, None);
                    rec.discard();
                    continue;
                }
                // Only a draft that a request ended has a trace of its own.
                Ok(passage::Endpoint::Route) if desk.decided.is_some() => {
                    desk.passage_progress(&heard, None)
                }
                Ok(passage::Endpoint::Route) => (),
                Ok(passage::Endpoint::Stop) => {
                    desk.passage_progress(&heard, None);
                    literal_end = Some(desk.stopped(controls, &heard, false));
                }
                Err(line) => {
                    desk.passage_progress(&heard, Some(line));
                    let _ = journal::compose(controls, seat::Compose::Cancel).await;
                    literal_end = Some(Reply::classified(line, Kind::Note));
                }
            }
        }
        let literal = if *mode == Mode::Navigation && literal_end.is_none() {
            match journal::with_focus_traces(
                desk.traces.clone(),
                &heard,
                desk.capture(controls, &mut recording, &heard),
            )
            .await
            {
                Some(dictation::Piece::More) => {
                    rec.discard();
                    continue;
                }
                Some(dictation::Piece::Stop) => {
                    desk.bubbles = 0;
                    literal_end = Some(desk.stopped(controls, &heard, false));
                    None
                }
                Some(dictation::Piece::End(line)) => {
                    desk.bubbles = 0;
                    literal_end = Some(Reply::classified(line, Kind::Note));
                    None
                }
                Some(dictation::Piece::Insert(task)) => Some(task),
                None => None,
            }
        } else {
            None
        };
        mark.set(if literal.is_some() {
            State::Writing
        } else {
            State::Working
        });
        let control = if literal.is_none() && literal_end.is_none() {
            answers::command(&super::normalize(&strip_address(&heard.words)))
        } else {
            None
        };
        // "Ghost, that was wrong": only while the trial trace is on. It
        // flags the request before in the trace and changes nothing else.
        if control.is_none()
            && literal.is_none()
            && literal_end.is_none()
            && *mode == Mode::Navigation
            && rec.active()
            && trace::is_flag(&super::normalize(&strip_address(&heard.words)))
        {
            let line = if rec.flag().is_some() {
                trace::FLAGGED
            } else {
                trace::NOTHING_TO_FLAG
            };
            let playback = d.stop.child_token();
            let _cancel_on_drop = playback.clone().drop_guard();
            let delivery = answers.deliver(
                Reply::classified(line, Kind::Receipt),
                answers::Turn::Reply,
                controls,
                output,
                d,
                &playback,
            );
            answers::finish(delivery, rx, &mut deferred, Some(&playback)).await;
            continue;
        }
        if matches!(control, Some(answers::Control::Dismiss)) {
            rec.route("control");
            rec.close(controls).await;
            if answers::finish(answers.dismiss(controls), rx, &mut deferred, None).await {
                desk.durations = None;
                desk.naming = None;
                desk.controls_choice = None;
                desk.app_choice = None;
            }
            continue;
        }
        let routed = route(&heard.words, None);
        if control.is_none()
            && !matches!(routed, Action::Stop(_) | Action::Quiet)
            && !answers::finish(answers.begin(controls), rx, &mut deferred, None).await
        {
            continue;
        }
        let local = matches!(
            routed,
            Action::Stop(_) | Action::Off | Action::Exit | Action::Pause
        );
        let typing = literal.is_some() || matches!(fast(&heard.words), Some(Task::Type(_)));
        desk.draft_until = desk
            .draft_until
            .filter(|until| heard.began <= *until && !local && !typing);
        let mut decision = None;
        if *mode == Mode::Navigation
            && !local
            && control.is_none()
            && literal_end.is_none()
            && literal.is_none()
            && !matches!(
                route(&heard.words, None),
                Action::Help
                    | Action::Quiet
                    | Action::Access
                    | Action::Setup
                    | Action::Memory(_)
                    | Action::Resume
            )
        {
            let next;
            (decision, next) = desk.gather(controls, &mut heard, rx, &mut partials).await;
            deferred.extend(next);
            // An explicit opener interrupts an unfinished natural request.
            // Start protecting its continuations before awaiting any work.
            if deferred
                .front()
                .is_some_and(|u| dictation::opening(&u.words).is_some())
            {
                continue;
            }
        }
        let mut stopped = None;
        let reply = match route(&heard.words, None) {
            _ if literal_end.is_some() || control.is_some() => {
                rec.route(if control.is_some() {
                    "control"
                } else {
                    "literal end"
                });
                literal_end.unwrap_or_else(|| Reply::classified("", Kind::VisibleSuccess))
            }
            Action::Stop(_) => {
                rec.route("stop");
                stopped = Some(true);
                let reply = desk.stopped(controls, &heard, false);
                if let Some(b) = d.late.voice_bridge.get() {
                    b.silence();
                }
                reply
            }
            Action::Exit => return None,
            Action::Off => {
                // Between requests nothing is in flight at the seat, and the
                // compositor's Stop would wipe the note drawn below.
                if d.mic.off(None).is_ok() {
                    // Said where the person looks, not only by the mark: with
                    // the microphone off nothing they say reaches Ghost.
                    mark.set(State::MicOff);
                    let playback = d.stop.child_token();
                    let _cancel_on_drop = playback.clone().drop_guard();
                    let delivery = answers.deliver(
                        Reply::classified(MIC_OFF, Kind::Note),
                        answers::Turn::Reply,
                        controls,
                        output,
                        d,
                        &playback,
                    );
                    answers::finish(delivery, rx, &mut deferred, Some(&playback)).await;
                    return None;
                }
                Reply::classified("I couldn't turn off the microphone.", Kind::Note)
            }
            Action::Pause => {
                *mode = Mode::Paused;
                ghost_voice::debug::withhold(true);
                mark.set(State::Paused);
                desk.paused()
            }
            Action::Resume => {
                *mode = Mode::Navigation;
                Reply::classified("Desktop commands are on.", Kind::Receipt)
            }
            _ if *mode == Mode::Paused => {
                rec.discard();
                continue;
            }
            Action::Note(kind, first) if first.trim().is_empty() && literal.is_none() => {
                return Some(PassiveWake::Note(kind, first));
            }
            other => {
                if literal.is_none()
                    && !normal(&heard.words).starts_with("forget what ")
                    && fast(&heard.words).is_none()
                    && decision.as_ref().is_none_or(|d| d.plan.is_none())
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
                    rec.route("navigate");
                    let reply = navigate(controls, other, None).await;
                    if reply.line == super::HELP
                        && !matches!(route(&heard.words, None), Action::Help)
                    {
                        // Help would answer a different question: say what
                        // was heard instead of ending in silence.
                        rec.why(UNHEARD_WHY);
                        Reply::classified(
                            unheard::note(
                                &heard.words,
                                unheard::Unheard::Unknown,
                                controls.world(),
                            ),
                            Kind::Note,
                        )
                    } else {
                        reply
                    }
                } else {
                    rec.route(if literal.is_some() {
                        "literal"
                    } else {
                        "natural"
                    });
                    let finished = {
                        let traces = desk.traces.clone();
                        let work = async {
                            if let Some(task) = literal {
                                let (reply, trace) = desk.run(controls, task, &heard).await;
                                (reply, vec![trace])
                            } else {
                                desk.execute(controls, &heard, decision).await
                            }
                        };
                        let work = journal::with_focus_traces(traces, &heard, work);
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
                                        deferred.clear();
                                        deferred.push_back(u);
                                        break Err(None);
                                    }
                                    if !matches!(route(&u.words,None),Action::Stop(_)|Action::Pause) {
                                        deferred.push_back(u);
                                        continue;
                                    }
                                    // A Stop during input bypasses the outer receive
                                    // loop. Preserve the heard words for the proof.
                                    #[cfg(test)]
                                    if std::env::var_os("GHOST_E2E_OUT").is_some() {
                                        HEARD.lock().unwrap().push(u.words.to_string());
                                    }
                                    if matches!(route(&u.words,None),Action::Stop(_)|Action::Pause){break Err(Some(u));}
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
                        Err(None) => {
                            stopped = Some(false);
                            desk.stopped(controls, &heard, true)
                        }
                        Err(Some(stop)) => {
                            stopped = Some(true);
                            deferred.clear();
                            let mut reply = desk.stopped(controls, &stop, true);
                            if let Some(b) = d.late.voice_bridge.get() {
                                b.silence();
                            }
                            if matches!(route(&stop.words, None), Action::Pause) {
                                // Paused in the middle of the work: cancelled
                                // as Stop cancels it, then on hold.
                                *mode = Mode::Paused;
                                ghost_voice::debug::withhold(true);
                                mark.set(State::Paused);
                                reply.line = format!("{} {PAUSED}", reply.line);
                            }
                            reply
                        }
                    }
                }
            }
        };
        let turn = if let Some(receipt) = stopped {
            answers.stopped(receipt);
            answers::Turn::Stopped
        } else if let Some(control) = control {
            answers::Turn::Control(control)
        } else {
            answers::Turn::Reply
        };
        rec.shown(&reply);
        let playback = d.stop.child_token();
        let _cancel_on_drop = playback.clone().drop_guard();
        let delivery = answers.deliver(reply, turn, controls, output, d, &playback);
        answers::finish(delivery, rx, &mut deferred, Some(&playback)).await;
        // Written behind the answer, by the trace's own thread.
        rec.close(controls).await;
    }
}

/// Follow the operator's trace switch; draw a short receipt when it turns on.
async fn follow(desk: &mut Desk, controls: &mut dyn Controls) {
    if desk.trial.poll(&mut desk.traces) == crate::desktop::trial::Change::TurnedOn {
        let _ = controls
            .seat(Request::Answer(answers::Drawing::Show {
                kind: world::DrawnKind::Receipt,
                text: trace::TRACE_ON.into(),
                geometry: Vec::new(),
                lifetime_ms: 3000,
            }))
            .await;
    }
}

/// While paused, after a bare name: is it followed by silence? Speech that
/// starts within [`hold::BARE_QUIET`] means the name began a sentence, so
/// Ghost stays paused and that speech is dropped with the name, whole.
async fn deliberate(
    rx: &mut mpsc::Receiver<Utterance>,
    partials: &mut Option<PartialWatch>,
) -> bool {
    use crate::desktop::hold::BARE_QUIET;
    let onset = async {
        match partials.as_mut() {
            // New speech, not the closing event of the name's own segment.
            Some(w) => loop {
                if w.changed().await.is_err() {
                    return std::future::pending().await;
                }
                if w.borrow_and_update().as_ref().is_some_and(|p| !p.is_final) {
                    return;
                }
            },
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        biased;
        _ = tokio::time::sleep(BARE_QUIET) => true,
        _ = onset => {
            // The rest of the sentence: wait for its words and drop them.
            let _ = tokio::time::timeout(Duration::from_secs(15), rx.recv()).await;
            false
        }
        next = rx.recv() => {
            drop(next);
            false
        }
    }
}

/// The old parser intentionally accepts a long tail after open/write.
/// Keep direct commands fast, but a named draft is not a focused write,
/// and a visible page or new draft is not an installed application.
fn fast(words: &str) -> Option<Task> {
    let plain = strip_address(words);
    let lower = plain.to_ascii_lowercase();
    if let Some(value) = lower.strip_prefix("jot down ") {
        let text = plain[plain.len() - value.len()..].trim();
        return (!text.is_empty() && !text.chars().any(char::is_control))
            .then(|| Task::Type(seat::TypedText(text.into())));
    }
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

/// A draft is bound to one editor. Search that window before widening
/// the optical scope. Even in a global view only the owning window's
/// button can satisfy Draft::bound and the worker's ClickIf check.
async fn submission_view(controls: &mut dyn Controls, owner: Option<u64>) -> Option<View> {
    let mut last = None;
    for request in owner
        .map(Request::LookWindow)
        .into_iter()
        .chain([Request::LookFocused, Request::Look])
    {
        if let Some(SeatReply::Look(Some(view))) = controls.seat(request).await {
            if view.labels.iter().any(|l| {
                is_submission(&l.words)
                    && owner.is_none_or(|id| {
                        view.controls
                            .iter()
                            .find(|c| c.number == l.number)
                            .and_then(|c| c.window)
                            .is_none_or(|window| window == id)
                    })
            }) {
                return Some(view);
            }
            last = Some(view);
        }
    }
    last
}

// A missing snapshot is normal during startup. Optical observations
// start at the smallest available scope. Only a miss, unavailable
// focused view or explicit desktop-wide search warrants a global read.
async fn observe(controls: &mut dyn Controls, scope: Scope) -> Option<View> {
    let request = match scope {
        Scope::Desktop => {
            if let Some(d) = snapshot::get(controls).await {
                return Some(snapshot::view(&d));
            }
            Request::Look
        }
        Scope::Focused => Request::LookFocused,
        Scope::Window(id) => Request::LookWindow(id),
        Scope::AcrossWindows => Request::Look,
    };
    match controls.seat(request).await {
        Some(SeatReply::Look(Some(v))) => Some(v),
        _ if matches!(scope, Scope::Focused | Scope::Window(_)) => {
            if matches!(scope, Scope::Window(_))
                && let Some(SeatReply::Look(Some(v))) = controls.seat(Request::LookFocused).await
            {
                return Some(v);
            }
            match controls.seat(Request::Look).await {
                Some(SeatReply::Look(view)) => view,
                _ => None,
            }
        }
        _ => None,
    }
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
            if questions.contains_key("intent") {
                let mut result = fixture_intent(&state, &questions)?;
                if let Some((risk, p)) = self.0 {
                    result["answers"]["risk"] = json!({"type":"choice","choice":risk,"confidence":p,"probabilities":{risk:p}});
                }
                return Ok(result);
            }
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
        pub(super) desktop: Option<Arc<world::Desktop>>,
        pub(super) inspected: Vec<Scope>,
        pub(super) cancels: usize,
        pub(super) label: String,
        memory: Option<crate::desktop::memory::Memory>,
        pub(super) typed: Vec<String>,
        pub(super) dialog: Option<Arc<world::Desktop>>,
        pub(super) submitted: Option<Arc<world::Desktop>>,
        pub(super) inputs: usize,
        pub(super) keys: Vec<(u64, world::Chord)>,
        received: Vec<seat::Typed>,
        hang: bool,
        pub(super) looks: usize,
        pub(super) presses: Arc<Mutex<Vec<(u64, u64)>>>,
        /// Every answer drawn, as its kind and words.
        pub(super) drawn: Vec<(world::DrawnKind, String)>,
    }

    #[async_trait]
    impl Controls for Seat {
        fn world(&self) -> Option<Arc<world::Desktop>> {
            self.desktop.clone()
        }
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
            // The trial trace's question at a request's end: a safe moment.
            if matches!(request, Request::TraceMoment) {
                return Some(SeatReply::Done(Done::refused(Outcome::Verified)));
            }
            if let Request::Keys {
                window: seat::WindowTarget::Id(id),
                chord,
            } = &request
            {
                self.keys.push((*id, *chord));
                if *chord == world::Chord::Submit && self.submitted.is_some() {
                    self.desktop = self.submitted.take();
                }
                if matches!(chord, world::Chord::Save | world::Chord::SaveAs)
                    && self.dialog.is_some()
                {
                    self.desktop = self.dialog.take();
                }
            }
            if matches!(request, Request::Desktop) {
                return Some(SeatReply::Desktop(None));
            }
            if let Request::Answer(answers::Drawing::Show { kind, text, .. }) = &request {
                self.drawn.push((*kind, text.clone()));
            }
            if matches!(request, Request::Answer(_)) {
                return Some(SeatReply::Done(Done::refused(Outcome::Verified)));
            }
            match request {
                Request::Look => self.inspected.push(Scope::AcrossWindows),
                Request::LookFocused => self.inspected.push(Scope::Focused),
                Request::LookWindow(id) => self.inspected.push(Scope::Window(id)),
                Request::ActionView(_) => self.inspected.push(Scope::Focused),
                _ => {}
            }
            if !matches!(
                request,
                Request::Look
                    | Request::LookFocused
                    | Request::LookWindow(_)
                    | Request::ActionView(_)
                    | Request::FieldHolds(_)
                    | Request::Bubble(_)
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
                    Request::Look | Request::LookFocused | Request::LookWindow(_) => {
                        self.looks += 1
                    }
                    Request::ActionView(_)
                    | Request::Find(_)
                    | Request::FindNext(_)
                    | Request::Scroll(_)
                    | Request::ManageWindow(_)
                    | Request::Keys { .. }
                    | Request::Compose(_)
                    | Request::FieldHolds(_)
                    | Request::Open(_)
                    | Request::FocusField { .. } => {}
                    other => panic!("Unexpected request {other:?}"),
                }
                return reply;
            }
            Some(match request {
                Request::Look | Request::LookFocused | Request::LookWindow(_) => {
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

    /// Turn the trial trace on for `desk` under `home`; the closure reads the
    /// records back once the session is over.
    pub(super) fn record_requests(
        desk: &mut Desk,
        home: &std::path::Path,
    ) -> impl FnOnce() -> Vec<Value> + use<> {
        use crate::desktop::trial::{self, Trial};
        let root = home.join("state").join(trial::DIR);
        let mut id = trial::SessionId::of(std::process::id()).unwrap();
        id.started = chrono::Utc::now() - chrono::Duration::minutes(1);
        trial::write_switch(
            &root,
            &trial::Switch {
                on_at: chrono::Utc::now(),
                max_mb: trial::DEFAULT_MAX_MB,
                session: Some(id.key()),
            },
        )
        .unwrap();
        desk.trial = trace::Recorder::with(Trial::new(root.clone(), id));
        let rec = desk.trial.clone();
        move || {
            rec.sync();
            trial::show::sessions(&root)
                .pop()
                .map(|dir| trial::show::records(&dir))
                .unwrap_or_default()
        }
    }

    /// The trial trace's verdict on a record: its stage and kind.
    pub(super) fn verdict(record: &Value) -> (&'static str, &'static str) {
        let v = crate::desktop::trial::show::verdict(record);
        (v.stage, v.kind)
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

    #[tokio::test]
    async fn risk_is_recorded_without_gating_the_requested_action() {
        for (said, label, task, risk, press) in [
            (
                "click Save draft",
                "Save draft",
                Task::Click("save draft".into()),
                Some(("unknown", 0.8)),
                true,
            ),
            (
                "click Save draft",
                "Save draft",
                Task::Click("save draft".into()),
                Some(("ordinary", 0.99)),
                true,
            ),
            (
                "click Save draft",
                "Save draft",
                Task::Click("save draft".into()),
                None,
                true,
            ),
            (
                "click Save draft",
                "Save draft",
                Task::Click("save draft".into()),
                Some(("send", 0.6)),
                true,
            ),
            (
                "click Save draft",
                "Save draft",
                Task::Click("save draft".into()),
                Some(("credentials", 0.9)),
                true,
            ),
            (
                "click Save draft",
                "Save draft",
                Task::Click("save draft".into()),
                Some(("send", 0.45)),
                true,
            ),
            (
                "click Delete account",
                "Delete account",
                Task::Click("delete account".into()),
                Some(("unknown", 0.8)),
                true,
            ),
            (
                "press the Pay now button",
                "Pay now",
                Task::Click("pay now".into()),
                Some(("ordinary", 0.99)),
                true,
            ),
            // A pointed reference binds only to what the pointer marks; with
            // nothing marked it is refused before any consequence is asked.
            (
                "click this",
                "this",
                Task::Click("this".into()),
                Some(("ordinary", 0.99)),
                false,
            ),
            ("send it", "Send", Task::Send, Some(("send", 0.99)), true),
            ("send it", "Send", Task::Send, Some(("unknown", 0.8)), true),
            ("send it", "Send", Task::Send, Some(("delete", 0.9)), true),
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
            assert_eq!(
                presses.lock().unwrap().len(),
                usize::from(press),
                "{case} {}",
                reply.line
            );
            assert!(!reply.line.contains("Say yes"), "{case}");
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
    async fn a_queue_rebinds_and_drops_the_suffix_on_failure() {
        for (words, actions, deleting) in [
            ("Click Review. Then click Review.", 2, false),
            ("Click Missing. Then click Review.", 0, false),
            (
                "Click Review. Then click Missing. Then click Review.",
                1,
                false,
            ),
            ("Click Place order. Stop before ordering.", 0, false),
            ("Click Delete. Then click Delete.", 2, true),
        ] {
            let presses = Arc::new(Mutex::new(Vec::new()));
            let label = if deleting {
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
