//! The trial trace's hooks in Ghost's own session (`desktop::trial`): one
//! record per request the listen loop takes, filled in as it goes and handed
//! to the trace's writer thread once the answer has been delivered.
//!
//! Inert unless the operator's switch is on: every hook first takes a lock
//! and finds no draft. Nothing here changes what Ghost hears, decides, sees
//! or does; the wrapper below passes every call through unchanged.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::{Value, json};

use super::super::{Controls, Reply, modules};
use super::Trace;
use crate::desktop::output::Kind;
use crate::desktop::seat::{self, Reply as SeatReply, Request, now_ns};
use crate::desktop::trial::{self, Change, Draft, Segment, Trial};
use crate::desktop::{
    atspi, browser, edit, hands, memory, notes, overlay, pointer, portal, reader, shell, terminal,
    windows, world,
};
use crate::wake::Utterance;

/// How many words of a look a record keeps: enough to see what Ghost read.
const WORDS: usize = 64;
/// Looks taken while the person was still speaking, kept for the next record.
const EARLY: usize = 4;

#[derive(Clone, Default)]
pub(crate) struct Recorder(Arc<Mutex<Inner>>);

#[derive(Default)]
struct Inner {
    trial: Option<Trial>,
    draft: Option<Draft>,
    early: VecDeque<Value>,
    /// The desk's trace channel while the trace borrows it, and the rig's
    /// (if any), which still gets every trace.
    rx: Option<tokio::sync::mpsc::UnboundedReceiver<Trace>>,
    forward: Option<tokio::sync::mpsc::UnboundedSender<Trace>>,
    /// A request to the seat was dropped before it was answered (Stop, an
    /// opener): the worker may still be finishing it, markers included.
    abandoned: bool,
    /// Records finished while a seat request was cut off: written only once
    /// the worker has answered a later request (it answers in order), so a
    /// marker it writes for the cut-off one is on disk before the record.
    held: Vec<Draft>,
    /// The request finished last is the newest held one (else it was written).
    last_held: bool,
}

/// How long the end of a request waits for the worker's word on its moment.
const MOMENT: std::time::Duration = std::time::Duration::from_millis(500);

const PROTECTED_FOCUS: &str = "a password or PIN field had the keyboard";

/// The world's keyboard field is a password or PIN field.
fn protected_focus(desktop: Option<&world::Desktop>) -> bool {
    desktop
        .and_then(|d| d.field.as_ref())
        .is_some_and(|f| f.protected)
}

impl Inner {
    /// Take the traces sent so far: into the open record, and on to the rig.
    fn drain(&mut self) {
        let Some(rx) = self.rx.as_mut() else { return };
        while let Ok(t) = rx.try_recv() {
            if let Some(d) = self.draft.as_mut() {
                d.traces.push(serde_json::to_value(&t).unwrap_or_default());
            }
            if let Some(f) = &self.forward {
                let _ = f.send(t);
            }
        }
    }
}

/// The fixed phrases that flag the request before, only while the trace is on.
pub(super) fn is_flag(core: &str) -> bool {
    matches!(
        core,
        "that was wrong"
            | "that s wrong"
            | "that is wrong"
            | "mark that"
            | "mark that wrong"
            | "flag that"
    )
}

pub(super) const FLAGGED: &str = "Marked the last request as wrong.";
pub(super) const NOTHING_TO_FLAG: &str = "There's no request to mark yet.";
pub(super) const TRACE_ON: &str = "Desktop trace on.";

impl Recorder {
    /// Ghost's own session: follow the operator's switch.
    pub(crate) fn start() -> Self {
        match (trial::root(), trial::SessionId::detect()) {
            (Some(root), Some(session)) => {
                let trial = Trial::new(root, session);
                trial.announce();
                Self::with(trial)
            }
            _ => Self::default(),
        }
    }

    pub(crate) fn with(trial: Trial) -> Self {
        Self(Arc::new(Mutex::new(Inner {
            trial: Some(trial),
            ..Default::default()
        })))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn enabled(&self) -> bool {
        self.lock().trial.is_some()
    }

    pub(crate) fn active(&self) -> bool {
        self.lock().trial.as_ref().is_some_and(Trial::active)
    }

    /// Read the switch. On: borrow the desk's trace channel (the rig's, if
    /// it has one, still gets every trace). Off: give it back.
    pub(super) fn poll(
        &self,
        traces: &mut Option<tokio::sync::mpsc::UnboundedSender<Trace>>,
    ) -> Change {
        let change = match self.lock().trial.as_mut() {
            Some(t) => t.poll(),
            None => return Change::Same,
        };
        match change {
            Change::TurnedOn => {
                let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Trace>();
                let mut inner = self.lock();
                inner.forward = traces.take();
                inner.rx = Some(rx);
                *traces = Some(tx);
            }
            Change::TurnedOff => {
                let mut inner = self.lock();
                inner.draft = None;
                // Held records are dropped, not written, when it turns off.
                inner.held.clear();
                inner.last_held = false;
                inner.abandoned = false;
                inner.drain();
                inner.rx = None;
                inner.early.clear();
                *traces = inner.forward.take();
            }
            Change::Same | Change::Restarted => {}
        }
        change
    }

    /// A request begins: its first words and where the desktop stands.
    pub(super) fn begin(&self, heard: &Utterance, desktop: Option<&world::Desktop>) {
        let mut inner = self.lock();
        if !inner.trial.as_ref().is_some_and(Trial::active) {
            return;
        }
        // A request still open (its end never came): held, with no word on
        // its moment yet, until the worker answers a later one.
        if let Some(mut open) = inner.draft.take() {
            inner.drain();
            open.end_ns = now_ns();
            open.interrupted = true;
            if protected_focus(desktop) {
                open.withheld = Some(PROTECTED_FOCUS.into());
            }
            inner.held.push(open);
            inner.last_held = true;
        }
        inner.drain();
        let address = super::strip_address(&heard.words);
        let mut draft = Draft {
            at: chrono::Utc::now().to_rfc3339(),
            start_ns: super::mono(heard.began).min(now_ns()),
            ..Default::default()
        };
        draft.heard.words = heard.words.to_string();
        draft.heard.addressed = address.len() != heard.words.len();
        draft.heard.name = trial::name_heard(&heard.words);
        draft.heard.segments.push(segment(heard));
        if let Some(d) = desktop {
            draft.place = place(d);
        }
        if protected_focus(desktop) {
            draft.withheld = Some(PROTECTED_FOCUS.into());
        }
        // A look taken while the person spoke, with a protected field focused.
        if inner.early.iter().any(|l| l["protected_focus"] == true) {
            draft.withheld = Some(PROTECTED_FOCUS.into());
        }
        draft.seen.extend(inner.early.drain(..));
        inner.draft = Some(draft);
    }

    /// Another segment joined the request.
    pub(super) fn segment(&self, joined: &Utterance, words: &str) {
        self.note(|d| {
            d.heard.words = words.to_owned();
            d.heard.name = trial::name_heard(words);
            d.heard.segments.push(segment(joined));
        });
    }

    pub(super) fn note(&self, f: impl FnOnce(&mut Draft)) {
        if let Some(d) = self.lock().draft.as_mut() {
            f(d);
        }
    }

    pub(super) fn route(&self, route: &str) {
        self.note(|d| {
            if d.route.is_empty() {
                d.route = route.into();
            }
        });
    }

    pub(super) fn understood(&self, entry: Value) {
        self.note(|d| d.understood.push(entry));
    }

    /// Why a decision with a plan still did nothing (cut off, outside, a
    /// missing dependency), on the last decision.
    pub(super) fn why(&self, why: &str) {
        self.note(|d| match d.understood.last_mut() {
            Some(u) => {
                u["why"] = why.into();
                u["chosen"] = Value::Null;
            }
            None => d.understood.push(json!({"why": why})),
        });
    }

    /// The view a decision was made on, when it did not come from a look of
    /// this request (the desktop model, or a view from speech onset).
    pub(super) fn decision_view(&self, view: &seat::View, source: &str) {
        self.note(|d| {
            if !d
                .seen
                .iter()
                .any(|s| s["view"] == json!(view.view) && view.view != 0)
            {
                d.seen.push(look(view, source));
            }
        });
    }

    /// One answered request to the seat. `protected` is the world's keyboard
    /// field being a password or PIN field before or after it.
    fn seat(
        &self,
        kind: &str,
        detail: Value,
        reply: &Option<SeatReply>,
        began_ns: u64,
        protected: bool,
    ) {
        let mut inner = self.lock();
        if !inner.trial.as_ref().is_some_and(Trial::active) {
            return;
        }
        if protected && let Some(d) = inner.draft.as_mut() {
            d.withheld = Some(PROTECTED_FOCUS.into());
        }
        if let Some(SeatReply::Look(Some(view))) = reply {
            let entry = look(view, "look");
            if let Some(d) = inner.draft.as_mut()
                && entry["protected_focus"] == true
            {
                d.withheld = Some(PROTECTED_FOCUS.into());
            }
            match inner.draft.as_mut() {
                // The same view again (a cached answer): once is enough.
                Some(d)
                    if d.seen.iter().any(|s| {
                        s["source"] == "look"
                            && s["view"] == entry["view"]
                            && s["frame_ns"] == entry["frame_ns"]
                    }) => {}
                Some(d) => d.seen.push(entry),
                None => {
                    inner.early.push_back(entry);
                    while inner.early.len() > EARLY {
                        inner.early.pop_front();
                    }
                }
            }
            return;
        }
        let Some(d) = inner.draft.as_mut() else {
            return;
        };
        let mut entry = json!({
            "request": kind,
            "detail": detail,
            "at_ns": began_ns,
            "took_ms": now_ns().saturating_sub(began_ns) / 1_000_000,
        });
        match reply {
            Some(SeatReply::Done(done)) => {
                entry["outcome"] = json!(done.outcome);
                entry["count"] = json!(done.count);
                entry["proof"] = json!(done.proof);
                entry["reason"] = json!(done.reason);
                entry["field_source"] = json!(done.field_source);
                entry["times"] = json!(done.times);
                // The seat refused the input as protected: the words asked
                // for text in a password or PIN field.
                if done.reason == Some(seat::Reason::Protected) {
                    d.withheld = Some("the seat refused a protected field".into());
                }
            }
            Some(SeatReply::Look(None)) => entry["outcome"] = json!("nothing seen"),
            Some(SeatReply::ActionView(v)) => {
                entry["outcome"] = json!(if v.is_some() { "found" } else { "not found" });
            }
            Some(SeatReply::Desktop(_)) => entry["outcome"] = json!("model"),
            Some(SeatReply::Composed(c)) => {
                if c.field.is_some_and(|f| f.protected) {
                    d.withheld = Some(PROTECTED_FOCUS.into());
                }
                entry["outcome"] = json!({
                    "committed": c.committed, "provisional": c.provisional,
                    "ended": c.ended, "moved": c.moved, "unconfirmed": c.unconfirmed,
                });
            }
            Some(SeatReply::Look(Some(_))) => {}
            None => entry["outcome"] = json!("Unavailable"),
        }
        d.done.push(entry);
    }

    /// What Ghost says or draws for the request.
    pub(super) fn shown(&self, reply: &Reply) {
        self.note(|d| {
            d.shown = json!({"line": reply.line, "kind": kind_name(&reply.kind)});
        });
    }

    /// The request is over and its answer delivered. Off the reply's path,
    /// the worker is asked once about this moment (`TraceMoment`: protected,
    /// digits or number field, password manager, or unknown withholds), so a
    /// request that made no seat request of its own is judged too. The worker
    /// answers it only after its trace work for everything before, so its
    /// markers are on disk. Then the record goes to the writer.
    pub(super) async fn close(&self, controls: &mut dyn Controls) {
        let open = {
            let inner = self.lock();
            inner.trial.as_ref().is_some_and(Trial::active)
                && (inner.draft.is_some() || !inner.held.is_empty())
        };
        if !open {
            return;
        }
        let answer = tokio::time::timeout(MOMENT, controls.seat(Request::TraceMoment)).await;
        let (answered, safe) = match &answer {
            Ok(Some(SeatReply::Done(d))) if d.outcome == seat::Outcome::Verified => (true, true),
            Ok(Some(SeatReply::Done(d))) if d.reason == Some(seat::Reason::Protected) => {
                (true, false)
            }
            // Busy, stopped, timed out, no worker: no word on the moment.
            _ => (false, false),
        };
        self.finish(controls.world().as_deref(), answered, safe);
    }

    /// Hand the open record to the writer. Unless the worker genuinely
    /// answered this request's moment, with no seat request of it cut off,
    /// the record is held (and counts the worker's markers until a later
    /// genuine answer releases it). Held records go first when one does.
    fn finish(&self, desktop: Option<&world::Desktop>, answered: bool, safe: bool) {
        let mut inner = self.lock();
        inner.drain();
        let cut = std::mem::take(&mut inner.abandoned);
        let release = answered && !cut;
        if release {
            let held = std::mem::take(&mut inner.held);
            if let Some(t) = inner.trial.as_mut() {
                for draft in held {
                    t.write(draft);
                }
            }
        }
        let Some(mut draft) = inner.draft.take() else {
            return;
        };
        draft.end_ns = now_ns();
        if protected_focus(desktop) || !safe {
            draft.withheld.get_or_insert_with(|| {
                if answered {
                    PROTECTED_FOCUS.into()
                } else {
                    "the field records of the moment were unknown".into()
                }
            });
        }
        if release {
            if let Some(t) = inner.trial.as_mut() {
                t.write(draft);
            }
            inner.last_held = false;
        } else {
            draft.interrupted = true;
            inner.held.push(draft);
            inner.last_held = true;
        }
    }

    fn abandoned(&self) {
        self.lock().abandoned = true;
    }

    /// Discards the open record when desktop mode is left: the words that
    /// left it are not a request, and the one before stays the last.
    pub(super) fn closing(&self) -> Closing {
        Closing(self.clone())
    }

    /// The words were not a request (a dictation piece, live text, paused).
    pub(super) fn discard(&self) {
        let mut inner = self.lock();
        inner.draft = None;
        inner.drain();
    }

    /// Desktop mode is left: the open record is not a request, and held
    /// records are dropped, not written (nothing more can release them).
    fn leave(&self) {
        let mut inner = self.lock();
        inner.draft = None;
        inner.held.clear();
        inner.last_held = false;
        inner.drain();
    }

    /// Mark the request finished last wrong, held or written.
    pub(super) fn flag(&self) -> Option<u64> {
        let mut inner = self.lock();
        inner.draft = None;
        inner.drain();
        if inner.last_held
            && let Some(held) = inner.held.last_mut()
        {
            held.flagged = true;
            return Some(0);
        }
        inner.trial.as_mut()?.flag_last()
    }

    #[cfg(test)]
    pub(super) fn sync(&self) {
        if let Some(t) = self.lock().trial.as_ref() {
            t.sync();
        }
    }
}

fn segment(u: &Utterance) -> Segment {
    Segment {
        words: u.words.to_string(),
        began_ns: super::mono(u.began),
        endpoint_ns: super::mono(u.endpoint),
        recognized_ns: super::mono(u.recognized),
    }
}

fn place(d: &world::Desktop) -> Value {
    let focused = d
        .focused
        .and_then(|id| d.windows.iter().find(|w| w.id == id))
        .map(|w| json!({"app_id": w.app_id, "title": w.title, "output": w.output}));
    json!({
        "focused": focused,
        "outputs": d.outputs.iter().map(|o| json!({
            "name": o.name, "scale_milli": o.scale_milli, "focused": o.focused,
        })).collect::<Vec<_>>(),
        "windows": d.windows.iter().map(|w| json!({
            "app_id": w.app_id, "title": w.title, "output": w.output,
            "focused": w.focused, "minimized": w.minimized,
        })).collect::<Vec<_>>(),
        "field": d.field.as_ref().map(|f| json!({"protected": f.protected, "window": f.window})),
        "launcher": d.launcher.is_some(),
    })
}

fn look(view: &seat::View, source: &str) -> Value {
    let words: Vec<&str> = view
        .labels
        .iter()
        .map(|l| l.words.as_str())
        .chain(view.readings.iter().map(String::as_str))
        .take(WORDS)
        .collect();
    json!({
        "source": source,
        "view": view.view,
        "labels": view.labels.len(),
        "boxed": view.controls.iter().filter(|c| c.boxed).count(),
        "readings": view.readings.len(),
        "windows": view.windows.len(),
        "partial": view.partial,
        "frame_ns": view.frame_ns,
        "ready_ns": view.ready_ns,
        "words": words,
        "covered": view.covered.len(),
        "protected_focus": view.focused_field.is_some_and(|f| f.protected),
    })
}

fn kind(request: &Request) -> &'static str {
    match request {
        Request::Look => "look",
        Request::LookFocused => "look focused",
        Request::LookWindow(_) => "look window",
        Request::Bubble(_) => "bubble",
        Request::Answer(_) => "answer",
        Request::Click { .. } => "click",
        Request::ClickIf { .. } => "click if",
        Request::Type(..) => "type",
        Request::Window(_) => "window",
        Request::ManageWindow(_) => "manage window",
        Request::ActionView(_) => "action view",
        Request::Drag(_) => "drag",
        Request::Scroll(_) => "scroll",
        Request::Annotate(_) => "annotate",
        Request::Launch(_) => "launch",
        Request::Find(_) => "find",
        Request::FindNext(_) => "find next",
        Request::Desktop => "desktop",
        Request::Open(_) => "open",
        Request::Apps(_) => "apps",
        Request::Keys { .. } => "keys",
        Request::FocusField { .. } => "focus field",
        Request::FieldHolds(_) => "field holds",
        Request::Compose(_) => "compose",
        Request::TraceMoment => "trace moment",
    }
}

/// What a request named. Live text's words stay with the passage: a compose
/// step is recorded by kind and counts only.
fn detail(request: &Request) -> Value {
    match request {
        Request::Compose(_) | Request::Desktop | Request::FieldHolds(_) | Request::TraceMoment => {
            Value::Null
        }
        Request::Answer(crate::desktop::output::Drawing::Show { kind, text, .. }) => {
            json!({"kind": kind, "text": text})
        }
        other => serde_json::to_value(other)
            .ok()
            .and_then(|v| match v {
                Value::Object(m) => m.into_iter().next().map(|(_, v)| v),
                v => Some(v),
            })
            .unwrap_or(Value::Null),
    }
}

fn kind_name(kind: &Kind) -> &'static str {
    match kind {
        Kind::VisibleSuccess => "visible success",
        Kind::Question => "question",
        Kind::Note => "note",
        Kind::Answer => "answer",
        Kind::Receipt => "receipt",
        Kind::Applications => "applications",
        Kind::Point(_) => "point",
        Kind::Items(_) => "items",
        Kind::Resolved(k) => kind_name(k),
    }
}

/// Every call passes through unchanged; seat requests are recorded.
pub(super) struct Traced<'a> {
    pub(super) inner: &'a mut dyn Controls,
    pub(super) rec: Recorder,
}

type ObservationId = crate::desktop::worker::ObservationId;

#[async_trait]
impl Controls for Traced<'_> {
    fn world(&self) -> Option<Arc<world::Desktop>> {
        self.inner.world()
    }
    async fn screen(&mut self, changes: bool) -> Option<String> {
        self.inner.screen(changes).await
    }
    async fn reading(&mut self) -> Result<reader::Document, atspi::Failure> {
        self.inner.reading().await
    }
    async fn edit(&mut self, command: edit::Command) -> edit::Outcome {
        self.inner.edit(command).await
    }
    async fn access(&mut self, mode: portal::Mode) -> portal::Status {
        self.inner.access(mode).await
    }
    async fn windows(&mut self) -> Result<(ObservationId, windows::Menu), windows::Failure> {
        self.inner.windows().await
    }
    async fn navigate(
        &mut self,
        id: ObservationId,
        command: windows::Command,
    ) -> Result<(), windows::Failure> {
        self.inner.navigate(id, command).await
    }
    async fn present(
        &mut self,
        id: ObservationId,
        command: overlay::Command,
    ) -> Result<overlay::Page, overlay::Failure> {
        self.inner.present(id, command).await
    }
    async fn observe(
        &mut self,
        name: Option<&str>,
    ) -> Result<crate::desktop::worker::Observation, crate::desktop::worker::Failure> {
        self.inner.observe(name).await
    }
    async fn perform(
        &mut self,
        id: ObservationId,
        number: u64,
        verb: &str,
    ) -> crate::desktop::targets::Outcome {
        self.inner.perform(id, number, verb).await
    }
    fn cancel(&mut self) {
        self.inner.cancel()
    }
    fn spoken_stop(&mut self) {
        self.inner.spoken_stop()
    }
    async fn explain(&mut self) -> Option<String> {
        self.inner.explain().await
    }
    async fn browser(&mut self, command: browser::Command) -> browser::Outcome {
        self.inner.browser(command).await
    }
    async fn notes(&mut self, command: notes::Command) -> String {
        self.inner.notes(command).await
    }
    async fn terminal(&mut self, command: terminal::Command) -> terminal::Outcome {
        self.inner.terminal(command).await
    }
    async fn pointer(
        &mut self,
        command: pointer::Command,
    ) -> Result<pointer::Event, pointer::Failure> {
        self.inner.pointer(command).await
    }
    async fn point(&mut self, label: &str) -> hands::Seen {
        self.inner.point(label).await
    }
    async fn draft(&mut self, command: modules::Draft) -> Reply {
        self.inner.draft(command).await
    }
    fn addressed(&self) -> bool {
        self.inner.addressed()
    }
    fn memory(&mut self) -> Option<&mut memory::Memory> {
        self.inner.memory()
    }
    async fn shell(&mut self, command: shell::Command) -> (shell::Outcome, Option<ObservationId>) {
        self.inner.shell(command).await
    }
    async fn choose_app(&mut self, id: ObservationId, number: u64) -> shell::Outcome {
        self.inner.choose_app(id, number).await
    }
    async fn focused_app(&mut self) -> Option<ghost_core::desktop_memory::App> {
        self.inner.focused_app().await
    }
    fn seat_mode(&self) -> bool {
        self.inner.seat_mode()
    }
    async fn ready(&mut self, within: std::time::Duration) -> Option<Arc<world::Desktop>> {
        self.inner.ready(within).await
    }
    async fn seat(&mut self, request: Request) -> Option<SeatReply> {
        if !self.rec.active() {
            return self.inner.seat(request).await;
        }
        let began = now_ns();
        // The request moves into the seat: keep what the record needs first.
        let (kind, detail) = (kind(&request), detail(&request));
        let before = protected_focus(self.inner.world().as_deref());
        // Dropped before the answer (Stop): the record waits for the worker.
        let cut = Cut(Some(self.rec.clone()));
        let reply = self.inner.seat(request).await;
        cut.done();
        let protected = before || protected_focus(self.inner.world().as_deref());
        self.rec.seat(kind, detail, &reply, began, protected);
        reply
    }
}

pub(super) struct Closing(Recorder);

impl Drop for Closing {
    fn drop(&mut self) {
        self.0.leave();
    }
}

/// Marks the recorder when a seat request's future is dropped unanswered.
struct Cut(Option<Recorder>);

impl Cut {
    /// The request came back (answered or not): nothing was cut off.
    fn done(mut self) {
        self.0 = None;
    }
}

impl Drop for Cut {
    fn drop(&mut self) {
        if let Some(rec) = self.0.take() {
            rec.abandoned();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;
    use std::time::Duration;

    use async_trait::async_trait;
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    use super::super::tests::{Judge, Seat, heard};
    use super::super::{Desk, Mode, listen};
    use super::*;
    use crate::daemon::Daemon;
    use crate::desktop::compositor::{Field, Stamp};
    use crate::desktop::coordinator::Feedback;
    use crate::desktop::seat::{Done, Outcome, Reason};

    const CANARY: &str = "zebracanary7Q47";

    /// What Ghost says, when answers are read aloud.
    #[derive(Clone, Default)]
    struct Voice(Arc<Mutex<Vec<String>>>);
    #[async_trait]
    impl Feedback for Voice {
        async fn say(&mut self, line: &str, _: &Daemon, _: &CancellationToken) -> bool {
            self.0.lock().unwrap().push(line.to_owned());
            true
        }
        async fn read(
            &mut self,
            _: crate::desktop::reader::Command,
            _: &mut dyn Controls,
            _: &Daemon,
            _: &CancellationToken,
        ) {
        }
    }

    /// Every log line of the whole process, every thread (the trace's writer
    /// included), at every level. nextest runs each test in its own process.
    #[derive(Clone, Default)]
    struct Lines(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Lines {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn log() -> &'static Lines {
        static LINES: OnceLock<Lines> = OnceLock::new();
        LINES.get_or_init(|| {
            let lines = Lines::default();
            let writer = lines.clone();
            tracing::subscriber::set_global_default(
                tracing_subscriber::fmt()
                    .with_max_level(tracing::Level::TRACE)
                    .with_writer(move || writer.clone())
                    .finish(),
            )
            .expect("the trace's tests hold the process's logger");
            lines
        })
    }

    fn holding(dir: &Path, needle: &[u8], out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                holding(&p, needle, out);
            } else if std::fs::read(&p).is_ok_and(|b| b.windows(needle.len()).any(|w| w == needle))
            {
                out.push(p);
            }
        }
    }

    /// A field record as the compositor reports it.
    fn field(flags: u64, purpose: u32) -> Field {
        Field {
            surface: 7,
            flags,
            purpose,
            hint: 0,
            scale_milli: 1000,
            visible: [0, 0, 8, 8],
            cursor: [0, 0, 1, 1],
        }
    }

    fn frame(fields: Vec<Field>) -> Arc<crate::desktop::capture::Frame> {
        let stamp = Stamp {
            output: 1,
            sequence: 1,
            epoch: 1,
            generation: 1,
            sample_ns: now_ns(),
            commit: 1,
            origin: [0, 0],
            size: [8, 8],
            scale_milli: 1000,
            transform: 0,
            pointer: [0.0, 0.0],
        };
        crate::desktop::capture::Frame::for_test_paired(stamp, vec![200; 8 * 8 * 4], fields)
    }

    /// How the fake seat answers a request to type.
    #[derive(Clone, Copy, Default, PartialEq)]
    enum Typing {
        /// The worker types it and keeps a picture of a plain field.
        #[default]
        Plain,
        /// The worker refuses: a password field has the keyboard.
        Protected,
        /// The worker types into a digits field (a one-time code), and its
        /// picture hook sees that field's records.
        Digits,
        /// The first request hangs until it is cut off.
        HangOnce,
    }

    /// How the fake worker answers the trace's question at a request's end.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    enum Moment {
        #[default]
        Safe,
        Protected,
        /// Busy, stopped: no word on the moment.
        Unanswered,
    }

    /// A seat that answers like the worker, its picture hook included.
    #[derive(Default)]
    struct Fake {
        world: Option<Arc<world::Desktop>>,
        typing: Typing,
        frames: Option<PathBuf>,
        memory: Option<memory::Memory>,
        /// The moments to answer, in order; Safe once they run out.
        moments: std::collections::VecDeque<Moment>,
        /// How often the trace's question was asked.
        asked: Arc<std::sync::atomic::AtomicUsize>,
        /// The first look hangs until it is cut off.
        hang_look: bool,
    }

    #[async_trait]
    impl Controls for Fake {
        fn world(&self) -> Option<Arc<world::Desktop>> {
            self.world.clone()
        }
        async fn reading(&mut self) -> Result<reader::Document, atspi::Failure> {
            Err(atspi::Failure::Unavailable)
        }
        async fn edit(&mut self, _: edit::Command) -> edit::Outcome {
            edit::Outcome::Done
        }
        async fn present(
            &mut self,
            _: ObservationId,
            _: overlay::Command,
        ) -> Result<overlay::Page, overlay::Failure> {
            Err(overlay::Failure::Changed)
        }
        async fn observe(
            &mut self,
            _: Option<&str>,
        ) -> Result<crate::desktop::worker::Observation, crate::desktop::worker::Failure> {
            Err(crate::desktop::worker::Failure::Stopped)
        }
        async fn perform(
            &mut self,
            _: ObservationId,
            _: u64,
            _: &str,
        ) -> crate::desktop::targets::Outcome {
            crate::desktop::targets::Outcome::Blocked
        }
        fn cancel(&mut self) {}
        fn seat_mode(&self) -> bool {
            true
        }
        async fn ready(&mut self, _: std::time::Duration) -> Option<Arc<world::Desktop>> {
            Some(Arc::new(world::Desktop {
                serial: 42,
                ..Default::default()
            }))
        }
        fn memory(&mut self) -> Option<&mut memory::Memory> {
            Some(self.memory.get_or_insert_with(|| {
                memory::Memory::new(Some(Arc::new(
                    ghost_core::store::Store::in_memory().unwrap(),
                )))
            }))
        }
        async fn seat(&mut self, request: Request) -> Option<SeatReply> {
            let frames = self.frames.clone();
            let hook = |fields: Vec<Field>| {
                if let Some(dir) = &frames {
                    crate::desktop::worker::trial_hook_for_test(
                        dir,
                        "after-type",
                        frame(fields),
                        true,
                    );
                }
            };
            if matches!(request, Request::TraceMoment) {
                self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                return match self.moments.pop_front().unwrap_or_default() {
                    Moment::Safe => Some(SeatReply::Done(Done::refused(Outcome::Verified))),
                    Moment::Protected => Some(SeatReply::Done(Done::because(
                        Outcome::Refused,
                        Reason::Protected,
                    ))),
                    Moment::Unanswered => {
                        Some(SeatReply::Done(Done::refused(Outcome::Unavailable)))
                    }
                };
            }
            if self.hang_look
                && matches!(
                    request,
                    Request::Look | Request::LookFocused | Request::LookWindow(_)
                )
            {
                self.hang_look = false;
                std::future::pending::<()>().await;
            }
            Some(SeatReply::Done(match request {
                Request::Type(..) => match self.typing {
                    Typing::Protected => Done::because(Outcome::Refused, Reason::Protected),
                    Typing::Digits => {
                        hook(vec![field(Field::TEXT_ENABLED, trial::purpose::DIGITS)]);
                        Done::refused(Outcome::Verified)
                    }
                    Typing::HangOnce => {
                        self.typing = Typing::Plain;
                        std::future::pending::<()>().await;
                        unreachable!()
                    }
                    Typing::Plain => {
                        hook(vec![field(Field::TEXT_ENABLED, 0)]);
                        Done::refused(Outcome::Verified)
                    }
                },
                Request::Look | Request::LookFocused | Request::LookWindow(_) => {
                    return Some(SeatReply::Look(Some(seat::View {
                        view: 1,
                        windows: vec![seat::WindowInfo {
                            id: 1,
                            output: 1,
                            focused: true,
                            bounds: [0, 0, 400, 300],
                            app_id: "editor".into(),
                            title: String::new(),
                        }],
                        partial: false,
                        frame_ns: now_ns(),
                        ready_ns: now_ns(),
                        focused_field: Some(seat::FieldRef {
                            surface: 7,
                            protected: false,
                        }),
                        ..Default::default()
                    })));
                }
                _ => Done::refused(Outcome::Verified),
            }))
        }
    }

    /// One step of a scripted session: words heard, or something the worker
    /// does late (with the trace's frames folder).
    enum Step {
        Say(String),
        Late(fn(&Path)),
    }

    fn say(words: &str) -> Step {
        Step::Say(words.into())
    }

    struct Run {
        /// Files under the temporary home holding the canary.
        found: Vec<PathBuf>,
        /// Log lines this session wrote, process-wide.
        log: String,
        /// Events on the daemon's bus.
        bus: Vec<String>,
        /// What Ghost said (answers read aloud).
        said: Vec<String>,
        root: PathBuf,
        tmp: tempfile::TempDir,
    }

    impl Run {
        fn records(&self) -> Vec<Value> {
            trial::show::sessions(&self.root)
                .pop()
                .map(|d| trial::show::records(&d))
                .unwrap_or_default()
        }
    }

    /// One desk session with the trace on or off, through the real listen
    /// loop, recorder and writer.
    async fn session(on: bool, steps: Vec<Step>, controls: Option<Fake>) -> Run {
        let lines = log();
        let tmp = tempfile::tempdir().unwrap();
        let d = crate::daemon::tests::daemon(&tmp.path().join("ghost"));
        crate::daemon::lock(&d.cfg).desktop_read_answers_aloud = true;
        let mut bus = d.state.bus.tap();
        let root = tmp.path().join("state").join(trial::DIR);
        let id = trial::SessionId::of(std::process::id()).unwrap();
        if on {
            trial::write_switch(
                &root,
                &trial::Switch {
                    on_at: chrono::Utc::now(),
                    max_mb: trial::DEFAULT_MAX_MB,
                    session: Some(id.key()),
                },
            )
            .unwrap();
        }
        let trial = Trial::new(root.clone(), id);
        let frames = trial.session_dir().join(trial::FRAMES);
        let logged = lines.0.lock().unwrap().len();
        let mut seat = Seat::default();
        seat.label = "Review".into();
        let mut fake = controls.map(|mut f| {
            f.frames = Some(frames.clone());
            f
        });
        let controls: &mut dyn Controls = match fake.as_mut() {
            Some(f) => f,
            None => &mut seat,
        };
        let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
        desk.warmed = true;
        desk.trial = Recorder::with(trial);
        let rec = desk.trial.clone();
        let (tx, mut rx) = mpsc::channel(1);
        let mut mode = Mode::Navigation;
        let mut voice = Voice::default();
        let spoken = voice.0.clone();
        let late_frames = frames.clone();
        let script = async move {
            for step in steps {
                tokio::time::sleep(Duration::from_secs(2)).await;
                match step {
                    Step::Say(words) => tx.send(heard(&words)).await.unwrap(),
                    Step::Late(act) => act(&late_frames),
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
            tx.send(heard("Exit desktop mode.")).await.unwrap();
        };
        tokio::join!(
            listen(
                &d, &mut mode, controls, &mut voice, &mut rx, None, &mut desk
            ),
            script
        );
        rec.sync();
        let mut found = Vec::new();
        holding(tmp.path(), CANARY.as_bytes(), &mut found);
        let found = found
            .into_iter()
            .map(|p| p.strip_prefix(tmp.path()).unwrap().to_path_buf())
            .collect();
        let log = String::from_utf8_lossy(&lines.0.lock().unwrap()[logged..]).into_owned();
        let mut events = Vec::new();
        while let Ok(e) = bus.try_recv() {
            events.push(e);
        }
        let said = spoken.lock().unwrap().clone();
        Run {
            found,
            log,
            bus: events,
            said,
            root,
            tmp,
        }
    }

    fn hostile() -> Vec<Step> {
        vec![
            say("Click Review."),
            say(&format!("Make the {CANARY} sparkle.")),
            say("Ghost, that was wrong."),
        ]
    }

    /// The hostile-words fixture. With the trace off the words are nowhere:
    /// not on disk, in any log line of any thread, or on the bus. With it on,
    /// the only new place is the trace folder.
    #[tokio::test(start_paused = true)]
    async fn spoken_words_reach_only_the_trace_folder() {
        let off = session(false, hostile(), None).await;
        assert!(!off.root.exists(), "off leaves no trace folder");
        assert!(off.found.is_empty(), "off: {:?}", off.found);
        assert!(!off.log.contains(CANARY), "{}", off.log);
        assert!(!off.bus.iter().any(|e| e.contains(CANARY)));
        let on = session(true, hostile(), None).await;
        assert!(!on.log.contains(CANARY), "the trace writes no log line");
        assert!(!on.bus.iter().any(|e| e.contains(CANARY)), "{:?}", on.bus);
        let trace = on.root.strip_prefix(on.tmp.path()).unwrap();
        assert!(!on.found.is_empty(), "the trace keeps what was heard");
        for p in &on.found {
            assert!(p.starts_with(trace), "{} holds the words", p.display());
        }
    }

    /// "That was wrong" flags the request before it, and only while the
    /// trace is on; off, the same words are not that intent.
    #[tokio::test(start_paused = true)]
    async fn that_was_wrong_flags_the_previous_request_only_while_on() {
        let off = session(false, hostile(), None).await;
        assert!(
            !off.said
                .iter()
                .any(|l| l == FLAGGED || l == NOTHING_TO_FLAG),
            "off, the words are not the flag: {:?}",
            off.said
        );
        let on = session(true, hostile(), None).await;
        assert!(on.said.iter().any(|l| l == FLAGGED), "{:?}", on.said);
        let records = on.records();
        let heard: Vec<&str> = records
            .iter()
            .map(|r| r["heard"]["words"].as_str().unwrap())
            .collect();
        let hostile = format!("Make the {CANARY} sparkle.");
        assert_eq!(
            heard,
            ["Click Review.", hostile.as_str()],
            "the flag itself is not a request"
        );
        assert_eq!(records[1]["flagged"], true);
        assert!(records[0].get("flagged").is_none());
        assert_eq!(records[0]["route"], "natural");
        let first = trial::show::verdict(&records[0]);
        assert_eq!(first.kind, "worked", "{first:?} {}", records[0]);
        assert!(!records[0]["seen"].as_array().unwrap().is_empty());
        assert!(!records[0]["traces"].as_array().unwrap().is_empty());
        let second = trial::show::verdict(&records[1]);
        assert_eq!(second.stage, "understood", "{second:?} {}", records[1]);
        assert!(!is_flag("that was right"));
        for words in ["that was wrong", "mark that", "that s wrong"] {
            assert!(is_flag(words), "{words}");
        }
    }

    /// Hold: while commands are paused nothing heard is kept, the flag
    /// included, and the record resumes with the next request.
    #[tokio::test(start_paused = true)]
    async fn nothing_heard_while_paused_is_kept() {
        let steps = vec![
            say("Pause commands."),
            say(&format!("Read me the {CANARY} letter.")),
            say("Ghost, that was wrong."),
            say("Resume commands."),
            say("Click Review."),
        ];
        let run = session(true, steps, None).await;
        assert!(run.found.is_empty(), "{:?}", run.found);
        let heard: Vec<String> = run
            .records()
            .iter()
            .map(|r| r["heard"]["words"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(heard, ["Pause commands.", "Click Review."]);
    }

    fn keeps_no_word(run: &Run, secret: &str) {
        let mut found = Vec::new();
        holding(run.tmp.path(), secret.as_bytes(), &mut found);
        assert!(found.is_empty(), "{secret} kept in {found:?}");
    }

    /// A protected field, every way the coordinator or the worker learns of
    /// it, withholds the request's words and keeps no picture: the seat
    /// refuses the text as protected; the world's keyboard field is a
    /// password field; the worker's own picture hook sees a digits field (a
    /// one-time code) after typing into it, with no look at all.
    #[tokio::test(start_paused = true)]
    async fn a_protected_field_withholds_the_words_and_every_picture() {
        let protected_world = Arc::new(world::Desktop {
            field: Some(world::FocusedField {
                surface: 7,
                window: None,
                protected: true,
                nonempty: None,
            }),
            ..Default::default()
        });
        for (case, secret, fake) in [
            (
                "refused as protected",
                "hunter2",
                Fake {
                    typing: Typing::Protected,
                    ..Default::default()
                },
            ),
            (
                "a password field has the keyboard",
                "hunter3",
                Fake {
                    world: Some(protected_world.clone()),
                    ..Default::default()
                },
            ),
            (
                "a digits field takes the text",
                "493817",
                Fake {
                    typing: Typing::Digits,
                    ..Default::default()
                },
            ),
        ] {
            let run = session(true, vec![say(&format!("Type {secret}."))], Some(fake)).await;
            let records = run.records();
            assert_eq!(records.len(), 1, "{case}: {records:?}");
            assert!(records[0]["withheld"].is_string(), "{case}: {}", records[0]);
            assert_eq!(records[0]["heard"]["words"], "[withheld]", "{case}");
            keeps_no_word(&run, secret);
            let frames = trial::show::sessions(&run.root)
                .pop()
                .unwrap()
                .join(trial::FRAMES);
            let pictures: Vec<_> = std::fs::read_dir(&frames)
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".png") || n.ends_with(".pending"))
                .collect();
            assert!(pictures.is_empty(), "{case}: {pictures:?}");
        }
        // The same request into a plain field keeps the words and a picture.
        let run = session(true, vec![say("Type plainword.")], Some(Fake::default())).await;
        let records = run.records();
        assert!(records[0].get("withheld").is_none(), "{}", records[0]);
        assert_eq!(records[0]["heard"]["words"], "Type plainword.");
        // Its picture was published with it, the encoder waited for.
        let frames = trial::show::sessions(&run.root)
            .pop()
            .unwrap()
            .join(trial::FRAMES);
        let published = std::fs::read_dir(&frames)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".png"))
            .count();
        assert_eq!(published, 1, "the plain request keeps its picture");
    }

    /// The trace's question at a request's end judges a request that made no
    /// seat request of its own (silence, a question) and withholds its words
    /// when the moment is protected; with the trace off it is never asked.
    #[tokio::test(start_paused = true)]
    async fn the_moment_withholds_words_said_over_a_protected_field() {
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let protected = || Fake {
            moments: [Moment::Protected].into(),
            asked: asked.clone(),
            ..Default::default()
        };
        let run = session(true, vec![say("493817.")], Some(protected())).await;
        let records = run.records();
        assert_eq!(records.len(), 1, "{records:?}");
        assert!(records[0]["withheld"].is_string(), "{}", records[0]);
        keeps_no_word(&run, "493817");
        assert!(asked.load(std::sync::atomic::Ordering::SeqCst) >= 1);
        asked.store(0, std::sync::atomic::Ordering::SeqCst);
        let off = session(false, vec![say("493817.")], Some(protected())).await;
        assert!(off.found.is_empty());
        assert_eq!(
            asked.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "the trace off asks the worker nothing"
        );
    }

    /// No genuine word from the worker on the moment (busy, stopped): the
    /// record is held, never written on a guess.
    #[tokio::test(start_paused = true)]
    async fn an_unanswered_moment_writes_nothing() {
        let fake = Fake {
            moments: [Moment::Unanswered, Moment::Unanswered].into(),
            ..Default::default()
        };
        let run = session(
            true,
            vec![say("Type hunter5."), say("Type hunter6.")],
            Some(fake),
        )
        .await;
        assert!(run.records().is_empty(), "{:?}", run.records());
        keeps_no_word(&run, "hunter5");
        keeps_no_word(&run, "hunter6");
    }

    /// A look cut off by Stop never reaches the record, so its view is not
    /// the record's; the worker's marker for it still withholds the record,
    /// matched by its time whatever its name.
    #[tokio::test(start_paused = true)]
    async fn an_interrupted_look_is_withheld_by_its_marker_whatever_its_view() {
        let steps = vec![
            say("Click Review."),
            say("Stop."),
            Step::Late(|frames| {
                crate::desktop::worker::trial_hook_for_test(
                    frames,
                    "look-77",
                    frame(vec![field(Field::TEXT_ENABLED, trial::purpose::DIGITS)]),
                    true,
                )
            }),
            say("Type plainword."),
        ];
        let fake = Fake {
            hang_look: true,
            ..Default::default()
        };
        let run = session(true, steps, Some(fake)).await;
        let records = run.records();
        let cut = records
            .iter()
            .find(|r| r["interrupted"] == true)
            .unwrap_or_else(|| panic!("{records:?}"));
        assert!(cut["withheld"].is_string(), "{cut}");
        assert_eq!(cut["heard"]["words"], "[withheld]");
    }

    /// The flag marks the request finished last, held or written.
    #[tokio::test(start_paused = true)]
    async fn the_flag_marks_the_request_finished_last_held_or_written() {
        let fake = Fake {
            moments: [Moment::Safe, Moment::Unanswered].into(),
            ..Default::default()
        };
        let steps = vec![
            say("Type one."),
            say("Type two."),
            say("Ghost, that was wrong."),
            say("Type three."),
        ];
        let run = session(true, steps, Some(fake)).await;
        let flagged: Vec<(String, bool)> = run
            .records()
            .iter()
            .map(|r| {
                (
                    r["heard"]["words"].as_str().unwrap().to_owned(),
                    r["flagged"] == true,
                )
            })
            .collect();
        // The second was held (no word on its moment), so it is withheld.
        assert_eq!(
            flagged,
            [
                ("Type one.".to_string(), false),
                ("[withheld]".to_string(), true),
                ("Type three.".to_string(), false),
            ]
        );
    }

    /// A request cut off by Stop while the worker is still answering is held
    /// until the worker answers a later request: a marker the worker writes
    /// late for it (a protected field) still withholds it.
    #[tokio::test(start_paused = true)]
    async fn a_late_marker_still_withholds_an_interrupted_request() {
        let steps = vec![
            say("Type hunter4."),
            say("Stop."),
            Step::Late(|frames| {
                crate::desktop::worker::trial_hook_for_test(
                    frames,
                    "after-type",
                    frame(vec![field(Field::TEXT_ENABLED | Field::PROTECTED_INPUT, 0)]),
                    true,
                )
            }),
            say("Type plainword."),
        ];
        let run = session(
            true,
            steps,
            Some(Fake {
                typing: Typing::HangOnce,
                ..Default::default()
            }),
        )
        .await;
        let records = run.records();
        let first = records
            .iter()
            .find(|r| r["interrupted"] == true)
            .unwrap_or_else(|| panic!("{records:?}"));
        assert!(first["withheld"].is_string(), "{first}");
        keeps_no_word(&run, "hunter4");
        assert!(
            records
                .iter()
                .any(|r| r["heard"]["words"] == "Type plainword."),
            "{records:?}"
        );
    }

    /// The trace's wrapper passes every call through: the seat worker is
    /// started by `ready` at desktop mode's start, trace on or off.
    #[tokio::test]
    async fn the_wrapper_passes_ready_through() {
        let mut fake = Fake::default();
        let mut traced = Traced {
            inner: &mut fake,
            rec: Recorder::default(),
        };
        let ready = traced.ready(std::time::Duration::from_secs(1)).await;
        assert_eq!(ready.map(|d| d.serial), Some(42));
    }

    /// Leaving desktop mode keeps nothing half-said: on coming back, "that
    /// was wrong" marks the last real request, not the words that left.
    #[tokio::test(start_paused = true)]
    async fn leaving_desktop_mode_keeps_no_half_said_request() {
        let tmp = tempfile::tempdir().unwrap();
        let d = crate::daemon::tests::daemon(&tmp.path().join("ghost"));
        let root = tmp.path().join("state").join(trial::DIR);
        let id = trial::SessionId::of(std::process::id()).unwrap();
        trial::write_switch(
            &root,
            &trial::Switch {
                on_at: chrono::Utc::now(),
                max_mb: trial::DEFAULT_MAX_MB,
                session: Some(id.key()),
            },
        )
        .unwrap();
        let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
        desk.warmed = true;
        desk.trial = Recorder::with(Trial::new(root.clone(), id));
        let rec = desk.trial.clone();
        for said in [["Type one."], ["Ghost, that was wrong."]] {
            let mut seat = Seat::default();
            seat.label = "Review".into();
            let (tx, mut rx) = mpsc::channel(1);
            let mut mode = Mode::Navigation;
            let mut voice = Voice::default();
            let script = async move {
                for words in said.into_iter().chain(["Exit desktop mode."]) {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    tx.send(heard(words)).await.unwrap();
                }
            };
            tokio::join!(
                listen(
                    &d, &mut mode, &mut seat, &mut voice, &mut rx, None, &mut desk
                ),
                script
            );
        }
        rec.sync();
        let dir = trial::show::sessions(&root).pop().unwrap();
        let records: Vec<(String, bool)> = trial::show::records(&dir)
            .iter()
            .map(|r| {
                (
                    r["heard"]["words"].as_str().unwrap().to_owned(),
                    r["flagged"] == true,
                )
            })
            .collect();
        assert_eq!(records, [("Type one.".to_string(), true)]);
    }

    /// A trace already on when desktop mode starts keeps the very first
    /// request, even one heard before the switch's first tick.
    #[tokio::test(start_paused = true)]
    async fn a_trace_already_on_keeps_the_first_request() {
        let tmp = tempfile::tempdir().unwrap();
        let d = crate::daemon::tests::daemon(&tmp.path().join("ghost"));
        let root = tmp.path().join("state").join(trial::DIR);
        let id = trial::SessionId::of(std::process::id()).unwrap();
        trial::write_switch(
            &root,
            &trial::Switch {
                on_at: chrono::Utc::now(),
                max_mb: trial::DEFAULT_MAX_MB,
                session: Some(id.key()),
            },
        )
        .unwrap();
        let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
        desk.warmed = true;
        desk.trial = Recorder::with(Trial::new(root.clone(), id));
        let rec = desk.trial.clone();
        let mut seat = Seat::default();
        seat.label = "Review".into();
        let (tx, mut rx) = mpsc::channel(4);
        // Heard before desktop mode's loop has looked at anything.
        tx.send(heard("Type one.")).await.unwrap();
        let mut mode = Mode::Navigation;
        let mut voice = Voice::default();
        let script = async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            tx.send(heard("Exit desktop mode.")).await.unwrap();
        };
        tokio::join!(
            listen(
                &d, &mut mode, &mut seat, &mut voice, &mut rx, None, &mut desk
            ),
            script
        );
        rec.sync();
        let dir = trial::show::sessions(&root)
            .pop()
            .expect("a session folder");
        let heard: Vec<String> = trial::show::records(&dir)
            .iter()
            .map(|r| r["heard"]["words"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(heard, ["Type one."]);
    }
}
