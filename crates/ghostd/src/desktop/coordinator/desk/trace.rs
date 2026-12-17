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
}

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
            (Some(root), Some(session)) => Self::with(Trial::new(root, session)),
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
                inner.held.clear();
                inner.abandoned = false;
                inner.drain();
                inner.rx = None;
                inner.early.clear();
                *traces = inner.forward.take();
            }
            Change::Same => {}
        }
        change
    }

    /// A request begins: its first words and where the desktop stands.
    pub(super) fn begin(&self, heard: &Utterance, desktop: Option<&world::Desktop>) {
        let mut inner = self.lock();
        if !inner.trial.as_ref().is_some_and(Trial::active) {
            return;
        }
        if inner.draft.is_some() {
            drop(inner);
            self.finish(desktop);
            inner = self.lock();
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

    /// The request is over: hand it to the writer, with the desktop as it
    /// stands now. A record whose seat request was cut off waits for the
    /// worker to answer a later one ([`Self::answered`]).
    pub(super) fn finish(&self, desktop: Option<&world::Desktop>) {
        let mut inner = self.lock();
        inner.drain();
        let Some(mut draft) = inner.draft.take() else {
            return;
        };
        draft.end_ns = now_ns();
        if protected_focus(desktop) {
            draft.withheld = Some(PROTECTED_FOCUS.into());
        }
        if std::mem::take(&mut inner.abandoned) {
            draft.interrupted = true;
            inner.held.push(draft);
            return;
        }
        if let Some(t) = inner.trial.as_mut() {
            t.write(draft);
        }
    }

    /// The worker answered a request: anything it was still doing for a
    /// cut-off one is done, so the held records can go to the writer.
    fn answered(&self) {
        let mut inner = self.lock();
        let held = std::mem::take(&mut inner.held);
        if let Some(t) = inner.trial.as_mut() {
            for draft in held {
                t.write(draft);
            }
        }
    }

    fn abandoned(&self) {
        self.lock().abandoned = true;
    }

    /// The words were not a request (a dictation piece, live text, paused).
    pub(super) fn discard(&self) {
        let mut inner = self.lock();
        inner.draft = None;
        inner.drain();
    }

    /// Mark the previous request wrong (a held one included).
    pub(super) fn flag(&self) -> Option<u64> {
        let mut inner = self.lock();
        inner.draft = None;
        inner.drain();
        if let Some(held) = inner.held.last_mut() {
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
    }
}

/// What a request named. Live text's words stay with the passage: a compose
/// step is recorded by kind and counts only.
fn detail(request: &Request) -> Value {
    match request {
        Request::Compose(_) | Request::Desktop | Request::FieldHolds(_) => Value::Null,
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
        cut.answered();
        let protected = before || protected_focus(self.inner.world().as_deref());
        self.rec.seat(kind, detail, &reply, began, protected);
        reply
    }
}

/// Marks the recorder when a seat request's future is dropped unanswered.
struct Cut(Option<Recorder>);

impl Cut {
    fn answered(mut self) {
        if let Some(rec) = self.0.take() {
            rec.answered();
        }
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
    use std::time::Duration;

    use async_trait::async_trait;
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    use super::super::tests::{Judge, Seat, heard};
    use super::super::{Desk, Mode, listen};
    use super::*;
    use crate::daemon::Daemon;
    use crate::desktop::coordinator::Feedback;

    const CANARY: &str = "zebracanary7Q47";

    #[derive(Default)]
    struct Voice;
    #[async_trait]
    impl Feedback for Voice {
        async fn say(&mut self, _: &str, _: &Daemon, _: &CancellationToken) -> bool {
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

    /// Captures every log line on this thread, at every level.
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

    /// One desk session with the trace on or off. Returns the files under the
    /// temporary home that hold the canary, the log lines, and the trace root.
    fn hostile() -> Vec<String> {
        vec![
            "Click Review.".to_string(),
            format!("Make the {CANARY} sparkle."),
            "Ghost, that was wrong.".to_string(),
            "Exit desktop mode.".to_string(),
        ]
    }

    async fn session(
        on: bool,
        said: Vec<String>,
    ) -> (Vec<PathBuf>, String, PathBuf, tempfile::TempDir) {
        let tmp = tempfile::tempdir().unwrap();
        let d = crate::daemon::tests::daemon(&tmp.path().join("ghost"));
        let root = tmp.path().join("state").join(trial::DIR);
        if on {
            trial::write_switch(
                &root,
                &trial::Switch {
                    on_at: chrono::Utc::now(),
                    max_mb: trial::DEFAULT_MAX_MB,
                },
            )
            .unwrap();
        }
        let mut id = trial::SessionId::of(std::process::id()).unwrap();
        id.started = chrono::Utc::now() - chrono::Duration::minutes(1);
        let lines = Lines::default();
        let writer = lines.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish();
        let _log = tracing::subscriber::set_default(subscriber);
        let mut seat = Seat::default();
        seat.label = "Review".into();
        let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
        desk.warmed = true;
        desk.trial = Recorder::with(Trial::new(root.clone(), id));
        let rec = desk.trial.clone();
        let (tx, mut rx) = mpsc::channel(1);
        let mut mode = Mode::Navigation;
        let mut voice = Voice;
        let script = async move {
            for words in said {
                tokio::time::sleep(Duration::from_secs(2)).await;
                tx.send(heard(&words)).await.unwrap();
            }
        };
        tokio::join!(
            listen(
                &d, &mut mode, &mut seat, &mut voice, &mut rx, None, &mut desk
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
        let log = String::from_utf8_lossy(&lines.0.lock().unwrap()).into_owned();
        (found, log, root, tmp)
    }

    /// The hostile-words fixture: with the trace off the words are nowhere
    /// on disk or in the log; with it on, the only new place is the trace
    /// folder. The journal, audit, store, reports and log stay as they were.
    #[tokio::test(start_paused = true)]
    async fn spoken_words_reach_only_the_trace_folder() {
        let (off, off_log, off_root, _keep) = session(false, hostile()).await;
        assert!(!off_root.exists(), "off leaves no trace folder");
        assert!(!off_log.contains(CANARY), "{off_log}");
        let (on, on_log, root, tmp) = session(true, hostile()).await;
        assert!(!on_log.contains(CANARY), "the trace writes no log line");
        let trace = root.strip_prefix(tmp.path()).unwrap();
        let new: Vec<_> = on.iter().filter(|p| !off.contains(p)).collect();
        assert!(!new.is_empty(), "the trace keeps what was heard");
        for p in &new {
            assert!(p.starts_with(trace), "{} holds the words", p.display());
        }
    }

    /// "That was wrong" flags the request before it, and only while the
    /// trace is on; off, the same words are an ordinary request.
    #[tokio::test(start_paused = true)]
    async fn that_was_wrong_flags_the_previous_request_only_while_on() {
        let (_, _, root, _tmp) = session(true, hostile()).await;
        let dir = trial::show::sessions(&root).pop().unwrap();
        let records = trial::show::records(&dir);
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
        assert!(
            records[0]["done"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["request"] == "click" && d["outcome"] == "Verified"),
            "{}",
            records[0]
        );
        assert!(!records[0]["seen"].as_array().unwrap().is_empty());
        assert!(!records[0]["traces"].as_array().unwrap().is_empty());
        let second = trial::show::verdict(&records[1]);
        assert_eq!(second.stage, "understood", "{second:?} {}", records[1]);
        assert!(!records[1]["understood"].as_array().unwrap().is_empty());
        assert!(!is_flag("that was right"));
        for words in ["that was wrong", "mark that", "that s wrong"] {
            assert!(is_flag(words), "{words}");
        }
    }

    /// Hold: while commands are paused nothing heard is kept, the flag
    /// included, and the record resumes with the next request.
    #[tokio::test(start_paused = true)]
    async fn nothing_heard_while_paused_is_kept() {
        let said = [
            "Pause commands.".to_string(),
            format!("Read me the {CANARY} letter."),
            "Ghost, that was wrong.".to_string(),
            "Resume commands.".to_string(),
            "Click Review.".to_string(),
            "Exit desktop mode.".to_string(),
        ];
        let (found, _, root, tmp) = session(true, said.to_vec()).await;
        assert!(found.is_empty(), "{found:?}");
        let dir = trial::show::sessions(&root).pop().unwrap();
        let heard: Vec<String> = trial::show::records(&dir)
            .iter()
            .map(|r| r["heard"]["words"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(heard, ["Pause commands.", "Click Review."]);
        drop(tmp);
    }
}
