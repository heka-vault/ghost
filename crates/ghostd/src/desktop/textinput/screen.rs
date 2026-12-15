//! Restricted optical evidence for a known, public, single-line field.
//! A blinking line cannot establish field identity or exclude passwords.
//! The caller must establish those separately before taking either crop.
//!
//! Not on the live path yet: screen-only edits read the field with OCR and
//! the Shell's caret (`desktop::hands`). This calibrated monospace reader is
//! kept for a field whose grid has been measured; its OCR half is untested.
#![allow(dead_code)]
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use zeroize::Zeroizing;

use super::LIMIT;

/// Calibration in crop pixels. Both crops are tightly packed grayscale,
/// dark text on light background, no border, wrapping, scroll or selection.
pub(in crate::desktop) struct Grid {
    pub width: usize,
    pub height: usize,
    pub origin: f64,
    pub advance: f64,
}

impl Grid {
    fn blink(&self, a: &[u8], b: &[u8]) -> Option<usize> {
        let w = self.width;
        if !(8..=2048).contains(&w)
            || !(10..=128).contains(&self.height)
            || a.len() != w * self.height
            || b.len() != a.len()
            || !(0.0..w as f64).contains(&self.origin)
            || !(6.0..=96.0).contains(&self.advance)
        {
            return None;
        }
        let mut left = w;
        let mut right = 0;
        let mut rows = 0;
        let mut last = None;
        for (y, (ra, rb)) in a.chunks_exact(w).zip(b.chunks_exact(w)).enumerate() {
            if ra == rb {
                continue;
            }
            if last.is_some_and(|prev| prev + 1 != y) {
                return None;
            }
            last = Some(y);
            rows += 1;
            for (x, (&u, &v)) in ra.iter().zip(rb).enumerate() {
                if u != v {
                    left = left.min(x);
                    right = right.max(x);
                }
            }
        }
        if rows < 9 || left > right || right - left > 2 {
            return None;
        }
        let cell = (left as f64 - self.origin) / self.advance;
        ((cell - cell.round()).abs() <= 0.15).then_some(cell.round() as usize)
    }

    /// Wait for a fresh pair at each read. Recheck the lease after OCR.
    /// No whole-screen word joining: whitespace changes must fail closed.
    pub(in crate::desktop) async fn read(
        &self,
        a: &[u8],
        b: &[u8],
    ) -> Option<(Zeroizing<String>, usize)> {
        let caret = self.blink(a, b)?;
        let mut image =
            Zeroizing::new(format!("P5\n{} {}\n255\n", self.width, self.height).into_bytes());
        image.extend(a.iter().zip(b).map(|(&u, &v)| u.max(v)));
        let text = tokio::time::timeout(Duration::from_secs(3), recognize(&image))
            .await
            .ok()??;
        if text.is_empty()
            || text.len() > LIMIT
            || caret > text.len()
            || !text.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
            || self.origin + self.advance * text.len() as f64 >= self.width as f64
        {
            return None;
        }
        // An OCR engine can silently collapse spaces. Reject disagreement
        // between printed cells and ink, including extra trailing glyphs.
        let mut ink = [false; LIMIT];
        for (y, row) in image[image.len() - a.len()..]
            .chunks_exact(self.width)
            .enumerate()
        {
            for (x, &pixel) in row.iter().enumerate() {
                if pixel >= 128 {
                    continue;
                }
                let cell = ((x as f64 - self.origin) / self.advance).floor();
                if y == 0
                    || y + 1 == self.height
                    || cell < 0.0
                    || !text.as_bytes().get(cell as usize)?.is_ascii_graphic()
                {
                    return None;
                }
                ink[cell as usize] = true;
            }
        }
        if text
            .bytes()
            .enumerate()
            .any(|(i, b)| b.is_ascii_graphic() != ink[i])
        {
            return None;
        }
        Some((text, caret))
    }
}

async fn recognize(image: &[u8]) -> Option<Zeroizing<String>> {
    let mut child = Command::new("/usr/bin/tesseract")
        .env_clear()
        .env("OMP_THREAD_LIMIT", "1")
        .args(["stdin", "stdout", "-l", "eng", "--psm", "7"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let mut stdout = child.stdout.take()?.take((LIMIT + 2) as u64);
    let mut text = Zeroizing::new(String::new());
    let write = async move { stdin.write_all(image).await };
    let (_, _, status) =
        tokio::try_join!(write, stdout.read_to_string(&mut text), child.wait()).ok()?;
    (status.success() && text.pop() == Some('\n')).then_some(text)
}

#[test]
fn only_an_isolated_blink_on_the_grid_counts() {
    let grid = Grid {
        width: 40,
        height: 15,
        origin: 2.,
        advance: 8.,
    };
    let white = [255; 600];
    for (x, height, noise, expected) in [
        (18, 12, false, Some(2)),
        (21, 12, false, None),
        (18, 7, false, None),
        (18, 12, true, None),
    ] {
        let mut dark = white;
        for y in 1..=height {
            dark[y * 40 + x] = 0;
        }
        if noise {
            dark[2] = 0;
        }
        assert_eq!(
            grid.blink(&white, &dark),
            expected,
            "x={x} height={height} noise={noise}"
        );
    }
}
