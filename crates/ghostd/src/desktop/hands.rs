//! The worker's hands (ADR 0082; docs/design/ghost-see-decide-act.md §3).
//! One owner per portal generation holds the granted EIS connection, the
//! pointer's [pointer::Owner] and the screen-only text writer. It moves,
//! checks, presses once and looks again. Accessibility is optional evidence:
//! a click by name and a literal edit both work from the screen alone.
//!
//! Stop is not routed through here. The coordinator retires the whole
//! worker, which closes the EIS socket, and the compositor drops every
//! virtual device and with it anything held. Inside the worker the owner
//! releases first ([pointer::Owner::interrupt]) whenever the generation
//! ends, the device goes away or the request is dropped.

#[cfg(test)]
mod tests;

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tokio::time::{Instant, sleep, timeout};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::capture::Capture;
use super::edit::{self, Outcome as EditOutcome, Snapshot, Target as Field};
use super::input::{self, EisInput, ExplicitKey, TextMode};
use super::perception::{self, Line};
use super::pointer::{self, Event, Failure, Outcome};
use super::screen::{Screen, Sight};
use super::{portal, textinput, windows};

const SHELL: &str = "dev.heka.Ghost.Desktop";
const SHELL_PATH: &str = "/dev/heka/Ghost/Desktop";
const SHELL_BUDGET: Duration = Duration::from_millis(400);
/// The pointer guard refuses evidence older than this.
const FRESH: Duration = Duration::from_millis(400);
const TICK: Duration = Duration::from_millis(15);
/// Longest a single pointer command may take to settle, dwell included.
const SETTLE: Duration = Duration::from_millis(1500);
/// How long a click waits for the screen to change before saying it can't tell.
const LOOK: Duration = Duration::from_millis(900);
const LABEL_LIMIT: usize = 96;

// IBus numbering, as GNOME Shell keeps it (misc/inputMethod.js).
const PURPOSES: [u32; 5] = [0, 1, 5, 6, 7]; // free form, alpha, URL, email, name
const PRIVATE_HINTS: u32 = 2048 | 4096 | 16384; // private, hidden text, multiline

/// One portal generation's input and pixels. Published by the portal task
/// once EIS is connected and withdrawn before the session is dropped.
pub(super) struct Live {
    pub input: EisInput,
    pub capture: Option<Arc<Capture>>,
    pub sources: Vec<portal::Source>,
}

pub(super) type Slot = watch::Sender<Option<Arc<Live>>>;

pub(super) fn slot() -> (Slot, watch::Receiver<Option<Arc<Live>>>) {
    watch::channel(None)
}

/// Withdraws the generation and releases everything held when the portal
/// task ends for any reason, cancellation included.
pub(super) struct Published<'a>(pub &'a Slot);

impl Drop for Published<'_> {
    fn drop(&mut self) {
        if let Some(live) = self.0.send_replace(None) {
            live.input.stop();
        }
    }
}

/// What a click by name did. Only the counts cross the socket, never the
/// text read from the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Seen {
    /// One press and release reached the compositor. `changed` says whether
    /// a later frame differed; neither proves what the app did.
    Clicked {
        changed: bool,
    },
    NotFound,
    Ambiguous(u8),
    Unavailable,
    Changed,
    Duplicate,
    Uncertain,
}

impl Seen {
    pub fn spoken(self, label: &str) -> String {
        let label: String = label.chars().take(48).collect();
        match self {
            Self::Clicked { changed: true } => format!("Clicked {label}."),
            Self::Clicked { changed: false } => {
                format!("I clicked {label} once. I can't see a change yet.")
            }
            Self::NotFound => format!("I can't see {label} on this screen."),
            Self::Ambiguous(n) => {
                format!("I see {n} of those. Say show grid, or say show choices to pick by number.")
            }
            Self::Unavailable => {
                "Pointer control isn't connected yet, so nothing moved. Say check desktop access."
                    .into()
            }
            Self::Changed => "That moved before I could click. Say it again.".into(),
            Self::Duplicate => "That was already done.".into(),
            Self::Uncertain => {
                "I couldn't verify the click. Check the screen before trying again.".into()
            }
        }
    }
}

#[derive(Deserialize)]
struct Where {
    pointer: [f64; 2],
    /// The overview's search entry takes text input too, and windows are
    /// drawn there as thumbnails.
    #[serde(default)]
    overview: bool,
    caret: Option<[i32; 3]>,
    #[serde(default)]
    text_input: Option<TextInput>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
struct TextInput {
    purpose: Option<u32>,
    hints: Option<u32>,
}

impl TextInput {
    /// A plain, public single-line field by the client's own declaration.
    fn plain(self) -> bool {
        self.purpose.is_some_and(|p| PURPOSES.contains(&p))
            && self.hints.is_some_and(|h| h & PRIVATE_HINTS == 0)
    }
}

/// One Shell turn: the window list's revision on both sides of the pointer.
struct View {
    snapshot: windows::Snapshot,
    at: Where,
}

async fn call(bus: &zbus::Connection, method: &str) -> Option<String> {
    let reply = timeout(
        SHELL_BUDGET,
        bus.call_method(Some(SHELL), SHELL_PATH, Some(SHELL), method, &()),
    )
    .await
    .ok()?
    .ok()?;
    let body = reply.body();
    if body.len() > 128 * 1024 {
        return None;
    }
    body.deserialize::<String>().ok()
}

async fn look(bus: &zbus::Connection) -> Option<View> {
    let before: windows::Snapshot = serde_json::from_str(&call(bus, "Windows").await?).ok()?;
    let at: Where = serde_json::from_str(&call(bus, "Where").await?).ok()?;
    let after: windows::Snapshot = serde_json::from_str(&call(bus, "Windows").await?).ok()?;
    (before.revision == after.revision && at.pointer.iter().all(|v| v.is_finite())).then_some(
        View {
            snapshot: after,
            at,
        },
    )
}

/// The pointer's scene from verified Shell geometry and the EIS regions.
/// The revision covers the Shell revision, the regions and the canvas, never
/// the pointer, so motion alone doesn't retire a target.
fn scene(live: &Live, view: &View) -> Option<pointer::Scene> {
    let regions: Vec<pointer::Region> = live
        .sources
        .iter()
        .filter(|s| s.source_type == Some(1))
        .filter_map(|s| {
            let (x, y) = s.position?;
            let (w, h) = s.size?;
            live.input.region(s.node, pointer::Rect([x, y, w, h]))
        })
        .collect();
    let monitors = &view.snapshot.monitors;
    let focused = view
        .snapshot
        .focus
        .as_ref()
        .filter(|f| f.showing == Some(true))
        .and_then(|f| monitors.get(f.monitor? as usize)?.frame);
    let canvas = focused.or_else(|| {
        monitors
            .iter()
            .filter_map(|m| m.frame)
            .find(|f| pointer::Rect(*f).contains(view.at.pointer))
    })?;
    let mut hash = DefaultHasher::new();
    view.snapshot.revision.hash(&mut hash);
    canvas.hash(&mut hash);
    for r in &regions {
        (r.node, r.stage.0, r.device, r.eis_origin).hash(&mut hash);
    }
    Some(pointer::Scene {
        revision: hash.finish(),
        canvas: pointer::Rect(canvas),
        regions,
        pointer: Some(view.at.pointer),
    })
}

#[derive(Default)]
struct Fresh {
    revision: u64,
    pointer: Option<[f64; 2]>,
    at: Option<std::time::Instant>,
}

/// The seat's synchronous, bounded guard: only evidence from the last look,
/// and only while it is fresh, can let input through.
fn guard(fresh: &Arc<Mutex<Fresh>>) -> Arc<input::PointerGuard> {
    let fresh = fresh.clone();
    Arc::new(move |target, here| {
        let f = fresh.lock().unwrap();
        f.at.is_some_and(|t| t.elapsed() < FRESH)
            && f.revision == target.revision
            && (!here || f.pointer == Some(target.stage))
    })
}

struct Owned {
    live: Arc<Live>,
    owner: pointer::Owner<input::EisSeat>,
}

pub(super) struct Hands {
    live: watch::Receiver<Option<Arc<Live>>>,
    owned: Option<Owned>,
    fresh: Arc<Mutex<Fresh>>,
    bus: Option<zbus::Connection>,
    origin: Instant,
    /// The coordinator's request ids, strictly increasing per worker.
    last_request: u64,
    /// The owner's own command ids. One spoken request can be two commands.
    next: u64,
    /// The screen-only writer's history, apart from the accessible one.
    history: edit::History,
    epoch: u64,
    last_read: Option<(Zeroizing<String>, usize)>,
}

impl Hands {
    pub(super) fn new(live: watch::Receiver<Option<Arc<Live>>>) -> Self {
        Self {
            live,
            owned: None,
            fresh: Arc::default(),
            bus: None,
            origin: Instant::now(),
            last_request: 0,
            next: 0,
            history: edit::History::default(),
            epoch: 0,
            last_read: None,
        }
    }

    /// A granted input seat is connected for this generation.
    pub(super) fn ready(&self) -> bool {
        self.live.borrow().is_some()
    }

    /// The screen-only writer holds the last confirmed edit.
    pub(super) fn holds_edit(&self) -> bool {
        !self.history.is_empty()
    }

    fn current(&mut self) -> Option<Arc<Live>> {
        let live = self.live.borrow().clone();
        let Some(live) = live else {
            // Owner drop releases, then closes the retired seat.
            self.owned = None;
            return None;
        };
        if !self
            .owned
            .as_ref()
            .is_some_and(|o| Arc::ptr_eq(&o.live, &live))
        {
            let seat = live.input.pointer_seat(guard(&self.fresh));
            self.owned = Some(Owned {
                live: live.clone(),
                owner: pointer::Owner::new(seat),
            });
            self.history = edit::History::default();
        }
        Some(live)
    }

    async fn bus(&mut self) -> Option<zbus::Connection> {
        if self.bus.is_none() {
            self.bus = Some(
                timeout(SHELL_BUDGET, zbus::Connection::session())
                    .await
                    .ok()?
                    .ok()?,
            );
        }
        self.bus.clone()
    }

    /// Look at the Shell and record what the guard may trust.
    async fn observe(&mut self, live: &Live) -> Option<(View, pointer::Scene)> {
        let bus = self.bus().await?;
        let view = look(&bus).await;
        let scene = view.as_ref().and_then(|v| scene(live, v));
        let mut fresh = self.fresh.lock().unwrap();
        *fresh = match &scene {
            Some(s) => Fresh {
                revision: s.revision,
                pointer: s.pointer,
                at: Some(std::time::Instant::now()),
            },
            None => Fresh::default(),
        };
        drop(fresh);
        Some((view?, scene?))
    }

    fn owner(&mut self) -> Option<&mut pointer::Owner<input::EisSeat>> {
        self.owned.as_mut().map(|o| &mut o.owner)
    }

    fn accept(&mut self, request: u64) -> bool {
        if request <= self.last_request {
            return false;
        }
        self.last_request = request;
        true
    }

    /// Priority release. Runs before any other cleanup on Stop and loss.
    pub(super) fn interrupt(&mut self, reason: pointer::Interrupt) -> Outcome {
        self.owner()
            .map_or(Outcome::Released, |owner| owner.interrupt(reason))
    }

    /// One spoken pointer command, settled: a move is reported only once
    /// the Shell shows the pointer there, or as changed when it doesn't.
    pub(super) async fn pointer(
        &mut self,
        request: u64,
        command: pointer::Command,
    ) -> Result<Event, Failure> {
        if command == pointer::Command::Cancel {
            self.accept(request);
            return Ok(Event::Outcome(self.interrupt(pointer::Interrupt::Stop)));
        }
        if !self.accept(request) {
            return Err(Failure::Duplicate);
        }
        let live = self.current().ok_or(Failure::Unavailable)?;
        let (_, scene) = self.observe(&live).await.ok_or(Failure::Unavailable)?;
        self.next += 1;
        let (id, now) = (self.next, self.origin.elapsed());
        let event = self
            .owner()
            .ok_or(Failure::Unavailable)?
            .command(id, command, &scene, now)?;
        self.settle(&live, event).await
    }

    async fn settle(&mut self, live: &Arc<Live>, mut last: Event) -> Result<Event, Failure> {
        let limit = Instant::now() + SETTLE;
        let moved = matches!(last, Event::Outcome(Outcome::Moving) | Event::Grid(_));
        while self.owner().and_then(|o| o.deadline()).is_some() {
            if Instant::now() >= limit {
                self.interrupt(pointer::Interrupt::Timeout);
                return Err(Failure::Uncertain);
            }
            tokio::select! {
                biased;
                _ = live.input.ended() => {
                    self.interrupt(pointer::Interrupt::DeviceRemoved);
                    return Err(Failure::Uncertain);
                }
                _ = sleep(TICK) => {}
            }
            let scene = self.observe(live).await.map(|(_, s)| s);
            let now = self.origin.elapsed();
            let owner = self.owner().ok_or(Failure::Unavailable)?;
            match owner.tick(scene.as_ref(), now)? {
                // A grid move that arrived keeps the grid as its answer.
                Some(Outcome::Ready) if matches!(last, Event::Grid(_)) => {}
                // The motion never showed up where it was sent.
                Some(Outcome::Released) if moved => return Err(Failure::Changed),
                Some(outcome) => last = Event::Outcome(outcome),
                None => {}
            }
        }
        Ok(last)
    }

    /// "Click Save draft" from the screen alone: find the one visible
    /// reading of the label, move there, check the pointer arrived in the
    /// same scene, press once and look for a later, different frame.
    pub(super) async fn click_text(&mut self, request: u64, label: &str, screen: &Screen) -> Seen {
        if !self.accept(request) {
            return Seen::Duplicate;
        }
        if label.is_empty() || label.len() > LABEL_LIMIT {
            return Seen::NotFound;
        }
        let Some(live) = self.current() else {
            return Seen::Unavailable;
        };
        // A reading goes stale with every new frame; the next is ~200 ms off.
        let mut sight = None;
        for _ in 0..15 {
            sight = screen.sight().await;
            if sight.is_some() {
                break;
            }
            sleep(Duration::from_millis(100)).await;
        }
        let Some(sight) = sight else {
            return Seen::Unavailable;
        };
        let found = find(&sight.lines, label);
        let rect = match found.as_slice() {
            [] => return Seen::NotFound,
            [one] => *one,
            many => return Seen::Ambiguous(many.len().min(9) as u8),
        };
        match self.press_at(&live, &sight, rect).await {
            Ok(changed) => Seen::Clicked { changed },
            Err(Failure::Unavailable) => Seen::Unavailable,
            Err(Failure::Uncertain) => Seen::Uncertain,
            Err(_) => Seen::Changed,
        }
    }

    async fn press_at(
        &mut self,
        live: &Arc<Live>,
        sight: &Sight,
        rect: [u32; 4],
    ) -> Result<bool, Failure> {
        let [x, y, w, h] = rect;
        let pixel = [x + w / 2, y + h / 2];
        let (view, scene) = self.observe(live).await.ok_or(Failure::Unavailable)?;
        let window = view
            .snapshot
            .focus
            .as_ref()
            .map(|f| f.handle.clone())
            .ok_or(Failure::Changed)?;
        let target = pointer::landmark(&sight.capture, &sight.frame, pixel, &scene, &window)
            .await
            .ok_or(Failure::Changed)?;
        // The Shell reports whole logical pixels. Aim at one.
        let stage = target.stage.map(f64::round);
        let target = scene
            .target_on(target.region.node, stage)
            .ok_or(Failure::Changed)?;
        let owner = self.owner().ok_or(Failure::Unavailable)?;
        owner.landmarks(vec![target]);
        self.next += 1;
        let (id, now) = (self.next, self.origin.elapsed());
        let moved = self.owner().ok_or(Failure::Unavailable)?.command(
            id,
            pointer::Command::Landmark(1),
            &scene,
            now,
        )?;
        if self.settle(live, moved).await? != Event::Outcome(Outcome::Ready) {
            return Err(Failure::Changed);
        }
        // The press needs its own fresh look: same scene, pointer on target.
        let (_, scene) = self.observe(live).await.ok_or(Failure::Unavailable)?;
        let before = sight.capture.latest(sight.node).await;
        self.next += 1;
        let (id, now) = (self.next, self.origin.elapsed());
        let sent = self.owner().ok_or(Failure::Unavailable)?.command(
            id,
            pointer::Command::Click(pointer::Button::Left),
            &scene,
            now,
        )?;
        if sent != Event::Outcome(Outcome::Sent) {
            return Err(Failure::Uncertain);
        }
        Ok(changed_after(&sight.capture, sight.node, before).await)
    }

    /// A literal edit with no accessible editor: keys through EIS, evidence
    /// from the screen. Refuses a field the client didn't declare plain.
    pub(super) async fn edit(&mut self, command: edit::Command) -> EditOutcome {
        let Some(live) = self.current() else {
            return EditOutcome::Blocked;
        };
        let Some(bus) = self.bus().await else {
            return EditOutcome::Blocked;
        };
        let Some(capture) = live.capture.clone() else {
            return EditOutcome::Blocked;
        };
        let Some(field) = focused_field(&bus, &live).await else {
            return EditOutcome::Blocked;
        };
        let target = field.target.clone();
        let mut evidence = Optical {
            bus: bus.clone(),
            live: &live,
            capture,
            epoch: &mut self.epoch,
            last: &mut self.last_read,
        };
        let ok = AtomicBool::new(true);
        let focused = || ok.load(Ordering::Acquire);
        let mut keys = Keys {
            eis: &live.input,
            focused: &focused,
            mode: TextMode::Direct,
            uncertain: false,
        };
        let cancel = CancellationToken::new();
        let watch = async {
            loop {
                sleep(Duration::from_millis(50)).await;
                let same = focused_field(&bus, &live)
                    .await
                    .is_some_and(|f| f.target == target);
                ok.store(same, Ordering::Release);
            }
        };
        // Unicode stays off until an editor's hex entry has been verified.
        let run = textinput::run(
            &mut self.history,
            &mut keys,
            &mut evidence,
            &target,
            false,
            command,
            &cancel,
        );
        tokio::select! {
            biased;
            outcome = run => outcome,
            () = watch => unreachable!(),
        }
    }
}

impl Drop for Hands {
    fn drop(&mut self) {
        self.interrupt(pointer::Interrupt::WorkerLost);
    }
}

/// Normalized words of a label: letters and digits only, lowercase.
fn words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// Every place on screen whose consecutive words read exactly as the label.
/// Rectangles are crop-local pixels of the reading's frame.
pub(super) fn find(lines: &[Line], label: &str) -> Vec<[u32; 4]> {
    let wanted = words(label);
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for line in lines {
        let read: Vec<(String, [u32; 4])> = line
            .words
            .iter()
            .filter_map(|w| Some((words(&w.text).into_iter().next()?, w.rect)))
            .collect();
        for start in 0..read.len() {
            let end = start + wanted.len();
            if end <= read.len() && read[start..end].iter().map(|(w, _)| w).eq(wanted.iter()) {
                let rects = read[start..end].iter().map(|(_, r)| *r);
                found.push(rects.reduce(union).expect("non-empty label"));
            }
        }
    }
    found
}

fn union(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    let left = a[0].min(b[0]);
    let top = a[1].min(b[1]);
    let right = (a[0] + a[2]).max(b[0] + b[2]);
    let bottom = (a[1] + a[3]).max(b[1] + b[3]);
    [left, top, right - left, bottom - top]
}

/// Wait for a later frame of the same monitor that differs from `before`.
async fn changed_after(
    capture: &Capture,
    node: u32,
    before: Option<Arc<super::capture::Frame>>,
) -> bool {
    let deadline = Instant::now() + LOOK;
    while Instant::now() < deadline {
        sleep(Duration::from_millis(60)).await;
        let Some(now) = capture.latest(node).await else {
            continue;
        };
        match &before {
            Some(old) if Arc::ptr_eq(old, &now) => {}
            Some(old) => {
                if now.changed_since(old).is_some() {
                    return true;
                }
            }
            None => return true,
        }
    }
    false
}

struct Keys<'a> {
    eis: &'a EisInput,
    focused: &'a dyn Fn() -> bool,
    mode: TextMode,
    uncertain: bool,
}

impl textinput::Keyboard for Keys<'_> {
    async fn type_text(&mut self, literal: &str) -> bool {
        self.uncertain = true;
        self.uncertain = self
            .eis
            .type_text(literal, self.mode, self.focused)
            .await
            .is_err();
        !self.uncertain
    }

    async fn press(&mut self, key: textinput::Key) -> bool {
        let key = match key {
            textinput::Key::Left => ExplicitKey::Left,
            textinput::Key::Right => ExplicitKey::Right,
            textinput::Key::Backspace => ExplicitKey::Backspace,
        };
        self.uncertain = self.eis.press(key, self.focused).is_err();
        !self.uncertain
    }

    fn release_all(&mut self) {
        if self.uncertain {
            self.eis.stop();
        }
    }
}

/// The focused field as the Shell describes it: the window, the caret and
/// the client's declared purpose. Never its text.
struct Focused {
    target: Field,
    window: [i32; 4],
    caret: [i32; 3],
}

async fn focused_field(bus: &zbus::Connection, live: &Live) -> Option<Focused> {
    let view = look(bus).await?;
    let focus = view.snapshot.focus.as_ref()?;
    let caret = view.at.caret?;
    let window = focus.frame?;
    if view.at.overview
        || focus.showing != Some(true)
        || !view.at.text_input?.plain()
        || caret[2] <= 0
        || !pointer::Rect(window).contains([f64::from(caret[0]), f64::from(caret[1])])
    {
        return None;
    }
    // The caret must sit on a captured monitor.
    live.sources.iter().find(|s| on(s, caret))?;
    Some(Focused {
        target: Field {
            session: view.snapshot.session.clone(),
            window: focus.handle.clone(),
            modal: None,
            // A synthetic namespace, never sent to AT-SPI: this focus
            // generation of this window, on this caret row.
            object: crate::dictation::focus::Node {
                bus: "screen".into(),
                path: format!("/{}/{}", view.snapshot.focus_generation, caret[1]),
            },
            role: 79,
            multiline: false,
        },
        window,
        caret,
    })
}

fn on(source: &portal::Source, [x, y, _]: [i32; 3]) -> bool {
    source.source_type == Some(1)
        && source
            .position
            .zip(source.size)
            .is_some_and(|((sx, sy), (w, h))| {
                pointer::Rect([sx, sy, w, h]).contains([f64::from(x), f64::from(y)])
            })
}

/// Text field evidence from the screen. The field row is read by OCR and
/// the caret placed by the Shell's caret rectangle, never by a guess.
struct Optical<'a> {
    bus: zbus::Connection,
    live: &'a Live,
    capture: Arc<Capture>,
    epoch: &'a mut u64,
    last: &'a mut Option<(Zeroizing<String>, usize)>,
}

impl Optical<'_> {
    /// The field once the app has caught up with the last keys: the Shell's
    /// caret stays put across two looks. A field that keeps moving for a
    /// second is not evidence of anything.
    async fn settled(&self, target: &Field) -> Result<Focused, EditOutcome> {
        let mut last: Option<[i32; 3]> = None;
        for _ in 0..12 {
            sleep(Duration::from_millis(90)).await;
            let field = focused_field(&self.bus, self.live)
                .await
                .ok_or(EditOutcome::Blocked)?;
            if field.target != *target {
                return Err(EditOutcome::Changed);
            }
            if last == Some(field.caret) {
                return Ok(field);
            }
            last = Some(field.caret);
        }
        Err(EditOutcome::Changed)
    }
}

impl textinput::Evidence for Optical<'_> {
    async fn read(&mut self, target: &Field) -> Result<Snapshot, EditOutcome> {
        let field = self.settled(target).await?;
        let source = self
            .live
            .sources
            .iter()
            .find(|s| on(s, field.caret))
            .ok_or(EditOutcome::Blocked)?;
        let frame = self
            .capture
            .latest(source.node)
            .await
            .ok_or(EditOutcome::Blocked)?;
        let (strip, scale, origin) = strip(source, &frame, &field).ok_or(EditOutcome::Blocked)?;
        let lines = perception::strip(frame.clone(), strip)
            .await
            .ok_or(EditOutcome::Blocked)?;
        // Same field and caret after OCR, or the reading belongs to nothing.
        let again = focused_field(&self.bus, self.live)
            .await
            .ok_or(EditOutcome::Changed)?;
        if again.target != *target || again.caret != field.caret {
            return Err(EditOutcome::Changed);
        }
        let caret_px = (f64::from(field.caret[0] - origin[0]) * scale).round() as i64;
        let (text, caret) = read_row(&lines, caret_px).ok_or(EditOutcome::Blocked)?;
        let reading = (Zeroizing::new(text), caret);
        if self.last.as_ref() != Some(&reading) {
            *self.epoch += 1;
            *self.last = Some(reading.clone());
        }
        Ok(Snapshot {
            target: target.clone(),
            epoch: *self.epoch,
            text: reading.0,
            caret: reading.1,
            selection: None,
        })
    }
}

/// The field's row inside the window, in crop pixels, with the scale and
/// the monitor origin used to get there. Unrotated monitors only.
fn strip(
    source: &portal::Source,
    frame: &super::capture::Frame,
    field: &Focused,
) -> Option<([u32; 4], f64, [i32; 2])> {
    let (mx, my) = source.position?;
    let (mw, mh) = source.size?;
    let [_, _, width, height] = frame.crop();
    if frame.transform() != 0 || mw <= 0 || mh <= 0 {
        return None;
    }
    let scale = f64::from(width) / f64::from(mw);
    let [cx, cy, ch] = field.caret;
    let [wx, _, ww, _] = field.window;
    let pad = ch / 2;
    let left = wx.max(mx);
    let right = (wx + ww).min(mx + mw);
    let top = (cy - pad).max(my);
    let bottom = (cy + ch + pad).min(my + mh);
    if right <= left || bottom <= top || !(left..right).contains(&cx) {
        return None;
    }
    let px = |v: i32, o: i32| (f64::from(v - o) * scale).round().max(0.0) as u32;
    let x = px(left, mx).min(width - 1);
    let y = px(top, my).min(height - 1);
    let w = px(right, mx).min(width) - x;
    let h = px(bottom, my).min(height) - y;
    (w > 0 && h > 0).then_some(([x, y, w, h], scale, [mx, my]))
}

/// One row of words and the caret's place among them. The caret counts
/// only when exactly one word edge is within reach of it. Inside a word,
/// past the last word or between two close edges the reading can't say
/// which character, so it says nothing.
pub(super) fn read_row(lines: &[Line], caret: i64) -> Option<(String, usize)> {
    const SLACK: i64 = 4;
    let mut words: Vec<_> = lines.iter().flat_map(|l| &l.words).collect();
    if words.is_empty() || words.len() > 64 {
        return None;
    }
    words.sort_by_key(|w| w.rect[0]);
    let mut text = String::new();
    let mut edges = Vec::new();
    for word in &words {
        if !text.is_empty() {
            text.push(' ');
        }
        let start = text.chars().count();
        text.push_str(&word.text);
        let left = i64::from(word.rect[0]);
        let right = left + i64::from(word.rect[2]);
        if caret > left + SLACK && caret < right - SLACK {
            return None;
        }
        edges.push((left, start));
        edges.push((right, text.chars().count()));
    }
    let mut near = edges
        .iter()
        .filter(|(x, _)| (caret - x).abs() <= SLACK)
        .map(|&(_, at)| at);
    let at = near.next()?;
    near.all(|other| other == at).then_some((text, at))
}
