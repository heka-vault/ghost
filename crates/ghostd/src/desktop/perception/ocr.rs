//! PGM in, bounded TSV out. The subprocess gets no screen text in argv,
//! no inherited environment, no diagnostics channel and no output path.

use std::process::Stdio;

use pipewire::spa::param::video::VideoFormat;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};

use super::{Line, MAX_WORDS, Rect, Word, union};

const MAX_OUTPUT: usize = 512 * 1024;
const MAX_WORD: usize = 192;
const MIN_SCORE: f32 = 60.0;

pub(super) fn start(program: &str) -> Option<Child> {
    Command::new(program)
        .env_clear()
        .env("OMP_THREAD_LIMIT", "1")
        .args(["stdin", "stdout", "-l", "eng", "--psm", "11", "tsv"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()
}

pub(super) async fn collect(mut child: Child, image: Vec<u8>) -> Option<Vec<u8>> {
    let mut input = child.stdin.take()?;
    let output = child.stdout.take()?;
    let write = async move { input.write_all(&image).await };
    let read = async move {
        let mut bytes = Vec::new();
        output
            .take(MAX_OUTPUT as u64 + 1)
            .read_to_end(&mut bytes)
            .await?;
        if bytes.len() > MAX_OUTPUT {
            return Err(std::io::Error::from(std::io::ErrorKind::InvalidData));
        }
        Ok(bytes)
    };
    let (_, bytes, status) = tokio::try_join!(write, read, child.wait()).ok()?;
    status.success().then_some(bytes)
}

/// The grey page Tesseract reads: `crop` of the frame, protected `masks`
/// filled with the paper beside them before anything else, and every side
/// multiplied by `scale` (1 to 4) so small glyphs reach the height Tesseract
/// reads best. [parse] divides the boxes back.
pub(super) fn image(
    pixels: &[u8],
    width: u32,
    format: VideoFormat,
    crop: Rect,
    scale: u32,
    masks: &[Rect],
) -> Option<Vec<u8>> {
    let (grey, w, h) = grey(pixels, width, format, crop, scale, masks)?;
    Some(pgm(&grey, w, h))
}

/// A PGM page of packed grey pixels.
pub(super) fn pgm(grey: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut bytes = format!("P5\n{w} {h}\n255\n").into_bytes();
    bytes.extend_from_slice(grey);
    bytes
}

/// The grey pixels of [image], with their width and height.
pub(super) fn grey(
    pixels: &[u8],
    width: u32,
    format: VideoFormat,
    crop: Rect,
    scale: u32,
    masks: &[Rect],
) -> Option<(Vec<u8>, usize, usize)> {
    if !(1..=4).contains(&scale) {
        return None;
    }
    let (r, b) = match format {
        VideoFormat::BGRx | VideoFormat::BGRA => (2, 0),
        VideoFormat::RGBx | VideoFormat::RGBA => (0, 2),
        _ => return None,
    };
    let [x, y, w, h] = crop.map(|v| v as usize);
    let mut grey = Vec::with_capacity(w * h);
    for row in y..y + h {
        let start = (row * width as usize + x) * 4;
        let data = pixels.get(start..start + w * 4)?;
        grey.extend(data.as_chunks::<4>().0.iter().map(|p| {
            ((77 * u32::from(p[r]) + 150 * u32::from(p[1]) + 29 * u32::from(p[b])) >> 8) as u8
        }));
    }
    super::protect::mask_grey(&mut grey, crop, masks);
    islands(&mut grey, w);
    polarity(&mut grey, w);
    if w > 0 {
        for row in grey.chunks_exact_mut(w) {
            contrast(row);
        }
    }
    let (grey, w, h) = if scale > 1 {
        (
            enlarge(&grey, w, h, scale as usize),
            w * scale as usize,
            h * scale as usize,
        )
    } else {
        (grey, w, h)
    };
    Some((grey, w, h))
}

/// Bilinear enlargement by a whole factor, sampling pixel centres.
fn enlarge(grey: &[u8], w: usize, h: usize, k: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * k * h * k];
    if w == 0 || h == 0 {
        return out;
    }
    let at = |x: usize, y: usize| f32::from(grey[y.min(h - 1) * w + x.min(w - 1)]);
    for oy in 0..h * k {
        let sy = ((oy as f32 + 0.5) / k as f32 - 0.5).max(0.0);
        let (y0, fy) = (sy as usize, sy.fract());
        for ox in 0..w * k {
            let sx = ((ox as f32 + 0.5) / k as f32 - 0.5).max(0.0);
            let (x0, fx) = (sx as usize, sx.fract());
            let top = at(x0, y0) * (1.0 - fx) + at(x0 + 1, y0) * fx;
            let bottom = at(x0, y0 + 1) * (1.0 - fx) + at(x0 + 1, y0 + 1) * fx;
            out[oy * w * k + ox] = (top * (1.0 - fy) + bottom * fy).round() as u8;
        }
    }
    out
}

/// A flat background darker than this is a dark surface (a Dracula button).
const DARK: u8 = 96;
/// A mid-tone surface (a primary button: white on blue is about 120 here)
/// is turned only when its strokes are lighter than it.
const MID: u8 = 176;
/// A surface continues this many rows above or below; a glyph's bar does not.
const REACH: usize = 8;
/// Surfaces may shade slightly from row to row.
const SHADE: u8 = 6;

// Tesseract reads dark ink on light paper and binarises a page with one
// threshold, so a light label on a dark button inside a light window (Ghost
// Desktop's Dracula theme) reads as nothing. A dark surface island, a run of
// at least 16 equal pixels that also continues REACH rows away, with light
// surface on both sides in its row, becomes white paper with its strokes
// scaled to dark ink, and its dark border turns white. A dark page that
// reaches the edge is left to Tesseract, which inverts whole lines itself.
fn polarity(grey: &mut [u8], w: usize) {
    if w == 0 {
        return;
    }
    let h = grey.len() / w;
    let source = grey.to_vec();
    let at = |x: usize, y: usize| source[y * w + x];
    for y in 0..h {
        let row = &source[y * w..(y + 1) * w];
        // Surface runs in this row: (start, end, value).
        let mut runs: Vec<(usize, usize, u8)> = Vec::new();
        let mut start = 0;
        while start < w {
            let mut end = start + 1;
            while end < w && row[end] == row[start] {
                end += 1;
            }
            let v = row[start];
            let centre = (start + end) / 2;
            let continues = [y.checked_sub(REACH), Some(y + REACH).filter(|r| *r < h)]
                .into_iter()
                .flatten()
                .any(|r| at(centre, r).abs_diff(v) <= SHADE);
            if end - start >= 16 && (v >= DARK || continues) {
                runs.push((start, end, v));
            }
            start = end;
        }
        let mut paper: Vec<Option<u8>> = vec![None; w];
        let mut i = 0;
        while i < runs.len() {
            if runs[i].2 >= DARK {
                i += 1;
                continue;
            }
            let mut j = i;
            while j + 1 < runs.len() && runs[j + 1].2 < DARK {
                j += 1;
            }
            if i > 0 && j + 1 < runs.len() {
                for k in i..=j {
                    let (s, e, b) = runs[k];
                    paper[s..e].fill(Some(b));
                    if k > i {
                        paper[runs[k - 1].1..s].fill(Some(b));
                    }
                }
                for (from, to) in [(runs[i - 1].1, runs[i].0), (runs[j].1, runs[j + 1].0)] {
                    for x in from..to {
                        if row[x] < DARK {
                            paper[x] = Some(row[x]);
                        }
                    }
                }
            }
            i = j + 1;
        }
        for (x, p) in paper.into_iter().enumerate() {
            if let Some(b) = p {
                let v = row[x];
                let lift = u32::from(v.saturating_sub(b)) * 255 / (255 - u32::from(b));
                grey[y * w + x] = 255 - lift.min(255) as u8;
            }
        }
    }
}

/// Dark surfaces too small for [polarity]'s rows: a button whose padding
/// and letter gaps are shorter than its 16-pixel runs (labels of 10 to 16
/// pixels). A dark surface is one four-connected region of near-equal dark
/// grey, at least 16 by 10 pixels, filling at least half its box, away from
/// the page's edges, with light paper just left and right of it. Inside its
/// box the surface becomes white paper and everything else (the label's
/// strokes) dark ink by how much lighter it is than the surface.
fn islands(grey: &mut [u8], w: usize) {
    if w == 0 {
        return;
    }
    let h = grey.len() / w;
    let mut label = vec![u32::MAX; w * h];
    let mut stack = Vec::new();
    let mut found = Vec::new();
    for start in 0..w * h {
        if grey[start] >= MID || label[start] != u32::MAX {
            continue;
        }
        let id = found.len() as u32;
        let base = grey[start];
        let (mut x0, mut y0, mut x1, mut y1, mut n) = (w, h, 0, 0, 0usize);
        label[start] = id;
        stack.clear();
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            n += 1;
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
            let mut visit = |j: usize| {
                if label[j] == u32::MAX && grey[j] < MID && grey[j].abs_diff(base) <= SHADE {
                    label[j] = id;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < w {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - w);
            }
            if y + 1 < h {
                visit(i + w);
            }
        }
        found.push((base, [x0, y0, x1, y1], n));
    }
    for (id, (base, [x0, y0, x1, y1], n)) in found.into_iter().enumerate() {
        let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
        let cy = (y0 + y1) / 2;
        if bw < 16
            || bh < 10
            || n * 2 < bw * bh
            || x0 == 0
            || y0 == 0
            || x1 + 1 >= w
            || y1 + 1 >= h
            || grey[cy * w + x0 - 1] < DARK
            || grey[cy * w + x1 + 1] < DARK
        {
            continue;
        }
        // A mid-tone surface: only with lighter paper beside it and strokes
        // lighter than it (light text on a coloured button). Dark text on a
        // grey selection or a pale button is already ink on paper.
        if base >= DARK {
            let paper = base.saturating_add(24);
            if grey[cy * w + x0 - 1] < paper || grey[cy * w + x1 + 1] < paper {
                continue;
            }
            let (mut lighter, mut darker) = (0usize, 0usize);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let v = grey[y * w + x];
                    if label[y * w + x] != id as u32 {
                        if v > base.saturating_add(SHADE) {
                            lighter += 1;
                        } else if v + SHADE < base {
                            darker += 1;
                        }
                    }
                }
            }
            if lighter == 0 || lighter < darker * 2 {
                continue;
            }
        }
        for y in y0..=y1 {
            for x in x0..=x1 {
                let i = y * w + x;
                // The surface, and the holes in its letters (the same grey,
                // enclosed by a stroke), are paper.
                if label[i] == id as u32 || grey[i] <= base.saturating_add(SHADE) {
                    grey[i] = 255;
                } else {
                    let lift = u32::from(grey[i] - base) * 255 / (255 - u32::from(base));
                    grey[i] = 255 - lift.min(255) as u8;
                }
            }
        }
    }
}

// Faint labels on flat buttons can disappear under a screen-wide threshold.
// Stretch only low-contrast strokes bracketed by the same flat background.
fn contrast(row: &mut [u8]) {
    let mut left = 0;
    let mut start = 0;
    while start < row.len() {
        let background = row[start];
        let mut end = start + 1;
        while end < row.len() && row[end] == background {
            end += 1;
        }
        if end - start >= 16 {
            if left > 0 && row[left - 1] == background {
                let span = &mut row[left..start];
                let delta = span.iter().map(|v| v.abs_diff(background)).max();
                if matches!(delta, Some(6..=63)) {
                    let bg = i16::from(background);
                    for v in span {
                        *v = (bg + 12 * (i16::from(*v) - bg)).clamp(0, 255) as u8;
                    }
                }
            }
            left = end;
        }
        start = end;
    }
}

/// Tesseract's TSV for an image of `crop` enlarged `scale` times: boxes are
/// divided back to frame pixels (rounding outwards).
pub(super) fn parse(bytes: &[u8], [x, y, width, height]: Rect, scale: u32) -> Option<Vec<Line>> {
    let scale = scale.max(1);
    let mut rows = std::str::from_utf8(bytes).ok()?.lines();
    if rows.next()?
        != "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext"
    {
        return None;
    }
    if !rows.next()?.starts_with("1\t1\t") {
        return None;
    }
    let mut lines: Vec<Line> = Vec::new();
    let mut words = 0;
    for row in rows {
        let mut fields = row.split('\t');
        match fields.next()? {
            "2" | "3" => continue,
            "4" if lines.len() < MAX_WORDS => {
                lines.push(Line {
                    words: Vec::new(),
                    rect: [0; 4],
                    confidence: 100.0,
                });
                continue;
            }
            "5" => (),
            _ => return None,
        }
        words += 1;
        if words > MAX_WORDS {
            return None;
        }
        let left: u32 = fields.nth(5)?.parse().ok()?;
        let top: u32 = fields.next()?.parse().ok()?;
        let w: u32 = fields.next()?.parse().ok()?;
        let h: u32 = fields.next()?.parse().ok()?;
        let (left, top, w, h) = (
            left / scale,
            top / scale,
            (left + w).div_ceil(scale) - left / scale,
            (top + h).div_ceil(scale) - top / scale,
        );
        let confidence: f32 = fields.next()?.parse().ok()?;
        let text = fields.next()?.trim();
        if w == 0
            || h == 0
            || left.checked_add(w)? > width
            || top.checked_add(h)? > height
            || !(0.0..=100.0).contains(&confidence)
            || text.is_empty()
            || text.len() > MAX_WORD
            || text.chars().any(char::is_control)
            || fields.next().is_some()
        {
            return None;
        }
        let line = lines.last_mut()?;
        let rect = [x + left, y + top, w, h];
        line.rect = if line.words.is_empty() {
            rect
        } else {
            union(line.rect, rect)
        };
        line.confidence = line.confidence.min(confidence);
        line.words.push(Word {
            text: text.to_owned(),
            rect,
            confidence,
        });
    }
    let mut out = Vec::new();
    for line in lines {
        out.extend(segments(line));
    }
    out.retain(|line| !line.words.is_empty() && line.confidence >= MIN_SCORE);
    Some(out)
}

/// A word with no letter or digit: a box's edge or a separator dot read as
/// "|", "[", "—" or "-". It carries no reading, so it neither joins words
/// nor makes their line uncertain.
fn mark(text: &str) -> bool {
    !text.chars().any(char::is_alphanumeric)
}

/// One Tesseract line as the separate runs of text it reads across: a new
/// run wherever the gap between words is wider than the line is tall many
/// times over (a control's edge, not a space). Marks are not words: one
/// beside words (a border between two buttons, a dot between a date and a
/// time) is dropped without joining them or lowering their score; one
/// standing alone (a calculator's "+") is its own run. Each run keeps its
/// own lowest score, so an uncertain word still voids the words beside it.
fn segments(line: Line) -> Vec<Line> {
    let (words, marks): (Vec<Word>, Vec<Word>) =
        line.words.into_iter().partition(|w| !mark(&w.text));
    let tall = words
        .iter()
        .chain(&marks)
        .map(|w| w.rect[3])
        .max()
        .unwrap_or(0);
    let wide = (tall * 9 / 5).max(24);
    let near = |a: Rect, b: Rect| a[0] <= b[0] + b[2] + wide && b[0] <= a[0] + a[2] + wide;
    let mut out: Vec<Line> = Vec::new();
    let mut end = 0;
    for word in &words {
        let [x, _, w, _] = word.rect;
        match out.last_mut() {
            Some(run) if x <= end + wide => {
                run.rect = union(run.rect, word.rect);
                run.confidence = run.confidence.min(word.confidence);
                run.words.push(word.clone());
            }
            _ => out.push(Line {
                rect: word.rect,
                confidence: word.confidence,
                words: vec![word.clone()],
            }),
        }
        end = x + w;
    }
    for m in marks {
        if !words.iter().any(|w| near(w.rect, m.rect)) {
            out.push(Line {
                rect: m.rect,
                confidence: m.confidence,
                words: vec![m],
            });
        }
    }
    out.sort_by_key(|l| l.rect[0]);
    out
}

#[cfg(test)]
mod surface_tests {
    use super::islands;

    /// A page of `paper` with a button of `surface` from (10, 8) to (49, 21)
    /// holding a stroke of `ink` from (20, 12) to (39, 16).
    fn page(paper: u8, surface: u8, ink: u8) -> Vec<u8> {
        let (w, h) = (60usize, 30usize);
        let mut g = vec![paper; w * h];
        for y in 8..22 {
            for x in 10..50 {
                g[y * w + x] = if (12..17).contains(&y) && (20..40).contains(&x) {
                    ink
                } else {
                    surface
                };
            }
        }
        g
    }

    #[test]
    fn light_text_on_a_coloured_button_becomes_dark_ink_on_paper() {
        let w = 60;
        for (name, paper, surface, ink, turned) in [
            ("white on blue (Chrome's Accept)", 245, 121, 255, true),
            ("light on Dracula purple", 245, 70, 240, true),
            ("dark text on a grey selection", 245, 150, 20, false),
            ("dark text on a pale button", 245, 200, 20, false),
            ("a blue button on a dark page", 40, 121, 255, false),
        ] {
            let mut g = page(paper, surface, ink);
            islands(&mut g, w);
            let (bg, stroke) = (g[9 * w + 12], g[14 * w + 30]);
            if turned {
                assert!(
                    bg == 255 && stroke < 64,
                    "{name}: surface {bg}, stroke {stroke}"
                );
            } else {
                assert!(
                    bg == surface && stroke == ink,
                    "{name}: surface {bg}, stroke {stroke}"
                );
            }
        }
    }
}
