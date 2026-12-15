//! Worker-only desktop pixels (ADR 0082). Hold Capture alongside the portal
//! Session until ended(), lock or owner loss. No frames on coordinator IPC.
//! The Shell view must agree before capture and again before consumption.

mod geometry;
mod native;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pipewire::spa::param::video::VideoFormat;
use rustix::time::{ClockId, clock_gettime};
use tokio::time::{sleep, timeout};
use tokio_util::task::AbortOnDropHandle;

use super::portal::Session;
pub use geometry::Point;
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

/// One immutable, tightly packed crop. No stride padding or pixels outside
/// the crop survive the PipeWire callback. Never log or serialize this.
pub struct Frame {
    scene: Arc<Scene>,
    screen: Screen,
    image: Image,
    pixels: Vec<u8>,
}

impl Frame {
    pub(super) fn focused_monitor(&self) -> bool {
        self.scene.focused_monitor(self.screen)
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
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
        if !Arc::ptr_eq(&self.scene, &previous.scene)
            || self.screen != previous.screen
            || self.image != previous.image
        {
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

#[derive(Default)]
struct State {
    closed: bool,
    scene: Option<Arc<Scene>>,
    since: i64,
    bus: Option<zbus::Connection>,
    latest: HashMap<u32, Arc<Frame>>,
}

type Shared = Arc<Mutex<State>>;

impl State {
    fn close(&mut self) {
        self.closed = true;
        self.scene = None;
        self.bus = None;
        self.latest.clear();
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
    }

    fn current(&self, frame: &Arc<Frame>) -> bool {
        self.latest
            .get(&frame.screen.node)
            .is_some_and(|current| Arc::ptr_eq(current, frame))
    }
}

/// Only a single producer writes each slot. No image copy, comparison, or
/// PipeWire call holds the lock shared with cancellation and Shell updates.
fn publish(
    state: &Shared,
    screen: Screen,
    image: Image,
    pts: i64,
    data: &[u8],
    stride: usize,
) -> Option<()> {
    let (scene, previous) = {
        let mut state = state.lock().unwrap();
        // Retire the old target before inspecting a newly arrived image.
        let previous = state.latest.remove(&screen.node);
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
            scene,
            screen,
            image,
            pixels,
        }),
    };
    let mut state = state.lock().unwrap();
    if Arc::ptr_eq(state.scene.as_ref()?, &frame.scene) {
        state.latest.insert(screen.node, frame);
    }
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
    _watch: AbortOnDropHandle<()>,
}

impl Capture {
    pub fn start(session: &Session) -> Option<Self> {
        let fd = session.take_pipewire()?;
        let screens = geometry::screens(&session.sources())?;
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
            _watch: AbortOnDropHandle::new(task),
        })
    }

    async fn current(&self, frame: &Arc<Frame>) -> bool {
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
        frame.scene.project(frame.screen, frame.image, pixel)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.state.lock().unwrap().close();
    }
}
