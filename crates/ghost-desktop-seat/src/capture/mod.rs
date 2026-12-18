//! Worker-only desktop pixels (ADR 0082). Hold Capture alongside the portal
//! Session until ended(), lock or owner loss. No frames on coordinator IPC.
//! The Shell view must agree before capture and again before consumption.

mod geometry;
mod native;
mod seat;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use pipewire::spa::param::video::VideoFormat;
use rustix::time::{ClockId, clock_gettime};
use tokio::time::{sleep, timeout};
use tokio_util::task::AbortOnDropHandle;

use super::compositor::Stamp;
use super::portal::Session;
pub use geometry::Point;
pub use seat::{protected as protected_rects, to_buffer};
/// The logical rectangle of a compositor export's output.
pub fn seat_logical(stamp: &Stamp) -> [i32; 4] {
    seat::logical(stamp)
}
use geometry::{Scene, Screen};

const BUDGET: Duration = Duration::from_millis(400);
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u32 = 4096 * 2160;

// Mutter timestamps captured frames in CLOCK_MONOTONIC nanoseconds.
// Dequeue time could admit a queued frame from before a move or a mark.
fn now() -> i64 {
    let t = clock_gettime(ClockId::Monotonic);
    t.tv_sec * 1_000_000_000 + t.tv_nsec
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Image {
    size: [u32; 2],
    crop: [u32; 4],
    transform: u32,
    format: VideoFormat,
}

impl Image {
    fn valid(self) -> bool {
        let [w, h] = self.size;
        let [x, y, cw, ch] = self.crop;
        w <= MAX_SIDE
            && h <= MAX_SIDE
            && w * h <= MAX_PIXELS
            && self.transform < 8
            && cw > 0
            && ch > 0
            && x.checked_add(cw).is_some_and(|end| end <= w)
            && y.checked_add(ch).is_some_and(|end| end <= h)
    }

    fn copy(self, data: &[u8], stride: usize) -> Option<Vec<u8>> {
        if !self.valid() {
            return None;
        }
        let [w, h] = self.size.map(|v| v as usize);
        let [x, y, cw, ch] = self.crop.map(|v| v as usize);
        if stride < w * 4 || (h - 1).checked_mul(stride)?.checked_add(w * 4)? > data.len() {
            return None;
        }
        let mut pixels = Vec::with_capacity(cw * ch * 4);
        for row in y..y + ch {
            let start = row * stride + x * 4;
            pixels.extend_from_slice(&data[start..start + cw * 4]);
        }
        Some(pixels)
    }
}

/// Facts about one accepted image buffer, kept apart from its pixels. A
/// buffer with identical pixels keeps the earlier Frame but gets its own
/// Arrival, so a genuinely fresh frame can renew evidence without stamping
/// a cached image with a new time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arrival {
    /// Changes with every new Shell scene; never reused within a Capture.
    pub generation: u64,
    /// Image buffers accepted on this monitor in this generation, from 1.
    pub sequence: u64,
    /// Producer time (SPA header PTS), CLOCK_MONOTONIC nanoseconds.
    pub pts: i64,
    /// CLOCK_MONOTONIC nanoseconds when the PipeWire callback ran.
    pub received: i64,
    /// The producer's sequence skipped, a discontinuity was flagged, a
    /// buffer was rejected, or this thread dropped queued buffers to reach
    /// this one. Damage is then incomplete.
    pub gap: bool,
    /// Producer damage relative to the crop, at most 16 rectangles. Only a
    /// scheduling hint: it never replaces a pixel comparison.
    pub damage: Option<Vec<[u32; 4]>>,
}

/// The pointer as cursor metadata reports it. Never inferred from pixels:
/// with the cursor hidden, two pointer positions give identical images.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub generation: u64,
    /// Pointer position in buffer pixels as Mutter reports it, or None when
    /// the metadata says the pointer is not on this monitor.
    pub position: Option<[i32; 2]>,
    /// Hotspot inside the cursor bitmap; the sprite is drawn at
    /// position minus hotspot.
    pub hotspot: [i32; 2],
    pub pts: i64,
    pub received: i64,
    /// The cursor as drawn is the text cursor (an I-beam,
    /// `vision::cursor::is_text`); false when not, unknown or not drawn.
    pub text: bool,
}

/// The newest accepted buffer of one monitor, for the evidence recorder.
pub struct Observation {
    pub frame: Arc<Frame>,
    pub arrival: Arrival,
    pub cursor: Option<Cursor>,
}

/// Where a frame came from: the GNOME Shell scene it was checked against,
/// or the exact compositor export it was copied from (Ghost's own session).
#[derive(Clone)]
enum Place {
    Shell { scene: Arc<Scene>, screen: Screen },
    Seat(Stamp),
}

impl Place {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Shell { scene, screen },
                Self::Shell {
                    scene: s,
                    screen: t,
                },
            ) => Arc::ptr_eq(scene, s) && screen == t,
            (Self::Seat(a), Self::Seat(b)) => seat::same_mapping(a, b),
            _ => false,
        }
    }
}

/// One immutable, tightly packed crop. No stride padding or pixels outside
/// the crop survive the producer's callback. Never log or serialize this.
pub struct Frame {
    place: Place,
    image: Image,
    /// What evidence and OCR read: the plain view when the compositor
    /// paired one with this frame, otherwise the displayed one.
    pixels: Vec<u8>,
    /// Ghost's own session on FX: the displayed twin of plain `pixels`
    /// (blur, shadows and rounding as the person sees them) and the
    /// floating windows' content geometry.
    shown: Option<Arc<Shown>>,
    /// Protected rectangles in these pixels (left, top, width, height): a
    /// protected input or a password manager, as the compositor reported
    /// them with this very frame. Never read, never sent.
    protected: Vec<[u32; 4]>,
}

/// The displayed view of a paired export, packed like `Frame::pixels`.
pub struct Shown {
    fields: Vec<super::compositor::Field>,
    pub pixels: Vec<u8>,
    pub windows: Vec<super::compositor::Geometry>,
}

impl Frame {
    /// The PipeWire node, or the compositor output, this crop came from.
    pub fn node(&self) -> u32 {
        match &self.place {
            Place::Shell { screen, .. } => screen.node,
            Place::Seat(stamp) => stamp.output as u32,
        }
    }
    /// The monitor's logical rectangle on the stage.
    pub fn stage(&self) -> [i32; 4] {
        match &self.place {
            Place::Shell { screen, .. } => screen.rect,
            Place::Seat(stamp) => seat::logical(stamp),
        }
    }
    /// The compositor export this frame was copied from, in Ghost's own
    /// session only. The input owner arms a permit with a *newer* stamp.
    pub fn stamp(&self) -> Option<Stamp> {
        match &self.place {
            Place::Seat(stamp) => Some(*stamp),
            Place::Shell { .. } => None,
        }
    }
    /// Width and height of the crop in pixels.
    pub fn size(&self) -> [u32; 2] {
        let [_, _, w, h] = self.image.crop;
        [w, h]
    }

    pub(super) fn focused_monitor(&self) -> bool {
        match &self.place {
            Place::Shell { scene, screen } => scene.focused_monitor(*screen),
            // Ghost's session reports focus per surface through INSPECT;
            // every exported output is a candidate for reading.
            Place::Seat(_) => true,
        }
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }
    /// What the person sees: the displayed twin of a plain frame, or the
    /// same pixels when nothing was paired.
    pub fn displayed(&self) -> &[u8] {
        self.shown.as_deref().map_or(&self.pixels, |s| &s.pixels)
    }
    /// Read from the compositor's plain view (no effects, cursor or marks).
    pub fn plain(&self) -> bool {
        self.shown.is_some()
    }
    /// A frame of Ghost's own session from packed BGRx pixels, for tests.
    #[cfg(any(test, feature = "test-helpers"))]
    pub fn for_test(stamp: Stamp, pixels: Vec<u8>, protected: Vec<[u32; 4]>) -> Arc<Self> {
        Arc::new(Self {
            place: Place::Seat(stamp),
            image: Image {
                size: stamp.size,
                crop: [0, 0, stamp.size[0], stamp.size[1]],
                transform: 0,
                format: VideoFormat::BGRx,
            },
            pixels,
            shown: None,
            protected,
        })
    }

    /// A paired frame with the compositor's field records, for tests.
    #[cfg(any(test, feature = "test-helpers"))]
    pub fn for_test_paired(
        stamp: Stamp,
        pixels: Vec<u8>,
        fields: Vec<super::compositor::Field>,
    ) -> Arc<Self> {
        let plain = Self::for_test(stamp, pixels.clone(), Vec::new());
        let mut frame = Arc::try_unwrap(plain).ok().expect("a fresh frame");
        frame.shown = Some(Arc::new(Shown {
            fields,
            pixels,
            windows: Vec::new(),
        }));
        Arc::new(frame)
    }

    /// Protected rectangles the compositor reported with this frame.
    pub fn protected(&self) -> &[[u32; 4]] {
        &self.protected
    }
    /// Floating windows' content rectangles from the plain view, if paired.
    /// The text-input metadata sampled with this plain frame.
    pub fn fields(&self) -> Option<&[super::compositor::Field]> {
        Some(&self.shown.as_ref()?.fields)
    }

    pub fn windows(&self) -> &[super::compositor::Geometry] {
        self.shown.as_deref().map_or(&[], |s| &s.windows)
    }
    pub fn format(&self) -> VideoFormat {
        self.image.format
    }
    /// Left, top, width, height in the original buffer.
    pub fn crop(&self) -> [u32; 4] {
        self.image.crop
    }
    /// SPA transform applied to the original buffer.
    pub fn transform(&self) -> u32 {
        self.image.transform
    }

    /// Bounds of changed pixels in this crop against the actual last image
    /// the reader used. Per-buffer damage would miss skipped frames.
    pub fn changed_since(&self, previous: &Self) -> Option<[u32; 4]> {
        let [_, _, w, h] = self.image.crop;
        if !self.place.same(&previous.place) || self.image != previous.image {
            return Some([0, 0, w, h]);
        }
        let stride = w as usize * 4;
        let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
        for (row, (new, old)) in self
            .pixels
            .chunks_exact(stride)
            .zip(previous.pixels.chunks_exact(stride))
            .enumerate()
        {
            if new == old {
                continue;
            }
            top = top.min(row as u32);
            bottom = row as u32 + 1;
            let pairs = new.as_chunks::<4>().0.iter().zip(old.as_chunks::<4>().0);
            left = left.min(pairs.clone().position(|(a, b)| a != b)? as u32);
            right = right.max(w - pairs.rev().position(|(a, b)| a != b)? as u32);
        }
        if bottom == 0 {
            None
        } else {
            Some([left, top, right - left, bottom - top])
        }
    }
}

impl ghost_desktop_platform::perception::FrameSource for Frame {
    fn crop(&self) -> ghost_desktop_platform::perception::Rect {
        self.crop()
    }

    fn transform(&self) -> u32 {
        self.transform()
    }

    fn pixels(&self) -> &[u8] {
        self.pixels()
    }

    fn format(&self) -> VideoFormat {
        self.format()
    }

    fn scale_milli(&self) -> Option<u32> {
        self.stamp().map(|s| s.scale_milli)
    }

    fn protected(&self) -> &[ghost_desktop_platform::perception::Rect] {
        self.protected()
    }

    fn changed_since(&self, previous: &Self) -> Option<ghost_desktop_platform::perception::Rect> {
        self.changed_since(previous)
    }
}

#[derive(Default)]
struct State {
    closed: bool,
    scene: Option<Arc<Scene>>,
    since: i64,
    bus: Option<zbus::Connection>,
    latest: HashMap<u32, Arc<Frame>>,
    /// Bumped with every new scene.
    generation: u64,
    sequences: HashMap<u32, u64>,
    arrivals: HashMap<u32, Arrival>,
    /// Monitors whose next accepted buffer follows a rejected or lost one.
    gaps: HashSet<u32>,
    cursors: HashMap<u32, Cursor>,
    /// Counts every arrival, cursor update, scene change and close, behind
    /// its own lock so a waiter never holds this one.
    signal: Arc<(Mutex<u64>, Condvar)>,
    /// Requests for a fresh buffer on a quiet screen.
    refresh: u64,
    /// Ghost's own session: the newest export per output, even when its
    /// pixels equal the frame already held.
    seat: HashMap<u32, seat::Output>,
    /// Outputs whose evidence comes from paired plain exports: their plain
    /// frame is kept until the next pair, and a displayed-only export
    /// renews only the stamp and the pointer.
    paired: HashSet<u32>,
    /// Outputs whose displayed pixels moved on since their plain frame.
    pub(super) behind: HashSet<u32>,
}

type Shared = Arc<Mutex<State>>;

impl State {
    fn close(&mut self) {
        self.closed = true;
        self.seat.clear();
        self.scene = None;
        self.bus = None;
        self.latest.clear();
        self.arrivals.clear();
        self.cursors.clear();
        self.changed();
    }

    fn changed(&mut self) {
        let (count, wake) = &*self.signal;
        *count.lock().unwrap() += 1;
        wake.notify_all();
    }

    /// Retire a monitor's image after a rejected or lost buffer.
    fn lose(&mut self, node: u32) {
        self.latest.remove(&node);
        self.arrivals.remove(&node);
        self.seat.remove(&node);
        self.gaps.insert(node);
    }

    fn cursor(&mut self, node: u32, mut cursor: Cursor) {
        if self.closed || self.scene.is_none() {
            return;
        }
        cursor.generation = self.generation;
        if self
            .cursors
            .get(&node)
            .is_none_or(|old| old.generation != cursor.generation || old.pts < cursor.pts)
        {
            self.cursors.insert(node, cursor);
            self.changed();
        }
    }

    fn observe(&mut self, scene: Scene, at: i64) {
        if self.closed || self.scene.as_deref() == Some(&scene) {
            return;
        }
        // A v5 node id cannot prove continuity across hotplug or Shell restart.
        if self
            .scene
            .as_ref()
            .is_some_and(|old| !old.same_displays(&scene))
        {
            self.close();
            return;
        }
        self.latest.clear();
        self.scene = Some(Arc::new(scene));
        self.since = at;
        self.generation += 1;
        self.sequences.clear();
        self.arrivals.clear();
        self.cursors.clear();
        self.gaps.clear();
        self.changed();
    }

    fn current(&self, frame: &Arc<Frame>) -> bool {
        self.latest
            .get(&frame.node())
            .is_some_and(|current| Arc::ptr_eq(current, frame))
    }
}

/// What the PipeWire callback knew about a buffer besides its pixels.
struct Facts {
    pts: i64,
    received: i64,
    gap: bool,
    damage: Option<Vec<[u32; 4]>>,
}

/// Only a single producer writes each slot. No image copy, comparison, or
/// PipeWire call holds the lock shared with cancellation and Shell updates.
#[cfg(test)]
fn publish(
    state: &Shared,
    screen: Screen,
    image: Image,
    pts: i64,
    data: &[u8],
    stride: usize,
) -> Option<()> {
    let facts = Facts {
        pts,
        received: pts,
        gap: false,
        damage: None,
    };
    publish_buffer(state, screen, image, facts, data, stride)
}

fn publish_buffer(
    state: &Shared,
    screen: Screen,
    image: Image,
    facts: Facts,
    data: &[u8],
    stride: usize,
) -> Option<()> {
    let result = accept(state, screen, image, facts, data, stride);
    if result.is_none() {
        state.lock().unwrap().lose(screen.node);
    }
    result
}

fn accept(
    state: &Shared,
    screen: Screen,
    image: Image,
    facts: Facts,
    data: &[u8],
    stride: usize,
) -> Option<()> {
    let pts = facts.pts;
    let (scene, previous) = {
        let mut state = state.lock().unwrap();
        // Retire the old target before inspecting a newly arrived image.
        let previous = state.latest.remove(&screen.node);
        state.arrivals.remove(&screen.node);
        let scene = state.scene.as_ref()?;
        if scene.overlay_visible
            || pts <= state.since
            || !image.valid()
            || !scene.matches(screen, image)
        {
            return None;
        }
        (scene.clone(), previous)
    };
    let pixels = image.copy(data, stride)?;
    let frame = match previous {
        Some(old) if old.image == image && old.pixels == pixels => old,
        _ => Arc::new(Frame {
            place: Place::Shell {
                scene: scene.clone(),
                screen,
            },
            image,
            pixels,
            shown: None,
            protected: Vec::new(),
        }),
    };
    let mut state = state.lock().unwrap();
    if !Arc::ptr_eq(state.scene.as_ref()?, &scene) {
        return None;
    }
    let generation = state.generation;
    let sequence = {
        let s = state.sequences.entry(screen.node).or_default();
        *s += 1;
        *s
    };
    let gap = state.gaps.remove(&screen.node) || facts.gap;
    state.arrivals.insert(
        screen.node,
        Arrival {
            generation,
            sequence,
            pts,
            received: facts.received,
            gap,
            damage: facts.damage,
        },
    );
    state.latest.insert(screen.node, frame);
    state.changed();
    Some(())
}

async fn read(bus: &zbus::Connection) -> Option<Scene> {
    const NAME: &str = "dev.heka.Ghost.Desktop";
    let reply = timeout(
        BUDGET,
        bus.call_method(
            Some(NAME),
            "/dev/heka/Ghost/Desktop",
            Some(NAME),
            "Windows",
            &(),
        ),
    )
    .await
    .ok()?
    .ok()?;
    let body = reply.body();
    if body.len() > 128 * 1024 {
        return None;
    }
    Scene::parse(body.deserialize::<&str>().ok()?)
}

pub struct Capture {
    state: Shared,
    _watch: Option<AbortOnDropHandle<()>>,
}

impl Capture {
    pub fn start(session: &Session) -> Option<Self> {
        Self::from_parts(session.take_pipewire()?, &session.sources())
    }

    /// The same capture over a PipeWire remote the caller already opened.
    /// Production takes it from the portal session; the disposable native
    /// check connects to its own private PipeWire daemon.
    pub fn from_parts(fd: std::os::fd::OwnedFd, sources: &[super::portal::Source]) -> Option<Self> {
        let screens = geometry::screens(sources)?;
        let state = Shared::default();
        let shared = state.clone();
        let task = tokio::spawn(async move {
            let Ok(Ok(bus)) = timeout(BUDGET, zbus::Connection::session()).await else {
                return;
            };
            let Some(first) = read(&bus).await else {
                return;
            };
            {
                let mut state = shared.lock().unwrap();
                if state.closed {
                    return;
                }
                state.observe(first, now());
                state.bus = Some(bus.clone());
            }
            let producer = shared.clone();
            if std::thread::Builder::new()
                .name("desktop-video".into())
                .spawn(move || {
                    let _ = native::run(fd, &screens, &producer);
                    producer.lock().unwrap().close();
                })
                .is_err()
            {
                shared.lock().unwrap().close();
                return;
            }
            loop {
                sleep(Duration::from_millis(200)).await;
                let view = read(&bus).await;
                let mut state = shared.lock().unwrap();
                match view {
                    Some(scene) => state.observe(scene, now()),
                    None => state.close(),
                }
                if state.closed {
                    return;
                }
            }
        });
        Some(Self {
            state,
            _watch: Some(AbortOnDropHandle::new(task)),
        })
    }

    async fn current(&self, frame: &Arc<Frame>) -> bool {
        if frame.stamp().is_some() {
            // The compositor's own export: current while it is the newest
            // accepted buffer of its output. No Shell to ask again.
            return self.state.lock().unwrap().current(frame);
        }
        let bus = self.state.lock().unwrap().bus.clone();
        let Some(bus) = bus else {
            return false;
        };
        let view = read(&bus).await;
        let mut state = self.state.lock().unwrap();
        if !state.current(frame) {
            return false;
        }
        match view {
            Some(scene) => state.observe(scene, now()),
            None => state.close(),
        }
        state.current(frame)
    }

    /// The newest accepted buffer of one monitor with its arrival facts and
    /// the latest cursor metadata, without the Shell recheck. For building
    /// evidence only: anything that acts goes through project().
    pub fn observe(&self, node: u32) -> Option<Observation> {
        let state = self.state.lock().unwrap();
        if state.closed {
            return None;
        }
        let frame = state.latest.get(&node)?.clone();
        let arrival = state.arrivals.get(&node)?.clone();
        Some(Observation {
            frame,
            arrival,
            cursor: state.cursors.get(&node).copied(),
        })
    }

    /// The facts of the newest accepted buffer, cheap enough for every
    /// staleness check.
    pub fn arrival(&self, node: u32) -> Option<Arrival> {
        let state = self.state.lock().unwrap();
        if state.closed {
            return None;
        }
        state.arrivals.get(&node).cloned()
    }

    /// Latest cursor metadata for one monitor, if Mutter sends any.
    pub fn cursor(&self, node: u32) -> Option<Cursor> {
        let state = self.state.lock().unwrap();
        if state.closed {
            return None;
        }
        state.cursors.get(&node).copied()
    }

    /// Monitors with an accepted image now.
    pub fn nodes(&self) -> Vec<u32> {
        let mut nodes: Vec<u32> = self.state.lock().unwrap().latest.keys().copied().collect();
        nodes.sort_unstable();
        nodes
    }

    pub fn closed(&self) -> bool {
        self.state.lock().unwrap().closed
    }

    /// Block the calling thread until something changed after `seen` (an
    /// arrival, cursor update, scene change or close) or the limit passes.
    /// Returns the current change count. For a worker thread, never a task.
    pub fn wait(&self, seen: u64, limit: Duration) -> u64 {
        let signal = self.state.lock().unwrap().signal.clone();
        let (count, wake) = &*signal;
        let guard = count.lock().unwrap();
        let (guard, _) = wake
            .wait_timeout_while(guard, limit, |now| *now == seen)
            .unwrap();
        *guard
    }

    /// Ask for a fresh buffer when the screen has gone quiet. The capture
    /// thread reactivates its streams once per request, at most every 50 ms.
    /// A fresh buffer of identical pixels renews evidence; nothing else does.
    pub fn refresh(&self) {
        self.state.lock().unwrap().refresh += 1;
    }

    /// Obtain at most the latest useful image. Recheck after any inference.
    pub async fn latest(&self, node: u32) -> Option<Arc<Frame>> {
        let frame = self.state.lock().unwrap().latest.get(&node)?.clone();
        self.current(&frame).await.then_some(frame)
    }

    /// Revalidate the image and focus immediately before using a crop-local
    /// pixel. Only the input owner may dispatch, after its own target checks.
    pub async fn project(&self, frame: &Arc<Frame>, pixel: [u32; 2]) -> Option<Point> {
        if !self.current(frame).await {
            return None;
        }
        match &frame.place {
            Place::Shell { scene, screen } => scene.project(*screen, frame.image, pixel),
            Place::Seat(stamp) => seat::project(stamp, frame.image, pixel),
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.state.lock().unwrap().close();
    }
}
