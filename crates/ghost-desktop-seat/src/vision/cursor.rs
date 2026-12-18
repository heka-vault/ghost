//! Whether the pointer, resting on a place, is drawn as the text cursor (an
//! I-beam): the client's own word that the place under it takes typing.
//! Read from the cursor exactly as the compositor draws it with each frame
//! export (a theme's image chosen by name through cursor-shape-v1, or the
//! client's own image), so it does not matter which way the client set it.
//!
//! It decides whether Ghost may press a place it found by looking, so it
//! fails closed: anything not recognised as an I-beam is "not text" (an
//! arrow, a hand, a resize or wait cursor, a hidden cursor, an unknown
//! drawing), and the cost of a text cursor not recognised is a refusal.

/// The drawn cursor: `opaque(x, y)` for each pixel of a `w` × `h` image and
/// its hotspot.
pub fn is_text(w: u32, h: u32, hotspot: [i32; 2], opaque: impl Fn(u32, u32) -> bool) -> bool {
    if w == 0 || h == 0 || w > 256 || h > 256 {
        return false;
    }
    let row_width = |y: u32| {
        let xs: Vec<u32> = (0..w).filter(|&x| opaque(x, y)).collect();
        xs.first().map(|&a| (a, xs[xs.len() - 1]))
    };
    let rows: Vec<(u32, (u32, u32))> = (0..h)
        .filter_map(|y| row_width(y).map(|r| (y, r)))
        .collect();
    let (Some(&(y0, _)), Some(&(y1, _))) = (rows.first(), rows.last()) else {
        return false;
    };
    let x0 = rows.iter().map(|(_, (a, _))| *a).min().unwrap_or(0);
    let x1 = rows.iter().map(|(_, (_, b))| *b).max().unwrap_or(0);
    let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
    // Tall and narrow.
    if bh < 10 || bw * 100 > bh * 60 {
        return false;
    }
    // The hotspot inside, in the middle half of its height and away from
    // its sides: an arrow's and a hand's are at a tip, at the top.
    let [hx, hy] = hotspot;
    let (hx, hy) = (hx as f64, hy as f64);
    let (fx0, fx1, fy0, fy1) = (x0 as f64, x1 as f64, y0 as f64, y1 as f64);
    let fbh = fy1 - fy0;
    let fbw = (fx1 - fx0).max(1.0);
    if hy < fy0 + fbh * 0.25
        || hy > fy1 - fbh * 0.25
        || hx < fx0 + fbw * 0.2
        || hx > fx1 - fbw * 0.2
    {
        return false;
    }
    // Serifs: an I-beam is (nearly) its full width on its first and last
    // rows; a resize arrow comes to a point there.
    let span = |(a, b): (u32, u32)| b - a + 1;
    let top = span(rows[0].1);
    let bottom = span(rows[rows.len() - 1].1);
    if top * 10 < bw * 6 || bottom * 10 < bw * 6 {
        return false;
    }
    // And a thin stem at the hotspot's row: under half its full width.
    let stem = rows
        .iter()
        .find(|(y, _)| *y as f64 >= hy.floor())
        .map(|(_, r)| span(*r))
        .unwrap_or(bw);
    stem * 2 <= bw
}

#[cfg(test)]
mod tests {
    use super::is_text;

    /// Cursor images from the themes on this system and the one Ghost
    /// Desktop's session uses (Dracula-cursors), at their 24 and 48 px
    /// sizes: theme, kind, nominal size, width, height, hotspot, and the
    /// opaque pixels (alpha over half) as hex bits, row by row.
    const FIXTURES: &str = include_str!("cursors.txt");

    #[test]
    fn only_a_themes_text_cursor_is_text_and_nothing_else_ever_is() {
        let mut missed = Vec::new();
        let mut text = 0;
        for line in FIXTURES.lines() {
            let f: Vec<&str> = line.split(' ').collect();
            let (theme, kind) = (f[0], f[1]);
            let n = |i: usize| f[i].parse::<u32>().unwrap();
            let (w, h, hx, hy) = (n(3), n(4), n(5) as i32, n(6) as i32);
            let hex = f.get(7).copied().unwrap_or("");
            let total = (w * h) as usize;
            let mut bits = String::new();
            for c in hex.chars() {
                bits.push_str(&format!("{:04b}", c.to_digit(16).unwrap()));
            }
            let bits: Vec<bool> = bits[bits.len() - total..]
                .chars()
                .map(|c| c == '1')
                .collect();
            let got = is_text(w, h, [hx, hy], |x, y| bits[(y * w + x) as usize]);
            if kind == "text" {
                text += 1;
                if !got {
                    missed.push(format!("{theme} {} px", f[2]));
                }
            } else {
                assert!(
                    !got,
                    "{theme} {kind} {} px was taken for the text cursor",
                    f[2]
                );
            }
        }
        // Every theme's text cursor must be recognised at both sizes, and
        // Ghost Desktop's own (Dracula) and Adwaita without exception.
        assert!(text >= 12, "{text} text cursors in the fixtures");
        assert!(missed.is_empty(), "text cursors not recognised: {missed:?}");
    }

    #[test]
    fn no_cursor_is_not_text() {
        assert!(!is_text(0, 0, [0, 0], |_, _| true));
        assert!(!is_text(24, 24, [12, 12], |_, _| false));
    }
}
