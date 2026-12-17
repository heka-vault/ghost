//! The current map of visible evidence, one monitor at a time, with no way
//! to dispatch anything. Every entry carries the frame it was made from and
//! the last frame it was checked against. An entry is usable only for that
//! frame's sequence and epoch; anything else is a refusal or a refresh.
//!
//! Time is CLOCK_MONOTONIC nanoseconds, passed in by the caller, so replay
//! can run on a simulated clock. Age begins at the producer's timestamp.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::Arc;

use super::shapes::{self, Kind, Shape};
use super::tiles::{self, Grid, Rect, Tiles};

/// Oldest actionable visual evidence (design §1, “Age”).
pub const ACTIONABLE_NS: i64 = 100_000_000;
/// Oldest usable pointer position.
pub const POINTER_NS: i64 = 50_000_000;
/// Frames of tile changes kept to judge late OCR results.
const HISTORY: usize = 32;
/// Attempts to grow a rebuild area before rebuilding the whole image.
const MAX_GROW: usize = 8;
/// More than one in four tiles changed: rebuild everything.
const FULL_SHARE: usize = 4;
/// Never silently drop candidates at a cap: past this the monitor refuses.
pub const MAX_ENTRIES: usize = 4096;

/// A tightly packed 4-byte-per-pixel image.
pub trait Pixels {
    fn pixels(&self) -> &[u8];
    fn size(&self) -> [u32; 2];
}

/// Which frame. `generation` changes with the Shell scene or the stream
/// mapping; `sequence` counts image buffers accepted on that monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub generation: u64,
    pub sequence: u64,
    pub pts: i64,
}

/// Where the monitor's pixels land on the stage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// Logical rectangle in stage coordinates.
    pub stage: [i32; 4],
    /// SPA transform. Only 0 is mapped; anything else refuses projection.
    pub transform: u32,
}

/// One image buffer as capture accepted it.
pub struct Arrival<P> {
    pub node: u32,
    pub mark: Mark,
    pub layout: Layout,
    pub image: Arc<P>,
    /// Producer damage in image pixels, if negotiated. A scheduling hint.
    pub damage: Option<Vec<Rect>>,
    /// The producer's sequence skipped or flagged a discontinuity.
    pub gap: bool,
}

/// A cursor observation from cursor metadata, never from image pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    pub node: u32,
    pub generation: u64,
    /// Hotspot in image pixels, or None when the pointer is not on this monitor.
    pub position: Option<[i32; 2]>,
    pub pts: i64,
}

/// Opaque and generation-local. Never supplied by a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Pixel components and alignment.
    Contour,
    /// The perception index (Tesseract).
    Ocr,
}

/// Printed words read off the screen. Data, never a command. No Debug
/// contents and no serialization.
#[derive(Clone, PartialEq)]
pub struct Words(pub String);

impl fmt::Debug for Words {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Words({} bytes)", self.0.len())
    }
}

#[derive(Clone, Debug)]
struct Entry {
    id: Id,
    shape: Shape,
    appearance: u64,
    made: Mark,
    /// Last sequence whose changed tiles touched the entry's neighbourhood.
    touched: u64,
}

#[derive(Clone, Debug)]
struct TextLine {
    rect: Rect,
    words: Words,
    confidence: f32,
    made: Mark,
}

/// A line of OCR output for attach_text, in image pixels.
pub struct TextIn {
    pub rect: Rect,
    pub words: Words,
    pub confidence: f32,
}

impl TextIn {
    pub fn copy(&self) -> Self {
        Self {
            rect: self.rect,
            words: self.words.clone(),
            confidence: self.confidence,
        }
    }
}

/// What the decision layer holds to ask “is this still what I saw”.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ticket {
    pub node: u32,
    pub id: Id,
    generation: u64,
    layout: Layout,
    rect: Rect,
    appearance: u64,
    issued: u64,
    twins: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// No monitor, capture closed or no current frame.
    Closed,
    /// Scene, mapping, scale, size or transform changed.
    Epoch,
    /// The shape is no longer there as seen: covered, moved, changed.
    Gone,
    /// Capture holds a newer frame the map has not consumed yet.
    Behind,
    /// No fresh frame within the age limit: a still screen or a stalled stream.
    Quiet,
    /// Something next to it changed since the ticket was issued.
    Context,
    /// A look-alike appeared, moved or disappeared in scope.
    Duplicates,
    /// More shapes than the map holds. Never a partial list.
    Overflow,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    Current {
        rect: Rect,
        age_ns: i64,
    },
    /// Ask again after a fresh frame or a fresh snapshot.
    Refresh(Why),
    /// This entry is dead.
    Refuse(Why),
}

impl Verdict {
    pub fn current(&self) -> bool {
        matches!(self, Self::Current { .. })
    }
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub ticket: Ticket,
    pub kind: Kind,
    pub source: Source,
    /// Image pixels of the frame in Snapshot::mark.
    pub rect: Rect,
    pub label: Option<Rect>,
    pub words: Option<Words>,
    /// Look-alikes on every monitor, this one included.
    pub twins: usize,
    /// Unique and unchanged over at least one later frame.
    pub anchor: bool,
    /// Safe interior on the stage for ranking only. The pointer owner maps
    /// through Capture::project after revalidating, never through this.
    pub stage: Option<[f64; 4]>,
    pub made: Mark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextCoverage {
    /// No OCR result for the current frame.
    None,
    /// Some lines survived from an older frame; others are unread.
    Partial,
    /// An OCR result made from exactly this frame.
    Current,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerReading {
    Fresh {
        position: [i32; 2],
        age_ns: i64,
    },
    /// The latest metadata says the pointer is elsewhere.
    Elsewhere,
    Stale {
        age_ns: i64,
    },
    /// No cursor metadata. Pixels cannot tell where a hidden cursor is.
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Coverage {
    pub tiles: usize,
    pub shapes: usize,
    pub text: TextCoverage,
    pub pointer: PointerReading,
    /// The frame the newest whole-page read was made from (or an identical
    /// later one). Everything that changed before it has been read.
    pub page: Option<Mark>,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub node: u32,
    pub mark: Mark,
    pub age_ns: i64,
    /// Err means every candidate is unusable now; candidates is empty.
    pub usable: Result<(), Why>,
    pub coverage: Coverage,
    pub candidates: Vec<Candidate>,
    /// OCR lines independent of component geometry. They have no ticket.
    pub readings: Vec<(Rect, Words)>,
    pub readings_truncated: bool,
}

/// The kind of change a later action should cause.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expect {
    /// Hover: only the target may change. Anything below it is a menu.
    Hover,
    /// Press: the target or the area under it changes, the anchors do not.
    Press,
}

/// The test for an effect, prepared before acting. Plain data.
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub ticket: Ticket,
    pub expect: Expect,
    pub made: Mark,
    pub watch: Rect,
    pub below: Option<Rect>,
    pub context: Vec<Rect>,
    baseline: (u64, Option<u64>, Vec<u64>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    Expected,
    Unchanged,
    /// An anchor changed, or hover opened something.
    Conflict,
    Unknown(Why),
}

/// What one consumed frame cost and did.
#[derive(Clone, Copy, Debug, Default)]
pub struct Update {
    pub reset: bool,
    pub full: bool,
    pub renewed: bool,
    pub changed_tiles: usize,
    pub outside_hint: usize,
    pub areas: usize,
    pub grown: usize,
    pub added: usize,
    pub retired: usize,
    pub text_dropped: usize,
}

struct Monitor<P> {
    node: u32,
    layout: Layout,
    mark: Mark,
    /// Producer time of the newest buffer whose pixels equal `image`.
    fresh: i64,
    image: Arc<P>,
    grid: Grid,
    bg: u8,
    entries: Vec<Entry>,
    text: Vec<TextLine>,
    /// The frame the last whole-monitor OCR read, lines or none: an output
    /// with nothing to read is read, not unread.
    read: Option<Mark>,
    /// The frame and area of the newest page read.
    page: Option<Mark>,
    page_scope: Option<Rect>,
    history: VecDeque<(u64, Tiles)>,
    overflow: bool,
    pointer: Option<Pointer>,
}

/// Look-alikes by kind and appearance: every member and a revision that
/// changes whenever the membership does.
type Twins = HashMap<(Kind, u64), (Vec<(u32, Id)>, u64)>;

pub struct Map<P> {
    monitors: Vec<Monitor<P>>,
    next: u64,
    twins: Twins,
    twin_rev: u64,
    max_age_ns: i64,
}

impl<P: Pixels> Default for Map<P> {
    fn default() -> Self {
        Self {
            monitors: Vec::new(),
            next: 1,
            twins: HashMap::new(),
            twin_rev: 0,
            max_age_ns: ACTIONABLE_NS,
        }
    }
}

impl<P: Pixels> Map<P> {
    /// Native input is tied to an export remembered for up to ten seconds
    /// by Sway, which checks generation, surface and intervening damage on
    /// submission. The portal has no such check and keeps its short limit.
    pub(super) fn for_seat() -> Self {
        Self {
            max_age_ns: 10_000_000_000,
            ..Self::default()
        }
    }
}

fn neighbourhood(rect: Rect, grid: &Grid) -> Rect {
    tiles::pad(rect, tiles::TILE, grid)
}

/// The safe interior of a shape: inset by a fifth of each side, at least
/// two pixels, so rounding never lands on an edge.
pub fn interior([x, y, w, h]: Rect) -> Option<Rect> {
    let dx = 2.max(w / 5);
    let dy = 2.max(h / 5);
    (w > 2 * dx && h > 2 * dy).then(|| [x + dx, y + dy, w - 2 * dx, h - 2 * dy])
}

fn to_stage(layout: Layout, [iw, ih]: [u32; 2], [x, y, w, h]: Rect) -> Option<[f64; 4]> {
    if layout.transform != 0 || iw == 0 || ih == 0 {
        return None;
    }
    let [sx, sy, sw, sh] = layout.stage;
    let kx = f64::from(sw) / f64::from(iw);
    let ky = f64::from(sh) / f64::from(ih);
    Some([
        f64::from(sx) + f64::from(x) * kx,
        f64::from(sy) + f64::from(y) * ky,
        f64::from(w) * kx,
        f64::from(h) * ky,
    ])
}

impl<P: Pixels> Map<P> {
    fn id(&mut self) -> Id {
        self.next += 1;
        Id(self.next)
    }

    fn monitor(&self, node: u32) -> Option<&Monitor<P>> {
        self.monitors.iter().find(|m| m.node == node)
    }

    /// Forget a monitor: lock, owner loss, source reset or session end.
    pub fn clear(&mut self, node: Option<u32>) {
        self.monitors.retain(|m| node.is_some_and(|n| n != m.node));
        self.recount_twins();
    }

    /// The mark of the last consumed frame.
    pub fn consumed(&self, node: u32) -> Option<Mark> {
        self.monitor(node).map(|m| m.mark)
    }

    /// Consume the newest accepted buffer. `outdated` is polled between
    /// areas; when it says a newer buffer is waiting, the work is dropped
    /// unpublished and None is returned, so the next call compares against
    /// the same last consumed image.
    pub fn consume(&mut self, arrival: Arrival<P>, outdated: &dyn Fn() -> bool) -> Option<Update> {
        let [width, height] = arrival.image.size();
        if arrival.image.pixels().len() != (width as usize) * (height as usize) * 4 {
            self.clear(Some(arrival.node));
            return Some(Update {
                reset: true,
                ..Update::default()
            });
        }
        let index = self.monitors.iter().position(|m| m.node == arrival.node);
        let same_epoch = index.is_some_and(|i| {
            let m = &self.monitors[i];
            m.mark.generation == arrival.mark.generation
                && m.layout == arrival.layout
                && m.image.size() == [width, height]
        });
        if same_epoch {
            let m = &self.monitors[index.unwrap()];
            // Already consumed, or out of order: never renew with it.
            if arrival.mark.sequence <= m.mark.sequence || arrival.mark.pts <= m.mark.pts {
                return Some(Update::default());
            }
        }
        let update = if same_epoch {
            self.advance(index.unwrap(), arrival, outdated)?
        } else {
            if let Some(i) = index {
                self.monitors.remove(i);
            }
            self.reset(arrival)
        };
        self.recount_twins();
        Some(update)
    }

    fn full(&mut self, image: &P, bg: u8, mark: Mark, old: &[Entry]) -> Option<Vec<Entry>> {
        let [w, h] = image.size();
        let shapes = shapes::detect(image.pixels(), w, h, [0, 0, w, h], bg).ok()?;
        Some(self.adopt(image, shapes, mark, old))
    }

    /// New entries for freshly detected shapes. An id survives only for an
    /// identical shape with identical pixels.
    fn adopt(&mut self, image: &P, shapes: Vec<Shape>, mark: Mark, old: &[Entry]) -> Vec<Entry> {
        let [w, _] = image.size();
        shapes
            .into_iter()
            .map(|shape| {
                let appearance = tiles::digest(image.pixels(), w, shape.rect);
                match old
                    .iter()
                    .find(|e| e.shape == shape && e.appearance == appearance)
                {
                    Some(e) => Entry {
                        made: e.made,
                        touched: mark.sequence,
                        ..e.clone()
                    },
                    None => Entry {
                        id: self.id(),
                        shape,
                        appearance,
                        made: mark,
                        touched: mark.sequence,
                    },
                }
            })
            .collect()
    }

    fn reset(&mut self, a: Arrival<P>) -> Update {
        let [w, h] = a.image.size();
        let bg = shapes::background(a.image.pixels(), w, h);
        let entries = self.full(&a.image, bg, a.mark, &[]);
        let overflow = entries.as_ref().is_none_or(|e| e.len() > MAX_ENTRIES);
        let added = entries.as_ref().map_or(0, Vec::len);
        self.monitors.push(Monitor {
            node: a.node,
            layout: a.layout,
            mark: a.mark,
            fresh: a.mark.pts,
            image: a.image,
            grid: Grid::new(w, h),
            bg,
            entries: if overflow {
                Vec::new()
            } else {
                entries.unwrap_or_default()
            },
            text: Vec::new(),
            read: None,
            page: None,
            page_scope: None,
            history: VecDeque::new(),
            overflow,
            pointer: None,
        });
        Update {
            reset: true,
            full: true,
            added,
            ..Update::default()
        }
    }

    fn advance(&mut self, i: usize, a: Arrival<P>, outdated: &dyn Fn() -> bool) -> Option<Update> {
        let mut update = Update::default();
        let (grid, bg) = (self.monitors[i].grid, self.monitors[i].bg);
        let same_buffer = Arc::ptr_eq(&self.monitors[i].image, &a.image);
        let hint = match (&a.damage, a.gap) {
            (Some(d), false) => d.clone(),
            _ => Vec::new(),
        };
        let diff = if same_buffer {
            None
        } else {
            Some(tiles::diff(
                &grid,
                self.monitors[i].image.pixels(),
                a.image.pixels(),
                &hint,
            ))
        };
        let changed = diff
            .as_ref()
            .map_or_else(|| Tiles::new(grid.tiles()), |d| d.changed.clone());
        update.changed_tiles = changed.count();
        update.outside_hint = diff.as_ref().map_or(0, |d| d.outside_hint);
        if changed.is_empty() {
            // A genuinely fresh buffer of identical pixels in the same
            // epoch renews age. Nothing else does.
            update.renewed = true;
            let m = &mut self.monitors[i];
            // Identical pixels: text read on the previous frame reads the
            // same on this one. Keeping it current spares a Look waiting
            // for OCR of a screen that did not change.
            for line in &mut m.text {
                if line.made == m.mark {
                    line.made = a.mark;
                }
            }
            if m.read == Some(m.mark) {
                m.read = Some(a.mark);
            }
            if m.page == Some(m.mark) {
                m.page = Some(a.mark);
            }
            m.mark = a.mark;
            m.fresh = a.mark.pts;
            m.image = a.image;
            push_history(&mut m.history, a.mark.sequence, changed);
            return Some(update);
        }
        let old = self.monitors[i].entries.clone();
        let [w, h] = a.image.size();
        let mut entries = old.clone();
        let mut new_bg = bg;
        if changed.count() * FULL_SHARE > grid.tiles() {
            update.full = true;
            new_bg = shapes::background(a.image.pixels(), w, h);
            entries = self.full(&a.image, new_bg, a.mark, &old)?;
        } else {
            for cluster in clusters(&grid, &changed) {
                if outdated() {
                    return None;
                }
                update.areas += 1;
                let mut area = cluster;
                let mut shapes = None;
                for _ in 0..MAX_GROW {
                    loop {
                        let before = area;
                        for e in &entries {
                            let outer = shapes::outer(&e.shape);
                            if tiles::overlaps(area, outer) {
                                area = tiles::union(area, outer);
                            }
                        }
                        if before == area {
                            break;
                        }
                    }
                    match shapes::detect(a.image.pixels(), w, h, area, bg) {
                        Ok(found) => {
                            shapes = Some(found);
                            break;
                        }
                        Err(bigger) => {
                            update.grown += 1;
                            area = bigger;
                        }
                    }
                }
                let Some(found) = shapes else {
                    update.full = true;
                    entries = self.full(&a.image, bg, a.mark, &old)?;
                    break;
                };
                let (gone, kept): (Vec<Entry>, Vec<Entry>) = entries
                    .into_iter()
                    .partition(|e| tiles::overlaps(area, shapes::outer(&e.shape)));
                entries = kept;
                entries.extend(self.adopt(&a.image, found, a.mark, &gone));
            }
        }
        if outdated() {
            return None;
        }
        // Commit. From here nothing is abandoned half way.
        let m = &mut self.monitors[i];
        for e in &mut entries {
            if changed.touches(&grid, neighbourhood(e.shape.rect, &grid)) {
                e.touched = a.mark.sequence;
            }
        }
        update.retired = old
            .iter()
            .filter(|o| !entries.iter().any(|e| e.id == o.id))
            .count();
        update.added = entries
            .iter()
            .filter(|e| !old.iter().any(|o| o.id == e.id))
            .count();
        let before = m.text.len();
        m.text.retain(|line| !changed.touches(&grid, line.rect));
        if let Some(scope) = m.page_scope
            && m.page == Some(m.mark)
            && !changed.touches(&grid, scope)
        {
            m.page = Some(a.mark);
            for line in &mut m.text {
                if line.made == m.mark && tiles::contains(scope, line.rect) {
                    line.made = a.mark;
                }
            }
        }
        update.text_dropped = before - m.text.len();
        m.overflow = entries.len() > MAX_ENTRIES;
        m.entries = if m.overflow { Vec::new() } else { entries };
        m.bg = new_bg;
        m.mark = a.mark;
        m.fresh = a.mark.pts;
        m.image = a.image;
        push_history(&mut m.history, a.mark.sequence, changed);
        Some(update)
    }

    fn recount_twins(&mut self) {
        let mut next: HashMap<(Kind, u64), Vec<(u32, Id)>> = HashMap::new();
        for m in &self.monitors {
            for e in &m.entries {
                next.entry((e.shape.kind, e.appearance))
                    .or_default()
                    .push((m.node, e.id));
            }
        }
        let mut twins = HashMap::with_capacity(next.len());
        for (key, mut members) in next {
            members.sort();
            let rev = match self.twins.get(&key) {
                Some((old, rev)) if *old == members => *rev,
                _ => {
                    self.twin_rev += 1;
                    self.twin_rev
                }
            };
            twins.insert(key, (members, rev));
        }
        self.twins = twins;
    }

    /// A cursor metadata observation. Never renews the age of content.
    pub fn pointer(&mut self, p: Pointer) {
        if let Some(m) = self.monitors.iter_mut().find(|m| m.node == p.node)
            && m.mark.generation == p.generation
            && m.pointer.is_none_or(|old| old.pts < p.pts)
        {
            m.pointer = Some(p);
        }
    }

    pub fn read_pointer(&self, node: u32, now: i64) -> PointerReading {
        let Some(m) = self.monitor(node) else {
            return PointerReading::Unknown;
        };
        match m.pointer {
            Some(p) if p.generation == m.mark.generation => {
                let age_ns = now - p.pts;
                match p.position {
                    _ if age_ns > POINTER_NS => PointerReading::Stale { age_ns },
                    Some(position) => PointerReading::Fresh { position, age_ns },
                    None => PointerReading::Elsewhere,
                }
            }
            _ => PointerReading::Unknown,
        }
    }

    fn usable(&self, m: &Monitor<P>, latest: Option<Mark>, now: i64) -> Result<(), Why> {
        match latest {
            None => return Err(Why::Closed),
            Some(l) if l.generation != m.mark.generation => return Err(Why::Epoch),
            Some(l) if l.sequence > m.mark.sequence => return Err(Why::Behind),
            _ => {}
        }
        if m.overflow {
            return Err(Why::Overflow);
        }
        if now - m.fresh > self.max_age_ns {
            return Err(Why::Quiet);
        }
        Ok(())
    }

    /// Is this still what I saw? `latest` is the newest buffer capture has
    /// accepted for the ticket's monitor (consumed or not).
    pub fn still(&self, t: &Ticket, latest: Option<Mark>, now: i64) -> Verdict {
        let Some(m) = self.monitor(t.node) else {
            return Verdict::Refuse(Why::Closed);
        };
        if m.mark.generation != t.generation || m.layout != t.layout {
            return Verdict::Refuse(Why::Epoch);
        }
        let Some(e) = m.entries.iter().find(|e| e.id == t.id) else {
            return match self.usable(m, latest, now) {
                Err(why @ (Why::Closed | Why::Epoch)) => Verdict::Refuse(why),
                Err(Why::Behind) => Verdict::Refresh(Why::Behind),
                Err(Why::Overflow) => Verdict::Refuse(Why::Overflow),
                _ => Verdict::Refuse(Why::Gone),
            };
        };
        if e.shape.rect != t.rect || e.appearance != t.appearance {
            return Verdict::Refuse(Why::Gone);
        }
        match self.usable(m, latest, now) {
            Err(why @ (Why::Closed | Why::Epoch | Why::Overflow)) => return Verdict::Refuse(why),
            Err(why) => return Verdict::Refresh(why),
            Ok(()) => {}
        }
        if self
            .twins
            .get(&(e.shape.kind, e.appearance))
            .is_none_or(|(_, rev)| *rev != t.twins)
        {
            return Verdict::Refuse(Why::Duplicates);
        }
        if e.touched > t.issued {
            return Verdict::Refresh(Why::Context);
        }
        Verdict::Current {
            rect: e.shape.rect,
            age_ns: now - m.fresh,
        }
    }

    /// Current candidates on one monitor, or a refusal with none.
    pub fn snapshot(&self, node: u32, latest: Option<Mark>, now: i64) -> Option<Snapshot> {
        let m = self.monitor(node)?;
        let usable = self.usable(m, latest, now);
        let text = if m.text.is_empty() {
            // Read on this very frame and nothing there: current, so a Look
            // does not wait on an empty output.
            if m.read == Some(m.mark) {
                TextCoverage::Current
            } else {
                TextCoverage::None
            }
        } else if m.text.iter().all(|l| l.made == m.mark) {
            TextCoverage::Current
        } else {
            TextCoverage::Partial
        };
        let coverage = Coverage {
            tiles: m.grid.tiles(),
            shapes: m.entries.len(),
            text,
            pointer: self.read_pointer(node, now),
            page: m.page,
        };
        let candidates = if usable.is_ok() {
            m.entries.iter().map(|e| self.candidate(m, e)).collect()
        } else {
            Vec::new()
        };
        let mut readings = Vec::new();
        let mut readings_truncated = false;
        if usable.is_ok() {
            let mut lines = m.text.iter().collect::<Vec<_>>();
            lines.sort_by_key(|l| (l.rect[1] / 8, l.rect[0]));
            let mut bytes = 0;
            for line in lines {
                bytes += line.words.0.len();
                if readings.len() == 128 || bytes > 8192 {
                    readings_truncated = true;
                    break;
                }
                readings.push((line.rect, line.words.clone()));
            }
        }
        Some(Snapshot {
            node,
            mark: m.mark,
            age_ns: now - m.fresh,
            usable,
            coverage,
            candidates,
            readings,
            readings_truncated,
        })
    }

    fn candidate(&self, m: &Monitor<P>, e: &Entry) -> Candidate {
        let (members, rev) = self
            .twins
            .get(&(e.shape.kind, e.appearance))
            .map_or((1, 0), |(v, r)| (v.len(), *r));
        let area = e.shape.label.unwrap_or(e.shape.rect);
        let words: Vec<&str> = m
            .text
            .iter()
            .filter(|l| tiles::overlaps(area, l.rect) && tiles::contains(e.shape.rect, l.rect))
            .map(|l| l.words.0.as_str())
            .collect();
        let source = if words.is_empty() {
            Source::Contour
        } else {
            Source::Ocr
        };
        Candidate {
            ticket: Ticket {
                node: m.node,
                id: e.id,
                generation: m.mark.generation,
                layout: m.layout,
                rect: e.shape.rect,
                appearance: e.appearance,
                issued: m.mark.sequence,
                twins: rev,
            },
            kind: e.shape.kind,
            source,
            rect: e.shape.rect,
            label: e.shape.label,
            words: (!words.is_empty()).then(|| Words(words.join(" "))),
            twins: members,
            anchor: members == 1
                && matches!(e.shape.kind, Kind::Text | Kind::Control)
                && e.made.sequence < m.mark.sequence,
            stage: interior(e.shape.rect).and_then(|r| to_stage(m.layout, m.image.size(), r)),
            made: e.made,
        }
    }

    /// What the whole page left unread on the frame `made`, as the crops to
    /// read on their own: each box of control size that no line in `read`
    /// lies inside (its edge inset, so the border is not read as a letter),
    /// then each line of glyphs outside every box that no line in `read`
    /// touches (padded a little, so no stroke is cut). Containers (a box
    /// holding another such box) are left out, and so is anything whose
    /// pixels changed since `made`. Boxes first, then the widest lines,
    /// bounded.
    pub fn unread(&self, node: u32, made: Mark, read: &[Rect]) -> Vec<Rect> {
        let Some(m) = self.monitor(node) else {
            return Vec::new();
        };
        if m.mark.generation != made.generation {
            return Vec::new();
        }
        let [iw, ih] = m.image.size();
        let boxes = self.boxes(node);
        let mut crops: Vec<Rect> = boxes
            .iter()
            .copied()
            .filter(|&b| {
                !read.iter().any(|&r| tiles::contains(b, r))
                    && !boxes.iter().any(|&o| o != b && tiles::contains(b, o))
                    && self.unchanged_since(m, made.sequence, b)
            })
            .filter(|&[_, _, w, h]| w > 10 && h > 10)
            .map(|[x, y, w, h]| [x + 3, y + 3, w - 6, h - 6])
            .collect();
        crops.sort_by_key(|r| std::cmp::Reverse(r[2] * r[3]));
        let mut lines: Vec<Rect> = m
            .entries
            .iter()
            .filter(|e| e.shape.kind == Kind::Text)
            .map(|e| e.shape.rect)
            .filter(|&[_, _, w, h]| (6..=60).contains(&h) && w >= 16 && w >= h)
            .filter(|&t| {
                !read.iter().any(|&r| tiles::overlaps(t, r))
                    && !boxes.iter().any(|&b| tiles::contains(b, t))
                    && self.unchanged_since(m, made.sequence, t)
            })
            .map(|[x, y, w, h]| {
                let (left, top) = (x.saturating_sub(4), y.saturating_sub(4));
                [
                    left,
                    top,
                    (x + w + 4).min(iw) - left,
                    (y + h + 4).min(ih) - top,
                ]
            })
            .collect();
        lines.sort_by_key(|r| std::cmp::Reverse(r[2]));
        crops.extend(lines);
        crops.truncate(crate::desktop::perception::MAX_CONTROLS);
        crops
    }

    /// Boxes of control size on the monitor's current frame: a button, a
    /// field or a key, whatever their outline looked like to the finder.
    pub fn boxes(&self, node: u32) -> Vec<Rect> {
        let sized = |[_, _, w, h]: Rect| (30..=640).contains(&w) && (20..=120).contains(&h);
        self.monitor(node).map_or_else(Vec::new, |m| {
            m.entries
                .iter()
                .filter(|e| {
                    matches!(e.shape.kind, Kind::Control | Kind::Mark) && sized(e.shape.rect)
                })
                .map(|e| e.shape.rect)
                .collect()
        })
    }

    /// Whether an OCR job made from `made` over `crop` can still be useful.
    /// Check before starting it and again before parsing its output.
    pub fn ocr_wanted(&self, node: u32, made: Mark, crop: Rect) -> bool {
        let Some(m) = self.monitor(node) else {
            return false;
        };
        made.generation == m.mark.generation
            && made.sequence <= m.mark.sequence
            && self.unchanged_since(m, made.sequence, crop)
    }

    fn unchanged_since(&self, m: &Monitor<P>, sequence: u64, rect: Rect) -> bool {
        if sequence == m.mark.sequence {
            return true;
        }
        // The history must reach back to the frame right after `sequence`.
        m.history
            .front()
            .is_some_and(|(first, _)| *first <= sequence + 1)
            && m.history
                .iter()
                .filter(|(s, _)| *s > sequence)
                .all(|(_, t)| !t.touches(&m.grid, rect))
    }

    /// Attach OCR lines read from frame `made` over `crop`, replacing older
    /// lines there. A line whose pixels changed since `made` is dropped.
    /// Returns how many lines were attached.
    pub fn attach_text(&mut self, node: u32, made: Mark, crop: Rect, lines: Vec<TextIn>) -> usize {
        let Some(i) = self.monitors.iter().position(|m| m.node == node) else {
            return 0;
        };
        if made.generation != self.monitors[i].mark.generation
            || made.sequence > self.monitors[i].mark.sequence
        {
            return 0;
        }
        let fresh: Vec<TextLine> = lines
            .into_iter()
            .filter(|l| self.unchanged_since(&self.monitors[i], made.sequence, l.rect))
            .map(|l| TextLine {
                rect: l.rect,
                words: l.words,
                confidence: l.confidence,
                made,
            })
            .collect();
        let unchanged = self.unchanged_since(&self.monitors[i], made.sequence, crop);
        let m = &mut self.monitors[i];
        let page = crop == [0, 0, m.grid.width, m.grid.height];
        if unchanged && page {
            m.read = Some(m.mark);
        }
        if page && m.page.is_none_or(|p| made.sequence >= p.sequence) {
            m.page = Some(if unchanged { m.mark } else { made });
            m.page_scope = Some(crop);
        }
        m.text
            .retain(|l| l.made.sequence > made.sequence || !tiles::overlaps(crop, l.rect));
        let n = fresh.len();
        m.text.extend(fresh);
        n
    }

    /// Record that OCR read this exact area, including when it found no text.
    pub(super) fn attach_page(&mut self, node: u32, made: Mark, scope: Rect, lines: Vec<TextIn>) {
        self.attach_text(node, made, scope, lines);
        let Some(i) = self.monitors.iter().position(|m| m.node == node) else {
            return;
        };
        let m = &self.monitors[i];
        if made.generation != m.mark.generation || made.sequence > m.mark.sequence {
            return;
        }
        let page = if self.unchanged_since(m, made.sequence, scope) {
            m.mark
        } else {
            made
        };
        self.monitors[i].page = Some(page);
        self.monitors[i].page_scope = Some(scope);
    }

    pub(super) fn page(&self, node: u32, scope: Rect) -> Option<Mark> {
        let m = self.monitor(node)?;
        (m.page_scope == Some(scope)).then_some(m.page).flatten()
    }

    pub(super) fn page_covers(&self, node: u32, area: Rect) -> bool {
        self.monitor(node).is_some_and(|m| {
            m.page == Some(m.mark)
                && m.page_scope
                    .is_some_and(|scope| tiles::contains(scope, area))
        })
    }

    /// The lowest OCR score of lines on a candidate, if any.
    pub fn confidence(&self, c: &Candidate) -> Option<f32> {
        let m = self.monitor(c.ticket.node)?;
        m.text
            .iter()
            .filter(|l| tiles::contains(c.rect, l.rect))
            .map(|l| l.confidence)
            .reduce(f32::min)
    }

    /// Prepare the crops that should change and those that must not.
    pub fn prepare(&self, t: &Ticket, expect: Expect) -> Option<Effect> {
        let m = self.monitor(t.node)?;
        let e = m.entries.iter().find(|e| e.id == t.id)?;
        if e.shape.rect != t.rect || m.mark.generation != t.generation {
            return None;
        }
        let g = &m.grid;
        let [x, y, w, h] = e.shape.rect;
        let watch = tiles::pad(e.shape.rect, 4, g);
        let below = (y + h + 4 < g.height).then(|| {
            let left = x.saturating_sub(w / 2);
            let top = y + h + 4;
            [
                left,
                top,
                (x + w + w / 2).min(g.width) - left,
                (top + 240.min(g.height / 3)).min(g.height) - top,
            ]
        });
        let mut anchors: Vec<(u64, Rect)> = m
            .entries
            .iter()
            .filter(|a| {
                a.id != e.id
                    && matches!(a.shape.kind, Kind::Text | Kind::Control)
                    && a.made.sequence < m.mark.sequence
                    && !tiles::overlaps(a.shape.rect, watch)
                    && below.is_none_or(|b| !tiles::overlaps(a.shape.rect, b))
                    && self
                        .twins
                        .get(&(a.shape.kind, a.appearance))
                        .is_some_and(|(v, _)| v.len() == 1)
            })
            .map(|a| {
                let [ax, ay, aw, ah] = a.shape.rect;
                let dx = i64::from(ax + aw / 2) - i64::from(x + w / 2);
                let dy = i64::from(ay + ah / 2) - i64::from(y + h / 2);
                ((dx * dx + dy * dy) as u64, a.shape.rect)
            })
            .collect();
        anchors.sort();
        let context: Vec<Rect> = anchors.into_iter().take(2).map(|(_, r)| r).collect();
        let [iw, _] = m.image.size();
        let px = m.image.pixels();
        Some(Effect {
            ticket: *t,
            expect,
            made: m.mark,
            watch,
            below,
            baseline: (
                tiles::digest(px, iw, watch),
                below.map(|b| tiles::digest(px, iw, b)),
                context.iter().map(|&r| tiles::digest(px, iw, r)).collect(),
            ),
            context,
        })
    }

    /// Judge a prepared effect against the current consumed frame. Needs a
    /// frame causally later than the one the effect was prepared from.
    pub fn effect(&self, e: &Effect, latest: Option<Mark>, now: i64) -> Seen {
        let Some(m) = self.monitor(e.ticket.node) else {
            return Seen::Unknown(Why::Closed);
        };
        if m.mark.generation != e.made.generation || m.layout != e.ticket.layout {
            return Seen::Unknown(Why::Epoch);
        }
        if let Err(why) = self.usable(m, latest, now) {
            return Seen::Unknown(why);
        }
        if m.mark.sequence <= e.made.sequence {
            return Seen::Unknown(Why::Quiet);
        }
        let [iw, _] = m.image.size();
        let px = m.image.pixels();
        if e.context
            .iter()
            .zip(&e.baseline.2)
            .any(|(&r, &d)| tiles::digest(px, iw, r) != d)
        {
            return Seen::Conflict;
        }
        let watch = tiles::digest(px, iw, e.watch) != e.baseline.0;
        let below = e
            .below
            .zip(e.baseline.1)
            .is_some_and(|(r, d)| tiles::digest(px, iw, r) != d);
        match (e.expect, watch, below) {
            (Expect::Hover, _, true) => Seen::Conflict,
            (Expect::Hover, true, false) | (Expect::Press, true, _) | (Expect::Press, _, true) => {
                Seen::Expected
            }
            _ => Seen::Unchanged,
        }
    }

    /// Rough bytes held besides the images, which capture shares.
    pub fn bytes(&self) -> usize {
        self.monitors
            .iter()
            .map(|m| {
                m.entries.len() * size_of::<Entry>()
                    + m.text
                        .iter()
                        .map(|l| size_of::<TextLine>() + l.words.0.len())
                        .sum::<usize>()
                    + m.history.len() * (m.grid.tiles() / 8 + 32)
            })
            .sum::<usize>()
            + self.twins.len() * 64
    }

    /// Distinct images held (the consumed one per monitor).
    pub fn images(&self) -> impl Iterator<Item = &Arc<P>> {
        self.monitors.iter().map(|m| &m.image)
    }

    /// The last consumed image of one monitor.
    pub fn image(&self, node: u32) -> Option<&Arc<P>> {
        self.monitor(node).map(|m| &m.image)
    }

    /// The whole image of one monitor, in its own pixels.
    pub fn bounds(&self, node: u32) -> Option<Rect> {
        self.monitor(node)
            .map(|m| [0, 0, m.grid.width, m.grid.height])
    }

    /// Shapes as last consumed, for comparison with a full rebuild.
    pub fn shapes(&self, node: u32) -> Option<(Mark, u8, Vec<Shape>)> {
        let m = self.monitor(node)?;
        let mut shapes: Vec<Shape> = m.entries.iter().map(|e| e.shape.clone()).collect();
        shapes::sort(&mut shapes);
        Some((m.mark, m.bg, shapes))
    }
}

fn push_history(history: &mut VecDeque<(u64, Tiles)>, sequence: u64, changed: Tiles) {
    history.push_back((sequence, changed));
    while history.len() > HISTORY {
        history.pop_front();
    }
}

/// Bounding rectangles of 8-connected groups of changed tiles.
fn clusters(grid: &Grid, changed: &Tiles) -> Vec<Rect> {
    let mut seen = Tiles::new(grid.tiles());
    let mut out = Vec::new();
    for start in changed.iter() {
        if seen.get(start) {
            continue;
        }
        seen.set(start);
        let mut stack = vec![start];
        let mut rect = grid.rect(start);
        while let Some(t) = stack.pop() {
            rect = tiles::union(rect, grid.rect(t));
            let (c, r) = ((t as u32 % grid.cols) as i64, (t as u32 / grid.cols) as i64);
            for dr in -1..=1 {
                for dc in -1..=1 {
                    let (nc, nr) = (c + dc, r + dr);
                    if nc < 0 || nr < 0 || nc >= i64::from(grid.cols) || nr >= i64::from(grid.rows)
                    {
                        continue;
                    }
                    let n = (nr * i64::from(grid.cols) + nc) as usize;
                    if changed.get(n) && !seen.get(n) {
                        seen.set(n);
                        stack.push(n);
                    }
                }
            }
        }
        out.push(tiles::pad(rect, 1, grid));
    }
    out
}
