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

pub(super) fn image(pixels: &[u8], width: u32, format: VideoFormat, crop: Rect) -> Option<Vec<u8>> {
    let (r, b) = match format {
        VideoFormat::BGRx | VideoFormat::BGRA => (2, 0),
        VideoFormat::RGBx | VideoFormat::RGBA => (0, 2),
        _ => return None,
    };
    let [x, y, w, h] = crop.map(|v| v as usize);
    let mut bytes = format!("P5\n{w} {h}\n255\n").into_bytes();
    bytes.reserve_exact(w * h);
    for row in y..y + h {
        let start = (row * width as usize + x) * 4;
        let data = pixels.get(start..start + w * 4)?;
        let offset = bytes.len();
        bytes.extend(data.as_chunks::<4>().0.iter().map(|p| {
            ((77 * u32::from(p[r]) + 150 * u32::from(p[1]) + 29 * u32::from(p[b])) >> 8) as u8
        }));
        contrast(&mut bytes[offset..]);
    }
    Some(bytes)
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

pub(super) fn parse(bytes: &[u8], [x, y, width, height]: Rect) -> Option<Vec<Line>> {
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
    lines.retain(|line| !line.words.is_empty() && line.confidence >= MIN_SCORE);
    Some(lines)
}
