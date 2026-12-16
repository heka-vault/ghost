//! A live map of visible evidence with no ability to dispatch anything
//! (design: docs/design/ghost-see-decide-act.md §1, first build).
//!
//! From the PipeWire frames capture already accepts, keep for each monitor
//! the last consumed image, its changed tiles, the shapes that look like
//! controls, text lines, anchors, OCR words and the cursor, each with its
//! source, frame sequence, producer time and age. Nothing here holds the
//! portal, EIS, a keyboard, the clipboard or a model; the reader can only
//! answer questions. The pointer owner maps through Capture::project and
//! revalidates before every input of its own.
//!
//! An entry is usable only for the frame sequence and generation it was
//! checked against, and only for 100 ms after that frame was produced. A
//! still screen, a newer unconsumed frame, a scale change, a covering menu
//! or a moved look-alike is a refusal or a refresh, never an old answer.
//! Needs no accessibility bus.

#[cfg(test)]
mod frames;
pub mod map;
#[cfg(test)]
mod replay;
pub mod shapes;
#[cfg(test)]
mod tests;
pub mod tiles;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, TryLockError, Weak};
use std::time::Duration;

use rustix::time::{ClockId, clock_gettime};
use tokio::sync::watch;
use tokio_util::task::AbortOnDropHandle;

use std::collections::HashMap;

use super::capture::{Capture, Frame};
use super::perception::{self, Index};
pub use map::{
    Candidate, Coverage, Effect, Expect, Id, Mark, PointerReading, Seen, Snapshot, Source,
    TextCoverage, Ticket, Verdict, Why, Words,
};
pub use shapes::Kind;
use tiles::Rect;

use map::{Arrival, Layout, Map, Pixels, Pointer, TextIn};

/// How long the recorder thread waits for a change before looking again.
/// It holds the capture alive for at most this long after its owner drops it.
const POLL: Duration = Duration::from_millis(50);
/// Nice value of the recorder thread: audio and input go first.
const NICENESS: i32 = 10;

impl Pixels for Frame {
    fn pixels(&self) -> &[u8] {
        Frame::pixels(self)
    }
    fn size(&self) -> [u32; 2] {
        Frame::size(self)
    }
}

fn now() -> i64 {
    let t = clock_gettime(ClockId::Monotonic);
    t.tv_sec * 1_000_000_000 + t.tv_nsec
}

struct Shared {
    map: Mutex<Map<Frame>>,
    capture: Weak<Capture>,
}

/// Owns the recorder thread and the OCR task. Hold it beside the Capture it
/// was started from; dropping it stops both. Hand out `reader()` copies.
pub struct Recorder {
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    _ocr: AbortOnDropHandle<()>,
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Recorder {
    /// Start from inside the tokio runtime, with the Capture the screen
    /// observer already holds. Starts one low-priority thread and one task.
    pub fn start(capture: &Arc<Capture>) -> Option<Self> {
        let shared = Arc::new(Shared {
            map: Mutex::new(Map::default()),
            capture: Arc::downgrade(capture),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let (consumed, watch_consumed) = watch::channel(0u64);
        let (thread_shared, thread_stop) = (shared.clone(), stop.clone());
        std::thread::Builder::new()
            .name("desktop-evidence".into())
            .spawn(move || {
                // On Linux this sets the calling thread only.
                let _ = rustix::process::setpriority_process(None, NICENESS);
                record(&thread_shared, &thread_stop, &consumed);
                thread_shared.map.lock().unwrap().clear(None);
            })
            .ok()?;
        let ocr = tokio::spawn(read_text(shared.clone(), watch_consumed));
        Some(Self {
            shared,
            stop,
            _ocr: AbortOnDropHandle::new(ocr),
        })
    }

    pub fn reader(&self) -> Reader {
        Reader {
            shared: self.shared.clone(),
        }
    }
}

/// Consume the newest accepted buffer of each monitor, one at a time, and
/// drop work for a buffer that was superseded mid-way.
fn record(shared: &Shared, stop: &AtomicBool, consumed: &watch::Sender<u64>) {
    let mut seen = 0;
    let mut count = 0u64;
    while !stop.load(Ordering::Relaxed) {
        let Some(capture) = shared.capture.upgrade() else {
            return;
        };
        seen = capture.wait(seen, POLL);
        if capture.closed() {
            return;
        }
        for node in capture.nodes() {
            if let Some(c) = capture.cursor(node) {
                shared.map.lock().unwrap().pointer(Pointer {
                    node,
                    generation: c.generation,
                    position: c.position,
                    pts: c.pts,
                });
            }
            let Some(obs) = capture.observe(node) else {
                continue;
            };
            let a = &obs.arrival;
            let mark = Mark {
                generation: a.generation,
                sequence: a.sequence,
                pts: a.pts,
            };
            if shared.map.lock().unwrap().consumed(node) == Some(mark) {
                continue;
            }
            let arrival = Arrival {
                node,
                mark,
                layout: Layout {
                    stage: obs.frame.stage(),
                    transform: obs.frame.transform(),
                },
                image: obs.frame,
                damage: obs.arrival.damage,
                gap: obs.arrival.gap,
            };
            let outdated = || {
                stop.load(Ordering::Relaxed)
                    || capture.arrival(node).is_none_or(|n| {
                        n.generation != mark.generation || n.sequence != mark.sequence
                    })
            };
            if outdated() {
                continue;
            }
            // Readers that find the lock taken answer “behind”: a newer
            // frame than the map's exists while it is being consumed.
            if shared
                .map
                .lock()
                .unwrap()
                .consume(arrival, &outdated)
                .is_some()
            {
                count += 1;
                consumed.send_replace(count);
            }
        }
    }
}

/// One bounded OCR job at a time through the perception index, low priority
/// and single-threaded inside Tesseract. Work already outdated is skipped
/// before it starts, and a result is attached only to lines whose pixels
/// have not changed since the frame it read.
async fn read_text(shared: Arc<Shared>, mut consumed: watch::Receiver<u64>) {
    let mut indexes: Vec<(u32, Index)> = Vec::new();
    let mut known = Known::new();
    // Start after the monitor read last, so a monitor that changes all the
    // time (a blinking caret, a clock) cannot starve the others.
    let mut last: Option<u32> = None;
    while consumed.changed().await.is_ok() {
        let Some(capture) = shared.capture.upgrade() else {
            return;
        };
        let mut nodes = capture.nodes();
        if let Some(at) = last.and_then(|l| nodes.iter().position(|n| *n == l)) {
            nodes.rotate_left(at + 1);
        }
        for node in nodes {
            let Some(obs) = capture.observe(node) else {
                continue;
            };
            let mark = Mark {
                generation: obs.arrival.generation,
                sequence: obs.arrival.sequence,
                pts: obs.arrival.pts,
            };
            let whole = {
                let map = shared.map.lock().unwrap();
                let Some(whole) = map.bounds(node) else {
                    continue;
                };
                let text_current = map
                    .snapshot(node, Some(mark), now())
                    .is_some_and(|s| s.coverage.text == TextCoverage::Current);
                if text_current
                    || map.consumed(node) != Some(mark)
                    || !map.ocr_wanted(node, mark, whole)
                {
                    continue;
                }
                whole
            };
            if obs.frame.transform() != 0 {
                continue;
            }
            let index = match indexes.iter_mut().position(|(n, _)| *n == node) {
                Some(i) => &mut indexes[i].1,
                None => {
                    indexes.retain(|(n, _)| capture.nodes().contains(n));
                    indexes.push((node, Index::default()));
                    &mut indexes.last_mut().unwrap().1
                }
            };
            if read_once(
                &shared.map,
                index,
                &mut known,
                node,
                mark,
                &obs.frame,
                whole,
            )
            .await
            .is_none()
            {
                continue;
            }
            last = Some(node);
            // One job per change notification: newer frames go first.
            break;
        }
    }
}

/// Control crops already read, by output, place and pixels.
type Known = HashMap<(u32, Rect, u64), Vec<TextIn>>;

/// One OCR job on one frame: the whole page through the perception index,
/// then what it left unread (boxed controls, stray lines of glyphs), each
/// read on its own, and only then both attached, so a Look never sees the
/// page's text without them.
async fn read_once(
    map: &Mutex<Map<Frame>>,
    index: &mut Index,
    known: &mut Known,
    node: u32,
    mark: Mark,
    frame: &Arc<Frame>,
    whole: Rect,
) -> Option<()> {
    index.update(frame.clone()).await?;
    let boxes = map.lock().unwrap().boxes(node);
    let lines: Vec<TextIn> = index
        .lines(frame)
        .unwrap_or_default()
        .iter()
        .flat_map(|l| at_edges(l, &boxes))
        .map(|l| text_in(&l))
        .collect();
    let rects: Vec<Rect> = lines.iter().map(|l| l.rect).collect();
    let unread = map.lock().unwrap().unread(node, mark, &rects);
    let [fw, _] = frame.size();
    let keyed: Vec<(Rect, u64)> = unread
        .iter()
        .map(|&r| (r, tiles::digest(frame.pixels(), fw, r)))
        .collect();
    let missing: Vec<Rect> = keyed
        .iter()
        .filter(|(r, d)| !known.contains_key(&(node, *r, *d)))
        .map(|(r, _)| *r)
        .collect();
    if !missing.is_empty() {
        // What the page found protected stays masked in the crops too.
        let hidden = index.protected(frame).unwrap_or_default().to_vec();
        if let Some(read) = perception::controls(frame.clone(), missing, hidden).await {
            if known.len() > 512 {
                known.clear();
            }
            for (rect, got) in read {
                let d = tiles::digest(frame.pixels(), fw, rect);
                known.insert((node, rect, d), got.iter().map(text_in).collect());
            }
        }
    }
    let controls: Vec<(Rect, Vec<TextIn>)> = keyed
        .iter()
        .filter_map(|(r, d)| {
            let got = known.get(&(node, *r, *d))?;
            (!got.is_empty()).then(|| (*r, got.iter().map(TextIn::copy).collect()))
        })
        .collect();
    let mut map = map.lock().unwrap();
    map.attach_text(node, mark, whole, lines);
    // Each crop's words replace only the page's lines they overlap (a line
    // run across a control's edge), never a neighbour the crop's margin
    // touched.
    for (_, got) in controls {
        if let Some(area) = got.iter().map(|l| l.rect).reduce(tiles::union) {
            map.attach_text(node, mark, area, got);
        }
    }
    Some(())
}

/// A line as the runs of words that share a box: a word inside a control
/// never joins a word outside it, or one inside another control, however
/// closely the page set them ("December 2026" beside a "December" button).
fn at_edges(line: &perception::Line, boxes: &[Rect]) -> Vec<perception::Line> {
    let within = |r: Rect| {
        boxes
            .iter()
            .filter(|b| tiles::contains(**b, r))
            .min_by_key(|b| b[2] * b[3])
            .copied()
    };
    let mut out: Vec<(Option<Rect>, perception::Line)> = Vec::new();
    for word in &line.words {
        let home = within(word.rect);
        match out.last_mut() {
            Some((h, run)) if *h == home => {
                run.rect = tiles::union(run.rect, word.rect);
                run.confidence = run.confidence.min(word.confidence);
                run.words.push(word.clone());
            }
            _ => out.push((
                home,
                perception::Line {
                    rect: word.rect,
                    confidence: word.confidence,
                    words: vec![word.clone()],
                },
            )),
        }
    }
    out.into_iter().map(|(_, l)| l).collect()
}

fn text_in(line: &perception::Line) -> TextIn {
    TextIn {
        rect: line.rect,
        words: Words(
            line.words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        ),
        confidence: line.confidence,
    }
}

/// What the decision layer and the pointer owner hold. It can only read.
#[derive(Clone)]
pub struct Reader {
    shared: Arc<Shared>,
}

/// A candidate's safe interior mapped through Capture::project, which
/// revalidated the frame and the Shell's focus and geometry.
#[derive(Debug, PartialEq)]
pub struct Projected {
    pub node: u32,
    /// Left, top, width, height on the stage.
    pub stage: [f64; 4],
    pub window: String,
    /// Left, top, width, height in the focused window's frame.
    pub window_frame: [f64; 4],
}

impl Reader {
    fn latest(&self, node: u32) -> Option<Mark> {
        let a = self.shared.capture.upgrade()?.arrival(node)?;
        Some(Mark {
            generation: a.generation,
            sequence: a.sequence,
            pts: a.pts,
        })
    }

    /// Candidates on one monitor now, or a refusal with none.
    pub fn snapshot(&self, node: u32) -> Option<Snapshot> {
        let latest = self.latest(node);
        // A frame being consumed means the map is behind: no snapshot.
        let map = self.shared.map.try_lock().ok()?;
        map.snapshot(node, latest, now())
    }

    /// Is this still what I saw? Never blocks behind a frame being consumed.
    pub fn still(&self, ticket: &Ticket) -> Verdict {
        let latest = self.latest(ticket.node);
        match self.shared.map.try_lock() {
            Ok(map) => map.still(ticket, latest, now()),
            Err(TryLockError::WouldBlock) => Verdict::Refresh(Why::Behind),
            Err(TryLockError::Poisoned(_)) => Verdict::Refuse(Why::Closed),
        }
    }

    /// Cursor position from metadata only, at most 50 ms old.
    pub fn pointer(&self, node: u32) -> PointerReading {
        match self.shared.map.try_lock() {
            Ok(map) => map.read_pointer(node, now()),
            Err(_) => PointerReading::Unknown,
        }
    }

    /// The crops a later action should change and those it must not.
    pub fn prepare(&self, ticket: &Ticket, expect: Expect) -> Option<Effect> {
        // Behind or Quiet say only that a newer buffer exists or none came
        // lately, such as a caret blinking in a field elsewhere. The
        // effect's crops are the target's own neighbourhood, judged against
        // later frames, so they are still preparable. A changed or gone
        // target, a new epoch or duplicates still refuse.
        match self.still(ticket) {
            Verdict::Current { .. } | Verdict::Refresh(Why::Behind | Why::Quiet) => {}
            _ => return None,
        }
        self.shared.map.lock().unwrap().prepare(ticket, expect)
    }

    /// Judge a prepared effect against a causally later frame.
    pub fn effect(&self, effect: &Effect) -> Seen {
        let latest = self.latest(effect.ticket.node);
        match self.shared.map.try_lock() {
            Ok(map) => map.effect(effect, latest, now()),
            Err(_) => Seen::Unknown(Why::Behind),
        }
    }

    /// Ask capture for a fresh buffer after a Quiet refusal. A fresh buffer
    /// of identical pixels renews the evidence; nothing else does.
    pub fn request_fresh(&self) {
        if let Some(capture) = self.shared.capture.upgrade() {
            capture.refresh();
        }
    }

    /// Map a current candidate's safe interior to the stage through
    /// Capture::project. None unless the entry is current before and after.
    pub async fn project(&self, ticket: &Ticket) -> Option<Projected> {
        let capture = self.shared.capture.upgrade()?;
        let (frame, rect) = {
            let Verdict::Current { rect, .. } = self.still(ticket) else {
                return None;
            };
            let map = self.shared.map.lock().unwrap();
            (map.image(ticket.node)?.clone(), rect)
        };
        let [x, y, w, h] = map::interior(rect)?;
        let a = capture.project(&frame, [x, y]).await?;
        let b = capture.project(&frame, [x + w - 1, y + h - 1]).await?;
        if a.window != b.window || a.node != ticket.node || !self.still(ticket).current() {
            return None;
        }
        Some(Projected {
            node: a.node,
            stage: [
                a.stage[0],
                a.stage[1],
                b.stage[0] - a.stage[0],
                b.stage[1] - a.stage[1],
            ],
            window: a.window,
            window_frame: [
                a.window_frame[0],
                a.window_frame[1],
                b.window_frame[0] - a.window_frame[0],
                b.window_frame[1] - a.window_frame[1],
            ],
        })
    }
}
