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
    self, Bind, Client, Descriptors, Field, Launch, Permit, Search, Stamp, Window, WindowOp,
};
use super::super::decide::Privacy;
use super::super::evidence::{self, Expect, Seen, Snapshot, TextCoverage, Ticket};
use super::super::perception::{Index, protect};
use super::super::pointer::Failure;
use super::super::seat::{
    self, Crops, Done, Label, Outcome, Placement, Reason, Request, Resolved, Times, View,
    WindowInfo, now_ns,
};

/// How long a Look waits for text read from a current export.
const LOOK: Duration = Duration::from_millis(1800);
/// How long a hover may take to show on a committed export.
const HOVER: Duration = Duration::from_millis(400);
/// How long the effect of one input may take to appear.
const EFFECT: Duration = Duration::from_millis(700);
const HEARTBEAT: Duration = Duration::from_millis(150);
/// How long the plain views stay warm after a Look or a bubble: while the
/// person is speaking the coordinator asks for one or the other every few
/// hundred milliseconds, so the views are current at the last word.
const WARM: Duration = Duration::from_millis(2500);
/// How often a warm seat asks for a fresh pair of every output.
const WARM_EVERY: Duration = Duration::from_millis(150);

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
    last: Option<(u64, Vec<Shown>)>,
    beating: Arc<AtomicBool>,
    /// Whether this compositor pairs a plain view with a frame (FX):
    /// UNKNOWN until a PAIRED request is answered.
    pairs: Arc<AtomicU8>,
    /// PAIRED refusals before the first acceptance.
    refusals: AtomicU8,
    /// Monotonic ns until which the heartbeat keeps the plain views warm.
    warm_until: Arc<AtomicU64>,
}

/// A number of the announced view: its ticket and the words it showed.
type Numbered = (u64, Ticket, String);
/// What a view showed: output, rectangle and words of each label.
type Shown = (u32, [u32; 4], String);

const UNKNOWN: u8 = 0;
const PAIRS: u8 = 1;
const NO_PAIRS: u8 = 2;

impl Drop for Desk {
    fn drop(&mut self) {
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
            stop: _,
        } = compositor::attach(seat.0)?;
        let capture = Arc::new(Capture::from_seat(observer).ok_or(std::io::ErrorKind::Other)?);
        let recorder = evidence::Recorder::start(&capture).ok_or(std::io::ErrorKind::Other)?;
        let reader = recorder.reader();
        let client = Arc::new(Mutex::new(client));
        let beating = Arc::new(AtomicBool::new(true));
        let pairs = Arc::new(AtomicU8::new(UNKNOWN));
        let warm_until = Arc::new(AtomicU64::new(0));
        {
            let (client, beating) = (client.clone(), beating.clone());
            let (pairs, warm_until, capture) = (pairs.clone(), warm_until.clone(), capture.clone());
            std::thread::Builder::new()
                .name("desktop-seat-heartbeat".into())
                .spawn(move || {
                    let mut warmed = std::time::Instant::now();
                    while beating.load(Ordering::Relaxed) {
                        if let Ok(mut c) = client.try_lock() {
                            let _ = c.heartbeat();
                            // Keep every output's plain view current while
                            // the person speaks: one request pairs them all.
                            if now_ns() < warm_until.load(Ordering::Relaxed)
                                && pairs.load(Ordering::Relaxed) == PAIRS
                                && warmed.elapsed() >= WARM_EVERY
                                && let Some(generation) = capture
                                    .nodes()
                                    .first()
                                    .and_then(|n| capture.stamp(*n))
                                    .map(|s| s.generation)
                            {
                                let _ = c.request_paired_all(generation);
                                warmed = std::time::Instant::now();
                            }
                        }
                        std::thread::sleep(HEARTBEAT.min(WARM_EVERY));
                    }
                })?;
        }
        let _ = lock(&client).sample();
        Ok(Self {
            client,
            permit,
            capture,
            recorder,
            reader,
            view: None,
            views: 0,
            last: None,
            beating,
            pairs,
            refusals: AtomicU8::new(0),
            warm_until,
        })
    }

    /// Keep the plain views warm for a while: the person is speaking.
    fn warm(&self) {
        let until = now_ns() + WARM.as_nanos() as u64;
        self.warm_until.fetch_max(until, Ordering::Relaxed);
    }

    pub async fn handle(&mut self, request: Request) -> super::super::seat::Reply {
        use super::super::seat::Reply;
        let _ = &self.recorder;
        if lock(&self.client).closed() {
            // Retired by a lost reply: say so, so the owner starts a worker
            // that attaches again. Nothing is replayed.
            debug(format_args!("channel retired"));
            return Reply::Done(Done::refused(Outcome::Unavailable));
        }
        let kind = match &request {
            Request::Look => "look",
            Request::Bubble(_) => "bubble",
            Request::Click { .. } => "click",
            Request::Type(..) => "type",
            Request::Window(_) => "window",
            Request::Launch(_) => "launch",
            Request::Find(_) => "find",
        };
        let began = Instant::now();
        let reply = self.dispatch(request).await;
        debug(format_args!(
            "{kind} took {} ms",
            began.elapsed().as_millis()
        ));
        self.debug_frames(&format!("after-{kind}"));
        reply
    }

    async fn dispatch(&mut self, request: Request) -> super::super::seat::Reply {
        use super::super::seat::Reply;
        if matches!(request, Request::Look | Request::Bubble(_)) {
            if matches!(request, Request::Look) {
                let warm = now_ns() < self.warm_until.load(Ordering::Relaxed);
                debug(format_args!("look: {}", if warm { "warm" } else { "cold" }));
            }
            self.warm();
        }
        match request {
            Request::Look => Reply::Look(self.look().await),
            // Feedback only: no permit, no view consumed.
            Request::Bubble(text) => Reply::Done(self.bubble(text.as_ref().map(|t| t.0.as_str()))),
            other => {
                // Any action consumes the announced view, whatever its outcome.
                let view = self.view.take();
                self.permit.clear();
                Reply::Done(match other {
                    Request::Click { view: id, number } => match view {
                        Some((v, tickets)) if v == id => {
                            match tickets.into_iter().find(|(n, _, _)| *n == number) {
                                Some((_, ticket, words)) => self.click(ticket, &words).await,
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
                    Request::Type(text, into) => self.type_text(&text.0, into.as_deref()).await,
                    Request::Window(place) => self.place(place).await,
                    Request::Launch(name) => self.launch(&name).await,
                    Request::Find(words) => {
                        let done = self.find(&words).await;
                        // The recognizer often hears a plural ("ghosts"); try the
                        // singular once when the plural marks nothing.
                        match words.strip_suffix('s') {
                            Some(one)
                                if done.count == 0
                                    && done.outcome != Outcome::Uncertain
                                    && one.len() > 2 =>
                            {
                                self.find(one).await
                            }
                            _ => done,
                        }
                    }
                    Request::Look | Request::Bubble(_) => unreachable!(),
                })
            }
        }
    }

    /// The words heard so far beside the pointer, on the pointer's output,
    /// or nothing. The overlay is never in the clean exports Ghost reads.
    fn bubble(&mut self, text: Option<&str>) -> Done {
        let mut client = lock(&self.client);
        let Some(text) = text.filter(|t| !t.trim().is_empty()) else {
            return match client.hide() {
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

    fn sample(&self) {
        self.sample_on(None);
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

    /// The newest export of `node` sampled after `after` that satisfies
    /// `ready`, asking the compositor for new exports while waiting.
    async fn export(
        &self,
        node: u32,
        after: u64,
        limit: Duration,
        ready: impl Fn(&Stamp) -> bool,
    ) -> Option<Stamp> {
        let end = Instant::now() + limit;
        let mut asked = Instant::now() - Duration::from_secs(1);
        loop {
            if let Some(s) = self.capture.stamp(node)
                && s.sample_ns > after
                && ready(&s)
            {
                return Some(s);
            }
            if Instant::now() >= end || self.capture.closed() {
                return None;
            }
            if asked.elapsed() >= Duration::from_millis(30) {
                self.sample_on(Some(node));
                asked = Instant::now();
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
        let end = Instant::now() + Duration::from_millis(600);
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

    async fn look(&mut self) -> Option<View> {
        self.view = None;
        let end = Instant::now() + LOOK;
        // A Look renews evidence on a still screen: ask for exports and wait
        // for every output's text to be read from a current one.
        self.sample();
        let start_at = Instant::now();
        let mut asked = Instant::now();
        let snapshots = loop {
            let nodes = self.capture.nodes();
            let snaps: Vec<Snapshot> = nodes.iter().filter_map(|&n| self.snapshot(n)).collect();
            // Text read from this export, or (once a caret has blinked a
            // few times) lines kept because their own pixels never changed.
            // Current text everywhere; or, once a caret has blinked, text
            // that survived on unchanged pixels and at least one named
            // control. An output with nothing to read never has current text.
            let waited = start_at.elapsed();
            let named = snaps
                .iter()
                .any(|s| s.candidates.iter().any(|c| c.words.is_some()));
            let read = snaps.iter().all(|s| s.coverage.text != TextCoverage::None);
            let ready = !nodes.is_empty()
                && snaps.len() == nodes.len()
                && (snaps
                    .iter()
                    .all(|s| s.coverage.text == TextCoverage::Current)
                    || (named && read && waited >= Duration::from_millis(250))
                    || (named && waited >= Duration::from_millis(900)));
            if ready {
                break snaps;
            }
            if Instant::now() >= end {
                if snaps.is_empty() {
                    return None;
                }
                break snaps;
            }
            if asked.elapsed() >= Duration::from_millis(60) {
                self.sample();
                asked = Instant::now();
            }
            sleep(Duration::from_millis(5)).await;
        };
        let ready_ns = now_ns();
        let frame_ns = snapshots
            .iter()
            .map(|s| s.mark.pts as u64)
            .max()
            .unwrap_or(0);
        let mut found: Vec<(u32, [u32; 4], String, Ticket)> = Vec::new();
        for s in &snapshots {
            for c in &s.candidates {
                let Some(words) = &c.words else { continue };
                let text = words.0.trim();
                if text.is_empty() || text.len() > 128 {
                    continue;
                }
                found.push((s.node, c.rect, text.to_owned(), c.ticket));
            }
        }
        // One control seen twice (its shape and its text line): keep the
        // larger, which contains the other.
        let inside = |a: [u32; 4], b: [u32; 4]| {
            let (cx, cy) = (a[0] + a[2] / 2, a[1] + a[3] / 2);
            cx >= b[0] && cx < b[0] + b[2] && cy >= b[1] && cy < b[1] + b[3]
        };
        let all = found.clone();
        found.retain(|(node, rect, words, _)| {
            !all.iter().any(|(n, r, w, _)| {
                n == node
                    && w == words
                    && r != rect
                    && r[2] * r[3] > rect[2] * rect[3]
                    && inside(*rect, *r)
            })
        });
        found.sort_by_key(|(node, rect, _, _)| (*node, rect[1] / 8, rect[0]));
        debug(format_args!(
            "look: {} labels on {} outputs",
            found.len(),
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
                && let Some(f) = self.frame(s.node)
                && let Some(png) = plain_png(&f, &self.label_areas(s.node))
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
        found.truncate(64);
        // The same labels in the same places as the last view: keep its
        // number, so a view the coordinator holds stays the worker's view.
        let shown: Vec<Shown> = found
            .iter()
            .map(|(n, r, w, _)| (*n, *r, w.clone()))
            .collect();
        let view = match &self.last {
            Some((id, before)) if *before == shown => *id,
            _ => {
                self.views += 1;
                self.views
            }
        };
        self.last = Some((view, shown));
        let mut labels = Vec::new();
        let mut tickets = Vec::new();
        for (i, (_, _, words, ticket)) in found.into_iter().enumerate() {
            let number = i as u64 + 1;
            tickets.push((number, ticket, words.clone()));
            labels.push(Label { number, words });
        }
        let windows = self.windows().await.unwrap_or_default();
        self.view = Some((view, tickets));
        Some(View {
            view,
            labels,
            windows: windows
                .iter()
                .filter(|w| w.id != 0)
                .map(|w| WindowInfo {
                    id: w.id,
                    output: w.output,
                    focused: w.focused,
                    bounds: w.bounds,
                    app_id: w.app_id.clone(),
                })
                .collect(),
            frame_ns,
            ready_ns,
        })
    }

    /// The scene's windows on a current committed export. A busy export
    /// (pending damage) is refused; ask again on a newer one.
    async fn windows(&self) -> Option<Vec<Window>> {
        let node = *self.capture.nodes().first()?;
        let end = Instant::now() + Duration::from_millis(800);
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

    /// Surface identities on every output, as Sway's scene has them now.
    async fn surfaces(&self) -> Vec<u64> {
        let mut ids = Vec::new();
        for node in self.capture.nodes() {
            let Some(stamp) = self
                .export(node, 0, Duration::from_millis(200), |s| s.commit != 0)
                .await
            else {
                continue;
            };
            let inspected = lock(&self.client).inspect_stamp(stamp);
            if let Ok(r) = inspected {
                ids.extend(r.stack.iter().map(|s| s.id));
            }
        }
        ids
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
        let mut until = Instant::now() + Duration::from_millis(400);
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
                until = Instant::now() + Duration::from_millis(400);
                continue;
            }
            // Evidence renews only from a plain view: ask for one, since a
            // displayed-only export refreshes the stamp and nothing else.
            if asked.elapsed() >= Duration::from_millis(50) {
                self.sample_on(Some(node));
                asked = Instant::now();
            }
            sleep(Duration::from_millis(4)).await;
        }
    }

    /// The plain frame of `node` made from an export sampled after `after`,
    /// asking for pairs while waiting; None when none came within `limit`.
    async fn plain_after(&self, node: u32, after: u64, limit: Duration) -> Option<Arc<Frame>> {
        let end = Instant::now() + limit;
        let mut asked = Instant::now();
        loop {
            if let Some(f) = self.frame(node)
                && f.stamp().is_some_and(|s| s.sample_ns > after)
            {
                return Some(f);
            }
            if Instant::now() >= end || self.capture.closed() {
                return None;
            }
            if asked.elapsed() >= Duration::from_millis(40) {
                self.sample_on(Some(node));
                asked = Instant::now();
            }
            sleep(Duration::from_millis(3)).await;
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
        let end = Instant::now() + Duration::from_millis(700);
        let mut asked = Instant::now() - Duration::from_secs(1);
        loop {
            if let Some(snap) = self.snapshot(node)
                && snap.coverage.text != TextCoverage::None
            {
                let same: Vec<&evidence::Candidate> = snap
                    .candidates
                    .iter()
                    .filter(|c| c.words.as_ref().is_some_and(|w| w.0.trim() == words))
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
            if asked.elapsed() >= Duration::from_millis(60) {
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
        let mut times = Times::default();
        let node = ticket.node;
        let Some((ticket, rect)) = self.current(ticket, words).await else {
            return Done::refused(Outcome::Changed);
        };
        let Some(effect) = self.reader.prepare(&ticket, Expect::Press) else {
            debug(format_args!("click: no effect test"));
            return Done::refused(Outcome::Changed);
        };
        let Some(before) = self.frame(node) else {
            return Done::refused(Outcome::Unavailable);
        };
        times.evidence_ns = before.stamp().map_or(0, |s| s.sample_ns);
        let Some(interior @ [x, y, w, h]) = evidence::map::interior(rect) else {
            debug(format_args!("click: no safe interior"));
            return Done::refused(Outcome::Changed);
        };
        let pixel = [x + w / 2, y + h / 2];
        // Where Sway says the target is now: the topmost surface there, on
        // a current export (the evidence above says the target is current).
        let Some((stamp, receipt)) = self.inspect(node).await else {
            debug(format_args!("click: no current export to inspect"));
            return Done::refused(Outcome::Changed);
        };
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
        let bind = Bind::at(expected, interior);
        let window = buffer_rect(&stamp, bounds).unwrap_or(rect);
        times.permit_ns = now_ns();
        match self
            .submit(
                node,
                stamp.sample_ns.saturating_sub(1),
                |_| true,
                |c| c.move_to(pixel, expected),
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
        let hover_frame = self.settled(node, hovered.sample_ns).await;
        let at_target = |s: &Stamp| {
            (s.pointer[0] - target[0]).abs() < 1.0 && (s.pointer[1] - target[1]).abs() < 1.0
        };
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
        let end = Instant::now() + EFFECT;
        let mut seen = Seen::Unchanged;
        let mut changed = false;
        while Instant::now() < end {
            if let Some(f) = self
                .export(node, pressed, Duration::from_millis(80), |_| true)
                .await
            {
                times.fresh_ns = f.sample_ns;
            }
            seen = self.reader.effect(&effect);
            // The pressed window's own pixels, on an export after the press.
            if let (Some(base), Some(now)) = (&hover_frame, self.frame(node))
                && now.stamp().is_some_and(|s| s.sample_ns > pressed)
                && now.changed_since(base).is_some_and(|c| overlaps(c, window))
            {
                changed = true;
            }
            if changed || matches!(seen, Seen::Expected | Seen::Conflict) {
                break;
            }
            sleep(Duration::from_millis(5)).await;
        }
        times.verified_ns = now_ns();
        let crops = match self.frame(node) {
            Some(after) => self.crops(&before, window, &after, window).await,
            None => None,
        };
        Done {
            outcome: if seen == Seen::Expected || changed {
                Outcome::Verified
            } else {
                Outcome::Unverified
            },
            times,
            crops,
            count: 0,
            reason: None,
        }
    }

    /// The frame the capture holds once an export sampled at or after
    /// `sample_ns` has been copied (or the newest within a short wait).
    async fn settled(&self, node: u32, sample_ns: u64) -> Option<Arc<Frame>> {
        let end = Instant::now() + Duration::from_millis(100);
        loop {
            let frame = self.frame(node);
            let current = self
                .capture
                .stamp(node)
                .is_some_and(|s| s.sample_ns >= sample_ns);
            if current || Instant::now() >= end {
                return frame;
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
    /// surface still has the keyboard, its pixels changed and no other
    /// window's did.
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
            let end = Instant::now() + Duration::from_millis(600);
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
        let others: Vec<(u32, [i32; 4])> = open
            .iter()
            .filter(|w| w.id != surface)
            .filter_map(|w| Some((u32::try_from(w.output).ok()?, w.bounds)))
            .collect();
        let before: HashMap<u32, Arc<Frame>> = self
            .capture
            .nodes()
            .into_iter()
            .filter_map(|n| Some((n, self.frame(n)?)))
            .collect();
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
        let end = Instant::now() + EFFECT;
        let mut committed = false;
        while Instant::now() < end {
            let Some(fresh) = self
                .export(node, typed, Duration::from_millis(80), |s| s.commit != 0)
                .await
            else {
                continue;
            };
            times.fresh_ns = fresh.sample_ns;
            // Bind the receipt first: the lock must not outlive this line.
            let inspected = lock(&self.client).inspect_stamp(fresh);
            if let Ok(r) = inspected
                && r.text_serial != receipt.text_serial
                && r.keyboard == surface
            {
                committed = true;
                // One more export so the field has repainted for the crop.
                let _ = self
                    .export(node, fresh.sample_ns, Duration::from_millis(60), |_| true)
                    .await;
                break;
            }
        }
        // Where the change appeared, on plain views made after the text:
        // inside the bound surface, and nowhere in another window. Only a
        // paired export makes a new plain frame, so ask for one of every
        // output and wait for it.
        let mut after_frames: HashMap<u32, Arc<Frame>> = HashMap::new();
        if committed {
            self.sample_on(None);
            for n in self.capture.nodes() {
                if let Some(f) = self.plain_after(n, typed, Duration::from_millis(300)).await {
                    after_frames.insert(n, f);
                }
            }
        }
        times.verified_ns = now_ns();
        let after = after_frames
            .get(&node)
            .cloned()
            .or_else(|| self.frame(node));
        let inside = match (before.get(&node), &after, region) {
            (Some(b), Some(a), Some(r)) => differs(b, a, r, None) > 0,
            _ => false,
        };
        let elsewhere = others.iter().any(|(n, bounds)| {
            let (Some(b), Some(a)) = (before.get(n), after_frames.get(n).cloned()) else {
                return false;
            };
            let Some(rect) = a.stamp().and_then(|s| buffer_rect(&s, *bounds)) else {
                return false;
            };
            let skip = if *n == node { region } else { None };
            let area = (rect[2] * rect[3]) as usize;
            differs(b, &a, rect, skip) > (area / 400).max(64)
        });
        if elsewhere {
            debug(format_args!("type: another window changed too"));
        }
        let crops = match (before.get(&node), after, region) {
            (Some(b), Some(a), Some(r)) => self.crops(b, r, &a, r).await,
            _ => None,
        };
        Done {
            outcome: if committed && inside && !elsewhere {
                Outcome::Verified
            } else {
                Outcome::Unverified
            },
            times,
            crops,
            count: 0,
            reason: (committed && elsewhere).then_some(Reason::ChangedElsewhere),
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
        for (s, f) in live?.iter().filter(|(s, _)| s.output == stamp.output) {
            found.extend(super::super::capture::protected_rects(s, f));
        }
        found.extend(protect::bullet_rows(frame.pixels(), frame.size()[0], area));
        // The evidence's own OCR is reading this output anyway: give it a
        // moment before reading the crop a second time.
        let read = |d: &Self| {
            d.reader
                .snapshot(frame.node())
                .is_some_and(|s| s.coverage.text != TextCoverage::None)
        };
        let end = Instant::now() + Duration::from_millis(300);
        while !read(self) && Instant::now() < end {
            sleep(Duration::from_millis(10)).await;
        }
        if read(self) {
            found.extend(self.label_areas(frame.node()));
        } else {
            // Text around the crop is not read yet (a whole window repainted
            // after the press): read the crop's own words for a label that
            // names a secret. Unreadable is unclassified.
            let lines = super::super::perception::strip(frame.clone(), area).await?;
            let [w, h] = frame.size();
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
        for node in [before.node(), after.node()] {
            if !live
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

    /// The focused window, placed and checked in the scene on a fresh export.
    async fn place(&mut self, place: Placement) -> Done {
        let mut times = Times::default();
        let Some(before) = self.windows().await else {
            return Done::refused(Outcome::Changed);
        };
        let Some(window) = before.iter().find(|w| w.id != 0 && w.focused) else {
            return Done::refused(Outcome::Refused);
        };
        let outputs: Vec<&Window> = before.iter().filter(|w| w.id == 0).collect();
        let Ok(node) = u32::try_from(window.output) else {
            return Done::refused(Outcome::Unavailable);
        };
        let Some(stamp) = self.export(node, 0, HOVER, |s| s.commit != 0).await else {
            return Done::refused(Outcome::Unavailable);
        };
        times.evidence_ns = stamp.sample_ns;
        let before_frame = self.frame(node);
        times.permit_ns = now_ns();
        let id = window.id;
        match self
            .submit(
                node,
                stamp.sample_ns.saturating_sub(1),
                |_| true,
                |c| c.window(Some(id), place.op()),
            )
            .await
        {
            Ok(_) => times.input_ns = now_ns(),
            Err(Failure::Uncertain) => return uncertain(times),
            Err(_) => return Done::refused(Outcome::Changed),
        }
        let sent = times.input_ns;
        let end = Instant::now() + EFFECT;
        let mut placed = false;
        let mut after_node = node;
        let mut moved_to = window.bounds;
        while Instant::now() < end && !placed {
            let Some(fresh) = self
                .export(node, sent, Duration::from_millis(80), |s| s.commit != 0)
                .await
            else {
                continue;
            };
            times.fresh_ns = fresh.sample_ns;
            let Ok(now) = lock(&self.client).windows_at(fresh) else {
                continue;
            };
            let Some(w) = now.iter().find(|w| w.id == window.id) else {
                break;
            };
            placed = placed_as(place, window, w, &outputs);
            after_node = u32::try_from(w.output).unwrap_or(node);
            moved_to = w.bounds;
        }
        times.verified_ns = now_ns();
        // The window's own rectangle on each side, so Jev compares the
        // window before and after rather than two whole outputs.
        let crops = match (before_frame, self.frame(after_node)) {
            (Some(b), Some(a)) => {
                let whole = |f: &Frame| [0, 0, f.size()[0], f.size()[1]];
                let own = |f: &Frame, bounds| {
                    f.stamp()
                        .and_then(|s| buffer_rect(&s, bounds))
                        .unwrap_or_else(|| whole(f))
                };
                let (rb, ra) = (own(&b, window.bounds), own(&a, moved_to));
                self.crops(&b, rb, &a, ra).await
            }
            _ => None,
        };
        Done {
            outcome: if placed {
                Outcome::Verified
            } else {
                Outcome::Unverified
            },
            times,
            crops,
            count: 0,
            reason: None,
        }
    }

    /// A trusted desktop entry chosen by its visible name, then a new
    /// window of it in the scene. A launch receipt alone proves nothing.
    async fn launch(&mut self, name: &str) -> Done {
        let mut times = Times::default();
        let Some(entry) = desktop_entry(name) else {
            return Done::refused(Outcome::Refused);
        };
        let Some(before) = self.windows().await else {
            return Done::refused(Outcome::Changed);
        };
        let known: Vec<u64> = before.iter().map(|w| w.id).collect();
        let surfaces = self.surfaces().await;
        let Some(node) = self.capture.nodes().first().copied() else {
            return Done::refused(Outcome::Unavailable);
        };
        let Some(stamp) = self.export(node, 0, HOVER, |s| s.commit != 0).await else {
            return Done::refused(Outcome::Unavailable);
        };
        times.evidence_ns = stamp.sample_ns;
        times.permit_ns = now_ns();
        match self
            .submit(
                node,
                stamp.sample_ns.saturating_sub(1),
                |_| true,
                |c| c.launch(Launch::Desktop(&entry)),
            )
            .await
        {
            Ok(_) => times.input_ns = now_ns(),
            Err(Failure::Uncertain) => return uncertain(times),
            Err(_) => return Done::refused(Outcome::Changed),
        }
        let sent = times.input_ns;
        let end = Instant::now() + Duration::from_secs(8);
        let mut opened = None;
        while Instant::now() < end && opened.is_none() {
            let Some(fresh) = self
                .export(node, sent, Duration::from_millis(100), |s| s.commit != 0)
                .await
            else {
                continue;
            };
            times.fresh_ns = fresh.sample_ns;
            if let Ok(now) = lock(&self.client).windows_at(fresh) {
                debug(format_args!(
                    "launch: {} new of {:?}",
                    now.iter().filter(|w| !known.contains(&w.id)).count(),
                    now.iter()
                        .map(|w| (w.id, w.output, w.minimized))
                        .collect::<Vec<_>>()
                ));
                opened = now
                    .into_iter()
                    .find(|w| w.id != 0 && w.output != 0 && !known.contains(&w.id));
            }
            if opened.is_none() {
                // A new top-level surface in Sway's scene is a new window
                // even before the window list shows it.
                let now = self.surfaces().await;
                if let Some(id) = now.iter().find(|id| !surfaces.contains(id)) {
                    debug(format_args!("launch: new surface {id}"));
                    opened = Some(Window {
                        id: *id,
                        output: 0,
                        focused: false,
                        minimized: false,
                        bounds: [0; 4],
                        output_name: String::new(),
                        app_id: String::new(),
                        title: String::new(),
                    });
                    break;
                }
                sleep(Duration::from_millis(20)).await;
            }
        }
        times.verified_ns = now_ns();
        let shown = opened.as_ref().and_then(|w| {
            let node = u32::try_from(w.output)
                .ok()
                .filter(|n| *n != 0)
                .or_else(|| self.capture.nodes().last().copied())?;
            let after = self.frame(node)?;
            let region = buffer_rect(&after.stamp()?, w.bounds).unwrap_or([
                0,
                0,
                after.size()[0],
                after.size()[1],
            ]);
            Some((after, region))
        });
        // No before crop of a window that did not exist: the output.
        let crops = match shown {
            Some((after, region)) => {
                let whole = [0, 0, after.size()[0], after.size()[1]];
                self.crops(&after, whole, &after, region).await
            }
            None => None,
        };
        Done {
            outcome: if opened.is_some() {
                Outcome::Verified
            } else {
                Outcome::Unverified
            },
            times,
            crops,
            count: 0,
            reason: None,
        }
    }

    /// Number every visible occurrence of the words on every output, from
    /// OCR of current exports, and check the pixels again before showing.
    async fn find(&mut self, words: &str) -> Done {
        let mut times = Times::default();
        let mut first = 1u32;
        let mut shown = 0u32;
        let mut indexes: HashMap<u32, Index> = HashMap::new();
        let start = now_ns();
        for node in self.capture.nodes() {
            let Some(mut search) = Search::new(words) else {
                return Done::refused(Outcome::Refused);
            };
            let Some(stamp) = self.export(node, start, HOVER, |s| s.commit != 0).await else {
                continue;
            };
            let Some(frame) = self.frame(node) else {
                continue;
            };
            times.evidence_ns = times.evidence_ns.max(stamp.sample_ns);
            let index = indexes.entry(node).or_default();
            if index.update(frame.clone()).await.is_none() {
                continue;
            }
            let Some(lines) = index.lines(&frame) else {
                continue;
            };
            let Ok(hits) = search.page(frame.stamp().unwrap_or(stamp), lines) else {
                debug(format_args!("find: page refused on output {node}"));
                continue;
            };
            debug(format_args!(
                "find: {} lines, {} hits on output {node}",
                lines.len(),
                hits.len()
            ));
            if hits.is_empty() {
                continue;
            }
            // Compare pixels again: the export the marks go on must equal
            // the one that was read.
            // Only the marked text matters: a caret blinking elsewhere does not.
            let Some(now) = self.frame(node) else {
                continue;
            };
            if !Arc::ptr_eq(&now, &frame)
                && now
                    .changed_since(&frame)
                    .is_some_and(|c| hits.iter().any(|h| overlaps(c, h.rect)))
            {
                continue;
            }
            if times.permit_ns == 0 {
                times.permit_ns = now_ns();
            }
            let Ok(first_number) = u8::try_from(first) else {
                break;
            };
            let read = frame.stamp().map_or(0, |s| s.sample_ns.saturating_sub(1));
            match self
                .submit(node, read, |_| true, |c| c.show_matches(first_number, hits))
                .await
            {
                Ok(_) => {
                    times.input_ns = now_ns();
                    shown += hits.len() as u32;
                    first += hits.len() as u32;
                }
                Err(Failure::Uncertain) => return uncertain(times),
                Err(e) => {
                    debug(format_args!("find: marks refused {e:?}"));
                    return Done::refused(Outcome::Changed);
                }
            }
        }
        times.verified_ns = now_ns();
        Done {
            outcome: if shown > 0 {
                Outcome::Verified
            } else {
                Outcome::Unverified
            },
            times,
            crops: None,
            count: shown,
            reason: None,
        }
    }
}

/// A diagnostic line for a disposable session: kinds and numbers only.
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
fn differs(before: &Frame, after: &Frame, rect: [u32; 4], skip: Option<[u32; 4]>) -> usize {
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
            if skip.is_some_and(|[sx, sy, sw, sh]| {
                col >= sx && col < sx + sw && row >= sy && row < sy + sh
            }) {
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

fn placed_as(place: Placement, old: &Window, new: &Window, outputs: &[&Window]) -> bool {
    let Some(out) = outputs.iter().find(|o| o.output == old.output) else {
        return false;
    };
    let [ox, oy, ow, oh] = out.bounds;
    let [x, y, w, h] = new.bounds;
    let near = |a: i32, b: i32| (a - b).abs() <= 2;
    // The panel reserves the top of each output; halves sit below it.
    let half = |left: bool| {
        new.output == old.output
            && near(w, ow / 2)
            && near(x, if left { ox } else { ox + ow / 2 })
            && y >= oy
            && y + h <= oy + oh
            && h >= oh / 2
    };
    match place {
        Placement::Left => half(true),
        Placement::Right => half(false),
        Placement::OtherMonitor => new.output != 0 && new.output != old.output,
        Placement::Full => new.output == old.output && near(w, ow) && h >= oh * 9 / 10,
        Placement::Front => new.focused,
        Placement::Minimize => new.minimized,
        Placement::TopLeft
        | Placement::TopRight
        | Placement::BottomLeft
        | Placement::BottomRight => new.output == old.output && near(w, ow / 2) && h < oh * 6 / 10,
    }
}

/// A visible desktop entry whose Name is exactly the spoken name, from the
/// session's own data directories. A unique match only.
fn desktop_entry(name: &str) -> Option<String> {
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("XDG_DATA_HOME") {
        dirs.push(std::path::PathBuf::from(home));
    }
    for d in std::env::var("XDG_DATA_DIRS")
        .unwrap_or_else(|_| "/usr/local/share:/usr/share".into())
        .split(':')
        .filter(|d| !d.is_empty())
    {
        dirs.push(d.into());
    }
    desktop_entry_in(&dirs, name)
}

fn desktop_entry_in(dirs: &[std::path::PathBuf], name: &str) -> Option<String> {
    let wanted = name.trim().to_lowercase();
    let mut found = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir.join("applications")) else {
            continue;
        };
        for entry in entries.flatten().take(2000) {
            let file = entry.file_name().to_string_lossy().into_owned();
            if !file.ends_with(".desktop") || found.iter().any(|(f, _)| *f == file) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            if text.len() > 64 * 1024 {
                continue;
            }
            let mut in_entry = false;
            let mut visible = true;
            let mut title = None;
            for line in text.lines() {
                let line = line.trim();
                if line.starts_with('[') {
                    in_entry = line == "[Desktop Entry]";
                    continue;
                }
                if !in_entry {
                    continue;
                }
                if let Some(v) = line.strip_prefix("Name=") {
                    title.get_or_insert(v.trim().to_lowercase());
                } else if line == "NoDisplay=true" || line == "Hidden=true" {
                    visible = false;
                }
            }
            if visible && title.as_deref() == Some(wanted.as_str()) {
                found.push((file, ()));
            }
        }
    }
    (found.len() == 1).then(|| found.remove(0).0)
}

/// The whole plain view (what evidence and OCR read) as a PNG, for a
/// disposable session's debugging and the failure ledger only.
///
/// Protected rectangles are painted over first: what the compositor
/// reported, rows of bullets, and the fields of labels naming a secret, so
/// no protected pixels reach the ledger.
fn plain_png(frame: &Frame, labelled: &[[u32; 4]]) -> Option<Vec<u8>> {
    let [w, h] = frame.size();
    let mut pixels = frame.pixels().to_vec();
    let mut masks: Vec<[u32; 4]> = frame.protected().to_vec();
    masks.extend(protect::bullet_rows(frame.pixels(), w, [0, 0, w, h]));
    masks.extend_from_slice(labelled);
    paint(&mut pixels, w, h, &masks);
    png_of(&pixels, w, [0, 0, w, h], 1)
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
fn png_of(pixels: &[u8], width: u32, [x, y, w, h]: [u32; 4], step: u32) -> Option<Vec<u8>> {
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

    fn decode(png_bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        (info.width, info.height, buf[..info.buffer_size()].to_vec())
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

    fn window(id: u64, output: u64, bounds: [i32; 4]) -> Window {
        Window {
            id,
            output,
            focused: true,
            minimized: false,
            bounds,
            output_name: String::new(),
            app_id: String::new(),
            title: String::new(),
        }
    }

    #[test]
    fn placement_is_judged_in_the_scene() {
        let outputs = [
            window(0, 3, [0, 0, 800, 600]),
            window(0, 4, [800, 0, 800, 600]),
        ];
        let outputs: Vec<&Window> = outputs.iter().collect();
        let old = window(7, 3, [90, 90, 620, 420]);
        for (place, new, expected) in [
            (Placement::Left, [0, 28, 400, 572], true),
            (Placement::Left, [400, 28, 400, 572], false),
            (Placement::Right, [400, 28, 400, 572], true),
            (Placement::Full, [0, 28, 800, 572], true),
            (Placement::TopLeft, [0, 28, 400, 286], true),
            (Placement::Left, [90, 90, 620, 420], false),
        ] {
            let moved = window(7, 3, new);
            assert_eq!(
                placed_as(place, &old, &moved, &outputs),
                expected,
                "{place:?} {new:?}"
            );
        }
        assert!(placed_as(
            Placement::OtherMonitor,
            &old,
            &window(7, 4, [850, 90, 620, 420]),
            &outputs
        ));
        assert!(!placed_as(
            Placement::OtherMonitor,
            &old,
            &window(7, 3, [90, 90, 620, 420]),
            &outputs
        ));
        assert!(
            !placed_as(
                Placement::OtherMonitor,
                &old,
                &window(7, 0, [0; 4]),
                &outputs
            ),
            "hidden"
        );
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

    #[test]
    fn desktop_entries_match_one_visible_name_exactly() {
        let tmp = tempfile::tempdir().unwrap();
        let apps = tmp.path().join("applications");
        std::fs::create_dir_all(&apps).unwrap();
        for (file, body) in [
            (
                "calculator.desktop",
                "[Desktop Entry]\nName=Calculator\nType=Application\n",
            ),
            (
                "hidden.desktop",
                "[Desktop Entry]\nName=Hidden\nNoDisplay=true\n",
            ),
            ("a.desktop", "[Desktop Entry]\nName=Twin\n"),
            ("b.desktop", "[Desktop Entry]\nName=Twin\n"),
            (
                "action.desktop",
                "[Desktop Entry]\nName=Files\n[Desktop Action new]\nName=Calc\n",
            ),
        ] {
            std::fs::write(apps.join(file), body).unwrap();
        }
        let dirs = [tmp.path().to_path_buf()];
        for (said, expected) in [
            ("calculator", Some("calculator.desktop")),
            ("Calculator", Some("calculator.desktop")),
            ("hidden", None),
            ("twin", None),
            ("calc", None),
            ("files", Some("action.desktop")),
        ] {
            assert_eq!(
                desktop_entry_in(&dirs, said).as_deref(),
                expected,
                "said {said:?}"
            );
        }
    }
}
