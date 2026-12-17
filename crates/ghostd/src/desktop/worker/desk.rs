//! The seat worker's sole action owner (compositor/README.md, "Worker
//! integration contract"). Frames come from the compositor's clean exports
//! through `Capture::from_seat` into the evidence recorder, so candidates
//! come from pixels with no accessibility bus. Every input is one checked
//! export, one permit, one submission; every result is judged on a fresh
//! export. Nothing is retried. Stop is the compositor's own eventfd, which
//! the coordinator signals directly before anything reaches this worker.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::time::{Instant, sleep};

use super::super::capture::{Capture, Frame};
use super::super::compositor::{
    self, Bind, Client, Descriptors, Field, Permit, Search, Stamp, Window, WindowOp,
};
use super::super::decide::Privacy;
use super::super::evidence::{self, Expect, Seen, Snapshot, Ticket};
use super::super::perception::{Index, protect};
use super::super::pointer::Failure;
use super::super::seat::{
    self, ControlEvidence, CoveredLabel, Crops, Done, Label, Outcome, Reason, Request, Resolved,
    Times, View, WindowInfo, now_ns,
};
use super::super::vision::describe;

#[path = "../seat/compose_actions.rs"]
mod compose_actions;
#[path = "../seat/field_actions.rs"]
mod field_actions;
#[path = "../seat/find_actions.rs"]
mod find_actions;
#[path = "../seat/key_actions.rs"]
mod key_actions;
#[path = "../seat/mark_actions.rs"]
mod mark_actions;
#[path = "../seat/pointer_actions.rs"]
mod pointer_actions;
#[path = "../structure/offer.rs"]
mod structure_offer;
#[path = "../seat/window_actions.rs"]
mod window_actions;
#[path = "../seat/world_actions.rs"]
mod world_actions;

#[cfg(test)]
#[path = "../seat/action_lab.rs"]
mod action_lab;

#[cfg(test)]
#[path = "../seat/session_lab.rs"]
mod session_lab;

#[cfg(test)]
#[path = "../seat/compose_lab.rs"]
mod compose_lab;
#[cfg(test)]
#[path = "../seat/proof_lab.rs"]
mod proof_lab;

#[cfg(test)]
#[path = "../seat/world_lab.rs"]
mod world_lab;

#[cfg(test)]
#[path = "../seat/trace_lab.rs"]
mod trace_lab;

#[cfg(test)]
#[path = "../structure/lab.rs"]
mod structure_lab;

/// How long a Look waits for text read from a current export.
const LOOK: Duration = Duration::from_millis(1800);
/// How long a hover may take to show on a committed export.
const HOVER: Duration = Duration::from_millis(400);
/// How long the effect of one input may take to appear.
const EFFECT: Duration = Duration::from_millis(700);
const HEARTBEAT: Duration = Duration::from_millis(150);
/// How long a sampled export took to arrive on the workstation the waits
/// in this worker were tuned on (a GPU at 60 Hz: one to two frames). On a
/// slower machine, a software renderer or a virtual GPU, every wait for a
/// frame or an effect stretches by how much slower exports arrive there
/// (`Desk::patient`), so a still screen is never "changed" and a tile that
/// landed is never "not there" merely because the machine is slow.
const PACE_NOMINAL: Duration = Duration::from_millis(30);
/// The most a wait stretches: the worker's own request budget (6 s for an
/// action) still bounds the whole.
const PACE_MOST: f64 = 8.;

pub struct Desk {
    client: Arc<Mutex<Client>>,
    permit: Permit,
    capture: Arc<Capture>,
    recorder: evidence::Recorder,
    reader: evidence::Reader,
    /// The announced view: each number's ticket and the words it showed,
    /// so a stale ticket can be renewed for the same words.
    view: Option<(u64, Vec<Numbered>)>,
    views: u64,
    /// What the last view showed, so an unchanged screen keeps its view.
    last: Option<(u64, LookKey)>,
    /// Labels last observed in a window while it was unobscured.
    seen_labels: HashMap<u64, Vec<String>>,
    beating: Arc<AtomicBool>,
    /// Whether this compositor pairs a plain view with a frame (FX):
    /// UNKNOWN until a PAIRED request is answered.
    pairs: Arc<AtomicU8>,
    /// PAIRED refusals before the first acceptance.
    refusals: AtomicU8,
    look_areas: Vec<(u32, [u32; 4])>,
    stop: compositor::Stop,
    window_reference: Option<(u64, u64)>,
    action_view: Option<pointer_actions::CachedActionView>,
    /// The slowest recent arrival of a sampled export, decaying, in ns.
    pace_ns: AtomicU64,
    /// The slowest recent control reply, decaying, in ns (the channel's).
    reply_ns: Arc<AtomicU64>,
    /// While a `ClickIf` runs: its receipt. Every press it makes, the look
    /// again included, rechecks it and lands only on the typed field's own
    /// surface (the window that holds the draft).
    sending: Option<seat::Typed>,
    /// Typed receipts a `ClickIf` already tried: each authorises one press.
    spent: Spent,
    /// The field FocusField itself focused, last: its output, its surface
    /// and the outlined box pressed (buffer pixels).
    focused_box: Option<FocusedBox>,
    /// A live-text passage in progress (`seat::Request::Compose`).
    passage: Option<compose_actions::Passage>,
    search: Option<find_actions::Scan>,
    /// The live desktop model, read from the compositor on every change.
    pub(super) live: crate::desktop::world::Live,
    /// The trial trace's work for the request just answered, done after
    /// its reply is sent ([`Desk::after_reply`]).
    trace_work: Vec<TraceWork>,
}

/// One output of a look for the trace: its node, frame, areas to paint
/// over, and whether it is stale (partial, or behind the newest export).
type LookFrame = (u32, Arc<Frame>, Vec<[u32; 4]>, bool);

/// What the trial trace still has to do for the requests answered so far.
#[derive(Clone)]
enum TraceWork {
    /// A look's pictures under the view number it returned.
    Look {
        dir: std::path::PathBuf,
        view: u64,
        frames: Vec<LookFrame>,
    },
    /// An action's moment.
    Action {
        dir: std::path::PathBuf,
        kind: &'static str,
    },
}

/// A number of the announced view: its ticket and the words it showed.
type Numbered = (u64, Ticket, String);

#[derive(Clone, Copy)]
enum LookScope {
    All,
    Focused,
    Window(u64),
}
#[derive(PartialEq)]
struct LookKey {
    labels: Vec<Label>,
    controls: Vec<ControlEvidence>,
    windows: Vec<WindowInfo>,
    partial: bool,
}

struct LookLabel {
    node: u32,
    rect: [u32; 4],
    words: String,
    kind: evidence::Kind,
    ticket: Ticket,
}

const UNKNOWN: u8 = 0;
const PAIRS: u8 = 1;
const NO_PAIRS: u8 = 2;

impl Drop for Desk {
    fn drop(&mut self) {
        self.live.stop();
        self.beating.store(false, Ordering::Relaxed);
    }
}

fn lock(client: &Mutex<Client>) -> std::sync::MutexGuard<'_, Client> {
    client.lock().unwrap_or_else(|e| e.into_inner())
}

impl Desk {
    /// Attach on the inherited descriptors. Inside the worker's runtime.
    pub fn start(seat: Descriptors) -> std::io::Result<Self> {
        let compositor::Connection {
            client,
            observer,
            permit,
            stop,
            world,
        } = compositor::attach(seat.0)?;
        let capture = Arc::new(Capture::from_seat(observer).ok_or(std::io::ErrorKind::Other)?);
        let recorder = evidence::Recorder::start(&capture).ok_or(std::io::ErrorKind::Other)?;
        let reader = recorder.reader();
        let reply_ns = client.reply_pace();
        let client = Arc::new(Mutex::new(client));
        let beating = Arc::new(AtomicBool::new(true));
        let pairs = Arc::new(AtomicU8::new(UNKNOWN));
        {
            let (client, beating) = (client.clone(), beating.clone());
            std::thread::Builder::new()
                .name("desktop-seat-heartbeat".into())
                .spawn(move || {
                    while beating.load(Ordering::Relaxed) {
                        if let Ok(mut c) = client.try_lock() {
                            let _ = c.heartbeat();
                        }
                        std::thread::sleep(HEARTBEAT);
                    }
                })?;
        }
        let _ = lock(&client).sample();
        // The push line to the coordinator: this worker's stdout, when the
        // owner made it one (`Worker::launch`). Never in a lab test, whose
        // stdout is the test's.
        let line = if std::env::var_os(crate::desktop::world::LINE).is_some() {
            use std::os::fd::AsFd;
            std::io::stdout()
                .as_fd()
                .try_clone_to_owned()
                .ok()
                .map(std::os::unix::net::UnixStream::from)
        } else {
            None
        };
        let live = crate::desktop::world::Live::start(client.clone(), world, line)?;
        let desk = Self {
            live,
            client,
            permit,
            capture,
            recorder,
            reader,
            view: None,
            views: 0,
            last: None,
            seen_labels: HashMap::new(),
            beating,
            pairs,
            refusals: AtomicU8::new(0),
            look_areas: Vec::new(),
            stop,
            window_reference: None,
            action_view: None,
            pace_ns: AtomicU64::new(0),
            reply_ns,
            sending: None,
            spent: Spent::default(),
            focused_box: None,
            passage: None,
            search: None,
            trace_work: Vec::new(),
        };
        desk.warm();
        Ok(desk)
    }

    /// What the first Look would otherwise do cold, done as the worker
    /// attaches and off the request path: the plain view paired with every
    /// output's next frame (the first Look waited a frame cycle or two for
    /// it, 2.6 s under slow frames), and the recognizer started once.
    fn warm(&self) {
        let began = Instant::now();
        self.sample_on(None);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                crate::desktop::perception::warm().await;
                debug(format_args!(
                    "warm: recognizer ready {} ms after attach",
                    began.elapsed().as_millis()
                ));
            });
        }
    }

    /// Attach on renewed endpoints (`compositor::renew`). The compositor
    /// withdrew its grant when the old connection closed; this worker was
    /// started for the operator's own spoken request, so it reconciles the
    /// last release (HEARTBEAT) and asks again (AUTHORIZE) on a committed
    /// export before any input. Nothing from the old connection is replayed.
    pub async fn resume(seat: Descriptors) -> std::io::Result<Self> {
        let desk = Self::start(seat)?;
        let granted = desk.reauthorize().await;
        debug(format_args!(
            "renewed seat: grant {}",
            if granted { "given" } else { "refused" }
        ));
        Ok(desk)
    }

    async fn reauthorize(&self) -> bool {
        let _ = lock(&self.client).heartbeat();
        let Some(node) = self.capture.nodes().first().copied() else {
            return false;
        };
        let end = Instant::now() + self.patient(Duration::from_millis(1500));
        let mut after = 0;
        while Instant::now() < end {
            let Some(stamp) = self
                .export(node, after, Duration::from_millis(500), |s| s.commit != 0)
                .await
            else {
                return false;
            };
            match lock(&self.client).reauthorize_at(stamp) {
                Ok(()) => return true,
                Err(Failure::Changed | Failure::Busy) => after = stamp.sample_ns,
                Err(_) => return false,
            }
        }
        false
    }

    /// The seat connection is over: this worker cannot act again.
    pub fn closed(&self) -> bool {
        self.capture.closed() || self.client.try_lock().is_ok_and(|c| c.closed())
    }

    /// `base`, stretched by how much slower exports arrive here than on the
    /// machine the waits were tuned on, never shortened (`PACE_NOMINAL`).
    /// A busy compositor loop slows both: a frame's arrival and every
    /// reply on the way to verifying it.
    pub(super) fn patient(&self, base: Duration) -> Duration {
        let pace = self.pace_ns.load(Ordering::Relaxed);
        stretch(pace.max(self.reply_ns.load(Ordering::Relaxed)), base)
    }

    /// One sampled export took `took` to arrive (or at least that long,
    /// when it never came): keep the slowest recent, decaying by a quarter.
    pub(super) fn paced(&self, took: Duration) {
        let took = took.as_nanos().min(u128::from(u64::MAX)) as u64;
        let _ = self
            .pace_ns
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |old| {
                Some(slowest(old, took))
            });
    }

    pub async fn handle(&mut self, request: Request) -> super::super::seat::Reply {
        use super::super::seat::Reply;
        let _ = &self.recorder;
        if self.closed() {
            // Retired by a lost reply: say so, so the owner starts a worker
            // that attaches again. Nothing is replayed.
            debug(format_args!("channel retired"));
            return Reply::Done(Done::refused(Outcome::Unavailable));
        }
        let kind = match &request {
            Request::Look | Request::LookFocused | Request::LookWindow(_) => "look",
            Request::Bubble(_) => "bubble",
            Request::Answer(_) => "answer",
            Request::Click { .. } | Request::ClickIf { .. } => "click",
            Request::Type(..) => "type",
            Request::Window(_) | Request::ManageWindow(_) => "window",
            Request::ActionView(_) => "action view",
            Request::Drag(_) => "drag",
            Request::Scroll(_) => "scroll",
            Request::Annotate(_) => "annotate",
            Request::Launch(_) => "launch",
            Request::Find(_) | Request::FindNext(_) => "find",
            Request::Desktop => "desktop",
            Request::Open(_) => "open",
            Request::Apps(_) => "apps",
            Request::Keys { .. } => "keys",
            Request::FocusField { .. } => "field",
            Request::FieldHolds(_) => "holds",
            Request::Compose(_) => "compose",
            Request::TraceMoment => "trace",
        };
        let began = Instant::now();
        let reply = self.dispatch(request).await;
        debug(format_args!(
            "{kind} took {} ms",
            began.elapsed().as_millis()
        ));
        self.debug_frames(&format!("after-{kind}"));
        // The trial trace looks at the action's moment after the reply is
        // sent, never before it. A live-text step is left to the request's
        // own end (`TraceMoment`), so a passage pays nothing per step.
        if !matches!(
            kind,
            "look" | "bubble" | "answer" | "desktop" | "holds" | "compose" | "trace"
        ) && let Some(dir) = trial_frames()
        {
            self.trace_work.push(TraceWork::Action { dir, kind });
        }
        reply
    }

    /// The trial trace's work for the requests answered so far, after their
    /// replies were sent. The server stops waiting on it when the next
    /// request arrives: an item leaves the queue only once it is done, so
    /// one cut short is done again later, and `TraceMoment` finishes it all
    /// before it answers.
    pub async fn after_reply(&mut self) {
        while let Some(work) = self.trace_work.first().cloned() {
            match work {
                TraceWork::Action { dir, kind } => self.trial_after(&dir, kind).await,
                TraceWork::Look { dir, view, frames } => {
                    let what = format!("look-{view}");
                    let mut fresh = None;
                    for (node, frame, masks, stale) in frames {
                        let own = frame.fields().map(<[Field]>::to_vec);
                        if stale {
                            // A partial or behind look: the moment's own
                            // records decide first (unknown withholds).
                            if fresh.is_none() {
                                fresh = Some(self.fields_now().await);
                            }
                            let now = fresh.as_ref().and_then(Option::as_deref);
                            if crate::desktop::trial::fields_withhold(now).is_some() {
                                trial_frame(&dir, &what, node, frame, masks, now, false);
                                continue;
                            }
                        }
                        // The frame the view was read from, judged by its
                        // own records too.
                        trial_frame(&dir, &what, node, frame, masks, own.as_deref(), true);
                    }
                }
            }
            self.trace_work.remove(0);
        }
    }

    /// The compositor's field records now, on the newest export (FIELDS
    /// covers the whole scene), asking on a committed one if that is refused.
    async fn fields_now(&self) -> Option<Vec<Field>> {
        let nodes = self.capture.nodes();
        for &node in &nodes {
            if let Some(stamp) = self.capture.stamp(node)
                && let Ok(f) = lock(&self.client).fields_at(stamp)
            {
                return Some(f);
            }
        }
        let node = *nodes.first()?;
        self.fields(node).await.map(|(_, f)| f)
    }

    async fn dispatch(&mut self, request: Request) -> super::super::seat::Reply {
        use super::super::seat::Reply;
        match request {
            Request::TraceMoment => {
                // Everything before it first: its markers are on disk once
                // this is answered.
                self.after_reply().await;
                let now = self.fields_now().await;
                Reply::Done(
                    match crate::desktop::trial::fields_withhold(now.as_deref()) {
                        None => Done::refused(Outcome::Verified),
                        Some(_) => Done::because(Outcome::Refused, Reason::Protected),
                    },
                )
            }
            Request::Look | Request::LookFocused | Request::LookWindow(_) => {
                let began = Instant::now();
                let target = match request {
                    Request::LookFocused => LookScope::Focused,
                    Request::LookWindow(id) => LookScope::Window(id),
                    _ => LookScope::All,
                };
                let mut view = self.look(target).await;
                let looked = Instant::now();
                if let Some(v) = view.as_mut()
                    && v.focused_field.is_none()
                    && self.pairs.load(Ordering::Relaxed) == NO_PAIRS
                {
                    v.focused_field = self.focused_field().await;
                }
                debug(format_args!(
                    "look stages: view_ms={} field_ms={}",
                    (looked - began).as_millis(),
                    looked.elapsed().as_millis()
                ));
                Reply::Look(view)
            }
            Request::ActionView(target) => Reply::ActionView(self.action_view(target).await),
            // The model needs no permit and consumes no view.
            Request::Desktop => Reply::Desktop(self.desktop().await.map(Box::new)),
            // Feedback only: no permit, no view consumed.
            Request::Bubble(text) => Reply::Done(self.bubble(text.as_ref().map(|t| t.0.as_str()))),
            // A question to the compositor: no permit, no input, no view consumed.
            Request::FieldHolds(text) => Reply::Done(self.field_holds(&text.0).await),
            // Live text binds to its field by identity: no view consumed.
            Request::Compose(step) => Reply::Composed(self.compose(step).await),
            Request::Answer(command) => Reply::Done(self.draw_answer(command).await),
            other => {
                // Any action consumes the announced view, whatever its outcome.
                self.sending = None;
                let view = self.view.take();
                self.permit.clear();
                if !matches!(
                    other,
                    Request::Drag(_)
                        | Request::Scroll(_)
                        | Request::Annotate(seat::MarkAction::PlaceNote(..))
                ) {
                    self.action_view = None;
                }
                // A send after dictation: press only while the receipt holds.
                let (other, typed) = match other {
                    Request::ClickIf {
                        view,
                        number,
                        typed,
                    } => {
                        // One send attempt per receipt, delivered or not: a
                        // receipt kept for verification never authorises a
                        // second press.
                        if !self.spent.spend(typed) {
                            debug(format_args!("click: that typed receipt was already used"));
                            return Reply::Done(Done::because(
                                Outcome::Refused,
                                Reason::DraftChanged,
                            ));
                        }
                        (Request::Click { view, number }, Some(typed))
                    }
                    other => (other, None),
                };
                self.sending = typed;
                Reply::Done(match other {
                    Request::Click { view: id, number } => match view {
                        Some((v, tickets)) if v == id => {
                            match tickets.into_iter().find(|(n, _, _)| *n == number) {
                                Some((_, ticket, words)) => {
                                    if let Some(typed) = typed
                                        && !self.still_typed(ticket.node, typed).await
                                    {
                                        debug(format_args!(
                                            "click: the typed field's receipt no longer holds"
                                        ));
                                        return Reply::Done(Done::because(
                                            Outcome::Refused,
                                            Reason::DraftChanged,
                                        ));
                                    }
                                    let done = self.click(ticket, &words).await;
                                    self.again_by_words(done, &words).await
                                }
                                None => {
                                    debug(format_args!("click: no number {number} in view {v}"));
                                    Done::refused(Outcome::Changed)
                                }
                            }
                        }
                        other => {
                            debug(format_args!(
                                "click: view {id} is not the announced one ({:?})",
                                other.map(|(v, _)| v)
                            ));
                            Done::refused(Outcome::Changed)
                        }
                    },
                    // Changed means nothing was sent: one fresh attempt on a
                    // fresh scene, never more, and never after Uncertain.
                    Request::Type(text, into) => {
                        let done = self.type_text(&text.0, into.as_deref()).await;
                        match done.outcome {
                            Outcome::Changed => self.type_text(&text.0, into.as_deref()).await,
                            _ => done,
                        }
                    }
                    Request::Window(place) => {
                        let action = seat::WindowAction::Place(seat::WindowTarget::Focused, place);
                        let done = self.window_action(action.clone(), false).await;
                        match done.outcome {
                            Outcome::Changed => self.window_action(action, false).await,
                            _ => done,
                        }
                    }
                    Request::ManageWindow(action) => {
                        let done = self.window_action(action.clone(), false).await;
                        match done.outcome {
                            Outcome::Changed => self.window_action(action, false).await,
                            _ => done,
                        }
                    }
                    // Changed means nothing was sent: look again at the same
                    // window and act once on the new view, as a click does.
                    // Never after Uncertain, and never a third time.
                    Request::Drag(action) => {
                        let seen = self.seen_for(action.view, Some(&action.label));
                        let done = self.drag_path(action.clone()).await;
                        match (done.outcome, seen) {
                            (Outcome::Changed, Some(seen)) => {
                                match self.drag_again(&seen, &action).await {
                                    Some(again) => self.drag_path(again).await,
                                    None => done,
                                }
                            }
                            _ => done,
                        }
                    }
                    Request::Scroll(action) => {
                        let seen = self.seen_for(action.view, None);
                        let done = self.scroll_page(action.clone()).await;
                        let done = match (done.outcome, seen) {
                            (Outcome::Changed, Some(seen)) => {
                                match self.scroll_again(&seen, &action).await {
                                    Some(again) => self.scroll_page(again).await,
                                    None => done,
                                }
                            }
                            _ => done,
                        };
                        find_actions::scrolled(&mut self.search, &action, done)
                    }
                    // Marks are in the window's own coordinates: a changed
                    // screen needs only a fresh scene (and a fresh view for
                    // a placed note), then one more try.
                    Request::Annotate(action) => {
                        let done = self.mark_action(action.clone()).await;
                        match done.outcome {
                            Outcome::Changed => {
                                if let seat::MarkAction::PlaceNote(target, _) = &action {
                                    let _ = self.action_view(target.clone()).await;
                                }
                                self.mark_action(action).await
                            }
                            _ => done,
                        }
                    }
                    // A spoken name: resolved on the model's catalog, a
                    // running application brought forward, a site or a
                    // folder opened (`world_actions`).
                    Request::Launch(name) => {
                        self.open(crate::desktop::world::Open {
                            target: crate::desktop::world::OpenTarget::Named(name),
                            new_window: false,
                        })
                        .await
                    }
                    Request::Find(words) => self.find(&words).await,
                    Request::FindNext(words) => self.find_next(&words).await,
                    Request::Open(open) => self.open(open).await,
                    Request::Apps(action) => self.apps(action).await,
                    Request::Keys { window, chord } => self.keys(window, chord).await,
                    Request::FocusField {
                        window,
                        near,
                        exclude,
                    } => self.focus_field(window, near, exclude).await,
                    Request::Look
                    | Request::LookFocused
                    | Request::LookWindow(_)
                    | Request::Bubble(_)
                    | Request::Answer(_)
                    | Request::ActionView(_)
                    | Request::Desktop
                    | Request::FieldHolds(_)
                    | Request::Compose(_)
                    | Request::TraceMoment
                    | Request::ClickIf { .. } => unreachable!(),
                })
            }
        }
    }

    /// The words heard so far beside the pointer, on the pointer's output,
    /// or nothing. The overlay is never in the clean exports Ghost reads.
    fn bubble(&mut self, text: Option<&str>) -> Done {
        let mut client = lock(&self.client);
        let Some(text) = text.filter(|t| !t.trim().is_empty()) else {
            return match client.hide_drawing() {
                Ok(()) => Done::refused(Outcome::Verified),
                Err(_) => Done::refused(Outcome::Unavailable),
            };
        };
        // The last words that fit one label, cut on a character boundary.
        let mut start = text.len().saturating_sub(120);
        while !text.is_char_boundary(start) {
            start += 1;
        }
        let shown = &text[start..];
        for node in self.capture.nodes() {
            let Some(stamp) = self.capture.stamp(node) else {
                continue;
            };
            let [left, top, w, h] = super::super::capture::seat_logical(&stamp);
            let [px, py] = stamp.pointer;
            if px < f64::from(left)
                || py < f64::from(top)
                || px >= f64::from(left + w)
                || py >= f64::from(top + h)
            {
                continue;
            }
            let scale = f64::from(stamp.scale_milli.max(1)) / 1000.;
            let at = |v: f64, origin: i32, size: u32| {
                (((v - f64::from(origin)) * scale) as i64 + 24).clamp(0, i64::from(size) - 1) as u16
            };
            let point = [at(px, left, stamp.size[0]), at(py, top, stamp.size[1])];
            let drawn = client.draw_at(stamp, &[compositor::Drawing::Label(point, shown)]);
            return Done::refused(if drawn.is_ok() {
                Outcome::Verified
            } else {
                Outcome::Unavailable
            });
        }
        Done::refused(Outcome::Unavailable)
    }

    /// Ask for new exports. On FX one PAIRED request asks for the plain view
    /// beside the displayed one on every output at once (or on `node`), so
    /// a Look no longer waits for the outputs to take turns. On stock Sway,
    /// or with `GHOST_SEAT_PLAIN=0` (a disposable session's comparison
    /// switch), an ordinary sample only.
    fn sample_on(&self, node: Option<u32>) {
        if self.pairs.load(Ordering::Relaxed) == UNKNOWN
            && std::env::var("GHOST_SEAT_PLAIN").is_ok_and(|v| v == "0")
        {
            self.pairs.store(NO_PAIRS, Ordering::Relaxed);
        }
        if self.pairs.load(Ordering::Relaxed) != NO_PAIRS {
            let any = node
                .or_else(|| self.capture.nodes().first().copied())
                .and_then(|n| self.capture.stamp(n));
            if let Some(stamp) = any {
                let asked = match node {
                    Some(_) => lock(&self.client).request_paired(stamp),
                    None => lock(&self.client).request_paired_all(stamp.generation),
                };
                match asked {
                    Ok(()) => {
                        if self.pairs.swap(PAIRS, Ordering::Relaxed) == UNKNOWN {
                            debug(format_args!("pairs: plain view on"));
                        }
                        return;
                    }
                    Err(Failure::Changed) if self.pairs.load(Ordering::Relaxed) == UNKNOWN => {
                        // Stock Sway refuses the unknown operation every time.
                        if self.refusals.fetch_add(1, Ordering::Relaxed) >= 4 {
                            self.pairs.store(NO_PAIRS, Ordering::Relaxed);
                            debug(format_args!("pairs: not offered; displayed view only"));
                        }
                    }
                    Err(_) => {}
                }
            }
        }
        let _ = lock(&self.client).sample();
    }

    /// A disposable session's fixture pixels only, never by default: the
    /// plain view of every output, for the failure ledger.
    fn debug_frames(&self, what: &str) {
        let Some(dir) = std::env::var_os("GHOST_SEAT_DEBUG_FRAMES") else {
            return;
        };
        for node in self.capture.nodes() {
            if let Some(f) = self.frame(node)
                && let Some(png) = plain_png(&f, &self.label_areas(node))
            {
                let path =
                    std::path::Path::new(&dir).join(format!("{what}-{}-{node}.png", now_ns()));
                let _ = std::fs::write(path, png);
            }
        }
    }

    pub(super) fn frame_delay(&self, node: u32) -> Duration {
        let ns = self
            .capture
            .arrival(node)
            .map_or(0, |a| (a.received - a.pts).max(0) as u64);
        Duration::from_nanos(ns).min(Duration::from_secs(6))
    }

    pub(super) fn frame_wait(&self, node: u32, limit: Duration) -> Duration {
        let reply = Duration::from_nanos(self.reply_ns.load(Ordering::Relaxed));
        self.patient(limit)
            .max(reply + self.frame_delay(node) + limit)
    }

    pub(super) fn retry_sample_after(&self, node: u32) -> Duration {
        Duration::from_nanos(self.reply_ns.load(Ordering::Relaxed))
            .max(self.frame_delay(node) / 2)
            .clamp(Duration::from_millis(30), Duration::from_millis(750))
    }

    /// The newest export of `node` sampled after `after` that satisfies
    /// `ready`, asking the compositor for new exports while waiting.
    async fn export(
        &self,
        node: u32,
        after: u64,
        limit: Duration,
        ready: impl Fn(&Stamp) -> bool,
    ) -> Option<Stamp> {
        let end = Instant::now() + self.frame_wait(node, limit);
        let mut asked = None;
        let mut first: Option<Instant> = None;
        loop {
            if let Some(s) = self.capture.stamp(node)
                && s.sample_ns > after
                && ready(&s)
            {
                if let Some(first) = first {
                    self.paced(first.elapsed());
                }
                return Some(s);
            }
            if Instant::now() >= end || self.capture.closed() {
                // Learn only from silence: no export at all since asking.
                // A frame that came but did not satisfy `ready` says
                // nothing about how slowly frames arrive.
                let silent = self
                    .capture
                    .stamp(node)
                    .is_none_or(|s| s.sample_ns <= after);
                if let Some(first) = first.filter(|_| silent) {
                    self.paced(first.elapsed());
                }
                return None;
            }
            first.get_or_insert_with(Instant::now);
            if asked.is_none_or(|at: Instant| at.elapsed() >= self.retry_sample_after(node)) {
                self.sample_on(Some(node));
                asked = Some(Instant::now());
            }
            sleep(Duration::from_millis(3)).await;
        }
    }

    /// One submission on the newest committed export of `node` sampled
    /// after `after`. The compositor refuses (`Changed`, nothing sent) while
    /// damage is pending or the export is over 100 ms old, as when a caret
    /// blinks; then arm again on a newer export, a few times. Any other
    /// result, an uncertain one above all, is final.
    async fn submit<T>(
        &self,
        node: u32,
        after: u64,
        ready: impl Fn(&Stamp) -> bool,
        mut op: impl FnMut(&mut Client) -> Result<T, Failure>,
    ) -> Result<(T, Stamp), Failure> {
        let end = Instant::now() + self.patient(Duration::from_millis(600));
        let mut after = after;
        loop {
            let Some(stamp) = self
                .export(node, after, Duration::from_millis(150), |s| {
                    s.commit != 0 && ready(s)
                })
                .await
            else {
                return Err(Failure::Changed);
            };
            self.permit.arm_stamp(stamp);
            let result = op(&mut lock(&self.client));
            match result {
                Err(Failure::Changed) if Instant::now() < end => {
                    debug(format_args!("refused on a busy export; arming again"));
                    after = stamp.sample_ns;
                }
                Ok(v) => return Ok((v, stamp)),
                Err(e) => return Err(e),
            }
        }
    }

    fn snapshot(&self, node: u32) -> Option<Snapshot> {
        self.reader.snapshot(node).filter(|s| s.usable.is_ok())
    }

    async fn look(&mut self, target: LookScope) -> Option<View> {
        self.view = None;
        let start_at = Instant::now();
        // WINDOWS is global. Its receipt carries focus, so a scoped Look
        // can leave the other exports and their OCR jobs alone.
        let windows = self.windows().await;
        let windows_ms = start_at.elapsed().as_millis();
        let selected = windows.as_ref().and_then(|list| {
            list.iter().find(|w| {
                w.id != 0
                    && w.output != 0
                    && match target {
                        LookScope::Window(id) => w.id == id,
                        _ => w.focused,
                    }
            })
        });
        let expected: Vec<u32> = windows
            .iter()
            .flatten()
            .filter(|w| {
                w.id != 0
                    && !w.minimized
                    && (matches!(target, LookScope::All) || selected.is_some_and(|s| w.id == s.id))
            })
            .filter_map(|w| u32::try_from(w.output).ok().filter(|&node| node != 0))
            .collect();
        let scope_started = Instant::now();
        let scope_budget = self.patient(LOOK).min(Duration::from_secs(6));
        let mut nodes = self.capture.nodes();
        let mut asked = None;
        // On a cold connection a blank output may arrive before the one
        // containing the window. Do not turn that into a complete view.
        while expected.iter().any(|node| !nodes.contains(node))
            && !self.capture.closed()
            && scope_started.elapsed() < scope_budget
        {
            if asked.is_none_or(|at: Instant| at.elapsed() >= Duration::from_millis(300)) {
                self.sample_on(None);
                asked = Some(Instant::now());
            }
            sleep(Duration::from_millis(5)).await;
            nodes = self.capture.nodes();
        }
        let missing_output = expected.iter().any(|node| !nodes.contains(node));
        let scope_wait_ms = scope_started.elapsed().as_millis();
        let scope: Vec<_> = nodes
            .iter()
            .filter_map(|&node| {
                let stamp = self.capture.stamp(node)?;
                let [w, h] = stamp.size;
                let whole = [0, 0, w, h];
                if matches!(target, LookScope::All) {
                    return Some((node, whole));
                }
                match selected {
                    Some(window) if window.output == u64::from(node) => {
                        Some((node, buffer_rect(&stamp, window.bounds).unwrap_or(whole)))
                    }
                    None if matches!(target, LookScope::Focused)
                        && nodes.first() == Some(&node) =>
                    {
                        Some((node, whole))
                    }
                    _ => None,
                }
            })
            .collect();
        if scope.is_empty() {
            debug(format_args!(
                "look stages: windows_ms={windows_ms} scope_wait_ms={scope_wait_ms} no output"
            ));
            return None;
        }
        let initial: HashMap<_, _> = scope
            .iter()
            .filter_map(|&(node, _)| {
                let arrival = self.capture.arrival(node)?;
                Some((node, (arrival.generation, arrival.sequence)))
            })
            .collect();
        let reader = self.reader.clone();
        let reading = reader.read(&scope);
        let budget = scope
            .iter()
            .map(|(node, _)| self.frame_wait(*node, LOOK))
            .max()?
            .min(Duration::from_secs(6));
        let end = scope_started + budget;
        let deadline_ns =
            now_ns() + end.saturating_duration_since(Instant::now()).as_nanos() as u64;
        let wait_started = Instant::now();
        let mut first_frame_ms = None;
        let mut asked = HashMap::<u32, Instant>::new();
        let (snapshots, mut partial) = loop {
            let mut snaps = Vec::with_capacity(scope.len());
            let mut refresh = Vec::new();
            let mut whole = true;
            for &(node, area) in &scope {
                let behind = self.capture.behind(node);
                let usable = reader
                    .snapshot_frame(node, area)
                    .filter(|(snap, frame, _)| {
                        snap.usable.is_ok()
                            && (self.pairs.load(Ordering::Relaxed) == NO_PAIRS || frame.plain())
                    });
                if behind || usable.is_none() {
                    refresh.push(node);
                }
                if let Some((s, frame, page)) = usable {
                    first_frame_ms.get_or_insert_with(|| wait_started.elapsed().as_millis());
                    // A displayed-only repaint can arrive ahead of a clean pair.
                    // Its older pair is still evidence of what was read. Mark the
                    // view partial and refresh the ticket before attempting input.
                    whole &= !behind && page == Some(s.mark);
                    // Reuse unchanged OCR, which advances with the frame.
                    // An earlier page from this mapping can no longer name
                    // the controls after a redraw that preceded this Look.
                    if page.is_some_and(|p| {
                        p.generation == s.mark.generation
                            && initial.get(&node).is_none_or(|&(generation, sequence)| {
                                p.generation != generation || p.sequence >= sequence
                            })
                    }) {
                        snaps.push((s, frame));
                    }
                } else {
                    whole = false;
                }
            }
            if whole && snaps.len() == scope.len() {
                break (snaps, false);
            }
            let named = snaps
                .iter()
                .any(|(s, _)| s.candidates.iter().any(|c| c.words.is_some()));
            if (snaps.len() == scope.len()
                && named
                && wait_started.elapsed() >= Duration::from_millis(250))
                || Instant::now() >= end
                || self.capture.closed()
            {
                if snaps.is_empty() {
                    debug(format_args!(
                        "look stages: windows_ms={windows_ms} scope_wait_ms={scope_wait_ms} wait_ms={} no readable frame",
                        wait_started.elapsed().as_millis()
                    ));
                    return None;
                }
                break (snaps, true);
            }
            for node in refresh {
                if asked
                    .get(&node)
                    .is_none_or(|at| at.elapsed() >= self.retry_sample_after(node))
                {
                    self.sample_on(Some(node));
                    asked.insert(node, Instant::now());
                }
            }
            sleep(Duration::from_millis(5)).await;
        };
        drop(reading);
        let waited_ms = wait_started.elapsed().as_millis();
        self.look_areas.clone_from(&scope);
        let within = |node, rect| {
            scope
                .iter()
                .any(|&(n, a)| n == node && evidence::tiles::contains(a, rect))
        };
        let frame_ns = snapshots
            .iter()
            .map(|(s, _)| s.mark.pts as u64)
            .max()
            .unwrap_or(0);
        let (snapshots, mut frames): (Vec<_>, HashMap<_, _>) = snapshots
            .into_iter()
            .map(|(s, frame)| {
                let node = s.node;
                (s, (node, frame))
            })
            .unzip();
        partial |= windows.is_none() || missing_output;
        // A scene query may have waited while the window or output moved.
        // Never attach geometry from the new scene to an old pixel mapping.
        frames.retain(|&node, frame| {
            partial |= self.capture.behind(node);
            frame
                .stamp()
                .zip(self.capture.stamp(node))
                .is_some_and(|(a, b)| {
                    a.epoch == b.epoch
                        && a.generation == b.generation
                        && a.origin == b.origin
                        && a.scale_milli == b.scale_milli
                        && a.size == b.size
                        && a.transform == b.transform
                })
        });
        partial |= frames.len() != snapshots.len();
        let masks: HashMap<_, _> = frames
            .iter()
            .map(|(&n, f)| {
                let [w, h] = f.size();
                let whole = [0, 0, w, h];
                let mut masks = super::super::perception::masks(f, whole);
                masks.extend(
                    snapshots
                        .iter()
                        .find(|s| s.node == n)
                        .into_iter()
                        .flat_map(|s| &s.readings)
                        .filter(|(_, words)| protect::labels_secret(&words.0))
                        .flat_map(|(rect, _)| protect::label_areas(*rect, whole)),
                );
                (n, masks)
            })
            .collect();

        let mut found: Vec<LookLabel> = Vec::new();
        for s in &snapshots {
            let Some(hidden) = masks.get(&s.node) else {
                continue;
            };
            for c in &s.candidates {
                let Some(words) = &c.words else { continue };
                let words = words.0.trim();
                if words.is_empty()
                    || words.len() > 128
                    || !within(s.node, c.rect)
                    || hidden.iter().any(|&r| evidence::tiles::overlaps(r, c.rect))
                {
                    continue;
                }
                found.push(LookLabel {
                    node: s.node,
                    rect: c.rect,
                    words: words.into(),
                    kind: c.kind,
                    ticket: c.ticket,
                });
            }
        }
        // One control seen twice (its shape and its text line).
        let duplicate: Vec<bool> = found
            .iter()
            .enumerate()
            .map(|(i, l)| {
                found.iter().enumerate().any(|(j, o)| {
                    let [x, y, w, h] = l.rect;
                    let [a, b, c, d] = o.rect;
                    l.node == o.node
                        && (c * d > w * h || (j < i && l.rect == o.rect))
                        && (a..a + c).contains(&(x + w / 2))
                        && (b..b + d).contains(&(y + h / 2))
                        && super::super::vision::locate::fit(&l.words, &o.words)
                            == Some(super::super::vision::locate::Fit::Exact)
                })
            })
            .collect();
        let mut duplicate = duplicate.into_iter();
        found.retain(|_| !duplicate.next().unwrap_or_default());
        found.sort_by_key(|l| (l.node, l.rect[1] / 8, l.rect[0]));

        let windows = windows.unwrap_or_default();
        let in_buffer = |node, bounds| {
            frames
                .get(&node)?
                .stamp()
                .and_then(|s| buffer_rect(&s, bounds))
        };
        let infos: Vec<WindowInfo> = windows
            .iter()
            .filter(|w| w.id != 0)
            .map(|w| {
                let title = u32::try_from(w.output)
                    .ok()
                    .and_then(|node| {
                        let rect = in_buffer(node, w.bounds)?;
                        let hidden = masks.get(&node)?;
                        (!w.minimized
                            && !protect::manager(&w.app_id)
                            && !protect::labels_secret(&w.title)
                            && !hidden.iter().any(|&r| evidence::tiles::overlaps(r, rect)))
                        .then(|| w.title.clone())
                    })
                    .unwrap_or_default();
                WindowInfo {
                    id: w.id,
                    output: w.output,
                    focused: w.focused,
                    bounds: w.bounds,
                    app_id: w.app_id.clone(),
                    title,
                }
            })
            .collect();
        let area = |node: u32, w: &WindowInfo| {
            (u64::from(node) == w.output)
                .then(|| in_buffer(node, w.bounds))
                .flatten()
        };
        let on = |l: &LookLabel, w: &WindowInfo| {
            area(l.node, w).is_some_and(|r| evidence::tiles::contains(r, l.rect))
        };
        let dialog = crate::desktop::vision::locate::in_front(&infos);
        if let Some(dialog) = dialog {
            found.retain(|l| on(l, dialog));
        }
        let focused = infos.iter().find(|w| w.focused);
        if let Some(focused) = focused {
            found.sort_by_key(|l| !on(l, focused));
        }
        let mut reading_bytes = 0;
        let mut readings = Vec::new();
        let mut lines: Vec<_> = snapshots
            .iter()
            .flat_map(|s| {
                s.readings
                    .iter()
                    .map(|(rect, words)| (s.node, *rect, &words.0))
            })
            .collect();
        lines.sort_by_key(|&(node, r, _)| {
            let in_focus = focused
                .and_then(|w| area(node, w))
                .is_some_and(|a| evidence::tiles::contains(a, r));
            (!in_focus, node, r[1] / 8, r[0])
        });
        partial |= snapshots.iter().any(|s| s.readings_truncated);
        for (node, rect, words) in lines {
            let Some(hidden) = masks.get(&node) else {
                continue;
            };
            if !within(node, rect)
                || hidden.iter().any(|&m| evidence::tiles::overlaps(m, rect))
                || dialog.is_some_and(|w| {
                    area(node, w).is_none_or(|a| !evidence::tiles::contains(a, rect))
                })
            {
                continue;
            }
            reading_bytes += words.len();
            if readings.len() == 128 || reading_bytes > 8192 {
                partial = true;
                break;
            }
            readings.push(words.clone());
        }
        partial |= found.len() > 64;
        found.truncate(64);
        let mut labels = Vec::new();
        let mut tickets = Vec::new();
        let mut controls = Vec::new();
        let mut visible_labels: HashMap<u64, Vec<String>> = HashMap::new();
        for (i, l) in found.into_iter().enumerate() {
            let number = i as u64 + 1;
            let owner = infos.iter().rev().find(|w| on(&l, w));
            let Some(frame) = frames.get(&l.node) else {
                continue;
            };
            let [w, h] = frame.size();
            let [_, _, width, height] = l.rect;
            let scale = frame.stamp().map_or(1000, |s| s.scale_milli.max(1));
            let logical = |px| px * 1000 / scale;
            let boxed = l.kind == evidence::Kind::Control
                || (l.kind == evidence::Kind::Mark
                    && (30..=640).contains(&logical(width))
                    && (20..=120).contains(&logical(height)));
            let control = ControlEvidence {
                number,
                output: l.node,
                rect: l.rect,
                window: owner.map(|w| w.id),
                area: owner.and_then(|w| area(l.node, w)).unwrap_or([0, 0, w, h]),
                boxed,
                colour: boxed
                    .then(|| describe::fill_colour(frame, l.rect, &masks[&l.node]))
                    .flatten(),
            };
            if let Some(window) = owner {
                visible_labels
                    .entry(window.id)
                    .or_default()
                    .push(l.words.clone());
            }
            tickets.push((number, l.ticket, l.words.clone()));
            labels.push(Label {
                number,
                words: l.words,
            });
            controls.push(control);
        }

        if !windows.is_empty() {
            self.seen_labels
                .retain(|id, _| windows.iter().any(|w| w.id == *id));
        }
        let mut covered = Vec::new();
        for (i, window) in infos.iter().enumerate() {
            if let Some(top) = describe::covering_window(&infos, i) {
                if let Some(words) = self.seen_labels.get(&window.id) {
                    covered.extend(
                        words
                            .iter()
                            .map(|words| CoveredLabel {
                                words: words.clone(),
                                window: window.id,
                                covering: top.id,
                            })
                            .take(64usize.saturating_sub(covered.len())),
                    );
                }
            } else if let Some(words) = visible_labels.remove(&window.id) {
                self.seen_labels.insert(window.id, words);
            }
        }

        debug(format_args!(
            "look: {} labels on {} outputs (partial={partial})",
            labels.len(),
            snapshots.len()
        ));
        for s in &snapshots {
            debug(format_args!(
                "look: output {} text {:?}, {} shapes, {} named",
                s.node,
                s.coverage.text,
                s.candidates.len(),
                s.candidates.iter().filter(|c| c.words.is_some()).count()
            ));
            // A disposable session's fixture pixels only, never by default.
            if let Some(dir) = std::env::var_os("GHOST_SEAT_DEBUG_FRAMES")
                && let Some(f) = frames.get(&s.node)
                && let Some(png) = plain_png(f, &masks[&s.node])
            {
                let path = std::path::Path::new(&dir).join(format!(
                    "look-{}-{}-{}.png",
                    self.views + 1,
                    s.node,
                    now_ns()
                ));
                let _ = std::fs::write(path, png);
            }
        }
        debug(format_args!(
            "look stages: windows_ms={windows_ms} scope_wait_ms={scope_wait_ms} first_frame_ms={} wait_ms={waited_ms} assemble_ms={}",
            first_frame_ms.unwrap_or_default(),
            start_at.elapsed().as_millis() - waited_ms - windows_ms - scope_wait_ms
        ));
        let focused_field = infos
            .iter()
            .find(|w| w.focused)
            .and_then(|w| frames.get(&u32::try_from(w.output).ok()?))
            .and_then(|f| {
                let mut editors = f.fields()?.iter().filter(|field| field.editing());
                let field = editors.next()?;
                editors.next().is_none().then_some(seat::FieldRef {
                    surface: field.surface,
                    protected: field.protected_input() || field.protected_app(),
                })
            });
        let key = LookKey {
            labels,
            controls,
            windows: infos,
            partial,
        };
        let view = match &self.last {
            Some((id, before)) if *before == key => *id,
            _ => {
                self.views += 1;
                self.views
            }
        };
        let (labels, controls, windows) = (
            key.labels.clone(),
            key.controls.clone(),
            key.windows.clone(),
        );
        self.last = Some((view, key));
        self.view = Some((view, tickets));
        // The trial trace: each output's picture under the view number this
        // look returns, kept after the reply is sent. A partial look, or a
        // frame behind the newest export, is not of the moment.
        if let Some(dir) = trial_frames() {
            let frames = snapshots
                .iter()
                .filter_map(|s| {
                    let f = frames.get(&s.node)?;
                    let stale = partial
                        || self.capture.behind(s.node)
                        || !same_export(f.stamp(), self.capture.stamp(s.node));
                    Some((s.node, f.clone(), masks[&s.node].clone(), stale))
                })
                .collect();
            self.trace_work.push(TraceWork::Look { dir, view, frames });
        }
        Some(View {
            view,
            labels,
            readings,
            windows,
            controls,
            covered,
            partial,
            deadline_ns,
            frame_ns,
            ready_ns: now_ns(),
            focused_field,
        })
    }

    /// The scene's windows on a current committed export. A busy export
    /// (pending damage) is refused; ask again on a newer one.
    async fn windows(&self) -> Option<Vec<Window>> {
        let started = Instant::now();
        let node = loop {
            if let Some(node) = self.capture.nodes().first() {
                break *node;
            }
            if started.elapsed() >= LOOK || self.capture.closed() {
                return None;
            }
            sleep(Duration::from_millis(5)).await;
        };
        let limit = Duration::from_millis(800);
        let end = Instant::now() + self.frame_wait(node, limit);
        let mut after = 0;
        while Instant::now() < end {
            let stamp = self
                .export(node, after, Duration::from_millis(200), |s| s.commit != 0)
                .await?;
            let listed = lock(&self.client).windows_at(stamp);
            match listed {
                Ok(list) => return Some(list),
                Err(Failure::Changed) => after = stamp.sample_ns,
                Err(_) => return None,
            }
        }
        None
    }

    fn frame(&self, node: u32) -> Option<Arc<Frame>> {
        Some(self.capture.observe(node)?.frame)
    }

    /// The ticket's target on current evidence, waiting a little for a
    /// newer export. A ticket whose evidence moved on for reasons that need
    /// not touch it (a new scene epoch, the control redrawn, a look-alike
    /// appearing elsewhere) is renewed once: the one candidate on the same
    /// output with the same words, read from current evidence. Nothing is
    /// ever pressed on evidence that is not current.
    async fn current(&mut self, ticket: Ticket, words: &str) -> Option<(Ticket, [u32; 4])> {
        let node = ticket.node;
        let mut ticket = ticket;
        let mut renewed = false;
        let mut until = Instant::now() + self.patient(Duration::from_millis(400));
        let mut asked = Instant::now() - Duration::from_secs(1);
        loop {
            let verdict = self.reader.still(&ticket);
            if let evidence::Verdict::Current { rect, .. } = verdict {
                return Some((ticket, rect));
            }
            if matches!(verdict, evidence::Verdict::Refuse(_)) || Instant::now() >= until {
                if renewed {
                    debug(format_args!(
                        "click: target not current after renewal: {verdict:?}"
                    ));
                    return None;
                }
                debug(format_args!("click: renewing the target: {verdict:?}"));
                renewed = true;
                ticket = self.renew(node, words).await?;
                until = Instant::now() + self.patient(Duration::from_millis(400));
                continue;
            }
            // Evidence renews only from a plain view: ask for one, since a
            // displayed-only export refreshes the stamp and nothing else.
            if asked.elapsed() >= self.retry_sample_after(node) {
                self.sample_on(Some(node));
                asked = Instant::now();
            }
            sleep(Duration::from_millis(4)).await;
        }
    }

    fn look_area(&self, node: u32) -> Option<[u32; 4]> {
        if let Some((_, area)) = self.look_areas.iter().find(|(n, _)| *n == node) {
            return Some(*area);
        }
        let [w, h] = self.capture.stamp(node)?.size;
        Some([0, 0, w, h])
    }

    /// Distinct controls showing `words` on `node`, read from a whole page
    /// at least as new as the screen now: waits up to 1.5 s for that read,
    /// then counts what the evidence has.
    async fn same_named(&self, node: u32, words: &str) -> usize {
        let Some(area) = self.look_area(node) else {
            return 0;
        };
        let _reading = self.reader.read(&[(node, area)]);
        let now = self
            .capture
            .arrival(node)
            .map(|a| (a.generation, a.sequence));
        let end = Instant::now() + self.frame_wait(node, LOOK).min(Duration::from_secs(6));
        let mut asked = Instant::now();
        loop {
            let snap = self.reader.snapshot(node);
            let read = snap.as_ref().is_some_and(|s| {
                s.usable.is_ok()
                    && self.reader.page(node, area).is_some_and(|p| {
                        now.is_none_or(|(g, q)| p.generation == g && p.sequence >= q)
                    })
            });
            if read || Instant::now() >= end {
                let Some(snap) = snap else {
                    return 0;
                };
                let seen: Vec<([u32; 4], &str)> = snap
                    .candidates
                    .iter()
                    .filter(|c| evidence::tiles::contains(area, c.rect))
                    .filter_map(|c| Some((c.rect, c.words.as_ref()?.0.trim())))
                    .collect();
                return crate::desktop::vision::locate::same_named(words, &seen);
            }
            if asked.elapsed() >= self.retry_sample_after(node) {
                self.sample_on(Some(node));
                asked = Instant::now();
            }
            sleep(Duration::from_millis(5)).await;
        }
    }

    /// INSPECT of a current committed export of `node`, asking again on a
    /// newer one when the compositor already has a newer export than the
    /// capture has read (a refusal that says nothing about the target).
    async fn inspect(&self, node: u32) -> Option<(Stamp, compositor::Receipt)> {
        let mut after = 0;
        for _ in 0..4 {
            let stamp = self
                .export(node, after, Duration::from_millis(150), |s| s.commit != 0)
                .await?;
            let inspected = lock(&self.client).inspect_stamp(stamp);
            match inspected {
                Ok(r) => return Some((stamp, r)),
                Err(Failure::Changed | Failure::Unavailable) => after = stamp.sample_ns,
                Err(_) => return None,
            }
        }
        None
    }

    /// The one control on `node` showing exactly `words`, on evidence that
    /// has read its text, or nothing (absent, or more than one). Partial
    /// text is enough: the map drops every line whose pixels changed.
    async fn renew(&self, node: u32, words: &str) -> Option<Ticket> {
        let area = self.look_area(node)?;
        let _reading = self.reader.read(&[(node, area)]);
        let end = Instant::now() + self.frame_wait(node, LOOK).min(Duration::from_secs(6));
        let mut asked = Instant::now() - Duration::from_secs(1);
        loop {
            if let Some(snap) = self.snapshot(node)
                && !self.capture.behind(node)
                && self
                    .reader
                    .page(node, area)
                    .is_some_and(|p| p.generation == snap.mark.generation)
            {
                let same: Vec<&evidence::Candidate> = snap
                    .candidates
                    .iter()
                    .filter(|c| {
                        evidence::tiles::contains(area, c.rect)
                            && c.words.as_ref().is_some_and(|w| w.0.trim() == words)
                    })
                    .collect();
                let inside = |a: [u32; 4], b: [u32; 4]| {
                    let (cx, cy) = (a[0] + a[2] / 2, a[1] + a[3] / 2);
                    a != b
                        && b[2] * b[3] > a[2] * a[3]
                        && cx >= b[0]
                        && cx < b[0] + b[2]
                        && cy >= b[1]
                        && cy < b[1] + b[3]
                };
                let outer: Vec<&&evidence::Candidate> = same
                    .iter()
                    .filter(|c| !same.iter().any(|o| inside(c.rect, o.rect)))
                    .collect();
                return match outer.as_slice() {
                    [one] => Some(one.ticket),
                    _ => {
                        debug(format_args!("click: renewal found {} matches", outer.len()));
                        None
                    }
                };
            }
            if Instant::now() >= end {
                return None;
            }
            if asked.elapsed() >= self.retry_sample_after(node) {
                self.sample_on(Some(node));
                asked = Instant::now();
            }
            sleep(Duration::from_millis(5)).await;
        }
    }

    /// Hover, recheck the hit on a committed export, press once, then
    /// judge the press against a fresh export. Never retried. Every input
    /// is bound to the surface the target resolved to, and the press to the
    /// target's box: the compositor refuses rather than redirects.
    async fn click(&mut self, ticket: Ticket, words: &str) -> Done {
        let began = Instant::now();
        let mut stages = ClickStages::default();
        let done = self.click_staged(ticket, words, &mut stages).await;
        debug(format_args!(
            "click stages: current_ms={} named_ms={} inspect_ms={} hover_ms={} settle_ms={} effect_ms={} total_ms={} outcome={:?}",
            stages.current,
            stages.named,
            stages.inspect,
            stages.hover,
            stages.settle,
            stages.effect,
            began.elapsed().as_millis(),
            done.outcome
        ));
        done
    }

    async fn click_staged(
        &mut self,
        ticket: Ticket,
        words: &str,
        stages: &mut ClickStages,
    ) -> Done {
        let times = Times::default();
        let node = ticket.node;
        let mut mark = Instant::now();
        let lap = |m: &mut Instant| {
            let ms = m.elapsed().as_millis();
            *m = Instant::now();
            ms
        };
        let current = self.current(ticket, words).await;
        stages.current = lap(&mut mark);
        let Some((ticket, rect)) = current else {
            return Done::refused(Outcome::Changed);
        };
        // A control with the same name drawn since the view was taken (a
        // lagging redraw) makes the target one of two: nothing is pressed,
        // and the coordinator looks again and asks which one.
        let named = self.same_named(node, words).await;
        stages.named = lap(&mut mark);
        if named > 1 {
            debug(format_args!("click: the target is no longer the only one"));
            return Done::refused(Outcome::Changed);
        }
        // A current ticket whose effect cannot be tested (a partial view,
        // as when a protected editor beside it is masked) is still pressed
        // once; the outcome then rests on the window's own pixels and is at
        // most Unverified without them (the operator, 16 December: act,
        // don't refuse). Only a stale ticket or a gone target refuses.
        let effect = self.reader.prepare(&ticket, Expect::Press);
        if effect.is_none() {
            debug(format_args!(
                "click: no effect test; pressing, judged by pixels"
            ));
        }
        // The control's own words: where to press when the rectangle was
        // read merged with the focused field beside it.
        let label = self
            .reader
            .snapshot(node)
            .and_then(|s| s.candidates.iter().find(|c| c.ticket == ticket)?.label);
        self.press_rect(
            node,
            PressTarget { rect, label },
            effect,
            stages,
            times,
            mark,
        )
        .await
    }

    /// Press the middle of `rect` on `node` once and judge it: the model
    /// first (`evidence::model`), then the prepared `effect` test, then the
    /// window's own pixels. For a numbered control after its ticket was
    /// checked, or for an area found by other means (`FocusField`'s
    /// outlined boxes), which has no ticket and no effect test.
    pub(super) async fn press_rect(
        &mut self,
        node: u32,
        PressTarget { rect, label }: PressTarget,
        effect: Option<evidence::Effect>,
        stages: &mut ClickStages,
        mut times: Times,
        mut mark: Instant,
    ) -> Done {
        let lap = |m: &mut Instant| {
            let ms = m.elapsed().as_millis();
            *m = Instant::now();
            ms
        };
        let Some(before) = self.capture.observe(node) else {
            return Done::refused(Outcome::Unavailable);
        };
        let before = (before.frame, before.arrival.pts as u64);
        // Where Sway says the target is now: the topmost surface there, on
        // a current export (the evidence above says the target is current).
        let inspected = self.inspect(node).await;
        stages.inspect = lap(&mut mark);
        let Some((stamp, receipt)) = inspected else {
            debug(format_args!("click: no current export to inspect"));
            return Done::refused(Outcome::Changed);
        };
        // The field that has the keyboard, on that export: a press meant
        // for a control beside it must not land in it, and its caret
        // blinking is never the press's effect.
        let field = lock(&self.client)
            .fields_at(stamp)
            .ok()
            .and_then(|f| focused_field(&stamp, receipt.keyboard, &f));
        // A field's record covers its whole surface (every toolkit reports
        // the window's surface, not the field): the field itself is the
        // outlined box in the window's pixels that holds its caret.
        let field_box = field.and_then(|f| {
            let [fw, _] = before.0.size();
            let outlined = super::super::vision::field::outlined(before.0.pixels(), fw, f.visible);
            // The field Ghost itself focused, while that surface still holds
            // the keyboard and the box is still outlined where it was; else
            // the outlined box holding the reported caret.
            known_field(self.focused_box, node, f.surface, &outlined)
                .or_else(|| field_around(&outlined, f.caret?))
        });
        if field.is_some_and(|f| f.caret.is_some()) && field_box.is_none() {
            debug(format_args!(
                "click: the focused field's caret is in no outlined box; field unknown, press as found"
            ));
        }
        let Ok(pressed_box) = press_box(rect, label, field_box) else {
            debug(format_args!(
                "click: the press point is in the focused field and the control's own words are too; nothing pressed"
            ));
            return Done::refused(Outcome::Changed);
        };
        if pressed_box != rect {
            debug(format_args!(
                "click: the press point was in the focused field; pressing the control's own words instead"
            ));
        }
        let Some(interior @ [x, y, w, h]) = evidence::map::interior(pressed_box) else {
            debug(format_args!("click: no safe interior"));
            return Done::refused(Outcome::Changed);
        };
        let pixel = [x + w / 2, y + h / 2];
        // Not effects of a press: the caret blinking, and anything inside the
        // focused field's own box (a send is proved by its own receipt).
        let caret: Vec<[u32; 4]> = field
            .and_then(|f| f.caret)
            .into_iter()
            .chain(field_box.filter(|b| *b != pressed_box))
            .collect();
        let target = logical(&stamp, pixel);
        let surface = receipt
            .stack
            .iter()
            .rev()
            .find(|s| contains(s.visible_extents, target) || contains(s.bounds, target))
            .map(|s| (s.id, s.bounds));
        let Some((expected, bounds)) = surface else {
            debug(format_args!("click: no surface under the target"));
            return Done::refused(Outcome::Changed);
        };
        // A send presses only in the window that holds the typed draft,
        // with its receipt still holding at this moment (a look again may
        // have found the same words in another window's composer).
        if let Some(typed) = self.sending
            && !send_target(typed, expected)
        {
            debug(format_args!(
                "click: a send outside the typed field's window"
            ));
            return Done::because(Outcome::Refused, Reason::DraftChanged);
        }
        let dialog = self.last.as_ref().and_then(|(_, view)| {
            let top = super::super::vision::locate::in_front(&view.windows)?;
            (top.id == expected).then_some(top)
        });
        let parents: Vec<_> = dialog.map_or_else(Vec::new, |top| {
            let [x, y, w, h] = top.bounds;
            self.last
                .iter()
                .flat_map(|(_, key)| &key.windows)
                .filter(|p| {
                    let [a, b, c, d] = p.bounds;
                    p.id != top.id
                        && p.output == top.output
                        && p.app_id == top.app_id
                        && c * d > w * h
                        && x >= a
                        && y >= b
                        && x + w <= a + c
                        && y + h <= b + d
                })
                .map(|p| p.id)
                .collect()
        });
        let bind = Bind::at(expected, interior);
        let window = buffer_rect(&stamp, bounds).unwrap_or(rect);
        times.permit_ns = now_ns();
        match self
            .submit(
                node,
                stamp.sample_ns.saturating_sub(1),
                |_| true,
                |c| c.move_to_bound(pixel, bind),
            )
            .await
        {
            Ok(_) => times.motion_ns = now_ns(),
            Err(Failure::Uncertain) => return uncertain(times),
            Err(e) => {
                debug(format_args!("click: motion refused {e:?}"));
                return Done::refused(Outcome::Changed);
            }
        }
        let moved = times.motion_ns;
        let Some(hovered) = self
            .export(node, moved, HOVER, |s| {
                s.commit != 0
                    && (s.pointer[0] - target[0]).abs() < 1.0
                    && (s.pointer[1] - target[1]).abs() < 1.0
            })
            .await
        else {
            debug(format_args!("click: hover not seen on a committed export"));
            return Done::refused(Outcome::Changed);
        };
        stages.hover = lap(&mut mark);
        // Recheck after hover: the same surface owns the point, and the
        // pointer is where the target was seen.
        match lock(&self.client).inspect_stamp(hovered) {
            Ok(r) if r.hit == expected && r.pointer_focus == expected => {}
            Ok(r) => {
                debug(format_args!(
                    "click: hit {} focus {} expected {expected}",
                    r.hit, r.pointer_focus
                ));
                return Done::refused(Outcome::Changed);
            }
            Err(Failure::Uncertain) => return uncertain(times),
            Err(_) => return Done::refused(Outcome::Changed),
        }
        // The window as it looks with the pointer resting on the target:
        // the baseline the press is judged against.
        let (before, sampled) = self
            .settled(node, hovered.sample_ns)
            .await
            .filter(|(frame, _)| {
                frame
                    .stamp()
                    .is_some_and(|s| s.epoch == hovered.epoch && s.generation == hovered.generation)
            })
            .unwrap_or(before);
        times.evidence_ns = sampled;
        stages.settle = lap(&mut mark);
        if let Some(typed) = self.sending
            && !self.still_typed(node, typed).await
        {
            return Done::because(Outcome::Refused, Reason::DraftChanged);
        }
        let at_target = |s: &Stamp| {
            (s.pointer[0] - target[0]).abs() < 1.0 && (s.pointer[1] - target[1]).abs() < 1.0
        };
        // The compositor's own model just before the press: what it shows
        // changed after is proof before any pixel (`evidence::model`).
        let model_before = self.live.refresh(&self.client);
        match self
            .submit(node, hovered.sample_ns.saturating_sub(1), at_target, |c| {
                c.click(bind)
            })
            .await
        {
            Ok(_) => times.input_ns = now_ns(),
            Err(Failure::Uncertain) => return uncertain(times),
            Err(e) => {
                debug(format_args!("click: press refused {e:?}"));
                return Done::refused(Outcome::Changed);
            }
        }
        let pressed = times.input_ns;
        let end = Instant::now() + self.frame_wait(node, EFFECT);
        let mut seen = Seen::Unchanged;
        let mut changed = false;
        let mut observed = None;
        let mut closed_dialog = false;
        let mut proof = None;
        let mut after_ns = pressed;
        // The model the live thread already pushed (on WORLD_CHANGED): no
        // compositor round trip per pass, which on a slow machine cost a
        // reply each time and starved the wait for exports.
        let modelled = |generation: u64| {
            let old = model_before.as_ref()?;
            let now = self.live.current()?;
            (generation == hovered.generation && now.taken_ns > pressed)
                .then(|| super::super::evidence::model::pressed(old, &now, expected))
                .flatten()
                .map(|found| (found, now.taken_ns))
        };
        while Instant::now() < end {
            let Some(stamp) = self
                .export(node, after_ns, Duration::from_millis(80), |s| s.commit != 0)
                .await
            else {
                // No new frame for a while (a page navigating draws nothing
                // until the next one loads): the effect may still come, from
                // the model or a later frame, until the bound. A press that
                // worked and is reported unverified costs more than one that
                // did nothing taking the bound to say so.
                if self.capture.closed() {
                    break;
                }
                let generation = self.capture.stamp(node).map_or(0, |s| s.generation);
                if let Some((found, taken_ns)) = modelled(generation) {
                    debug(format_args!("click: the model shows {found:?}"));
                    times.fresh_ns = taken_ns;
                    proof = Some(found);
                    break;
                }
                continue;
            };
            after_ns = stamp.sample_ns;
            if !parents.is_empty()
                && stamp.generation == hovered.generation
                && lock(&self.client).windows_at(stamp).is_ok_and(|list| {
                    !list.iter().any(|w| w.id == expected)
                        && list.iter().any(|w| w.focused && parents.contains(&w.id))
                })
            {
                times.fresh_ns = stamp.sample_ns;
                closed_dialog = true;
                break;
            }
            if let Some((found, taken_ns)) = modelled(stamp.generation) {
                debug(format_args!("click: the model shows {found:?}"));
                times.fresh_ns = taken_ns;
                proof = Some(found);
                break;
            }
            if let Some(effect) = &effect {
                seen = self.reader.effect(effect);
            }
            let Some(current) = self.capture.observe(node) else {
                continue;
            };
            let sampled = current.arrival.pts as u64;
            let now = current.frame;
            if sampled <= pressed
                || now.stamp().is_none_or(|s| {
                    s.origin != hovered.origin
                        || s.size != hovered.size
                        || s.scale_milli != hovered.scale_milli
                        || s.transform != hovered.transform
                        || s.generation != hovered.generation
                })
            {
                continue;
            }
            // Exclude the button itself when finding a result elsewhere in
            // the window. A pressed or highlighted button alone may not be
            // an application effect.
            // Not the pressed control, and not the focused field's caret
            // (blinking is no effect of a press).
            let skip: Vec<[u32; 4]> = std::iter::once(rect)
                .chain(std::iter::once(pressed_box))
                .chain(caret.iter().copied())
                .collect();
            changed = differs_outside(&before, &now, window, &skip) > 0;
            times.fresh_ns = sampled;
            observed = Some(now);
            if changed || matches!(seen, Seen::Expected | Seen::Conflict) {
                break;
            }
        }
        let crops = if !closed_dialog && proof.is_none() && self.sending.is_none() {
            match observed {
                Some(after) => self.crops(&before, window, &after, window).await,
                None => None,
            }
        } else {
            None
        };
        times.verified_ns = now_ns();
        stages.effect = lap(&mut mark);
        Done {
            outcome: pressed_outcome(seen, changed || closed_dialog || proof.is_some()),
            times,
            crops,
            closed_dialog,
            proof,
            // A send carries the receipt it pressed on, for its own proof
            // (the draft field emptied) and nothing else; and only when the
            // field reported text just before the press. Chrome reports its
            // text one edit behind (it may still say empty after Ghost's
            // commit), and an empty report then is no evidence of a send.
            typed: self.sending.filter(|typed| {
                model_before.as_ref().is_some_and(|m| {
                    m.field.is_some_and(|f| {
                        f.surface == typed.field.surface && f.nonempty == Some(true)
                    })
                })
            }),
            ..Done::refused(Outcome::Unverified)
        }
    }

    /// Keep the accepted image and its producer time together. Identical
    /// pixels share storage with older exports, whose Frame stamp may differ.
    async fn settled(&self, node: u32, sample_ns: u64) -> Option<(Arc<Frame>, u64)> {
        let end = Instant::now() + self.frame_wait(node, Duration::from_millis(100));
        loop {
            if let Some(observed) = self.capture.observe(node)
                && observed.arrival.pts as u64 >= sample_ns
            {
                return Some((observed.frame, observed.arrival.pts as u64));
            }
            if Instant::now() >= end || self.capture.closed() {
                return None;
            }
            sleep(Duration::from_millis(2)).await;
        }
    }

    /// FIELDS of a current committed export of `node`, asking again on a
    /// newer one when the scene moved under the request.
    async fn fields(&self, node: u32) -> Option<(Stamp, Vec<Field>)> {
        let mut after = 0;
        for _ in 0..4 {
            let stamp = self
                .export(node, after, Duration::from_millis(150), |s| s.commit != 0)
                .await?;
            let asked = lock(&self.client).fields_at(stamp);
            match asked {
                Ok(f) => return Some((stamp, f)),
                Err(Failure::Changed) => after = stamp.sample_ns,
                Err(_) => return None,
            }
        }
        None
    }

    /// INSPECT and FIELDS of one current committed export of `node` sampled
    /// after `since`, asking again on a newer export when either is refused.
    async fn resolve(
        &self,
        node: u32,
        since: u64,
    ) -> Option<(Stamp, compositor::Receipt, Vec<Field>)> {
        // The export that showed the focus itself qualifies.
        let mut after = since.saturating_sub(1);
        for _ in 0..4 {
            let stamp = self
                .export(node, after, Duration::from_millis(300), |s| s.commit != 0)
                .await?;
            let inspected = lock(&self.client).inspect_stamp(stamp);
            let receipt = match inspected {
                Ok(r) => r,
                // Changed: a newer export exists. Unavailable: the seat is
                // briefly in a state that answers nothing (a grab while the
                // focus moves). Neither is about the field: ask again.
                Err(e @ (Failure::Changed | Failure::Unavailable)) => {
                    debug(format_args!("type: inspect {e:?}, asking again"));
                    after = stamp.sample_ns;
                    continue;
                }
                Err(e) => {
                    debug(format_args!("type: inspect {e:?}"));
                    return None;
                }
            };
            let fields = lock(&self.client).fields_at(stamp);
            match fields {
                Ok(f) => return Some((stamp, receipt, f)),
                Err(Failure::Changed) => after = stamp.sample_ns,
                Err(e) => {
                    debug(format_args!("type: fields refused {e:?}"));
                    return None;
                }
            }
        }
        None
    }

    /// Literal text to the one surface the request resolved to. A named
    /// window ("in the Typefully draft", "in the terminal", "the one on the
    /// left") is found in the scene and brought to the front first, or the
    /// request is refused with the reason. The text goes only to that
    /// surface's keyboard destination (the compositor checks it in the same
    /// permit as the input and refuses otherwise), never into a protected
    /// field, and is verified afterwards: the editor's serial moved, the
    /// surface still has the keyboard and its pixels changed.
    async fn type_text(&mut self, text: &str, into: Option<&str>) -> Done {
        let mut times = Times::default();
        if text.is_empty() || text.chars().any(char::is_control) || text.len() > 4000 {
            return Done::refused(Outcome::Refused);
        }
        let Some(windows) = self.windows().await else {
            debug(format_args!("type: no window list"));
            return Done::refused(Outcome::Changed);
        };
        let open: Vec<&Window> = windows
            .iter()
            .filter(|w| w.id != 0 && w.output != 0 && !w.minimized)
            .collect();
        let (text, named) = match into {
            None => (text.to_owned(), None),
            Some(phrase) => {
                let candidates: Vec<seat::Candidate<'_>> = open
                    .iter()
                    .map(|w| seat::Candidate {
                        id: w.id,
                        app_id: &w.app_id,
                        title: &w.title,
                        bounds: w.bounds,
                    })
                    .collect();
                match seat::resolve(phrase, &candidates) {
                    Resolved::Window(id) => {
                        let rest = seat::split_destination(text)
                            .map(|(rest, _)| rest)
                            .unwrap_or_else(|| text.to_owned());
                        (rest, Some((id, phrase)))
                    }
                    Resolved::Missing { named: false } => (text.to_owned(), None),
                    Resolved::Missing { named: true } => {
                        debug(format_args!("type: the named window is not open"));
                        return Done::because(Outcome::Refused, Reason::NoWindow(phrase.into()));
                    }
                    Resolved::Several(n) => {
                        return Done::because(
                            Outcome::Refused,
                            Reason::SeveralWindows(phrase.into(), n),
                        );
                    }
                }
            }
        };
        let window = match named {
            Some((id, _)) => open.iter().find(|w| w.id == id).copied(),
            None => open.iter().find(|w| w.focused).copied(),
        };
        let Some(node) = window
            .and_then(|w| u32::try_from(w.output).ok())
            .or_else(|| self.capture.nodes().first().copied())
        else {
            debug(format_args!("type: no output"));
            return Done::refused(Outcome::Changed);
        };
        // A named window that is not in front is brought there first, and
        // must be seen focused in the scene before anything is typed.
        let mut since = 0;
        if let (Some((id, phrase)), Some(w)) = (named, window)
            && !w.focused
        {
            let Some(stamp) = self.export(node, 0, HOVER, |s| s.commit != 0).await else {
                return Done::refused(Outcome::Unavailable);
            };
            match self
                .submit(
                    node,
                    stamp.sample_ns.saturating_sub(1),
                    |_| true,
                    |c| c.window(Some(id), WindowOp::Front),
                )
                .await
            {
                Ok(_) => {}
                Err(Failure::Uncertain) => return uncertain(times),
                Err(_) => return Done::because(Outcome::Changed, Reason::FocusMoved),
            }
            let focused_at = now_ns();
            let end = Instant::now() + self.patient(Duration::from_millis(600));
            let mut focused = false;
            while Instant::now() < end && !focused {
                let Some(fresh) = self
                    .export(node, focused_at, Duration::from_millis(80), |s| {
                        s.commit != 0
                    })
                    .await
                else {
                    continue;
                };
                let listed = lock(&self.client).windows_at(fresh);
                focused = listed.is_ok_and(|l| l.iter().any(|w| w.id == id && w.focused));
                since = fresh.sample_ns;
            }
            if !focused {
                debug(format_args!("type: the named window did not take focus"));
                return Done::because(Outcome::Refused, Reason::NoWindow(phrase.into()));
            }
        }
        // Resolution: the keyboard destination and its field on one export.
        let Some((stamp, receipt, fields)) = self.resolve(node, since).await else {
            debug(format_args!(
                "type: no current export to resolve the field on"
            ));
            return Done::refused(Outcome::Changed);
        };
        times.evidence_ns = stamp.sample_ns;
        let surface = receipt.keyboard;
        if let Some((id, _)) = named
            && surface != id
        {
            debug(format_args!("type: keyboard is not on the named window"));
            return Done::because(Outcome::Changed, Reason::FocusMoved);
        }
        let Some(field) = receipt.stack.iter().find(|s| s.id == surface) else {
            debug(format_args!("type: no keyboard destination"));
            return Done::refused(Outcome::Refused);
        };
        let editor = fields.iter().find(|f| f.surface == surface);
        if editor.is_some_and(|f| f.protected_input() || f.protected_app()) {
            debug(format_args!("type: protected field, nothing typed"));
            return Done::because(Outcome::Refused, Reason::Protected);
        }
        let region = buffer_rect(&stamp, field.bounds);
        let before = self.frame(node);
        times.permit_ns = now_ns();
        match self
            .submit(
                node,
                stamp.sample_ns.saturating_sub(1),
                |_| true,
                |c| c.literal(&text, surface),
            )
            .await
        {
            Ok(_) => times.input_ns = now_ns(),
            Err(e) => {
                debug(format_args!(
                    "text refused: {e:?}, editors {}",
                    receipt.editors
                ));
                // Refused with the keyboard still where it was resolved: the
                // field is not one text can go into (none enabled, or not
                // wholly on the output). Only a moved focus is a moved focus.
                let still_there = match e {
                    Failure::Changed => self
                        .inspect(node)
                        .await
                        .is_some_and(|(_, r)| r.keyboard == surface),
                    _ => false,
                };
                let no_field = || match named {
                    Some((_, phrase)) => {
                        Done::because(Outcome::Refused, Reason::NoField(phrase.into()))
                    }
                    None => Done::refused(Outcome::Refused),
                };
                return match e {
                    Failure::Uncertain => uncertain(times),
                    Failure::Unavailable => no_field(),
                    _ if still_there => no_field(),
                    _ => Done::because(Outcome::Changed, Reason::FocusMoved),
                };
            }
        }
        let typed = times.input_ns;
        debug(format_args!(
            "text submitted, serial {}",
            receipt.text_serial
        ));
        let end = Instant::now() + self.frame_wait(node, EFFECT);
        let mut after = typed;
        let mut committed = None;
        let mut visible_at = None;
        while Instant::now() < end {
            let Some(fresh) = self
                .export(node, after, Duration::from_millis(150), |s| s.commit != 0)
                .await
            else {
                break;
            };
            after = fresh.sample_ns;
            let inspected = lock(&self.client).inspect_stamp(fresh);
            if let Ok(r) = inspected {
                if r.keyboard != surface || fresh.generation != stamp.generation {
                    break;
                }
                if r.text_serial != receipt.text_serial {
                    committed = Some(r.text_serial);
                }
            }
            if let (Some(b), Some(a), Some(region)) = (&before, self.capture.observe(node), region)
                && a.arrival.pts as u64 > typed
                && differs(b, &a.frame, region, None) > 0
            {
                visible_at = Some(a.arrival.pts as u64);
            }
            if let Some(visual) = visible_at
                && committed.is_some()
            {
                times.fresh_ns = after.max(visual);
                break;
            }
        }
        times.verified_ns = now_ns();
        let typed = committed
            .filter(|_| visible_at.is_some())
            .map(|serial| seat::Typed {
                field: seat::FieldRef {
                    surface,
                    protected: false,
                },
                serial,
                nonempty: !text.trim().is_empty(),
                generation: stamp.generation,
            });
        Done {
            outcome: if typed.is_some() {
                Outcome::Verified
            } else {
                Outcome::Unverified
            },
            times,
            crops: None,
            count: 0,
            reason: None,
            typed,
            closed_dialog: false,
            proof: None,
            field_source: None,
            first_run: None,
        }
    }

    async fn again_by_words(&mut self, done: Done, words: &str) -> Done {
        if done.outcome != Outcome::Changed {
            return done;
        }
        let Some(view) = self.look(LookScope::All).await else {
            return done;
        };
        let mut same = view.labels.iter().filter(|l| l.words == words);
        let (Some(label), None) = (same.next(), same.next()) else {
            return done;
        };
        let number = label.number;
        let ticket = self
            .view
            .take()
            .and_then(|(_, t)| t.into_iter().find(|(n, _, _)| *n == number));
        match ticket {
            Some((_, ticket, words)) => {
                debug(format_args!("click: looked again and found the same words"));
                self.click(ticket, &words).await
            }
            None => done,
        }
    }

    /// The field with keyboard focus on a current export, if it edits text.
    async fn focused_field(&self) -> Option<seat::FieldRef> {
        let node = self.capture.nodes().first().copied()?;
        let (stamp, receipt) = self.inspect(node).await?;
        if receipt.keyboard == 0 || receipt.editors == 0 {
            return None;
        }
        let fields = lock(&self.client).fields_at(stamp).ok()?;
        let field = fields
            .iter()
            .find(|f| f.surface == receipt.keyboard && f.editing())?;
        Some(seat::FieldRef {
            surface: field.surface,
            protected: field.protected_input() || field.protected_app(),
        })
    }

    /// Whether a Type's receipt still holds on a current export.
    async fn still_typed(&self, node: u32, typed: seat::Typed) -> bool {
        let started = Instant::now();
        let holds = self
            .resolve(node, 0)
            .await
            .is_some_and(|(stamp, r, fields)| {
                holds(typed, stamp.generation, r.keyboard, r.text_serial)
                    && fields
                        .iter()
                        .find(|field| field.surface == r.keyboard)
                        .is_none_or(|field| {
                            !field.protected_input()
                                && !field.protected_app()
                                && field.nonempty() != Some(false)
                        })
            });
        debug(format_args!(
            "click: draft check took {} ms on output {node}",
            started.elapsed().as_millis()
        ));
        holds
    }

    /// The trial trace after an action. The compositor's field records of
    /// this moment decide, asked once on the newest export (FIELDS covers
    /// the whole scene), never a plain frame from before the action: a
    /// stale frame can predate a focus that moved into a password field.
    /// Unknown records withhold the request. A picture is kept only of an
    /// output whose plain frame is that newest export itself.
    async fn trial_after(&mut self, dir: &std::path::Path, kind: &str) {
        use crate::desktop::trial;
        let nodes = self.capture.nodes();
        let fresh = self.fields_now().await;
        let what = format!("after-{kind}");
        if let Some(why) = trial::fields_withhold(fresh.as_deref()) {
            trial_marker(dir, &format!("{what}-0-{}", now_ns()), trial::WITHHELD, why);
            return;
        }
        for node in nodes {
            let Some(mut frame) = self.frame(node) else {
                continue;
            };
            let mut current =
                frame.fields().is_some() && same_export(frame.stamp(), self.capture.stamp(node));
            // Not the moment's own frame yet: ask for a plain pair of this
            // output and wait briefly for it (the reply is already sent).
            if !current {
                let after = self.capture.stamp(node).map_or(0, |s| s.sample_ns);
                self.sample_on(Some(node));
                let end = Instant::now() + Duration::from_millis(300);
                while Instant::now() < end {
                    sleep(Duration::from_millis(15)).await;
                    if let Some(f) = self.frame(node)
                        && f.fields().is_some()
                        && f.stamp().is_some_and(|s| s.sample_ns > after)
                    {
                        frame = f;
                        current = true;
                        break;
                    }
                }
            }
            let own = frame.fields().map(<[Field]>::to_vec);
            let fields = if current {
                own.as_deref()
            } else {
                fresh.as_deref()
            };
            let labelled = self.label_areas(node);
            trial_frame(dir, &what, node, frame, labelled, fields, current);
        }
    }

    /// Field areas of protected labels on `node`, from current evidence.
    fn label_areas(&self, node: u32) -> Vec<[u32; 4]> {
        let Some(snap) = self.reader.snapshot(node) else {
            return Vec::new();
        };
        let Some(frame) = self.frame(node) else {
            return Vec::new();
        };
        let [w, h] = frame.size();
        snap.candidates
            .iter()
            .filter(|c| {
                c.words
                    .as_ref()
                    .is_some_and(|t| protect::labels_secret(&t.0))
            })
            .flat_map(|c| protect::label_areas(c.rect, [0, 0, w, h]))
            .collect()
    }

    /// Everything protected in `area` of a frame: what the compositor
    /// reported with the frame and now, rows of bullets in its pixels, and
    /// the fields of labels naming a secret. None when the fields or the
    /// text around it could not be read: the area cannot be classified.
    async fn protected_in(
        &self,
        frame: &Arc<Frame>,
        area: [u32; 4],
        live: Option<&[(Stamp, Vec<Field>)]>,
    ) -> Option<Vec<[u32; 4]>> {
        let mut found: Vec<[u32; 4]> = frame.protected().to_vec();
        let stamp = frame.stamp()?;
        if frame.fields().is_none() {
            let (s, fields) = live?.iter().find(|(s, _)| {
                s.output == stamp.output
                    && s.epoch == stamp.epoch
                    && s.generation == stamp.generation
                    && s.scale_milli == stamp.scale_milli
                    && s.origin == stamp.origin
                    && s.size == stamp.size
            })?;
            found.extend(super::super::capture::protected_rects(s, fields));
        }
        found.extend(protect::bullet_rows(frame.pixels(), frame.size()[0], area));
        let [w, h] = frame.size();
        if let Some(readings) = self.reader.crop_readings(frame, area) {
            found.extend(
                readings
                    .into_iter()
                    .filter(|(_, text)| protect::labels_secret(&text.0))
                    .flat_map(|(rect, _)| protect::label_areas(rect, [0, 0, w, h])),
            );
        } else {
            let lines = super::super::perception::strip(frame.clone(), area).await?;
            found.extend(protect::areas(&lines, [0, 0, w, h]));
        }
        found.retain(|r| overlaps(*r, area));
        Some(found)
    }

    /// Before and after crops of one rectangle for Jev, only when both are
    /// classified clear: a protected field's pixels, or pixels that could
    /// not be classified, are never sent; the decision then rests on text
    /// and geometry alone.
    async fn crops(
        &self,
        before: &Arc<Frame>,
        b: [u32; 4],
        after: &Arc<Frame>,
        a: [u32; 4],
    ) -> Option<Crops> {
        let (rb, ra) = (crop_rect(before, b)?, crop_rect(after, a)?);
        let mut live = Vec::new();
        for frame in [before, after] {
            let node = frame.node();
            if frame.fields().is_none()
                && !live
                    .iter()
                    .any(|(s, _): &(Stamp, Vec<Field>)| s.output == u64::from(node))
                && let Some(f) = self.fields(node).await
            {
                live.push(f);
            }
        }
        let live = (!live.is_empty()).then_some(live.as_slice());
        let mut masks = Vec::new();
        for (frame, target, area) in [(before, b, rb), (after, a, ra)] {
            match judge(
                self.protected_in(frame, area, live).await.as_deref(),
                target,
            ) {
                Ok(m) => masks.push(m),
                Err(privacy) => {
                    debug(format_args!("crops withheld: {privacy:?}"));
                    return None;
                }
            }
        }
        Some(Crops::new(
            &crop_png_masked(before, b, &masks[0])?,
            &crop_png_masked(after, a, &masks[1])?,
        ))
    }
}

/// A diagnostic line for a disposable session: kinds and numbers only.
/// A send's press lands on the typed field's own surface: in Wayland a
/// window's controls and its fields share its surface, so another window's
/// Send is another surface.
/// Where one click's time went, for the seat's debug log only.
#[derive(Default)]
pub(super) struct ClickStages {
    current: u128,
    named: u128,
    inspect: u128,
    hover: u128,
    settle: u128,
    effect: u128,
}

/// The typed receipts a send has tried, newest last, bounded. A receipt is
/// its field, commit serial and generation: the same text typed again makes
/// a new one.
#[derive(Default)]
struct Spent(std::collections::VecDeque<seat::Typed>);

impl Spent {
    /// True the first time a receipt is offered, false ever after.
    fn spend(&mut self, typed: seat::Typed) -> bool {
        if self.0.contains(&typed) {
            return false;
        }
        if self.0.len() >= 64 {
            self.0.pop_front();
        }
        self.0.push_back(typed);
        true
    }
}

fn send_target(typed: seat::Typed, surface: u64) -> bool {
    surface != 0 && surface == typed.field.surface
}

/// A press that went in: Verified when the prepared effect was seen or the
/// pressed window's pixels changed after it, else Unverified. Never Changed:
/// something was sent. With no effect test `seen` stays Unchanged.
fn pressed_outcome(seen: Seen, changed: bool) -> Outcome {
    if seen == Seen::Expected || changed {
        Outcome::Verified
    } else {
        Outcome::Unverified
    }
}

/// A Type's receipt against the scene now: the same field in focus in the
/// same generation, text that was not empty, and a field that is not
/// protected. The text-input serial is information only: an app that
/// commits on a cursor move must not block a send (the operator, 16
/// December: a refusal is a failure for someone who cannot reach a mouse).
fn holds(typed: seat::Typed, generation: u64, keyboard: u64, _serial: u64) -> bool {
    typed.nonempty
        && !typed.field.protected
        && typed.generation == generation
        && typed.field.surface == keyboard
}

/// `base` stretched by `pace_ns` against `PACE_NOMINAL`, within 1×–8×.
fn stretch(pace_ns: u64, base: Duration) -> Duration {
    base.mul_f64((pace_ns as f64 / PACE_NOMINAL.as_nanos() as f64).clamp(1., PACE_MOST))
}

/// The decaying slowest arrival after one more sample.
fn slowest(old: u64, took: u64) -> u64 {
    took.max(old - old / 4)
}

fn debug(what: std::fmt::Arguments<'_>) {
    if std::env::var_os("GHOST_SEAT_DEBUG").is_some() {
        eprintln!("seat: {what}");
    }
}

fn uncertain(times: Times) -> Done {
    Done {
        outcome: Outcome::Uncertain,
        times,
        crops: None,
        count: 0,
        reason: None,
        typed: None,
        closed_dialog: false,
        proof: None,
        field_source: None,
        first_run: None,
    }
}

/// Whether a crop around `target` may be sent, given what is protected in
/// it (None: it could not be classified). A protected rectangle over the
/// target itself withholds the crop; one beside it is painted over and the
/// rest is sent.
fn judge(protected: Option<&[[u32; 4]]>, target: [u32; 4]) -> Result<Vec<[u32; 4]>, Privacy> {
    let protected = protected.ok_or(Privacy::Unknown)?;
    if protected.iter().any(|r| overlaps(*r, target)) {
        return Err(Privacy::Protected);
    }
    Ok(protected.to_vec())
}

/// Pixels of `rect` (buffer pixels, plain views of one output) that differ
/// between two frames, outside `skip`. Different mappings count as all.
/// What a press aims at: the control's rectangle and, when known, the box
/// of its own read words (where to press when the rectangle was read merged
/// with the focused field beside it).
pub(super) struct PressTarget {
    pub(super) rect: [u32; 4],
    pub(super) label: Option<[u32; 4]>,
}

/// The keyboard field on an export, in its buffer pixels: where it is
/// (`visible`) and its caret padded by 2 pixels, when the editor reports
/// one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FocusedRects {
    surface: u64,
    visible: [u32; 4],
    caret: Option<[u32; 4]>,
}

/// A field FocusField focused: where, by its outlined box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FocusedBox {
    pub(super) node: u32,
    pub(super) surface: u64,
    pub(super) rect: [u32; 4],
}

/// The remembered field, when it is still the keyboard's (same output and
/// surface) and still outlined where it was (a few pixels allowed).
fn known_field(
    remembered: Option<FocusedBox>,
    node: u32,
    surface: u64,
    outlined: &[[u32; 4]],
) -> Option<[u32; 4]> {
    let r = remembered.filter(|r| r.node == node && r.surface == surface)?;
    outlined
        .iter()
        .find(|o| o.iter().zip(r.rect).all(|(a, b)| a.abs_diff(b) <= 4))
        .copied()
}

fn focused_field(stamp: &Stamp, keyboard: u64, fields: &[Field]) -> Option<FocusedRects> {
    let f = fields
        .iter()
        .find(|f| keyboard != 0 && f.surface == keyboard && f.flags & Field::TEXT_ENABLED != 0)?;
    let [l, t, r, b] = f.visible;
    let visible = buffer_rect(stamp, [l, t, r - l, b - t])?;
    let [cx, cy, cw, ch] = f.cursor;
    let caret = (cw > 0 || ch > 0)
        .then(|| buffer_rect(stamp, [cx - 2, cy - 2, cw.max(1) + 4, ch.max(1) + 4]))
        .flatten();
    Some(FocusedRects {
        surface: f.surface,
        visible,
        caret,
    })
}

/// The focused field's own box: the smallest outlined box that holds the
/// middle of its caret.
fn field_around(outlined: &[[u32; 4]], caret: [u32; 4]) -> Option<[u32; 4]> {
    let [cx, cy, cw, ch] = caret;
    let [mx, my] = [cx + cw / 2, cy + ch / 2];
    outlined
        .iter()
        .filter(|[x, y, w, h]| mx >= *x && my >= *y && mx < x + w && my < y + h)
        .min_by_key(|[_, _, w, h]| u64::from(*w) * u64::from(*h))
        .copied()
}

/// Where to press a control at `rect` whose read words are at `label`,
/// given the focused field's `visible` rectangle. A press point in the
/// field is meant for the field only when the control is the field (its
/// rectangle within the field's, a few pixels allowed); otherwise the
/// control was read merged with the field beside it, and the press goes to
/// the middle of its own words, or nowhere when they are in the field too.
fn press_box(
    rect: [u32; 4],
    label: Option<[u32; 4]>,
    field: Option<[u32; 4]>,
) -> Result<[u32; 4], ()> {
    let Some(field) = field else {
        return Ok(rect);
    };
    let middle = |[x, y, w, h]: [u32; 4]| [x + w / 2, y + h / 2];
    let inside =
        |[px, py]: [u32; 2], [x, y, w, h]: [u32; 4]| px >= x && py >= y && px < x + w && py < y + h;
    let [fx, fy, fw, fh] = field;
    let [x, y, w, h] = rect;
    let is_field = x + 4 >= fx && y + 4 >= fy && x + w <= fx + fw + 4 && y + h <= fy + fh + 4;
    if is_field || !inside(middle(rect), field) {
        return Ok(rect);
    }
    match label {
        Some(l) if !inside(middle(l), field) => Ok(l),
        _ => Err(()),
    }
}

fn differs(before: &Frame, after: &Frame, rect: [u32; 4], skip: Option<[u32; 4]>) -> usize {
    differs_outside(before, after, rect, &skip.into_iter().collect::<Vec<_>>())
}

/// Pixels that changed in `rect` outside every `skip` rectangle.
fn differs_outside(before: &Frame, after: &Frame, rect: [u32; 4], skips: &[[u32; 4]]) -> usize {
    let [w, h] = after.size();
    if before.size() != [w, h] {
        return (rect[2] * rect[3]) as usize;
    }
    let [x, y, rw, rh] = rect;
    let (x1, y1) = ((x + rw).min(w), (y + rh).min(h));
    let stride = w as usize * 4;
    let (a, b) = (before.pixels(), after.pixels());
    let mut n = 0;
    for row in y..y1 {
        for col in x..x1 {
            if skips
                .iter()
                .any(|&[sx, sy, sw, sh]| col >= sx && col < sx + sw && row >= sy && row < sy + sh)
            {
                continue;
            }
            let p = row as usize * stride + col as usize * 4;
            if a[p..p + 3] != b[p..p + 3] {
                n += 1;
            }
        }
    }
    n
}

fn overlaps(a: [u32; 4], b: [u32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

fn contains([x, y, w, h]: [i32; 4], [px, py]: [f64; 2]) -> bool {
    w > 0
        && h > 0
        && px >= f64::from(x)
        && py >= f64::from(y)
        && px < f64::from(x + w)
        && py < f64::from(y + h)
}

/// Buffer pixel to global logical coordinates on an unrotated export.
fn logical(stamp: &Stamp, [x, y]: [u32; 2]) -> [f64; 2] {
    let scale = f64::from(stamp.scale_milli.max(1)) / 1000.;
    [
        f64::from(stamp.origin[0]) + f64::from(x) / scale,
        f64::from(stamp.origin[1]) + f64::from(y) / scale,
    ]
}

/// A logical rectangle in this export's buffer pixels, clipped.
fn buffer_rect(stamp: &Stamp, [x, y, w, h]: [i32; 4]) -> Option<[u32; 4]> {
    let scale = f64::from(stamp.scale_milli.max(1)) / 1000.;
    let map = |v: i32, o: i32| ((f64::from(v - o)) * scale).round() as i64;
    let (left, top) = (
        map(x, stamp.origin[0]).max(0),
        map(y, stamp.origin[1]).max(0),
    );
    let right = map(x + w, stamp.origin[0]).min(i64::from(stamp.size[0]));
    let bottom = map(y + h, stamp.origin[1]).min(i64::from(stamp.size[1]));
    (right > left && bottom > top).then(|| {
        [
            left as u32,
            top as u32,
            (right - left) as u32,
            (bottom - top) as u32,
        ]
    })
}

/// The whole plain view (what evidence and OCR read) as a PNG, for a
/// disposable session's debugging and the failure ledger only.
///
/// Protected rectangles are painted over first: what the compositor
/// reported, rows of bullets, and the fields of labels naming a secret, so
/// no protected pixels reach the ledger.
/// The same export: a frame's stamp and the newest one agree.
fn same_export(a: Option<Stamp>, b: Option<Stamp>) -> bool {
    a.zip(b).is_some_and(|(a, b)| {
        a.output == b.output && a.sequence == b.sequence && a.sample_ns == b.sample_ns
    })
}

/// The trial trace's frames folder while the operator's switch is on
/// (`desktop::trial`). Looked up at most once a second, so a look or an
/// action does no file work for it while the trace is off.
fn trial_frames() -> Option<std::path::PathBuf> {
    trial_frames_at(false)
}

fn trial_frames_at(fresh: bool) -> Option<std::path::PathBuf> {
    type Cached = (Option<std::time::Instant>, Option<std::path::PathBuf>);
    static ROOT: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    static CACHE: Mutex<Cached> = Mutex::new((None, None));
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if !fresh
        && let (Some(at), dir) = &*cache
        && at.elapsed() < std::time::Duration::from_secs(1)
    {
        return dir.clone();
    }
    let dir = ROOT
        .get_or_init(crate::desktop::trial::root)
        .as_deref()
        .and_then(crate::desktop::trial::frames_dir);
    *cache = (Some(std::time::Instant::now()), dir.clone());
    dir
}

/// One frame for the trace's encoder: where it goes and what to paint over.
type TrialJob = (std::path::PathBuf, Arc<Frame>, Vec<[u32; 4]>);

/// The encoder's work: a frame, or (tests) a word once all before are done.
enum TrialEncode {
    Frame(TrialJob),
    #[cfg_attr(not(test), allow(dead_code))]
    Sync(std::sync::mpsc::Sender<()>),
}

/// The trace's one encoder thread, at the lowest priority (nice 19, as the
/// evidence thread lowers its own), fed by a short queue: when it is full a
/// frame is skipped rather than queued behind the person's next request.
fn trial_encoder() -> &'static std::sync::mpsc::SyncSender<TrialEncode> {
    static ENCODER: std::sync::OnceLock<std::sync::mpsc::SyncSender<TrialEncode>> =
        std::sync::OnceLock::new();
    ENCODER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<TrialEncode>(6);
        let _ = std::thread::Builder::new()
            .name("trace-frames".into())
            .spawn(move || {
                use crate::desktop::trial::{private_file, still_on};
                // On Linux this sets the calling thread only.
                let _ = rustix::process::setpriority_process(None, 19);
                for job in rx {
                    let (path, frame, labelled) = match job {
                        TrialEncode::Frame(job) => job,
                        TrialEncode::Sync(done) => {
                            let _ = done.send(());
                            continue;
                        }
                    };
                    let on = || path.parent().is_some_and(still_on);
                    if !on() {
                        continue;
                    }
                    if let Some(png) = plain_png_with(&frame, &labelled, png::Compression::Fast)
                        && on()
                        && private_file(&path, &png).is_ok()
                        && !on()
                    {
                        // Turned off while it was written: not kept.
                        let _ = std::fs::remove_file(&path);
                    }
                }
            });
        tx
    })
}

/// Wait until the encoder has written everything queued before (tests).
#[cfg(test)]
pub(crate) fn trial_encoder_sync() {
    let (tx, rx) = std::sync::mpsc::channel();
    if trial_encoder().send(TrialEncode::Sync(tx)).is_ok() {
        let _ = rx.recv_timeout(std::time::Duration::from_secs(10));
    }
}

/// Keep one plain view for the trial trace, as the debug frames are kept
/// (protected areas and secret labels painted over), encoded by the trace's
/// own low-priority thread as a pending picture the trace's writer publishes
/// only once the request it belongs to is written whole.
///
/// `fields` are the compositor's field records of the moment the picture is
/// for. When they are unknown, or say a protected field had the keyboard (a
/// password or PIN, hidden or sensitive text, a digits or number field that
/// may take a one-time code) or a password manager was on screen, no picture
/// is kept and a marker withholds the request's words; a marker that cannot
/// be written turns the trace off, so the request is not kept at all. A
/// picture that is not of that moment (`current` false) is not kept either.
fn trial_frame(
    dir: &std::path::Path,
    what: &str,
    node: u32,
    frame: Arc<Frame>,
    labelled: Vec<[u32; 4]>,
    fields: Option<&[Field]>,
    current: bool,
) {
    use crate::desktop::trial;
    let name = format!("{what}-{node}-{}", now_ns());
    if let Some(why) = trial::fields_withhold(fields) {
        trial_marker(dir, &name, trial::WITHHELD, why);
        return;
    }
    if !current {
        trial_marker(dir, &name, trial::NOPICTURE, "no picture of that moment");
        return;
    }
    let path = dir.join(format!("{name}.{}", trial::PENDING));
    let _ = trial_encoder().try_send(TrialEncode::Frame((path, frame, labelled)));
}

/// The worker's picture hook as the worker calls it, for the trace's tests.
#[cfg(test)]
pub(crate) fn trial_hook_for_test(
    dir: &std::path::Path,
    what: &str,
    frame: Arc<Frame>,
    current: bool,
) {
    let fields = frame.fields().map(<[Field]>::to_vec);
    trial_frame(dir, what, 1, frame, Vec::new(), fields.as_deref(), current);
    trial_encoder_sync();
}

fn trial_marker(dir: &std::path::Path, name: &str, kind: &str, why: &str) {
    use crate::desktop::trial;
    let write = |dir: &std::path::Path| {
        trial::private_file(&dir.join(format!("{name}.{kind}")), why.as_bytes())
    };
    if write(dir).is_ok() {
        return;
    }
    // The folder may have moved on (cleared and started again): once more,
    // looked up now; otherwise the trace turns itself off.
    let again = trial_frames_at(true).filter(|d| d != dir);
    if !again.as_deref().is_some_and(|d| write(d).is_ok()) {
        trial::fail_closed(dir);
    }
}

fn plain_png(frame: &Frame, labelled: &[[u32; 4]]) -> Option<Vec<u8>> {
    plain_png_with(frame, labelled, png::Compression::default())
}

fn plain_png_with(
    frame: &Frame,
    labelled: &[[u32; 4]],
    compression: png::Compression,
) -> Option<Vec<u8>> {
    let [w, h] = frame.size();
    let mut pixels = frame.pixels().to_vec();
    let mut masks: Vec<[u32; 4]> = frame.protected().to_vec();
    masks.extend(protect::bullet_rows(frame.pixels(), w, [0, 0, w, h]));
    masks.extend_from_slice(labelled);
    paint(&mut pixels, w, h, &masks);
    png_with(&pixels, w, [0, 0, w, h], 1, compression)
}

/// A metadata-free RGB PNG of `rect` grown to Jev's 280-pixel minimum per
/// side and halved until both sides are at most 1,568 pixels, from the
/// displayed view (Jev judges what the person sees), with `masks` (frame
/// pixels) painted over before encoding.
fn crop_png_masked(frame: &Frame, rect: [u32; 4], masks: &[[u32; 4]]) -> Option<Vec<u8>> {
    let ([x, y, w, h], step) = crop_area(frame, rect)?;
    let fw = frame.size()[0];
    if masks.is_empty() {
        return png_of(frame.displayed(), fw, [x, y, w, h], step).filter(|p| p.len() <= 512 * 1024);
    }
    let mut pixels = frame.displayed().to_vec();
    paint(&mut pixels, fw, frame.size()[1], masks);
    png_of(&pixels, fw, [x, y, w, h], step).filter(|p| p.len() <= 512 * 1024)
}

/// Paint protected rectangles in packed four-byte pixels one colour.
fn paint(pixels: &mut [u8], w: u32, h: u32, masks: &[[u32; 4]]) {
    for [x, y, mw, mh] in masks {
        for row in *y..(y + mh).min(h) {
            let start = (row * w + (*x).min(w)) as usize * 4;
            let end = (row * w + (x + mw).min(w)) as usize * 4;
            for p in pixels[start..end].as_chunks_mut::<4>().0 {
                p[..3].copy_from_slice(&[0x5a, 0x47, 0x44]);
            }
        }
    }
}

/// The rectangle [crop_png_masked] actually encodes for `rect`: grown to Jev's
/// minimum, so privacy is judged on every pixel that would be sent.
fn crop_rect(frame: &Frame, rect: [u32; 4]) -> Option<[u32; 4]> {
    crop_area(frame, rect).map(|(r, _)| r)
}

fn crop_area(frame: &Frame, rect: [u32; 4]) -> Option<([u32; 4], u32)> {
    const MIN: u32 = 280;
    const MAX: u32 = 1568;
    let [fw, fh] = frame.size();
    if fw < MIN || fh < MIN {
        return None;
    }
    let grow = |start: u32, len: u32, limit: u32| {
        let len = len.max(MIN).min(limit);
        let centre = start + len.min(limit) / 2;
        let start = centre.saturating_sub(len / 2).min(limit - len);
        (start, len)
    };
    let (x, w) = grow(rect[0], rect[2], fw);
    let (y, h) = grow(rect[1], rect[3], fh);
    let mut step = 1;
    while w / step > MAX || h / step > MAX {
        step *= 2;
    }
    let (ow, oh) = (w / step, h / step);
    if ow < MIN || oh < MIN {
        return None;
    }
    Some(([x, y, w, h], step))
}

/// Every `step`th pixel of `rect` in packed BGRx rows `width` pixels wide.
fn png_of(pixels: &[u8], width: u32, rect: [u32; 4], step: u32) -> Option<Vec<u8>> {
    png_with(pixels, width, rect, step, png::Compression::default())
}

fn png_with(
    pixels: &[u8],
    width: u32,
    [x, y, w, h]: [u32; 4],
    step: u32,
    compression: png::Compression,
) -> Option<Vec<u8>> {
    let (ow, oh) = (w / step, h / step);
    let stride = width as usize * 4;
    let mut rgb = Vec::with_capacity(ow as usize * oh as usize * 3);
    for row in 0..oh {
        let sy = (y + row * step) as usize;
        for col in 0..ow {
            let sx = (x + col * step) as usize;
            let p = sy * stride + sx * 4;
            let [b, g, r] = [pixels[p], pixels[p + 1], pixels[p + 2]];
            rgb.extend_from_slice(&[r, g, b]);
        }
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, ow, oh);
        encoder.set_compression(compression);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&rgb).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(size: [u32; 2]) -> Stamp {
        Stamp {
            output: 3,
            sequence: 1,
            epoch: 1,
            generation: 1,
            sample_ns: 1,
            commit: 1,
            origin: [0, 0],
            size,
            scale_milli: 1000,
            transform: 0,
            pointer: [0., 0.],
        }
    }

    /// What the reader returns for rectangles of a saved plain frame: the
    /// crop read of each and the strip read of the whole. For diagnosing a
    /// recorded run offline; no session.
    /// GHOST_LAB_PNG=frame.png GHOST_LAB_SCALE=2000 GHOST_LAB_RECTS='x,y,w,h;x,y,w,h' \
    ///   cargo test -p ghostd --lib ocr_png_lab -- --ignored --nocapture
    #[test]
    #[ignore = "offline: set GHOST_LAB_PNG and GHOST_LAB_RECTS"]
    fn ocr_png_lab() {
        let path = std::env::var("GHOST_LAB_PNG").expect("GHOST_LAB_PNG");
        let (w, h, raw) = decode(&std::fs::read(path).unwrap());
        let n = raw.len() / (w * h) as usize;
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for p in raw.chunks(n) {
            px.extend_from_slice(&[p[2], p[1], p[0], 255]);
        }
        let mut st = stamp([w, h]);
        st.scale_milli = std::env::var("GHOST_LAB_SCALE")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1000);
        let frame = Frame::for_test(st, px, vec![]);
        let rects: Vec<[u32; 4]> = std::env::var("GHOST_LAB_RECTS")
            .unwrap()
            .split(';')
            .map(|r| {
                let v: Vec<u32> = r.split(',').map(|n| n.trim().parse().unwrap()).collect();
                [v[0], v[1], v[2], v[3]]
            })
            .collect();
        if std::env::var_os("GHOST_LAB_SHAPES").is_some() {
            let pixels = frame.pixels();
            let bg = crate::desktop::evidence::shapes::background(pixels, w, h);
            let found = crate::desktop::evidence::shapes::detect(pixels, w, h, [0, 0, w, h], bg);
            for s in found.into_iter().flatten() {
                if rects
                    .iter()
                    .any(|r| crate::desktop::evidence::tiles::overlaps(*r, s.rect))
                {
                    println!("lab shape {:?} {:?} label {:?}", s.kind, s.rect, s.label);
                }
            }
            return;
        }
        if std::env::var_os("GHOST_LAB_OUTLINE").is_some() {
            for r in &rects {
                let found = crate::desktop::vision::field::outlined(frame.pixels(), w, *r);
                println!("lab outline in {r:?}: {found:?}");
            }
            return;
        }
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let read = crate::desktop::perception::controls(frame.clone(), rects.clone(), vec![])
                .await
                .unwrap_or_default();
            for (rect, lines) in read {
                let words: Vec<String> = lines
                    .iter()
                    .map(|l| {
                        l.words
                            .iter()
                            .map(|w| w.text.clone())
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .collect();
                println!("lab ocr crop {rect:?}: {words:?}");
            }
            let all = rects.iter().copied().reduce(|a, b| {
                let x = a[0].min(b[0]);
                let y = a[1].min(b[1]);
                [
                    x,
                    y,
                    (a[0] + a[2]).max(b[0] + b[2]) - x,
                    (a[1] + a[3]).max(b[1] + b[3]) - y,
                ]
            });
            if let Some(area) = all
                && let Some(lines) = crate::desktop::perception::strip(frame.clone(), area).await
            {
                for l in lines {
                    let words: Vec<&str> = l.words.iter().map(|w| w.text.as_str()).collect();
                    println!("lab ocr strip {:?}: {words:?}", l.rect);
                }
            }
        });
    }

    fn decode(png_bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        (info.width, info.height, buf[..info.buffer_size()].to_vec())
    }

    /// FLOW run 20261216T170914Z: "Send it" on a current ticket of a
    /// partial view (no effect test) was refused as Changed and nothing was
    /// pressed. A press without an effect test now goes in and is judged by
    /// the window's pixels: Verified when they changed, else Unverified.
    #[test]
    fn a_press_without_an_effect_test_is_never_changed() {
        for (case, seen, changed, want) in [
            (
                "no effect test, window repainted",
                Seen::Unchanged,
                true,
                Outcome::Verified,
            ),
            (
                "no effect test, nothing seen",
                Seen::Unchanged,
                false,
                Outcome::Unverified,
            ),
            ("effect seen", Seen::Expected, false, Outcome::Verified),
        ] {
            assert_eq!(pressed_outcome(seen, changed), want, "{case}");
        }
    }

    /// FLOW's reading of dd19aba1: a look again after Changed could find
    /// "Send" in another window's composer. Two windows each with a Send:
    /// only the typed field's own surface takes the press.
    #[test]
    fn a_typed_receipt_authorises_one_send_attempt() {
        let typed = |serial| seat::Typed {
            field: seat::FieldRef {
                surface: 9,
                protected: false,
            },
            serial,
            nonempty: true,
            generation: 1,
        };
        let mut spent = Spent::default();
        for (name, receipt, allowed) in [
            ("first attempt", typed(3), true),
            ("the same receipt again", typed(3), false),
            ("a new commit of the field", typed(4), true),
            ("the first receipt a third time", typed(3), false),
        ] {
            assert_eq!(spent.spend(receipt), allowed, "{name}");
        }
        // Bounded: old receipts fall out only after 64 newer ones.
        for s in 100..164 {
            assert!(spent.spend(typed(s)));
        }
        assert!(!spent.spend(typed(163)), "the newest is still spent");
    }

    #[test]
    fn a_send_lands_only_in_the_typed_fields_window() {
        let typed = seat::Typed {
            field: seat::FieldRef {
                surface: 7,
                protected: false,
            },
            serial: 1,
            nonempty: true,
            generation: 1,
        };
        for (case, surface, ok) in [
            ("the draft's own window", 7, true),
            ("another window's Send", 9, false),
            ("nothing under the target", 0, false),
        ] {
            assert_eq!(send_target(typed, surface), ok, "{case}");
        }
    }

    /// Item 5 of cycle 3: a send presses only while the typed field holds.
    #[test]
    fn a_send_needs_the_field_that_took_the_text_unchanged() {
        let typed = seat::Typed {
            field: seat::FieldRef {
                surface: 7,
                protected: false,
            },
            serial: 12,
            nonempty: true,
            generation: 3,
        };
        let protected = seat::Typed {
            field: seat::FieldRef {
                surface: 7,
                protected: true,
            },
            ..typed
        };
        let empty = seat::Typed {
            nonempty: false,
            ..typed
        };
        for (case, receipt, generation, keyboard, serial, holds_now) in [
            ("unchanged", typed, 3, 7, 12, true),
            ("focus moved to another field", typed, 3, 8, 12, false),
            (
                "the app committed since (a cursor move)",
                typed,
                3,
                7,
                13,
                true,
            ),
            ("the seat was revoked", typed, 4, 7, 12, false),
            ("nothing was typed", empty, 3, 7, 12, false),
            ("a protected field", protected, 3, 7, 12, false),
        ] {
            assert_eq!(
                holds(receipt, generation, keyboard, serial),
                holds_now,
                "{case}"
            );
        }
    }

    /// Bug 4 of cycle 3: waits tuned on a GPU workstation stretch on a
    /// slow machine and never shrink on a fast one.
    #[test]
    fn waits_stretch_with_how_slowly_exports_arrive() {
        let ms = Duration::from_millis;
        for (pace_ms, base, want) in [
            (0u64, ms(150), ms(150)),  // nothing measured yet
            (16, ms(150), ms(150)),    // a 60 Hz GPU: unchanged
            (30, ms(700), ms(700)),    // the nominal pace
            (120, ms(150), ms(600)),   // a software renderer: 4×
            (300, ms(700), ms(5600)),  // a loaded VM: capped at 8×
            (5000, ms(150), ms(1200)), // never past 8×
        ] {
            assert_eq!(
                stretch(pace_ms * 1_000_000, base),
                want,
                "pace {pace_ms} ms, base {base:?}"
            );
        }
        // One slow arrival is remembered, then decays by a quarter a sample.
        let mut pace = 0;
        for (took, want) in [(400, 400), (20, 300), (20, 225), (500, 500)] {
            pace = slowest(pace, took);
            assert_eq!(pace, want, "after an arrival of {took}");
        }
    }

    #[test]
    fn a_crop_is_judged_by_what_is_protected_in_it() {
        let target = [100, 100, 80, 30];
        for (protected, expected) in [
            (None, Err(Privacy::Unknown)),
            (Some(vec![]), Ok(vec![])),
            // A password field beside the button: painted over, crop sent.
            (
                Some(vec![[200, 100, 160, 30]]),
                Ok(vec![[200, 100, 160, 30]]),
            ),
            // The target itself is protected: the crop is withheld.
            (Some(vec![[90, 95, 120, 40]]), Err(Privacy::Protected)),
        ] {
            assert_eq!(
                judge(protected.as_deref(), target),
                expected,
                "protected {protected:?}"
            );
        }
    }

    #[test]
    fn a_password_field_beside_a_requested_button_is_masked_out_of_the_crop() {
        // A light 400 x 300 output: a dark "button" at (40, 40), a field
        // full of secret-coloured pixels at (200, 40) reported protected.
        let (w, h) = (400u32, 300u32);
        let mut px = vec![240u8; (w * h * 4) as usize];
        let fill = |px: &mut Vec<u8>, [x, y, rw, rh]: [u32; 4], v: [u8; 3]| {
            for row in y..y + rh {
                for col in x..x + rw {
                    let p = ((row * w + col) * 4) as usize;
                    px[p..p + 3].copy_from_slice(&v);
                }
            }
        };
        let button = [40, 40, 100, 30];
        let secret = [200, 40, 150, 30];
        fill(&mut px, button, [10, 200, 10]);
        fill(&mut px, secret, [1, 2, 250]);
        let frame = Frame::for_test(stamp([w, h]), px, vec![secret]);
        let masks = judge(Some(frame.protected()), button).unwrap();
        let (cw, ch, rgb) = decode(&crop_png_masked(&frame, button, &masks).unwrap());
        assert_eq!((cw, ch), (280, 280), "the crop grows to Jev's minimum");
        let area = crop_rect(&frame, button).unwrap();
        let at = |x: u32, y: u32| {
            let (cx, cy) = (x - area[0], y - area[1]);
            let p = ((cy * cw + cx) * 3) as usize;
            [rgb[p], rgb[p + 1], rgb[p + 2]]
        };
        assert_eq!(at(60, 50), [10, 200, 10], "the button is sent as it is");
        assert!(
            (secret[0]..(secret[0] + secret[2]).min(area[0] + area[2]))
                .all(|x| at(x, 50) != [250, 2, 1]),
            "no protected pixel is in the crop"
        );
        // The ledger's whole-frame picture is masked the same way.
        let (_, _, whole) = decode(&plain_png(&frame, &[]).unwrap());
        let p = ((50 * w + 250) * 3) as usize;
        assert_ne!(&whole[p..p + 3], &[250, 2, 1]);
    }

    #[test]
    fn a_change_elsewhere_is_counted_outside_the_target() {
        let (w, h) = (100u32, 50u32);
        let a = Frame::for_test(stamp([w, h]), vec![0; (w * h * 4) as usize], vec![]);
        let mut changed = vec![0; (w * h * 4) as usize];
        for x in 10..20 {
            changed[((5 * w + x) * 4) as usize] = 9;
        }
        let b = Frame::for_test(stamp([w, h]), changed, vec![]);
        for (rect, skip, n) in [
            ([0, 0, 100, 50], None, 10),
            ([0, 0, 100, 50], Some([0, 0, 15, 50]), 5),
            ([50, 0, 50, 50], None, 0),
        ] {
            assert_eq!(differs(&a, &b, rect, skip), n, "{rect:?} {skip:?}");
        }
    }

    /// ns-m1 (run 20261217T082159Z): the only change after a press on
    /// "Send Reply" was the reply textarea's one-pixel caret blinking at
    /// x 109, y 311 to 324. That is no effect of the press.
    #[test]
    fn a_caret_blinking_in_the_focused_field_is_not_a_press_effect() {
        let (w, h) = (200u32, 100u32);
        let a = Frame::for_test(stamp([w, h]), vec![255; (w * h * 4) as usize], vec![]);
        let with = |cells: &[(u32, u32)]| {
            let mut px = vec![255; (w * h * 4) as usize];
            for &(x, y) in cells {
                let p = ((y * w + x) * 4) as usize;
                px[p..p + 3].copy_from_slice(&[0, 0, 0]);
            }
            Frame::for_test(stamp([w, h]), px, vec![])
        };
        let caret_cells: Vec<(u32, u32)> = (11..25).map(|y| (109 % w, y)).collect();
        let caret = with(&caret_cells);
        let mut both_cells = caret_cells.clone();
        both_cells.extend((60..70).map(|x| (x, 80)));
        let both = with(&both_cells);
        let window = [0, 0, w, h];
        let button = [150, 10, 40, 20];
        let caret_box = [107, 9, 5, 18];
        for (name, after, skips, n) in [
            ("the caret, counted today", &caret, vec![button], 14),
            ("the caret, skipped", &caret, vec![button, caret_box], 0),
            (
                "a real change elsewhere still counts",
                &both,
                vec![button, caret_box],
                10,
            ),
        ] {
            assert_eq!(differs_outside(&a, after, window, &skips), n, "{name}");
        }
    }

    /// ns-m1: the control read for "Send Reply" spanned the focused reply
    /// textarea and the button that touches it, and its middle was in the
    /// textarea. Its own words are on the button.
    #[test]
    fn a_press_meant_for_a_control_beside_the_focused_field_lands_on_the_control() {
        let field = Some([34, 292, 181, 34]);
        let merged = [34, 291, 267, 42];
        let words = Some([224, 316, 69, 13]);
        for (name, rect, label, field, want) in [
            (
                "merged with the field: the control's own words",
                merged,
                words,
                field,
                Ok([224, 316, 69, 13]),
            ),
            (
                "the words are in the field too: nothing pressed",
                merged,
                Some([40, 300, 60, 13]),
                field,
                Err(()),
            ),
            (
                "no words read: nothing pressed",
                merged,
                None,
                field,
                Err(()),
            ),
            (
                "the target IS the focused field: pressed as it is",
                [35, 293, 179, 32],
                None,
                field,
                Ok([35, 293, 179, 32]),
            ),
            (
                "a button away from the field",
                [216, 313, 85, 20],
                words,
                field,
                Ok([216, 313, 85, 20]),
            ),
            ("no field has the keyboard", merged, words, None, Ok(merged)),
        ] {
            assert_eq!(press_box(rect, label, field), want, "{name}");
        }
    }

    /// Every toolkit's FIELDS record covers its whole surface (fields_lab,
    /// 17 December): the field is the outlined box holding the caret.
    #[test]
    fn the_focused_field_is_the_outlined_box_holding_its_caret() {
        let page = [26, 31, 748, 538];
        let textarea = [34, 291, 182, 36];
        let button = [216, 312, 86, 22];
        let merged = [34, 291, 268, 43];
        for (name, boxes, caret, want) in [
            (
                "the textarea holds the caret",
                vec![page, textarea, button],
                [109, 311, 5, 19],
                Some(textarea),
            ),
            (
                "the smallest box that holds it",
                vec![page, merged, textarea],
                [109, 311, 5, 19],
                Some(textarea),
            ),
            (
                "a caret in no box",
                vec![textarea, button],
                [500, 500, 5, 19],
                None,
            ),
        ] {
            assert_eq!(field_around(&boxes, caret), want, "{name}");
        }
    }

    /// ns-m1 in the rig: Chrome's caret, reported behind the real one in a
    /// long wrapped reply, fell outside the textarea's box; the field
    /// FocusField itself focused is known without it.
    #[test]
    fn the_field_ghost_focused_is_known_while_it_holds_the_keyboard() {
        let textarea = [35, 291, 180, 36];
        let button = [217, 312, 83, 21];
        let remembered = Some(FocusedBox {
            node: 3,
            surface: 9,
            rect: textarea,
        });
        for (name, remembered, node, surface, outlined, want) in [
            (
                "same output, surface and box",
                remembered,
                3,
                9,
                vec![[35, 291, 180, 37], button],
                Some([35, 291, 180, 37]),
            ),
            (
                "another surface has the keyboard",
                remembered,
                3,
                8,
                vec![textarea, button],
                None,
            ),
            ("the box is gone", remembered, 3, 9, vec![button], None),
            (
                "another output",
                remembered,
                4,
                9,
                vec![textarea, button],
                None,
            ),
            (
                "nothing remembered",
                None,
                3,
                9,
                vec![textarea, button],
                None,
            ),
        ] {
            assert_eq!(
                known_field(remembered, node, surface, &outlined),
                want,
                "{name}"
            );
        }
    }

    #[test]
    fn logical_rectangles_map_to_buffer_pixels_and_clip() {
        let stamp = Stamp {
            output: 4,
            sequence: 1,
            epoch: 1,
            generation: 1,
            sample_ns: 1,
            commit: 1,
            origin: [800, 0],
            size: [1600, 1200],
            scale_milli: 2000,
            transform: 0,
            pointer: [0.0; 2],
        };
        for (logical, expected) in [
            ([800, 0, 100, 50], Some([0, 0, 200, 100])),
            ([1500, 550, 200, 200], Some([1400, 1100, 200, 100])),
            ([0, 0, 100, 100], None),
        ] {
            assert_eq!(buffer_rect(&stamp, logical), expected, "{logical:?}");
        }
        assert_eq!(logical(&stamp, [200, 100]), [900.0, 50.0]);
        assert!(contains([800, 0, 10, 10], [805.0, 5.0]));
        assert!(!contains([800, 0, 10, 10], [810.0, 5.0]));
        assert!(overlaps([0, 0, 10, 10], [5, 5, 10, 10]));
        assert!(!overlaps([0, 0, 10, 10], [10, 0, 10, 10]));
    }
}
