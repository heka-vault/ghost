//! Printed text on one monitor. All observations are Tesseract guesses,
//! including text that looks like a command. Never log or serialize the index.
//! Revalidate with Capture::latest after OCR and before every read.

mod ocr;
pub mod protect;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Duration;

use pipewire::spa::param::video::VideoFormat;
use tokio::sync::Semaphore;
use tokio::task::spawn_blocking;
use tokio::time::timeout;

/// Minimal captured-frame view required by OCR perception and incremental indexing.
pub trait FrameSource: Send + Sync + 'static {
    fn crop(&self) -> Rect;
    fn transform(&self) -> u32;
    fn pixels(&self) -> &[u8];
    fn format(&self) -> VideoFormat;
    fn scale_milli(&self) -> Option<u32>;
    fn protected(&self) -> &[Rect];
    fn changed_since(&self, previous: &Self) -> Option<Rect>;
}

impl<F: FrameSource> FrameSource for Arc<F> {
    fn crop(&self) -> Rect {
        (**self).crop()
    }

    fn transform(&self) -> u32 {
        (**self).transform()
    }

    fn pixels(&self) -> &[u8] {
        (**self).pixels()
    }

    fn format(&self) -> VideoFormat {
        (**self).format()
    }

    fn scale_milli(&self) -> Option<u32> {
        (**self).scale_milli()
    }

    fn protected(&self) -> &[Rect] {
        (**self).protected()
    }

    fn changed_since(&self, previous: &Self) -> Option<Rect> {
        (**self).changed_since(previous)
    }
}

// A single OCR job across monitors. The worker coalesces incoming frames.
static ENGINE: Semaphore = Semaphore::const_new(1);
const MAX_WORDS: usize = 2048;
const MAX_SUMMARY: usize = 512;

/// Left, top, width and height in Frame::pixels(), relative to the crop.
pub type Rect = [u32; 4];

#[derive(Clone)]
pub struct Word {
    pub text: String,
    pub rect: Rect,
    /// Tesseract's score from 0 to 100, not a probability.
    pub confidence: f32,
}

#[derive(Clone)]
pub struct Line {
    pub words: Vec<Word>,
    pub rect: Rect,
    /// Lowest word score. A doubtful word can change the whole meaning.
    pub confidence: f32,
}

impl Line {
    fn same_reading(&self, other: &Self) -> bool {
        self.rect == other.rect
            && self
                .words
                .iter()
                .map(|w| &w.text)
                .eq(other.words.iter().map(|w| &w.text))
    }
}

/// Read one strip of a frame, such as the row of a focused text field.
/// Same engine, the same single job and the same bounds as [Index::update].
/// The lines are guesses: never infer absence or identity from them.
pub async fn strip<F: FrameSource>(frame: Arc<F>, rect: Rect) -> Option<Vec<Line>> {
    let scale = scale_for(&frame);
    strip_at(frame, rect, scale).await
}

/// Run the recognizer once on a blank page, so the first real read does
/// not pay for starting it cold (its program and language data read from
/// disk: about 500 ms on the first crop read of a session under slow
/// frames, 70 ms after). Off the request path: the worker starts it as it
/// attaches, and a read that arrives first simply waits its turn.
pub async fn warm() {
    let Ok(_permit) = ENGINE.acquire().await else {
        return;
    };
    let page = ocr::pgm(&[255u8; 64 * 32], 64, 32);
    let Ok(Some(child)) = spawn_blocking(|| ocr::start("/usr/bin/tesseract")).await else {
        return;
    };
    let _ = timeout(Duration::from_secs(5), ocr::collect(child, page)).await;
}

/// [strip] with an explicit enlargement, for measuring it.
pub async fn strip_at<F: FrameSource>(frame: Arc<F>, rect: Rect, scale: u32) -> Option<Vec<Line>> {
    let [_, _, width, height] = frame.crop();
    let [x, y, w, h] = rect;
    if frame.transform() != 0
        || w == 0
        || h == 0
        || x.checked_add(w).is_none_or(|end| end > width)
        || y.checked_add(h).is_none_or(|end| end > height)
    {
        return None;
    }
    let _permit = ENGINE.acquire().await.ok()?;
    let full = frame.crop();
    let (child, image) = spawn_blocking(move || {
        let masks = masks(&frame, rect);
        let image = ocr::image(frame.pixels(), width, frame.format(), rect, scale, &masks)?;
        Some((ocr::start("/usr/bin/tesseract")?, image))
    })
    .await
    .ok()??;
    let output = timeout(Duration::from_secs(3), ocr::collect(child, image))
        .await
        .ok()??;
    spawn_blocking(move || {
        let mut lines = ocr::parse(&output, rect, scale)?;
        protect::filter_lines(&mut lines, [0, 0, full[2], full[3]]);
        Some(lines)
    })
    .await
    .ok()?
}

/// How much to enlarge a frame's text before OCR. The compositor's output
/// scale says how many buffer pixels a logical pixel has: at 1x a 14-pixel
/// label's capitals are about 10 pixels high, under the 20 or so Tesseract
/// reads reliably, so 1x is read at twice the size; 2x and more as is.
/// Frames from other sessions carry no scale and are read as is.
/// Most control crops read in one page.
pub const MAX_CONTROLS: usize = 32;
/// Blank paper around and between crops on the page, in frame pixels.
const GAP: u32 = 12;

/// Read crops whose words the whole-screen page missed: the inside of a
/// boxed control, a short line of small text. Tesseract reads a word inside
/// a bordered box poorly on a full screen and well on its own, so each crop
/// (protected areas and `hidden` masked first, exactly as a whole page is)
/// is stacked on one page with paper between, read in one run, and every
/// word is mapped back to the crop it came from. A word that does not lie
/// inside one crop is dropped. Returns each crop's lines in frame pixels.
pub async fn controls<F: FrameSource>(
    frame: Arc<F>,
    rects: Vec<Rect>,
    hidden: Vec<Rect>,
) -> Option<Vec<(Rect, Vec<Line>)>> {
    let [_, _, width, height] = frame.crop();
    let rects: Vec<Rect> = rects
        .into_iter()
        .filter(|&[x, y, w, h]| {
            w > 4
                && h > 4
                && x.checked_add(w).is_some_and(|e| e <= width)
                && y.checked_add(h).is_some_and(|e| e <= height)
        })
        .take(MAX_CONTROLS)
        .collect();
    if rects.is_empty() || frame.transform() != 0 {
        return Some(Vec::new());
    }
    let _permit = ENGINE.acquire().await.ok()?;
    let scale = scale_for(&frame);
    let (child, image, slots) = spawn_blocking(move || {
        let k = scale as usize;
        let crops: Vec<(Rect, Vec<u8>, usize, usize)> = rects
            .iter()
            .filter_map(|&inner| {
                let mut masks = masks(&frame, inner);
                masks.extend(hidden.iter().copied().filter(|m| overlaps(*m, inner)));
                let (grey, gw, gh) =
                    ocr::grey(frame.pixels(), width, frame.format(), inner, scale, &masks)?;
                Some((inner, grey, gw, gh))
            })
            .collect();
        let gap = GAP as usize * k;
        let page_w = crops.iter().map(|c| c.2).max()? + 2 * gap;
        let page_h = crops.iter().map(|c| c.3 + gap).sum::<usize>() + gap;
        let mut page = vec![255u8; page_w * page_h];
        // Where each crop sits on the page, in unscaled page pixels.
        let mut slots: Vec<(Rect, [u32; 2])> = Vec::new();
        let mut top = gap;
        for (inner, grey, gw, gh) in &crops {
            for row in 0..*gh {
                let at = (top + row) * page_w + gap;
                page[at..at + gw].copy_from_slice(&grey[row * gw..(row + 1) * gw]);
            }
            slots.push((*inner, [GAP, (top / k) as u32]));
            top += gh + gap;
        }
        Some((
            ocr::start("/usr/bin/tesseract")?,
            ocr::pgm(&page, page_w, page_h),
            (slots, [(page_w / k) as u32, (page_h / k) as u32]),
        ))
    })
    .await
    .ok()??;
    let output = timeout(Duration::from_secs(3), ocr::collect(child, image))
        .await
        .ok()??;
    let (slots, [pw, ph]) = slots;
    let full = [0, 0, width, height];
    spawn_blocking(move || {
        let lines = ocr::parse(&output, [0, 0, pw, ph], scale)?;
        let mut out: Vec<(Rect, Vec<Line>)> = slots
            .iter()
            .map(|(inner, _)| (*inner, Vec::new()))
            .collect();
        for line in lines {
            let Some(i) = slot_of(line.rect, &slots) else {
                continue;
            };
            let ([x, y, w, h], [sx, sy]) = slots[i];
            let shift = |r: Rect| {
                let [a, b, c, d] = clip(r, [sx, sy, w, h]);
                [a - sx + x, b - sy + y, c, d]
            };
            out[i].1.push(Line {
                rect: shift(line.rect),
                confidence: line.confidence,
                words: line
                    .words
                    .into_iter()
                    .map(|w| Word {
                        rect: shift(w.rect),
                        ..w
                    })
                    .collect(),
            });
        }
        for (_, lines) in &mut out {
            protect::filter_lines(lines, full);
        }
        Some(out)
    })
    .await
    .ok()?
}

/// The crop a line read on the batched page belongs to: the one it lies in,
/// give or take half the gap between crops. Tesseract's box for a line can
/// reach past a short crop into the white around it ("Send Reply" in a
/// 15-pixel crop came back 18 pixels tall); crops are a whole gap apart,
/// so the line is still one crop's alone.
fn slot_of([lx, ly, lw, lh]: Rect, slots: &[(Rect, [u32; 2])]) -> Option<usize> {
    let half = GAP / 2;
    slots.iter().position(|([_, _, w, h], [sx, sy])| {
        lx + half >= *sx && ly + half >= *sy && lx + lw <= sx + w + half && ly + lh <= sy + h + half
    })
}

/// `r` cut to `to` (a word or line box that reached past its crop).
fn clip([a, b, c, d]: Rect, [x, y, w, h]: Rect) -> Rect {
    let (left, top) = (a.max(x), b.max(y));
    let (right, bottom) = ((a + c).min(x + w), (b + d).min(y + h));
    [
        left.min(x + w),
        top.min(y + h),
        right.saturating_sub(left),
        bottom.saturating_sub(top),
    ]
}

pub fn scale_for<F: FrameSource>(frame: &F) -> u32 {
    if std::env::var("GHOST_OCR_SCALE").is_ok_and(|v| v == "1") {
        return 1;
    }
    match frame.scale_milli() {
        Some(scale_milli) if scale_milli > 0 && scale_milli < 1500 => 2,
        _ => 1,
    }
}

/// Protected rectangles inside `crop`: what the compositor reported with
/// this frame (a protected input, a password manager) and rows of bullets
/// found in its pixels. Never read by OCR.
pub fn masks<F: FrameSource>(frame: &F, crop: Rect) -> Vec<Rect> {
    let mut masks: Vec<Rect> = frame
        .protected()
        .iter()
        .copied()
        .filter(|m| overlaps(*m, crop))
        .collect();
    masks.extend(protect::bullet_rows(frame.pixels(), frame.crop()[2], crop));
    masks
}

pub struct Index<F> {
    scope: Option<Rect>,
    // The Arc is the source and epoch of every line, including reused lines
    // whose pixels were checked against this exact frame by changed_since.
    frame: Option<Arc<F>>,
    lines: Vec<Line>,
    changes: Option<String>,
    /// Field areas of protected labels found by OCR, whose words were
    /// dropped, in this frame's pixels.
    protected: Vec<Rect>,
}

impl<F> Clone for Index<F> {
    fn clone(&self) -> Self {
        Self {
            scope: self.scope,
            frame: self.frame.clone(),
            lines: self.lines.clone(),
            changes: self.changes.clone(),
            protected: self.protected.clone(),
        }
    }
}

impl<F> Default for Index<F> {
    fn default() -> Self {
        Self {
            scope: None,
            frame: None,
            lines: Vec::new(),
            changes: None,
            protected: Vec::new(),
        }
    }
}

impl<F: FrameSource> Index<F> {
    /// Error or cancellation clears the index. Successful OCR with no
    /// confident lines still establishes a baseline for pixel comparison.
    pub async fn update(&mut self, frame: Arc<F>) -> Option<()> {
        let [_, _, width, height] = frame.crop();
        self.update_area(frame, [0, 0, width, height]).await
    }

    /// OCR of the requested window, with unchanged reads reused in that scope.
    pub async fn update_area(&mut self, frame: Arc<F>, scope: Rect) -> Option<()> {
        if self.scope != Some(scope) {
            *self = Self {
                scope: Some(scope),
                ..Self::default()
            };
        }
        if self.lines(&frame).is_some() {
            return Some(());
        }
        let previous = std::mem::take(self);
        // Text orientation and OCR rectangles must agree with the raw crop.
        if frame.transform() != 0 {
            return None;
        }
        let permit = ENGINE.acquire().await.ok()?;
        let (mut next, work, _permit) = spawn_blocking(move || {
            let [_, _, width, _] = frame.crop();
            let full = scope;
            let mut next = previous;
            let dirty = match next.frame.replace(frame.clone()) {
                Some(old) => frame
                    .changed_since(&old)
                    .and_then(|dirty| intersection(full, dirty)),
                None => Some(full),
            };
            let work = if let Some(dirty) = dirty {
                // A full invalidation may mean another workspace or focus.
                if dirty == full {
                    next.lines.clear();
                }
                let region = Region::new(full, dirty, &next.lines);
                let masks = masks(&frame, region.crop);
                let scale = scale_for(&frame);
                let image = ocr::image(
                    frame.pixels(),
                    width,
                    frame.format(),
                    region.crop,
                    scale,
                    &masks,
                )?;
                Some((region, scale, ocr::start("/usr/bin/tesseract")?, image))
            } else {
                None
            };
            Some((next, work, permit))
        })
        .await
        .ok()??;
        if let Some((region, scale, child, image)) = work {
            let output = timeout(Duration::from_secs(3), ocr::collect(child, image))
                .await
                .ok()??;
            next = spawn_blocking(move || {
                let mut lines = ocr::parse(&output, region.crop, scale)?;
                let areas = protect::filter_lines(&mut lines, region.full);
                next.protected
                    .retain(|a| !overlaps(*a, region.core) && !region.reset);
                next.protected.extend(areas);
                next.replace(region, lines)?;
                Some(next)
            })
            .await
            .ok()??;
        }
        *self = next;
        Some(())
    }
}

impl<F> Index<F> {
    /// Tesseract coverage may be partial. Never infer absence or a control's
    /// identity from a missing or unique reading.
    pub fn lines(&self, current: &Arc<F>) -> Option<&[Line]> {
        Arc::ptr_eq(self.frame.as_ref()?, current).then_some(self.lines.as_slice())
    }

    /// Field areas of protected labels read on `current`.
    pub fn protected(&self, current: &Arc<F>) -> Option<&[Rect]> {
        Arc::ptr_eq(self.frame.as_ref()?, current).then_some(self.protected.as_slice())
    }

    pub fn summary(&self, current: &Arc<F>) -> Option<String> {
        summary(self.lines(current)?.iter())
    }

    /// Only current readings that appeared or changed position since the last
    /// distinct image. Never speak removed text or compare across scenes.
    pub fn changes(&self, current: &Arc<F>) -> Option<String> {
        self.lines(current)?;
        self.changes.clone()
    }

    fn replace(&mut self, region: Region, mut fresh: Vec<Line>) -> Option<()> {
        fresh.retain(|line| overlaps(line.rect, region.core));
        // A new, unusually long line might span the context margin. Fail
        // closed and rebuild on the next update instead of caching fragments.
        if fresh.iter().any(|line| region.clipped(line.rect)) {
            return None;
        }
        if self
            .lines
            .iter()
            .filter(|line| !overlaps(line.rect, region.core))
            .chain(&fresh)
            .map(|line| line.words.len())
            .sum::<usize>()
            > MAX_WORDS
        {
            return None;
        }
        self.changes = if region.reset {
            None
        } else {
            summary(
                fresh
                    .iter()
                    .filter(|line| !self.lines.iter().any(|old| old.same_reading(line))),
            )
        };
        self.lines.retain(|line| !overlaps(line.rect, region.core));
        if fresh
            .iter()
            .any(|line| self.lines.iter().any(|old| overlaps(line.rect, old.rect)))
        {
            return None;
        }
        self.lines.extend(fresh);
        self.lines.sort_by_key(|line| (line.rect[1], line.rect[0]));
        Some(())
    }
}

fn summary<'a>(lines: impl Iterator<Item = &'a Line>) -> Option<String> {
    let mut text = String::new();
    for line in lines {
        for (i, word) in line.words.iter().enumerate() {
            if text.len() + 1 + word.text.len() + '…'.len_utf8() > MAX_SUMMARY {
                text.push('…');
                return Some(text);
            }
            if !text.is_empty() {
                text.push(if i == 0 { '\n' } else { ' ' });
            }
            text.push_str(&word.text);
        }
    }
    (!text.is_empty()).then_some(text)
}

fn overlaps([x, y, w, h]: Rect, [a, b, c, d]: Rect) -> bool {
    x < a + c && a < x + w && y < b + d && b < y + h
}

fn union([x, y, w, h]: Rect, [a, b, c, d]: Rect) -> Rect {
    let left = x.min(a);
    let top = y.min(b);
    [
        left,
        top,
        (x + w).max(a + c) - left,
        (y + h).max(b + d) - top,
    ]
}

struct Region {
    full: Rect,
    reset: bool,
    core: Rect,
    crop: Rect,
}

fn intersection([x, y, w, h]: Rect, [a, b, c, d]: Rect) -> Option<Rect> {
    let left = x.max(a);
    let top = y.max(b);
    let right = (x + w).min(a + c);
    let bottom = (y + h).min(b + d);
    (left < right && top < bottom).then(|| [left, top, right - left, bottom - top])
}

impl Region {
    fn new(full: Rect, dirty: Rect, lines: &[Line]) -> Self {
        let pad = |[x, y, w, h]: Rect, dx, dy| {
            let left = x.saturating_sub(dx).max(full[0]);
            let top = y.saturating_sub(dy).max(full[1]);
            [
                left,
                top,
                (x + w + dx).min(full[0] + full[2]) - left,
                (y + h + dy).min(full[1] + full[3]) - top,
            ]
        };
        // Include adjacent glyphs and whole old lines, including any touched
        // by expanding over another line. OCR sees additional context, but
        // neither clipped words nor omissions in that margin replace text.
        let mut core = pad(dirty, 8, 8);
        loop {
            let before = core;
            for line in lines {
                if overlaps(core, line.rect) {
                    core = union(core, line.rect);
                }
            }
            if before == core {
                break;
            }
        }
        Self {
            full,
            reset: dirty == full,
            core,
            crop: pad(core, 96, 48),
        }
    }

    fn clipped(&self, [a, b, c, d]: Rect) -> bool {
        let [x, y, w, h] = self.crop;
        (x > self.full[0] && a <= x + 2)
            || (y > self.full[1] && b <= y + 2)
            || (x + w < self.full[0] + self.full[2] && a + c + 2 >= x + w)
            || (y + h < self.full[1] + self.full[3] && b + d + 2 >= y + h)
    }
}
