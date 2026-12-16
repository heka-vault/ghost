//! A spoken request on Ghost's own session, the whole loop: hear (partial
//! words and the final), decide (Jev through `desktop::decide`), see (the
//! seat worker's evidence map, from pixels), act (the compositor seat),
//! verify (a fresh export and Jev's effect question), say and remember.
//!
//! Local and first, before any judgment: Stop, the explicit dictation
//! openings, pause, exit. Jev answers only closed questions and is bound to
//! the observation it was asked about; an answer for another view, step or
//! revision is dropped. Nothing is dispatched before the final words.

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
/// A dictated piece that begins within this of the last one's end goes on
/// typing; a longer pause ends the dictation and the next words are a command.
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
    /// The spoken outcome was handed to the voice.
    pub feedback_ns: u64,
    /// Live dictation bubbles drawn at the pointer before the final words.
    pub bubbles: u32,
    /// Ghost's own sentence (never the operator's words).
    pub said: String,
}

/// What was prepared from the newest read while the person was speaking.
#[derive(Default)]
struct Early {
    view: Option<(View, Instant)>,
    /// The words a target was prepared for, the view and Jev's number.
    target: Option<(String, u64, u64)>,
    speech: Option<(String, Answer, u64)>,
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
    /// After a bare "write this" or dictation opening: the next utterance,
    /// until this moment, is literal text for the focused field.
    literal: Option<Instant>,
    /// The literal turn already typed a piece: the next one needs a space.
    continuing: bool,
    /// A click Ghost held because Jev could not call it ordinary, and until
    /// when the operator's spoken yes may confirm it.
    held: Option<(Task, Instant)>,
    /// The operator confirmed this click by voice: no consequences gate.
    confirmed: bool,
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
            literal: None,
            continuing: false,
            held: None,
            confirmed: false,
        }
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
    async fn warm(&mut self, controls: &mut dyn Controls) {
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
        // Dictation: the words so far, in a bubble at the pointer.
        let literal = self.literal.is_some_and(|until| Instant::now() < until);
        if literal && words.is_empty() {
            // The person started speaking into the literal turn: show that
            // Ghost is taking it down, at the pointer, at once.
            if let Some(SeatReply::Done(d)) = controls
                .seat(Request::Bubble(Some(seat::TypedText("…".into()))))
                .await
                && d.outcome == Outcome::Verified
            {
                self.bubbles += 1;
            }
            self.bubbling = true;
            return;
        }
        let typed = if literal {
            seat::literal(words).map(Task::Type)
        } else {
            seat_task(words)
        };
        if let Some(Task::Type(text)) = typed {
            if let Some(SeatReply::Done(d)) = controls.seat(Request::Bubble(Some(text))).await
                && d.outcome == Outcome::Verified
            {
                self.bubbles += 1;
            }
            self.bubbling = true;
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
        let (candidates, exact) = choices(view, &label);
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
    ) -> Result<Done, Box<(String, Option<Done>)>> {
        let looked = early.fresh;
        let fresh = early.view.filter(|(_, at)| at.elapsed() < VIEW_FOR);
        trace.early_view = fresh.is_some() && !looked;
        let view = match fresh {
            Some((v, _)) => Some(v),
            None => match controls.seat(Request::Look).await {
                Some(SeatReply::Look(v)) => v,
                _ => None,
            },
        };
        let Some(view) = view else {
            return Err(Box::new(("I can't see the screen right now.".into(), None)));
        };
        trace.view_ns = view.ready_ns;
        let (candidates, exact) = choices(&view, label);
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
        if exact.is_empty() && std::env::var_os("GHOST_E2E_OUT").is_some() {
            let seen: Vec<&str> = view.labels.iter().map(|l| l.words.as_str()).collect();
            eprintln!("e2e labels: {seen:?}");
        }
        match exact.len() {
            0 => return Err(Box::new((format!("I don't see {label}."), refused()))),
            1 => {}
            n => {
                let line = format!("I see {n} called {label}. Say which one.");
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
        let action = format!("click {label}");
        let prepared = early
            .target
            .filter(|(l, v, n)| *l == normal(label) && *v == view.view && *n == number);
        trace.early_target = prepared.is_some();
        // A confirming yes was judged already; it is not a request to ask about.
        let need_speech = speech.is_none() && !self.confirmed;
        let target_q = async {
            if prepared.is_some() {
                return (Some(Answer::Target(number)), now_ns());
            }
            let q = Question::Target {
                reference: label,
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
        trace.jev_target_ns = target.1;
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
        if self.jev.is_some() {
            if target.0 != Some(Answer::Target(number)) {
                let line = format!("I couldn't be sure which {label}. Say it again.");
                return Err(Box::new((line, refused())));
            }
            // Uncertain or consequential: hold input and settle it by voice.
            // The operator's own yes (local classifier, negation guarded)
            // confirms this one press; nothing is pressed meanwhile.
            let task = if sending {
                Task::Send
            } else {
                Task::Click(label.to_owned())
            };
            match risk.0 {
                _ if self.confirmed => {}
                Some(Answer::Risk(decide::Risk::Ordinary)) => {}
                // The operator said send: that plainly asks for this press.
                Some(Answer::Risk(decide::Risk::Send)) if sending => {}
                Some(Answer::Risk(r)) => {
                    let what = format!("{r:?}").to_lowercase();
                    self.held = Some((task, Instant::now() + HOLD));
                    let line = format!("{label} looks like it would {what}. Say yes to do it.");
                    return Err(Box::new((line, refused())));
                }
                _ => {
                    self.held = Some((task, Instant::now() + HOLD));
                    let line = format!("I'm not sure what {label} does. Say yes to click it.");
                    return Err(Box::new((line, refused())));
                }
            }
        }
        let done = act(
            controls,
            Request::Click {
                view: view.view,
                number,
            },
        )
        .await;
        #[cfg(test)]
        if std::env::var_os("GHOST_E2E_OUT").is_some() {
            eprintln!(
                "e2e click attempt on view {}: {:?}",
                view.view, done.outcome
            );
        }
        Ok(done)
    }

    /// The final words of one request: decide, act once, verify, say.
    async fn run(
        &mut self,
        controls: &mut dyn Controls,
        task: Task,
        heard: &Utterance,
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
        let (done, label) = match &task {
            Task::Click(label) => {
                let first = self
                    .click(controls, label, words, early, speech, &mut trace, false)
                    .await;
                // The view from speech onset was out of date: nothing was
                // sent, so look again and decide once more.
                let first = match first {
                    Ok(done) if done.outcome == Outcome::Changed => {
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
                    Ok(done) => (done, Some(label.clone())),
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
                    Ok(done) => (done, Some("Send".into())),
                    Err(held) => {
                        let (line, done) = *held;
                        return self.finish(controls, &task, trace, line, done, None, started);
                    }
                }
            }
            Task::Type(text) => (act(controls, Request::Type(text.clone())).await, None),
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
        // Jev's effect question on the two crops the worker took of the
        // same rectangle, before and after. Bound to this step.
        let crops = done.crops.as_ref().and_then(seat::Crops::decode);
        let judged = matches!(done.outcome, Outcome::Verified | Outcome::Unverified);
        let effect = match crops {
            Some((before, after)) if judged => {
                let expectation = expectation(&task, label.as_deref());
                let b = self.observation(1, 0);
                let a = self.observation(2, 0);
                let question = Question::Effect {
                    expectation: &expectation,
                    before: Crop {
                        observation: b,
                        privacy: Privacy::Clear,
                        png: &before,
                    },
                    after: Crop {
                        observation: a,
                        privacy: Privacy::Clear,
                        png: &after,
                    },
                };
                let answer = self.ask(a, question, Privacy::Clear).await;
                trace.jev_effect_ns = now_ns();
                trace.jev.push(format!("effect={answer:?}"));
                match answer {
                    Some(Answer::Effect(decide::Effect::Observed)) => Some(true),
                    Some(Answer::Effect(decide::Effect::Absent)) => Some(false),
                    _ => None,
                }
            }
            _ => None,
        };
        if std::mem::take(&mut self.bubbling) {
            let _ = controls.seat(Request::Bubble(None)).await;
        }
        let line = spoken(&task, label.as_deref(), &done, effect);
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
            trace.outcome = Some(done.outcome);
            trace.count = done.count;
            let t = done.times;
            trace.evidence_ns = t.evidence_ns;
            trace.permit_ns = t.permit_ns;
            trace.motion_ns = t.motion_ns;
            trace.input_ns = t.input_ns;
            trace.fresh_ns = t.fresh_ns;
            trace.verified_ns = t.verified_ns;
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
        trace.effect = effect;
        trace.bubbles = std::mem::take(&mut self.bubbles);
        trace.said = line.clone();
        (Reply::say(line), trace)
    }
}

async fn act(controls: &mut dyn Controls, request: Request) -> Done {
    match controls.seat(request).await {
        Some(SeatReply::Done(done)) => done,
        _ => Done::refused(Outcome::Unavailable),
    }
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

fn expectation(task: &Task, label: Option<&str>) -> String {
    match task {
        Task::Click(_) => format!(
            "the {} control was pressed and the window responded",
            label.unwrap_or("named")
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
fn spoken(task: &Task, label: Option<&str>, done: &Done, effect: Option<bool>) -> String {
    let seen = done.outcome == Outcome::Verified && effect != Some(false);
    match done.outcome {
        Outcome::Verified | Outcome::Unverified if !seen => match task {
            Task::Click(l) => format!("I clicked {l}, but I couldn't see it change."),
            Task::Type(_) => {
                "I typed it, but I couldn't confirm it landed. Check the field.".into()
            }
            Task::Window(_) => "I asked for that, but the window didn't end up there.".into(),
            Task::Launch(n) => format!("I asked to open {n}, but no window appeared yet."),
            Task::Find(w) => format!("I don't see {w} on screen."),
            Task::Send => {
                "I pressed Send, but I couldn't see it go. Check before sending again.".into()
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
        Outcome::Changed => "The screen changed before I could act. Say it again.".into(),
        Outcome::Refused => match task {
            Task::Type(_) => "There's no text field in focus.".into(),
            Task::Launch(n) => format!("I don't know an app called {n}."),
            Task::Window(_) => "There's no window in focus.".into(),
            _ => format!(
                "I couldn't do that{}.",
                label.map(|l| format!(" with {l}")).unwrap_or_default()
            ),
        },
        Outcome::Unavailable => "The desktop session isn't available.".into(),
        Outcome::Uncertain => "I'm not sure that went through. Check before trying again.".into(),
    }
}

/// Lowercase words only, for comparing a spoken name with screen text.
fn normal(s: &str) -> String {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Up to sixteen numbered labels for Jev (the exact ones first, then those
/// sharing a word), and the numbers whose label equals the spoken name.
fn choices(view: &View, label: &str) -> (Vec<(u64, String)>, Vec<u64>) {
    let wanted = normal(label);
    let exact: Vec<u64> = view
        .labels
        .iter()
        .filter(|l| normal(&l.words) == wanted)
        .map(|l| l.number)
        .collect();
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

fn mono(at: Instant) -> u64 {
    now_ns().saturating_sub(at.elapsed().as_nanos() as u64)
}

/// The seat's reading of final words: the local controls first (route),
/// then the seat's operations for the families it owns here.
pub(super) fn seat_task(words: &str) -> Option<Task> {
    // "Write this." with the recognizer's punctuation after the opening:
    // the rest is literal text, whatever it says.
    let plain = strip_address(words);
    // A dictation opening ("write this down for me", "take a note") first.
    if let Some((_, rest)) = ghost_voice::wakeword::dictation_opening(&plain) {
        return seat::literal(rest).map(Task::Type);
    }
    let lower = plain.to_lowercase();
    for opening in ["write this", "type this"] {
        if let Some(rest) = lower.strip_prefix(opening)
            && rest.starts_with(['.', ',', ':', ';', ' '])
        {
            let text = plain[opening.len()..].trim_start_matches(['.', ',', ':', ';', ' ']);
            return seat::literal(text).map(Task::Type);
        }
    }
    match route(words, None) {
        // In Ghost's session a dictation opening with words types them into
        // the focused field; the opening alone keeps the note flow.
        Action::Note(_, first) if !first.trim().is_empty() => seat::literal(&first).map(Task::Type),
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

/// "Write this." or "Write this down for me." with nothing after it.
fn is_bare_opening(words: &str) -> bool {
    let plain = strip_address(words);
    if let Some((_, rest)) = ghost_voice::wakeword::dictation_opening(&plain) {
        return rest.trim().is_empty();
    }
    matches!(
        super::normalize(&plain).as_str(),
        "write this" | "type this" | "write" | "dictate"
    )
}

fn strip_address(words: &str) -> String {
    static ADDRESS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^\s*(?:(?:hey|okay|ok)\W+)?ghost\b\W*").unwrap()
    });
    ADDRESS.replace(words, "").into_owned()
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
    desk.warm(controls).await;
    let mut last: Option<(u64, u32)> = None;
    loop {
        let heard = tokio::select! {
            biased;
            u = rx.recv() => u?,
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
                    let words = if desk.literal.is_some() { p.text() } else { p.stable_text() };
                    desk.prepare(controls, &words, u64::from(p.revision)).await;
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
        }
        // The literal turn after a bare opening: these words are the text,
        // whatever they say. Only the local controls cut across it.
        // A piece that begins soon after the last one continues it: the
        // recognizer ends a segment at every sentence pause.
        let open = desk
            .literal
            .take()
            .is_some_and(|until| heard.began <= until);
        let continuing = std::mem::take(&mut desk.continuing) && open;
        let local = matches!(
            route(&heard.words, None),
            Action::Stop(_) | Action::Off | Action::Exit | Action::Pause
        );
        let literal = if open && !local {
            seat::literal(&heard.words).map(|t| {
                if continuing {
                    Task::Type(seat::TypedText(format!(" {}", t.0)))
                } else {
                    Task::Type(t)
                }
            })
        } else {
            None
        };
        if literal.is_none() && is_bare_opening(&heard.words) {
            desk.literal = Some(heard.endpoint + Duration::from_secs(8));
            continue;
        }
        // Whatever is typed now may go on in the next piece.
        let typing = literal.is_some() || matches!(seat_task(&heard.words), Some(Task::Type(_)));
        if typing && !local {
            desk.literal = Some(heard.endpoint + CONTINUE);
            desk.continuing = true;
        }
        // A held click: the operator's own yes presses it once; anything
        // else lets it go.
        if let Some((task, until)) = desk.held.take()
            && Instant::now() < until
        {
            use ghost_core::confirmation::{Verdict, classify_confirmation};
            match classify_confirmation(&heard.words) {
                Verdict::Affirmative => {
                    desk.confirmed = true;
                    let (reply, mut trace) = desk.run(controls, task, &heard).await;
                    if !reply.line.is_empty() {
                        trace.feedback_ns = now_ns();
                        let cancel = d.stop.child_token();
                        output.say(&reply.line, d, &cancel).await;
                    }
                    if let Some(t) = &desk.traces {
                        let _ = t.send(trace);
                    }
                    continue;
                }
                Verdict::Negative => {
                    let cancel = d.stop.child_token();
                    output.say("Okay, I left it.", d, &cancel).await;
                    continue;
                }
                _ => {}
            }
        }
        let reply = match route(&heard.words, None) {
            _ if literal.is_some() => {
                let task = literal.unwrap();
                let (reply, mut trace) = desk.run(controls, task, &heard).await;
                if !reply.line.is_empty() {
                    trace.feedback_ns = now_ns();
                    let cancel = d.stop.child_token();
                    output.say(&reply.line, d, &cancel).await;
                }
                if let Some(t) = &desk.traces {
                    let _ = t.send(trace);
                }
                continue;
            }
            Action::Stop(_) => {
                controls.cancel();
                desk.early = Early::default();
                if let Some(b) = d.late.voice_bridge.get() {
                    b.silence();
                }
                continue;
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
            Action::Note(kind, first) if first.trim().is_empty() => {
                return Some(PassiveWake::Note(kind, first));
            }
            other => match seat_task(&heard.words) {
                Some(task) => {
                    // Stop still wins while the seat works.
                    let finished = {
                        let work = desk.run(controls, task, &heard);
                        tokio::pin!(work);
                        loop {
                            tokio::select! {
                                biased;
                                u = rx.recv() => {
                                    let u = u?;
                                    if matches!(route(&u.words, None), Action::Stop(_)) {
                                        break None;
                                    }
                                }
                                r = &mut work => break Some(r),
                            }
                        }
                    };
                    let Some((reply, mut trace)) = finished else {
                        controls.cancel();
                        desk.early = Early::default();
                        continue;
                    };
                    if !reply.line.is_empty() {
                        trace.feedback_ns = now_ns();
                        let cancel = d.stop.child_token();
                        output.say(&reply.line, d, &cancel).await;
                    }
                    if let Some(t) = &desk.traces {
                        let _ = t.send(trace);
                    }
                    continue;
                }
                None => navigate(controls, other, None).await,
            },
        };
        if !reply.line.is_empty() {
            let cancel = d.stop.child_token();
            output.say(&reply.line, d, &cancel).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_opening_makes_the_next_utterance_literal() {
        for (said, bare) in [
            ("Write this.", true),
            ("Write this down for me.", true),
            ("Ghost, take a note.", true),
            ("Write this. Hello", false),
            ("Click write this", false),
        ] {
            assert_eq!(is_bare_opening(said), bare, "said {said:?}");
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
}
