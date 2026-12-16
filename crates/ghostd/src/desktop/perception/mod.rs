//! Printed text on one monitor. All observations are Tesseract guesses,
//! including text that looks like a command. Never log or serialize the index.
//! Revalidate with Capture::latest after OCR and before every read.

mod ocr;
pub mod protect;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio::task::spawn_blocking;
use tokio::time::timeout;

use super::capture::Frame;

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
pub async fn strip(frame: Arc<Frame>, rect: Rect) -> Option<Vec<Line>> {
    let scale = scale_for(&frame);
    strip_at(frame, rect, scale).await
}

/// [strip] with an explicit enlargement, for measuring it.
pub async fn strip_at(frame: Arc<Frame>, rect: Rect, scale: u32) -> Option<Vec<Line>> {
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
pub fn scale_for(frame: &Frame) -> u32 {
    if std::env::var("GHOST_OCR_SCALE").is_ok_and(|v| v == "1") {
        return 1;
    }
    match frame.stamp() {
        Some(s) if s.scale_milli > 0 && s.scale_milli < 1500 => 2,
        _ => 1,
    }
}

/// Protected rectangles inside `crop`: what the compositor reported with
/// this frame (a protected input, a password manager) and rows of bullets
/// found in its pixels. Never read by OCR.
pub fn masks(frame: &Frame, crop: Rect) -> Vec<Rect> {
    let mut masks: Vec<Rect> = frame
        .protected()
        .iter()
        .copied()
        .filter(|m| overlaps(*m, crop))
        .collect();
    masks.extend(protect::bullet_rows(frame.pixels(), frame.crop()[2], crop));
    masks
}

#[derive(Clone, Default)]
pub struct Index {
    // The Arc is the source and epoch of every line, including reused lines
    // whose pixels were checked against this exact frame by changed_since.
    frame: Option<Arc<Frame>>,
    lines: Vec<Line>,
    changes: Option<String>,
    /// Field areas of protected labels found by OCR, whose words were
    /// dropped, in this frame's pixels.
    protected: Vec<Rect>,
}

impl Index {
    /// Error or cancellation clears the index. Successful OCR with no
    /// confident lines still establishes a baseline for pixel comparison.
    pub async fn update(&mut self, frame: Arc<Frame>) -> Option<()> {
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
            let [_, _, width, height] = frame.crop();
            let full = [0, 0, width, height];
            let mut next = previous;
            let dirty = match next.frame.replace(frame.clone()) {
                Some(old) => frame.changed_since(&old),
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

    /// Tesseract coverage may be partial. Never infer absence or a control's
    /// identity from a missing or unique reading.
    pub fn lines(&self, current: &Arc<Frame>) -> Option<&[Line]> {
        Arc::ptr_eq(self.frame.as_ref()?, current).then_some(self.lines.as_slice())
    }

    /// Field areas of protected labels read on `current`.
    pub fn protected(&self, current: &Arc<Frame>) -> Option<&[Rect]> {
        Arc::ptr_eq(self.frame.as_ref()?, current).then_some(self.protected.as_slice())
    }

    pub fn summary(&self, current: &Arc<Frame>) -> Option<String> {
        summary(self.lines(current)?.iter())
    }

    /// Only current readings that appeared or changed position since the last
    /// distinct image. Never speak removed text or compare across scenes.
    pub fn changes(&self, current: &Arc<Frame>) -> Option<String> {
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

impl Region {
    fn new(full: Rect, dirty: Rect, lines: &[Line]) -> Self {
        let pad = |[x, y, w, h]: Rect, dx, dy| {
            let left = x.saturating_sub(dx);
            let top = y.saturating_sub(dy);
            [
                left,
                top,
                (x + w + dx).min(full[2]) - left,
                (y + h + dy).min(full[3]) - top,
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
        (x > 0 && a <= x + 2)
            || (y > 0 && b <= y + 2)
            || (x + w < self.full[2] && a + c + 2 >= x + w)
            || (y + h < self.full[3] && b + d + 2 >= y + h)
    }
}
