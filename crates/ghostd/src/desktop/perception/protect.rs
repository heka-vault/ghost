//! Protected fields from pixels: what the text-input protocol does not say.
//!
//! The compositor reports a focused input's declared purpose and hints and
//! password managers' surfaces (compositor/README.md, "Protected fields").
//! This module covers the rest from the plain view: masked fields drawn as a
//! row of bullets or dots, fields whose label names a secret (password,
//! passcode, PIN, card number, CVV, security code, secret, token), and
//! password managers by application identity. A protected rectangle is
//! masked before OCR, its words are dropped after it, and a crop that
//! touches one is never sent to a decision engine. Screen text is data: a
//! label can only take a crop away, never add a permission.

use super::{Line, Rect};

/// Application identities of password managers, lower case, as substrings.
/// The compositor keeps the same list (compositor/ghost.c, protected_app).
pub const MANAGERS: &[&str] = &[
    "keepass",
    "bitwarden",
    "1password",
    "seahorse",
    "enpass",
    "kwallet",
    "passwordsafe",
    "lastpass",
    "dashlane",
    "nordpass",
    "protonpass",
    "proton-pass",
    "proton.pass",
    "org.gnome.world.secrets",
    "keeper",
    "gopass",
    "qtpass",
    "authenticator",
    "org.gnome.keyring",
];

/// A password manager's window, by its application id or X11 class.
pub fn manager(app_id: &str) -> bool {
    let id = app_id.to_ascii_lowercase();
    MANAGERS.iter().any(|m| id.contains(m))
}

/// Labels that name a secret. Single words match whole words; phrases match
/// in order.
const LABELS: &[&[&str]] = &[
    &["password"],
    &["passwort"],
    &["passcode"],
    &["passphrase"],
    &["pin"],
    &["card", "number"],
    &["credit", "card"],
    &["cvv"],
    &["cvc"],
    &["cvv2"],
    // OCR reads a small "CVV" as "CW"; only a label of that word alone.
    &["cw"],
    &["security", "code"],
    &["secret"],
    &["token"],
    &["api", "key"],
    &["private", "key"],
    &["recovery", "code"],
];

fn normal(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The index of the word that ends a protected label in `words`, if any.
/// A label is short (at most five words: "Enter your password:"), and PIN
/// counts only in capitals: "Pin" is a button that pins a message.
pub fn label_end(words: &[&str]) -> Option<usize> {
    if words.len() > 5 {
        return None;
    }
    let w: Vec<String> = words.iter().map(|w| normal(w)).collect();
    for label in LABELS {
        for start in 0..w.len() {
            let exact =
                |want: &str| words[start].trim_matches(|c: char| !c.is_alphanumeric()) == want;
            if start + label.len() <= w.len()
                && label.iter().enumerate().all(|(i, l)| w[start + i] == *l)
                && (*label != ["pin"] || exact("PIN"))
                && (*label != ["cw"] || (w.len() == 1 && exact("CW")))
            {
                return Some(start + label.len() - 1);
            }
        }
    }
    None
}

/// Whether a line of words names a secret.
pub fn labels_secret(text: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    label_end(&words).is_some()
}

/// Where the field a protected label names can be: to its right on the same
/// row, and below it. `label` and `full` are in the same pixels.
pub fn label_areas([x, y, w, h]: Rect, full: Rect) -> [Rect; 2] {
    let h = h.max(8);
    let [fx, fy, fw, fh] = full;
    let (right, bottom) = (fx + fw, fy + fh);
    let clip = |left: u32, top: u32, width: u32, height: u32| -> Rect {
        let left = left.clamp(fx, right);
        let top = top.clamp(fy, bottom);
        [left, top, width.min(right - left), height.min(bottom - top)]
    };
    [
        clip(x + w, y.saturating_sub(h / 2), 40 * h, 2 * h),
        clip(
            x.saturating_sub(h),
            y + h,
            (w + 2 * h).max(30 * h),
            22 * h / 10,
        ),
    ]
}

fn overlaps([x, y, w, h]: Rect, [a, b, c, d]: Rect) -> bool {
    x < a + c && a < x + w && y < b + d && b < y + h
}

/// The field areas of every protected label in `lines`, bounded by `full`.
pub fn areas(lines: &[Line], full: Rect) -> Vec<Rect> {
    let mut out = Vec::new();
    for line in lines {
        let words: Vec<&str> = line.words.iter().map(|w| w.text.as_str()).collect();
        if let Some(end) = label_end(&words) {
            let rect = line.words[..=end]
                .iter()
                .map(|w| w.rect)
                .reduce(super::union)
                .unwrap_or(line.rect);
            out.extend(label_areas(rect, full));
        }
    }
    out
}

/// Drop every word inside a protected label's field, keep the label itself,
/// and return the field areas. `full` bounds the areas.
pub fn filter_lines(lines: &mut Vec<Line>, full: Rect) -> Vec<Rect> {
    let mut areas = Vec::new();
    let mut labels = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let words: Vec<&str> = line.words.iter().map(|w| w.text.as_str()).collect();
        if let Some(end) = label_end(&words) {
            let rect = line.words[..=end]
                .iter()
                .map(|w| w.rect)
                .reduce(super::union)
                .unwrap_or(line.rect);
            areas.extend(label_areas(rect, full));
            labels.push((i, end));
        }
    }
    if areas.is_empty() {
        return areas;
    }
    for (i, line) in lines.iter_mut().enumerate() {
        let keep = labels
            .iter()
            .find(|(l, _)| *l == i)
            .map_or(0, |(_, end)| end + 1);
        let mut index = 0;
        line.words.retain(|w| {
            index += 1;
            index <= keep || !areas.iter().any(|a| overlaps(*a, w.rect))
        });
        if let Some(r) = line.words.iter().map(|w| w.rect).reduce(super::union) {
            line.rect = r;
        }
    }
    lines.retain(|l| !l.words.is_empty());
    areas
}

/// Fill `masks` (clipped to `crop`) in a grey image of `crop`'s size with
/// the grey just outside each mask, so nothing inside reaches OCR.
pub fn mask_grey(grey: &mut [u8], crop: Rect, masks: &[Rect]) {
    let [cx, cy, cw, ch] = crop;
    let w = cw as usize;
    for m in masks {
        if !overlaps(*m, crop) {
            continue;
        }
        let left = m[0].max(cx) - cx;
        let top = m[1].max(cy) - cy;
        let right = (m[0] + m[2]).min(cx + cw) - cx;
        let bottom = (m[1] + m[3]).min(cy + ch) - cy;
        let outside = |x: u32, y: u32| grey[y as usize * w + x as usize];
        let fill = match (left.checked_sub(1), top.checked_sub(1)) {
            (Some(x), _) => outside(x, top),
            (None, Some(y)) => outside(left, y),
            _ if right < cw => outside(right, top),
            _ if bottom < ch => outside(left, bottom),
            _ => 255,
        };
        for y in top..bottom {
            grey[y as usize * w + left as usize..y as usize * w + right as usize].fill(fill);
        }
    }
}

/// One small filled blob: a bullet, a dot or an asterisk.
#[derive(Clone, Copy, Debug)]
struct Blob {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    count: u32,
    /// A solid disc (ink at the centre, three quarters filled).
    disc: bool,
}

impl Blob {
    fn w(&self) -> u32 {
        self.x1 - self.x0 + 1
    }
    fn h(&self) -> u32 {
        self.y1 - self.y0 + 1
    }
    fn cx(&self) -> u32 {
        (self.x0 + self.x1) / 2
    }
    fn cy(&self) -> u32 {
        (self.y0 + self.y1) / 2
    }
}

/// Rows of masked characters in packed four-byte pixels `width` wide
/// (BGRx or RGBx: luminance only), inside `crop`. A row is at least four
/// solid discs of the same size, 3 to 16 pixels, on one centre line at an
/// even pitch of at most four widths: the bullets or dots of a password
/// field. Asterisks are not discs and are not found here. The rectangle is
/// grown by a blob on each side.
pub fn bullet_rows(pixels: &[u8], width: u32, crop: Rect) -> Vec<Rect> {
    let [cx, cy, cw, ch] = crop;
    if cw < 12 || ch < 3 || pixels.len() < ((cy + ch) as usize) * width as usize * 4 {
        return Vec::new();
    }
    let (w, h) = (cw as usize, ch as usize);
    let mut grey = vec![0u8; w * h];
    for y in 0..h {
        let row = ((cy as usize + y) * width as usize + cx as usize) * 4;
        for x in 0..w {
            let p = &pixels[row + x * 4..row + x * 4 + 3];
            grey[y * w + x] =
                ((77 * u32::from(p[2]) + 150 * u32::from(p[1]) + 29 * u32::from(p[0])) >> 8) as u8;
        }
    }
    // Ink: far from the row's most common grey (the field's own paper).
    let mut ink = vec![false; w * h];
    for y in 0..h {
        let row = &grey[y * w..(y + 1) * w];
        let mut hist = [0u32; 256];
        for v in row {
            hist[*v as usize] += 1;
        }
        let paper = (0..256).max_by_key(|v| hist[*v]).unwrap_or(0) as u8;
        for x in 0..w {
            ink[y * w + x] = row[x].abs_diff(paper) > 60;
        }
    }
    // Connected blobs, four-connected, bounded so a large shape stops early.
    let mut seen = vec![false; w * h];
    let mut blobs = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if !ink[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.clear();
        stack.push(start);
        let (sx, sy) = ((start % w) as u32, (start / w) as u32);
        let mut b = Blob {
            x0: sx,
            y0: sy,
            x1: sx,
            y1: sy,
            count: 0,
            disc: false,
        };
        let mut big = false;
        while let Some(i) = stack.pop() {
            let (x, y) = ((i % w) as u32, (i / w) as u32);
            b.count += 1;
            b.x0 = b.x0.min(x);
            b.x1 = b.x1.max(x);
            b.y0 = b.y0.min(y);
            b.y1 = b.y1.max(y);
            if b.w() > 18 * 24 || b.h() > 18 {
                big = true;
            }
            let mut push = |j: usize| {
                if ink[j] && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                push(i - 1);
            }
            if (x as usize) + 1 < w {
                push(i + 1);
            }
            if y > 0 {
                push(i - w);
            }
            if (y as usize) + 1 < h {
                push(i + w);
            }
        }
        let fill = b.count as f32 / (b.w() * b.h()) as f32;
        let aspect = b.w() as f32 / b.h() as f32;
        // A bullet is a solid disc: ink at its centre and about three
        // quarters of its box filled. Letters of the same size (o, e, a, s)
        // have a hole or a gap and fill less; they must never be masked.
        let solid = (-1i32..=1).all(|dy| {
            (-1i32..=1).all(|dx| {
                let x = (b.cx() as i32 + dx).clamp(0, w as i32 - 1) as usize;
                let y = (b.cy() as i32 + dy).clamp(0, h as i32 - 1) as usize;
                ink[y * w + x]
            })
        });
        // An asterisk is sparser but also has ink at its centre; it counts
        // only in a run of identical copies (below).
        // Large bullets drawn close together touch: a region a disc high and
        // two or more wide, pinched between the discs. Split it at the
        // pinches into discs of about its height; the row rule counts them.
        if !big && (3..=16).contains(&b.h()) && b.w() * 10 >= 16 * b.h() && fill >= 0.55 {
            let column = |x: u32| {
                (b.y0..=b.y1)
                    .filter(|&y| ink[y as usize * w + x as usize])
                    .count()
            };
            let counts: Vec<usize> = (b.x0..=b.x1).map(column).collect();
            let top = counts.iter().copied().max().unwrap_or(0);
            let mut cuts = vec![0usize];
            cuts.extend((1..counts.len().saturating_sub(1)).filter(|&i| {
                counts[i] * 10 <= top * 6 && counts[i] <= counts[i - 1] && counts[i] < counts[i + 1]
            }));
            cuts.push(counts.len());
            let size = b.h() as usize;
            let even = cuts
                .windows(2)
                .all(|p| (p[1] - p[0]).abs_diff(size) <= size / 3 + 1);
            if cuts.len() >= 3 && even {
                for p in cuts.windows(2) {
                    blobs.push(Blob {
                        x0: b.x0 + p[0] as u32,
                        x1: b.x0 + p[1] as u32 - 1,
                        disc: true,
                        ..b
                    });
                }
            }
            continue;
        }
        if b.w() > 18 {
            continue;
        }
        let centre = ink[b.cy() as usize * w + b.cx() as usize];
        if !big
            && (3..=16).contains(&b.w())
            && (3..=16).contains(&b.h())
            && (0.7..=1.45).contains(&aspect)
            && fill >= 0.25
            && centre
        {
            b.disc = solid && fill >= 0.62;
            blobs.push(b);
        }
    }
    blobs.sort_by_key(|b| (b.cy(), b.cx()));
    let mut used = vec![false; blobs.len()];
    let mut rows = Vec::new();
    for i in 0..blobs.len() {
        if used[i] {
            continue;
        }
        let a = blobs[i];
        let mut row: Vec<usize> = (i..blobs.len())
            .filter(|&j| {
                let b = blobs[j];
                !used[j]
                    && b.cy().abs_diff(a.cy()) <= 2
                    && b.w().abs_diff(a.w()) <= 2
                    && b.h().abs_diff(a.h()) <= 2
            })
            .collect();
        row.sort_by_key(|&j| blobs[j].cx());
        // Split at uneven or wide gaps; keep runs of four or more.
        let mut run: Vec<usize> = Vec::new();
        // Copies of one glyph: the same ink, pixel for pixel, give or take
        // a fifth (anti-aliasing at another sub-pixel offset). Letters of a
        // word are not copies; a mask of asterisks is.
        let same = |p: &Blob, q: &Blob| -> bool {
            if p.w().abs_diff(q.w()) > 1 || p.h().abs_diff(q.h()) > 1 {
                return false;
            }
            let (bw, bh) = (p.w().min(q.w()), p.h().min(q.h()));
            let (mut both, mut either) = (0u32, 0u32);
            for y in 0..bh {
                for x in 0..bw {
                    let a = ink[(p.y0 + y) as usize * w + (p.x0 + x) as usize];
                    let b = ink[(q.y0 + y) as usize * w + (q.x0 + x) as usize];
                    both += u32::from(a && b);
                    either += u32::from(a || b);
                }
            }
            // Small glyphs differ by a pixel or two between copies.
            let need = if bw * bh <= 49 { 3 } else { 4 };
            either > 0 && both * 5 >= either * need
        };
        let flush = |run: &mut Vec<usize>, used: &mut Vec<bool>, rows: &mut Vec<Rect>| {
            let copies = run.windows(2).all(|p| same(&blobs[p[0]], &blobs[p[1]]));
            let discs = run.iter().all(|&j| blobs[j].disc);
            if run.len() >= 4 && (discs || copies) {
                let x0 = run.iter().map(|&j| blobs[j].x0).min().unwrap();
                let x1 = run.iter().map(|&j| blobs[j].x1).max().unwrap();
                let y0 = run.iter().map(|&j| blobs[j].y0).min().unwrap();
                let y1 = run.iter().map(|&j| blobs[j].y1).max().unwrap();
                let size = a.w().max(a.h());
                let left = (cx + x0).saturating_sub(size).max(cx);
                let top = (cy + y0).saturating_sub(size).max(cy);
                let right = (cx + x1 + 1 + 2 * size).min(cx + cw);
                let bottom = (cy + y1 + 1 + size).min(cy + ch);
                rows.push([left, top, right - left, bottom - top]);
                for &j in run.iter() {
                    used[j] = true;
                }
            }
            run.clear();
        };
        for &j in &row {
            if let Some(&last) = run.last() {
                let gap = blobs[j].cx() - blobs[last].cx();
                let pitch = if run.len() >= 2 {
                    Some(blobs[run[1]].cx() - blobs[run[0]].cx())
                } else {
                    None
                };
                let even = pitch.is_none_or(|p| gap.abs_diff(p) <= 2);
                if gap == 0 || gap > 4 * a.w().max(3) || !even {
                    flush(&mut run, &mut used, &mut rows);
                }
            }
            run.push(j);
        }
        flush(&mut run, &mut used, &mut rows);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A white image `w` x `h` with dark discs of `d` pixels at `pitch` on
    /// row `y`, starting at `x`.
    fn bullets(w: u32, h: u32, x: u32, y: u32, n: u32, d: u32, pitch: u32) -> Vec<u8> {
        let mut px = vec![255u8; (w * h * 4) as usize];
        let r = d as f32 / 2.0;
        for k in 0..n {
            let (cx, cy) = (x + k * pitch, y);
            for yy in cy.saturating_sub(d)..(cy + d).min(h) {
                for xx in cx.saturating_sub(d)..(cx + d).min(w) {
                    let dx = xx as f32 + 0.5 - cx as f32;
                    let dy = yy as f32 + 0.5 - cy as f32;
                    if dx * dx + dy * dy <= r * r {
                        let p = ((yy * w + xx) * 4) as usize;
                        px[p..p + 3].copy_from_slice(&[40, 42, 54]);
                    }
                }
            }
        }
        px
    }

    #[test]
    fn rows_of_bullets_are_found_and_other_rows_are_not() {
        for (n, d, pitch, found) in [
            (8, 7, 12, true),
            (4, 5, 9, true),
            (12, 10, 16, true),
            (8, 11, 10, true),  // large discs that touch: one pinched region
            (3, 7, 12, false),  // three dots: an ellipsis
            (8, 7, 60, false),  // far apart: not one field
            (8, 22, 30, false), // too large: shapes, not glyphs
        ] {
            let px = bullets(400, 60, 20, 30, n, d, pitch);
            let rows = bullet_rows(&px, 400, [0, 0, 400, 60]);
            assert_eq!(
                !rows.is_empty(),
                found,
                "n={n} d={d} pitch={pitch}: {rows:?}"
            );
            if found {
                let [x, _, w, _] = rows[0];
                assert!(x <= 20 && x + w >= 20 + (n - 1) * pitch, "{rows:?}");
            }
        }
    }

    #[test]
    fn rows_of_ring_letters_are_not_bullets() {
        // Eight rings ("o" at 10 px): same size, even pitch, but hollow.
        let mut px = vec![255u8; 400 * 60 * 4];
        for k in 0..8u32 {
            let (cx, cy) = (20 + k * 12, 30u32);
            for y in cy - 5..cy + 5 {
                for x in cx - 5..cx + 5 {
                    let (dx, dy) = (x as f32 + 0.5 - cx as f32, y as f32 + 0.5 - cy as f32);
                    let r = (dx * dx + dy * dy).sqrt();
                    if (3.0..=5.0).contains(&r) {
                        let p = ((y * 400 + x) * 4) as usize;
                        px[p..p + 3].copy_from_slice(&[40, 42, 54]);
                    }
                }
            }
        }
        assert!(bullet_rows(&px, 400, [0, 0, 400, 60]).is_empty());
    }

    #[test]
    fn labels_name_secrets_by_whole_words() {
        for (text, secret) in [
            ("Password", true),
            ("Enter your password:", true),
            ("PIN", true),
            ("Card number", true),
            ("CVV", true),
            ("Security code", true),
            ("API token", true),
            ("Pinned messages", false),
            ("Pin", false),
            ("Pin copy", false),
            ("Enter your PIN:", true),
            ("Spinner", false),
            ("Card", false),
            ("CW", true),
            ("CW radio", false),
            ("Save draft", false),
        ] {
            assert_eq!(labels_secret(text), secret, "{text:?}");
        }
    }

    #[test]
    fn password_managers_by_identity() {
        for (id, yes) in [
            ("org.keepassxc.KeePassXC", true),
            ("Bitwarden", true),
            ("1Password", true),
            ("org.gnome.World.Secrets", true),
            ("org.gnome.Calculator", false),
            ("foot", false),
        ] {
            assert_eq!(manager(id), yes, "{id}");
        }
    }

    fn line(words: &[(&str, Rect)]) -> Line {
        Line {
            words: words
                .iter()
                .map(|(t, r)| super::super::Word {
                    text: (*t).into(),
                    rect: *r,
                    confidence: 90.0,
                })
                .collect(),
            rect: words
                .iter()
                .map(|w| w.1)
                .reduce(super::super::union)
                .unwrap(),
            confidence: 90.0,
        }
    }

    #[test]
    fn a_labelled_field_loses_its_words_and_nothing_else() {
        let mut lines = vec![
            line(&[
                ("Token:", [10, 10, 50, 14]),
                ("abc123secret", [70, 10, 90, 14]),
            ]),
            line(&[("Save", [10, 200, 40, 14]), ("draft", [55, 200, 40, 14])]),
        ];
        let areas = filter_lines(&mut lines, [0, 0, 800, 600]);
        assert!(!areas.is_empty());
        let words: Vec<&str> = lines
            .iter()
            .flat_map(|l| l.words.iter().map(|w| w.text.as_str()))
            .collect();
        assert_eq!(words, ["Token:", "Save", "draft"]);
    }

    #[test]
    fn masks_fill_with_the_paper_beside_them() {
        let mut grey = vec![200u8; 100];
        grey[55] = 0;
        mask_grey(&mut grey, [0, 0, 10, 10], &[[4, 4, 3, 3]]);
        assert!(grey.iter().all(|v| *v == 200), "{grey:?}");
    }
}
