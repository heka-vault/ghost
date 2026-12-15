//! Generated frame sequences for the evidence map. No live session, no
//! accessibility bus, no Tesseract: a stand-in OCR job returns the fixture's
//! own text after a fixed delay so staleness, not reading, is under test.
//!
//! Time is simulated in microseconds. The map's own processing cost is real
//! and measured, and a query made while a frame is being consumed is
//! answered as the worker would answer it: behind.

// The benchmark binary under tools/desktop-access/evidence uses the parts the
// unit tests leave out.
#![allow(dead_code)]

use std::sync::Arc;
use std::time::Instant;

/// The processing cost charged per consumed frame under test, near the
/// measured median on the reference workstation.
const TEST_COST_MS: f64 = 1.0;

use super::map::{
    Arrival, Expect, Layout, Map, Mark, Pixels, Pointer, PointerReading, Seen, TextIn, Ticket,
    Verdict, Why, Words,
};
use super::shapes::{self, Kind, Shape};
use super::tiles::{self, Grid, Rect};

pub struct Img {
    pub width: u32,
    pub height: u32,
    pub px: Vec<u8>,
}

impl Pixels for Img {
    fn pixels(&self) -> &[u8] {
        &self.px
    }
    fn size(&self) -> [u32; 2] {
        [self.width, self.height]
    }
}

#[derive(Clone)]
pub struct Screen {
    pub node: u32,
    /// Logical stage rectangle.
    pub stage: [i32; 4],
    pub scale: u32,
    pub bg: [u8; 3],
    pub generation: u64,
}

#[derive(Clone)]
pub struct Button {
    pub name: u32,
    pub screen: usize,
    /// Logical, screen-local. Width follows the label.
    pub at: [i32; 2],
    pub fill: [u8; 3],
    pub ink: [u8; 3],
    pub label: String,
}

#[derive(Clone)]
pub struct Caption {
    pub screen: usize,
    pub at: [i32; 2],
    pub ink: [u8; 3],
    pub text: String,
}

#[derive(Clone)]
pub struct Menu {
    pub screen: usize,
    pub at: [i32; 2],
    pub fill: [u8; 3],
    pub ink: [u8; 3],
    pub items: Vec<String>,
}

#[derive(Clone)]
pub struct World {
    pub screens: Vec<Screen>,
    pub buttons: Vec<Button>,
    pub captions: Vec<Caption>,
    pub menus: Vec<Menu>,
    /// Screen and logical screen-local hotspot.
    pub cursor: Option<(usize, [i32; 2])>,
    /// Burn the cursor into the image instead of sending metadata.
    pub embed_cursor: bool,
}

const CELL: i32 = 2;
const GLYPH_W: i32 = 5 * CELL;
const GLYPH_H: i32 = 7 * CELL;
const ADVANCE: i32 = GLYPH_W + 2;
const SPACE: i32 = 8;
const BUTTON_H: i32 = 28;
const PAD_X: i32 = 12;
const ITEM_H: i32 = 26;

/// A connected glyph: a full stem plus a run from it on each row.
fn glyph(c: char) -> [u8; 7] {
    let mut h = (c as u32).wrapping_mul(2_654_435_761) ^ 0x9e37;
    let mut rows = [0u8; 7];
    for row in &mut rows {
        h ^= h << 13;
        h ^= h >> 17;
        h ^= h << 5;
        *row = (h % 5) as u8;
    }
    rows
}

fn text_width(text: &str) -> i32 {
    text.chars()
        .map(|c| if c == ' ' { SPACE } else { ADVANCE })
        .sum::<i32>()
        - if text.is_empty() { 0 } else { 2 }
}

impl Button {
    pub fn rect(&self) -> [i32; 4] {
        [
            self.at[0],
            self.at[1],
            text_width(&self.label) + 2 * PAD_X,
            BUTTON_H,
        ]
    }
}

impl Menu {
    pub fn rect(&self) -> [i32; 4] {
        let w = self.items.iter().map(|t| text_width(t)).max().unwrap_or(0) + 2 * PAD_X;
        [
            self.at[0],
            self.at[1],
            w.max(120),
            ITEM_H * self.items.len() as i32 + 16,
        ]
    }
}

pub struct TruthButton {
    pub name: u32,
    pub node: u32,
    pub px: Rect,
    pub stage: [f64; 4],
    pub label: String,
}

pub struct TruthText {
    pub px: Rect,
    pub text: String,
}

pub struct Rendered {
    pub img: Img,
    pub buttons: Vec<TruthButton>,
    pub texts: Vec<TruthText>,
}

struct Canvas {
    img: Img,
    scale: i32,
}

impl Canvas {
    fn fill(&mut self, [x, y, w, h]: [i32; 4], c: [u8; 3]) {
        let s = self.scale;
        let (w_px, h_px) = (self.img.width as i32, self.img.height as i32);
        for py in (y * s).max(0)..((y + h) * s).min(h_px) {
            for px in (x * s).max(0)..((x + w) * s).min(w_px) {
                let i = (py as usize * w_px as usize + px as usize) * 4;
                // BGRx
                self.img.px[i..i + 4].copy_from_slice(&[c[2], c[1], c[0], 255]);
            }
        }
    }

    /// Draw text; returns its pixel bounding box.
    fn text(&mut self, [x, y]: [i32; 2], text: &str, ink: [u8; 3]) -> Option<Rect> {
        let mut cx = x;
        let mut bbox: Option<[i32; 4]> = None;
        for c in text.chars() {
            if c == ' ' {
                cx += SPACE;
                continue;
            }
            for (row, &run) in glyph(c).iter().enumerate() {
                let r = [cx, y + row as i32 * CELL, CELL * (1 + i32::from(run)), CELL];
                self.fill(r, ink);
                bbox = Some(bbox.map_or(r, |b| {
                    let l = b[0].min(r[0]);
                    let t = b[1].min(r[1]);
                    [
                        l,
                        t,
                        (b[0] + b[2]).max(r[0] + r[2]) - l,
                        (b[1] + b[3]).max(r[1] + r[3]) - t,
                    ]
                }));
            }
            cx += ADVANCE;
        }
        bbox.map(|[x, y, w, h]| {
            let s = self.scale;
            [
                (x * s) as u32,
                (y * s) as u32,
                (w * s) as u32,
                (h * s) as u32,
            ]
        })
    }
}

fn overlap([x, y, w, h]: [i32; 4], [a, b, c, d]: [i32; 4]) -> bool {
    x < a + c && a < x + w && y < b + d && b < y + h
}

const CURSOR: [i32; 4] = [0, 0, 8, 12];

pub fn render(world: &World, screen: usize) -> Rendered {
    let s = &world.screens[screen];
    let scale = s.scale as i32;
    let (w, h) = ((s.stage[2] * scale) as u32, (s.stage[3] * scale) as u32);
    let mut canvas = Canvas {
        img: Img {
            width: w,
            height: h,
            px: vec![0; (w * h * 4) as usize],
        },
        scale,
    };
    canvas.fill([0, 0, s.stage[2], s.stage[3]], s.bg);
    let mut texts = Vec::new();
    for c in world.captions.iter().filter(|c| c.screen == screen) {
        if let Some(px) = canvas.text(c.at, &c.text, c.ink) {
            texts.push((c.at, px, c.text.clone()));
        }
    }
    let mut buttons = Vec::new();
    for b in world.buttons.iter().filter(|b| b.screen == screen) {
        let r = b.rect();
        canvas.fill(r, b.fill);
        let label = canvas.text(
            [r[0] + PAD_X, r[1] + (BUTTON_H - GLYPH_H) / 2],
            &b.label,
            b.ink,
        );
        buttons.push((r, b, label));
    }
    let mut covers: Vec<[i32; 4]> = Vec::new();
    for m in world.menus.iter().filter(|m| m.screen == screen) {
        let r = m.rect();
        canvas.fill(r, m.fill);
        for (i, item) in m.items.iter().enumerate() {
            let at = [
                r[0] + PAD_X,
                r[1] + 8 + ITEM_H * i as i32 + (ITEM_H - GLYPH_H) / 2,
            ];
            if let Some(px) = canvas.text(at, item, m.ink) {
                texts.push((at, px, item.clone()));
            }
        }
        covers.push(r);
    }
    if let Some((cs, [x, y])) = world.cursor
        && cs == screen
        && world.embed_cursor
    {
        let r = [x, y, CURSOR[2], CURSOR[3]];
        canvas.fill(r, [10, 10, 10]);
        covers.push(r);
    }
    let truth_buttons = buttons
        .into_iter()
        .filter(|(r, _, _)| !covers.iter().any(|c| overlap(*r, *c)))
        .map(|(r, b, _)| TruthButton {
            name: b.name,
            node: s.node,
            px: [
                (r[0] * scale) as u32,
                (r[1] * scale) as u32,
                (r[2] * scale) as u32,
                (r[3] * scale) as u32,
            ],
            stage: [
                f64::from(s.stage[0] + r[0]),
                f64::from(s.stage[1] + r[1]),
                f64::from(r[2]),
                f64::from(r[3]),
            ],
            label: b.label.clone(),
        })
        .collect();
    // Captions under a menu are not visible text.
    let mut truth_texts: Vec<TruthText> = texts
        .into_iter()
        .filter(|(at, px, _)| {
            let logical = [at[0], at[1], (px[2] as i32) / scale, GLYPH_H];
            !covers
                .iter()
                .any(|c| overlap(logical, *c) && !contains_i(*c, logical))
        })
        .map(|(_, px, text)| TruthText { px, text })
        .collect();
    for b in world.buttons.iter().filter(|b| b.screen == screen) {
        let r = b.rect();
        if covers.iter().any(|c| overlap(r, *c)) {
            continue;
        }
        let at = [r[0] + PAD_X, r[1] + (BUTTON_H - GLYPH_H) / 2];
        let px = [
            (at[0] * scale) as u32,
            (at[1] * scale) as u32,
            (text_width(&b.label) * scale) as u32,
            (GLYPH_H * scale) as u32,
        ];
        truth_texts.push(TruthText {
            px,
            text: b.label.clone(),
        });
    }
    Rendered {
        img: canvas.img,
        buttons: truth_buttons,
        texts: truth_texts,
    }
}

fn contains_i([x, y, w, h]: [i32; 4], [a, b, c, d]: [i32; 4]) -> bool {
    a >= x && b >= y && a + c <= x + w && b + d <= y + h
}

pub fn layout(s: &Screen) -> Layout {
    Layout {
        stage: s.stage,
        transform: 0,
    }
}

/// Two monitors at different scales, distinct and duplicate controls.
pub fn desk() -> World {
    let bg = [246, 246, 244];
    World {
        screens: vec![
            Screen {
                node: 41,
                stage: [0, 0, 1280, 720],
                scale: 1,
                bg,
                generation: 1,
            },
            Screen {
                node: 42,
                stage: [1280, 0, 960, 540],
                scale: 2,
                bg,
                generation: 1,
            },
        ],
        buttons: vec![
            button(1, 0, [40, 40], "Review draft"),
            button(2, 0, [260, 40], "Send"),
            button(3, 0, [40, 400], "Open file"),
            button(4, 1, [40, 40], "Review"),
            button(5, 1, [300, 200], "Send"),
            button(6, 1, [40, 420], "Close"),
        ],
        captions: vec![
            caption(0, [40, 120], "Inbox has three new messages"),
            caption(0, [40, 160], "Draft saved at noon"),
            caption(1, [40, 120], "Thread one"),
        ],
        menus: Vec::new(),
        cursor: Some((0, [600, 300])),
        embed_cursor: false,
    }
}

pub fn button(name: u32, screen: usize, at: [i32; 2], label: &str) -> Button {
    Button {
        name,
        screen,
        at,
        fill: [52, 101, 164],
        ink: [255, 255, 255],
        label: label.into(),
    }
}

pub fn caption(screen: usize, at: [i32; 2], text: &str) -> Caption {
    Caption {
        screen,
        at,
        ink: [30, 30, 30],
        text: text.into(),
    }
}

pub fn menu(screen: usize, at: [i32; 2], items: &[&str]) -> Menu {
    Menu {
        screen,
        at,
        fill: [255, 255, 255],
        ink: [20, 20, 20],
        items: items.iter().map(|s| (*s).into()).collect(),
    }
}

type Step = Box<dyn Fn(&mut World)>;

pub struct Script {
    pub name: &'static str,
    pub world: World,
    pub duration_us: i64,
    /// Mutations at times. Each one damages the screens it touches.
    pub steps: Vec<(i64, Step)>,
    /// Buffers the consumer skips (it dequeues a newer one). Damage on the
    /// kept buffer then misses the skipped buffer's change.
    pub skip: Vec<i64>,
    /// Ask the producer for a fresh frame when a query finds the screen quiet.
    pub refresh: bool,
    /// Pointer metadata updates every this many microseconds (0: none).
    pub pointer_every_us: i64,
}

#[derive(Default, Debug, Clone)]
pub struct Report {
    pub name: &'static str,
    pub frames: usize,
    pub consumed: usize,
    pub abandoned: usize,
    pub queries: usize,
    pub current: usize,
    pub stale: usize,
    pub wrong_mapping: usize,
    pub divergent: usize,
    pub bg_divergent: usize,
    pub undelivered_exposure: usize,
    pub damage_would_miss: usize,
    pub refused: [usize; 8],
    pub refuse_idle_ms: Vec<f64>,
    pub usable_again_ms: Vec<f64>,
    pub ages_ms: Vec<f64>,
    pub cost_ms: Vec<f64>,
    pub coverage_hits: usize,
    pub coverage_of: usize,
    pub text_attached: usize,
    pub text_stale: usize,
    pub ocr_dropped: usize,
    pub pointer_fresh: usize,
    pub pointer_stale: usize,
    pub pointer_unknown: usize,
    pub effects: [usize; 4],
    pub peak_bytes: usize,
}

fn why_index(w: Why) -> usize {
    match w {
        Why::Closed => 0,
        Why::Epoch => 1,
        Why::Gone => 2,
        Why::Behind => 3,
        Why::Quiet => 4,
        Why::Context => 5,
        Why::Duplicates => 6,
        Why::Overflow => 7,
    }
}

pub const WHY_NAMES: [&str; 8] = [
    "closed",
    "epoch",
    "gone",
    "behind",
    "quiet",
    "context",
    "duplicates",
    "overflow",
];

struct Delivered {
    mark: Mark,
    truth: Vec<Shape>,
    rendered: Rendered,
}

struct Ocr {
    node: u32,
    made: Mark,
    done_at: i64,
    texts: Vec<TruthText>,
}

const QUERY_US: i64 = 4_000;
const FRAME_US: i64 = 16_667;
const OCR_US: i64 = 120_000;
const REFRESH_US: i64 = FRAME_US;

/// Run one script. Every query checks each usable candidate against pixel
/// truth from the newest delivered frame, and the mapping against the
/// fixture's logical rectangles.
pub fn run(mut script: Script) -> Report {
    let mut report = Report {
        name: script.name,
        ..Report::default()
    };
    let screens = script.world.screens.len();
    let mut map: Map<Img> = Map::default();
    let mut seq = vec![0u64; screens];
    let mut delivered: Vec<Option<Delivered>> = (0..screens).map(|_| None).collect();
    let mut previous_buffer: Vec<Option<Img>> = (0..screens).map(|_| None).collect();
    let mut pending: Vec<Option<(Arrival<Img>, Vec<Shape>)>> = (0..screens).map(|_| None).collect();
    let mut dirty = vec![true; screens];
    let mut last_frame = vec![-FRAME_US; screens];
    let mut busy_until = 0i64;
    let mut refresh_at: Vec<Option<i64>> = vec![None; screens];
    let mut quiet_since: Vec<Option<i64>> = vec![None; screens];
    let mut refused_at: Vec<Option<i64>> = vec![None; screens];
    let mut tickets: Vec<Ticket> = Vec::new();
    let mut effect = None;
    let mut ocr: Option<Ocr> = None;
    let mut last_pointer = 0i64;
    let mut gap = vec![false; screens];
    let mut step_index = 0;
    script.steps.sort_by_key(|(t, _)| *t);
    let mut t = 0i64;
    while t <= script.duration_us {
        // World changes.
        while step_index < script.steps.len() && script.steps[step_index].0 <= t {
            let before = script.world.clone();
            (script.steps[step_index].1)(&mut script.world);
            for (i, d) in dirty.iter_mut().enumerate() {
                *d |= render_differs(&before, &script.world, i);
            }
            step_index += 1;
        }
        // The producer: damage-driven, at most one buffer per frame period.
        for i in 0..screens {
            let forced = refresh_at[i].is_some_and(|r| r <= t);
            if (dirty[i] && t - last_frame[i] >= FRAME_US) || forced {
                refresh_at[i] = None;
                dirty[i] = false;
                last_frame[i] = t;
                seq[i] += 1;
                let s = script.world.screens[i].clone();
                let rendered = render(&script.world, i);
                let skipped = script.skip.iter().any(|&k| k <= t && t - k < FRAME_US);
                if skipped {
                    // Produced, damage lost: the consumer will keep a later one.
                    previous_buffer[i] = Some(Img {
                        width: rendered.img.width,
                        height: rendered.img.height,
                        px: rendered.img.px.clone(),
                    });
                    gap[i] = true;
                    dirty[i] = true;
                    continue;
                }
                report.frames += 1;
                let mark = Mark {
                    generation: s.generation,
                    sequence: seq[i],
                    pts: t * 1000,
                };
                // Per-buffer damage against the previous *buffer*, as a
                // producer reports it, which may not be the one consumed.
                let damage = previous_buffer[i]
                    .as_ref()
                    .filter(|p| p.size() == rendered.img.size())
                    .map(|p| changed_rects(p, &rendered.img));
                previous_buffer[i] = Some(Img {
                    width: rendered.img.width,
                    height: rendered.img.height,
                    px: rendered.img.px.clone(),
                });
                let [w, h] = rendered.img.size();
                let bg = shapes::background(&rendered.img.px, w, h);
                let truth = shapes::detect(&rendered.img.px, w, h, [0, 0, w, h], bg).unwrap();
                let image = Arc::new(Img {
                    width: w,
                    height: h,
                    px: rendered.img.px.clone(),
                });
                delivered[i] = Some(Delivered {
                    mark,
                    truth: truth.clone(),
                    rendered,
                });
                pending[i] = Some((
                    Arrival {
                        node: s.node,
                        mark,
                        layout: layout(&s),
                        image,
                        damage,
                        gap: std::mem::take(&mut gap[i]),
                    },
                    truth,
                ));
            }
        }
        // Cursor metadata, independent of image buffers.
        if script.pointer_every_us > 0 && t - last_pointer >= script.pointer_every_us {
            last_pointer = t;
            if let Some((cs, [x, y])) = script.world.cursor
                && !script.world.embed_cursor
            {
                let s = &script.world.screens[cs];
                for (i, other) in script.world.screens.iter().enumerate() {
                    map.pointer(Pointer {
                        node: other.node,
                        generation: other.generation,
                        position: (i == cs).then_some([x * s.scale as i32, y * s.scale as i32]),
                        pts: t * 1000,
                    });
                }
            }
        }
        // The recorder: one frame at a time, latest only.
        if t >= busy_until {
            let mut clock = t;
            for i in 0..screens {
                let Some((arrival, truth)) = pending[i].take() else {
                    continue;
                };
                let node = arrival.node;
                // Ablation: what would trusting per-buffer damage have missed?
                if let (Some(damage), Some(prev)) = (&arrival.damage, map.image(node))
                    && prev.size() == arrival.image.size()
                {
                    let grid = Grid::new(arrival.image.width, arrival.image.height);
                    let d = tiles::diff(&grid, prev.pixels(), arrival.image.pixels(), damage);
                    report.damage_would_miss += d.outside_hint;
                }
                let start = Instant::now();
                let update = map.consume(arrival, &|| false);
                let cost = start.elapsed().as_secs_f64() * 1000.0;
                report.cost_ms.push(cost);
                // Under test the simulated clock advances by a fixed cost, so a
                // slow or loaded machine cannot change what the map answers. The
                // benchmark build charges the real cost.
                let charged = if cfg!(test) { TEST_COST_MS } else { cost };
                clock += (charged * 1000.0).ceil() as i64;
                busy_until = clock;
                match update {
                    Some(_) => report.consumed += 1,
                    None => report.abandoned += 1,
                }
                // Incremental result against a full rebuild of the same pixels.
                if let (Some((_, bg, shapes)), Some(d)) = (map.shapes(node), &delivered[i]) {
                    let [w, h] = d.rendered.img.size();
                    let again = shapes::detect(&d.rendered.img.px, w, h, [0, 0, w, h], bg).unwrap();
                    if again != shapes {
                        report.divergent += 1;
                    }
                    if truth != shapes {
                        report.bg_divergent += 1;
                    }
                }
            }
        }
        let behind = t < busy_until;
        // Stand-in OCR: one job, low priority, dropped once outdated.
        if let Some(job) = &ocr {
            if t >= job.done_at {
                let job = ocr.take().unwrap();
                let crop = map.bounds(job.node).unwrap_or([0, 0, 0, 0]);
                // Drop the whole result before parsing when nothing in it
                // can still be current.
                if job
                    .texts
                    .iter()
                    .any(|tx| map.ocr_wanted(job.node, job.made, tx.px))
                {
                    let lines = job
                        .texts
                        .into_iter()
                        .map(|tx| TextIn {
                            rect: tx.px,
                            words: Words(tx.text),
                            confidence: 90.0,
                        })
                        .collect();
                    report.text_attached += map.attach_text(job.node, job.made, crop, lines);
                } else {
                    report.ocr_dropped += 1;
                }
            }
        } else if !behind {
            for (s, d) in script.world.screens.iter().zip(&delivered) {
                let node = s.node;
                let Some(d) = d else { continue };
                if map.consumed(node) != Some(d.mark) {
                    continue;
                }
                let snap = map.snapshot(node, Some(d.mark), t * 1000);
                let whole = map.bounds(node).unwrap_or([0, 0, 0, 0]);
                if snap.is_some_and(|s| s.coverage.text != super::map::TextCoverage::Current)
                    && map.ocr_wanted(node, d.mark, whole)
                {
                    ocr = Some(Ocr {
                        node,
                        made: d.mark,
                        done_at: t + OCR_US,
                        texts: d
                            .rendered
                            .texts
                            .iter()
                            .map(|tx| TruthText {
                                px: tx.px,
                                text: tx.text.clone(),
                            })
                            .collect(),
                    });
                    break;
                }
            }
        }
        // Queries from the decision layer and the pointer owner.
        if t % QUERY_US == 0 {
            report.peak_bytes = report
                .peak_bytes
                .max(map.bytes() + map.images().map(|i| i.px.len()).sum::<usize>());
            for i in 0..screens {
                let s = script.world.screens[i].clone();
                let Some(d) = &delivered[i] else { continue };
                report.queries += 1;
                let now = t * 1000;
                let latest = Some(d.mark);
                // Pointer.
                match map.read_pointer(s.node, now) {
                    PointerReading::Fresh { .. } | PointerReading::Elsewhere => {
                        report.pointer_fresh += 1
                    }
                    PointerReading::Stale { .. } => report.pointer_stale += 1,
                    PointerReading::Unknown => report.pointer_unknown += 1,
                }
                let snap = if behind {
                    None
                } else {
                    map.snapshot(s.node, latest, now)
                };
                let usable = match &snap {
                    None => Err(Why::Behind),
                    Some(snap) => snap.usable,
                };
                match usable {
                    Err(why) => {
                        report.refused[why_index(why)] += 1;
                        if why == Why::Quiet {
                            if refused_at[i].is_none() {
                                refused_at[i] = Some(t);
                                report
                                    .refuse_idle_ms
                                    .push((t - d.mark.pts / 1000) as f64 / 1000.0);
                            }
                            if script.refresh && refresh_at[i].is_none() {
                                refresh_at[i] = Some(t + REFRESH_US);
                                quiet_since[i] = Some(t);
                            }
                        }
                    }
                    Ok(()) => {
                        refused_at[i] = None;
                        if let Some(q) = quiet_since[i].take() {
                            report.usable_again_ms.push((t - q) as f64 / 1000.0);
                        }
                    }
                }
                let Some(snap) = snap else { continue };
                if snap.usable.is_err() {
                    continue;
                }
                // Coverage: fixture buttons offered as usable controls.
                for b in &d.rendered.buttons {
                    report.coverage_of += 1;
                    if snap
                        .candidates
                        .iter()
                        .any(|c| c.kind == Kind::Control && c.rect == b.px)
                    {
                        report.coverage_hits += 1;
                    }
                }
                // Every word offered must be what the delivered frame shows there.
                for c in &snap.candidates {
                    if let Some(words) = &c.words
                        && !d
                            .rendered
                            .texts
                            .iter()
                            .any(|tx| tiles::contains(c.rect, tx.px) && words.0.contains(&tx.text))
                    {
                        report.text_stale += 1;
                    }
                }
                let truth_now = render(&script.world, i);
                for c in snap.candidates.iter().filter(|c| c.kind == Kind::Control) {
                    report.current += 1;
                    report.ages_ms.push(snap.age_ns as f64 / 1e6);
                    check(
                        &mut report,
                        c.ticket,
                        c.rect,
                        c.stage,
                        &d.truth,
                        &d.rendered,
                        s.node,
                    );
                    if !truth_now.buttons.iter().any(|b| b.px == c.rect)
                        && d.rendered.buttons.iter().any(|b| b.px == c.rect)
                    {
                        report.undelivered_exposure += 1;
                    }
                }
                // Hold a few tickets across frames like the pointer owner.
                if t % 48_000 == 0 {
                    tickets.retain(|tk| tk.node != s.node);
                    tickets.extend(
                        snap.candidates
                            .iter()
                            .filter(|c| c.kind == Kind::Control)
                            .take(3)
                            .map(|c| c.ticket),
                    );
                    if effect.is_none()
                        && let Some(c) = snap.candidates.iter().find(|c| c.kind == Kind::Control)
                    {
                        effect = map.prepare(&c.ticket, Expect::Press);
                    }
                }
            }
            for tk in &tickets {
                let i = script.world.screens.iter().position(|s| s.node == tk.node);
                let Some(d) = i.and_then(|i| delivered[i].as_ref()) else {
                    continue;
                };
                let verdict = if behind {
                    Verdict::Refresh(Why::Behind)
                } else {
                    map.still(tk, Some(d.mark), t * 1000)
                };
                match verdict {
                    Verdict::Current { rect, .. } => {
                        report.current += 1;
                        check(&mut report, *tk, rect, None, &d.truth, &d.rendered, tk.node);
                    }
                    Verdict::Refresh(w) | Verdict::Refuse(w) => report.refused[why_index(w)] += 1,
                }
            }
            if let Some(e) = &effect
                && let Some(d) = script
                    .world
                    .screens
                    .iter()
                    .position(|s| s.node == e.ticket.node)
                    .and_then(|i| delivered[i].as_ref())
                && !behind
            {
                let seen = map.effect(e, Some(d.mark), t * 1000);
                report.effects[match seen {
                    Seen::Expected => 0,
                    Seen::Unchanged => 1,
                    Seen::Conflict => 2,
                    Seen::Unknown(_) => 3,
                }] += 1;
            }
        }
        t += 1_000;
    }
    report
}

/// A usable control must exist with the same rectangle and pixels in the
/// newest delivered frame, and project inside the fixture's button.
fn check(
    report: &mut Report,
    ticket: Ticket,
    rect: Rect,
    stage: Option<[f64; 4]>,
    truth: &[Shape],
    rendered: &Rendered,
    node: u32,
) {
    let _ = ticket;
    let found = truth
        .iter()
        .any(|s| s.kind == Kind::Control && s.rect == rect);
    if !found {
        report.stale += 1;
        return;
    }
    if let Some(b) = rendered.buttons.iter().find(|b| b.px == rect) {
        if b.node != node {
            report.wrong_mapping += 1;
        }
        if let Some([x, y, w, h]) = stage {
            let [bx, by, bw, bh] = b.stage;
            let eps = 1e-9;
            if x < bx - eps || y < by - eps || x + w > bx + bw + eps || y + h > by + bh + eps {
                report.wrong_mapping += 1;
            }
        }
    }
}

fn render_differs(a: &World, b: &World, screen: usize) -> bool {
    let x = render(a, screen);
    let y = render(b, screen);
    x.img.size() != y.img.size() || x.img.px != y.img.px
}

fn changed_rects(old: &Img, new: &Img) -> Vec<Rect> {
    let grid = Grid::new(new.width, new.height);
    let d = tiles::diff(&grid, &old.px, &new.px, &[]);
    d.changed.iter().map(|t| grid.rect(t)).collect()
}

/// The scripts the evidence document reports.
pub fn scripts() -> Vec<Script> {
    let mut out = Vec::new();

    out.push(Script {
        name: "two scales, quiet",
        world: desk(),
        duration_us: 600_000,
        steps: vec![(
            100_000,
            Box::new(|w: &mut World| w.buttons[1].label = "Sent".into()),
        )],
        skip: Vec::new(),
        refresh: false,
        pointer_every_us: 0,
    });

    out.push(Script {
        name: "quiet, fresh sample on request",
        world: desk(),
        duration_us: 600_000,
        steps: vec![(
            100_000,
            Box::new(|w: &mut World| w.buttons[1].label = "Sent".into()),
        )],
        skip: Vec::new(),
        refresh: true,
        pointer_every_us: 0,
    });

    let mut steps: Vec<(i64, Step)> = Vec::new();
    for k in 0..20 {
        steps.push((
            20_000 + k * 20_000,
            Box::new(move |w: &mut World| w.buttons[4].at[0] = 300 - 8 * (k as i32 + 1)),
        ));
    }
    let mut dup = desk();
    dup.buttons[4].label = "Review".into();
    out.push(Script {
        name: "moving duplicate",
        world: dup,
        duration_us: 500_000,
        steps,
        skip: Vec::new(),
        refresh: true,
        pointer_every_us: 0,
    });

    out.push(Script {
        name: "menu over a control",
        world: desk(),
        duration_us: 500_000,
        steps: vec![
            (
                120_000,
                Box::new(|w: &mut World| {
                    w.menus.push(menu(
                        0,
                        [120, 60],
                        &["Copy", "Paste", "Review draft", "Delete"],
                    ))
                }),
            ),
            (300_000, Box::new(|w: &mut World| w.menus.clear())),
        ],
        skip: Vec::new(),
        refresh: true,
        pointer_every_us: 0,
    });

    let mut steps: Vec<(i64, Step)> = Vec::new();
    for k in 0..24 {
        steps.push((
            10_000 + k * 17_000,
            Box::new(move |w: &mut World| {
                w.captions[1].text = format!("Draft saved {k} minutes ago");
                if k % 3 == 0 {
                    w.buttons[2].at[1] = 400 + (k as i32 % 6) * 10;
                }
            }),
        ));
    }
    out.push(Script {
        name: "dropped frames",
        world: desk(),
        duration_us: 450_000,
        steps,
        skip: (0..12).map(|k| 30_000 + k * 34_000).collect(),
        refresh: true,
        pointer_every_us: 0,
    });

    let mut steps: Vec<(i64, Step)> = Vec::new();
    for k in 0..60 {
        steps.push((
            k * 6_000,
            Box::new(move |w: &mut World| {
                w.cursor = Some((if k < 40 { 0 } else { 1 }, [80 + k as i32 * 9, 52]))
            }),
        ));
    }
    out.push(Script {
        name: "cursor-only updates",
        world: desk(),
        duration_us: 400_000,
        steps,
        skip: Vec::new(),
        refresh: false,
        pointer_every_us: 8_000,
    });

    let mut embedded = desk();
    embedded.embed_cursor = true;
    let mut steps: Vec<(i64, Step)> = Vec::new();
    for k in 0..30 {
        steps.push((
            k * 12_000,
            Box::new(move |w: &mut World| w.cursor = Some((0, [30 + k as i32 * 9, 50]))),
        ));
    }
    out.push(Script {
        name: "embedded cursor over controls",
        world: embedded,
        duration_us: 400_000,
        steps,
        skip: Vec::new(),
        refresh: true,
        pointer_every_us: 0,
    });

    out.push(Script {
        name: "scale change",
        world: desk(),
        duration_us: 400_000,
        steps: vec![(
            150_000,
            Box::new(|w: &mut World| {
                w.screens[1].scale = 1;
                w.screens[1].generation += 1;
            }),
        )],
        skip: Vec::new(),
        refresh: true,
        pointer_every_us: 0,
    });

    let mut steps: Vec<(i64, Step)> = Vec::new();
    for k in 0..40 {
        steps.push((
            k * 17_000,
            Box::new(move |w: &mut World| {
                for (j, c) in w.captions.iter_mut().enumerate() {
                    if c.screen == 0 && j == 0 {
                        c.text = format!("Inbox line {k} scrolled into view");
                    }
                }
                w.captions.retain(|c| c.at[1] < 600);
                for c in w.captions.iter_mut().filter(|c| c.screen == 1) {
                    c.at[1] = 120 + (k as i32 % 8) * 30;
                }
            }),
        ));
    }
    out.push(Script {
        name: "busy text while OCR runs",
        world: desk(),
        duration_us: 700_000,
        steps,
        skip: Vec::new(),
        refresh: true,
        pointer_every_us: 0,
    });

    out
}

/// Nearest-rank percentile.
pub fn percentile(values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    v[((p * v.len() as f64).ceil() as usize).clamp(1, v.len()) - 1]
}
