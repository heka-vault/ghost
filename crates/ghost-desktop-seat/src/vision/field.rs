//! Which boxed area of a window is the place to type when no field has the
//! keyboard: an entry or a document body, never a button. A button hugs its
//! centred label; an editable area is wide, with its text (the value or a
//! placeholder) at the left edge, or no text at all.
//!
//! Only a choice: the press that focuses it is an ordinary click, and only
//! the compositor's model (a field taking the keyboard) proves it worked.

/// A boxed control of one window, in buffer pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Boxed {
    pub number: u64,
    pub rect: [u32; 4],
    /// The union of the text inside it, if any.
    pub label: Option<[u32; 4]>,
    /// What it shows: screen text, data only.
    pub words: String,
}

/// The box shaped like an editable area, `window` being the window's own
/// rectangle (its top band and its full width known):
/// - at least 120 px and 15% of the window wide, between 20 px and 90% of
///   its height tall;
/// - not a band across the whole window (a page body, an infobar, a
///   toolbar) and not in its top 15% (a browser's address bar, an editor's
///   toolbar), unless the person named it;
/// - its text, if any, at its left edge: a button that wide centres its
///   label.
fn editable(window: [u32; 4], b: &Boxed, browser: bool) -> bool {
    let [_, wy, ww, wh] = window;
    let [_, y, w, h] = b.rect;
    let wide = w >= 120 && w * 100 >= ww * 15;
    let tall = h >= 20 && h * 10 <= wh * 9;
    let band = w * 100 >= ww * 98;
    // A browser's address bar: only in a browser's window (an app's own
    // first field, a map's address, sits as high).
    let top = browser && y.saturating_sub(wy) * 100 < wh * 15;
    wide && tall && !band && !top && text_left(b)
}

/// The point a press or a hover uses: the middle of the box.
pub fn point([x, y, w, h]: [u32; 4]) -> [u32; 2] {
    [x + w / 2, y + h / 2]
}

fn inside([px, py]: [u32; 2], [x, y, w, h]: [u32; 4]) -> bool {
    px >= x && py >= y && px < x + w && py < y + h
}

fn contains([x, y, w, h]: [u32; 4], [a, b, c, d]: [u32; 4]) -> bool {
    a >= x && b >= y && a + c <= x + w && b + d <= y + h
}

fn overlap(a: [u32; 4], b: [u32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

/// A box is one place only: no other box overlaps it partly (a box that
/// spans the gap between an editor and a button), and its press point is
/// in no other box but the ones that contain it (a frame around an editor
/// is not pressed at the editor's middle; the editor is).
fn alone(b: &Boxed, boxes: &[Boxed]) -> bool {
    let p = point(b.rect);
    // More than a shared border (4 px) both ways.
    let much = |a: [u32; 4], c: [u32; 4]| {
        let ox = (a[0] + a[2])
            .min(c[0] + c[2])
            .saturating_sub(a[0].max(c[0]));
        let oy = (a[1] + a[3])
            .min(c[1] + c[3])
            .saturating_sub(a[1].max(c[1]));
        ox > 4 && oy > 4
    };
    boxes.iter().filter(|o| o.rect != b.rect).all(|o| {
        let nested = contains(o.rect, b.rect) || contains(b.rect, o.rect);
        (!much(o.rect, b.rect) || nested) && (!inside(p, o.rect) || contains(o.rect, b.rect))
    })
}

/// Its text, if any, starts near its left edge and leaves more room on the
/// right: an entry's value or placeholder, not a button's centred label.
fn text_left(b: &Boxed) -> bool {
    let [x, _, w, _] = b.rect;
    // A mark under 10 pixels both ways (a resize grip, a caret) is no label.
    let label = b.label.filter(|[_, _, lw, lh]| *lw >= 10 || *lh >= 10);
    label.is_none_or(|[lx, _, lw, _]| {
        let left = lx.saturating_sub(x);
        let right = (x + w).saturating_sub(lx + lw);
        left <= (w / 8).max(24) && right > left + 8
    })
}

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 1)
        .map(str::to_lowercase)
        .collect()
}

/// The boxes to press, best first, at most `most`: none when no box is
/// shaped like an editable area. `near`: the person's own name for it ("the
/// draft", "the notes field"); a box whose words share one of those words
/// goes first, wherever it is and however narrow. Otherwise the largest:
/// the document or draft body before a search box.
pub fn ranked(window: [u32; 4], boxes: &[Boxed], near: Option<&str>, most: usize) -> Vec<u64> {
    ranked_with(window, boxes, near, most, true, &[])
}

/// [ranked] for a window that is (`browser`) or is not a browser's, with
/// the caller's `excluded` rectangles (submitting controls it saw: Send,
/// Submit, Post): a box overlapping one is never a place to type. Every
/// box returned is [alone] among the outlined boxes.
pub fn ranked_with(
    window: [u32; 4],
    boxes: &[Boxed],
    near: Option<&str>,
    most: usize,
    browser: bool,
    excluded: &[[u32; 4]],
) -> Vec<u64> {
    let wanted = near.map(words).unwrap_or_default();
    let named =
        |b: &Boxed| !wanted.is_empty() && words(&b.words).iter().any(|w| wanted.contains(w));
    let mut fit: Vec<&Boxed> = boxes
        .iter()
        .filter(|b| editable(window, b, browser) || (named(b) && text_left(b)))
        .filter(|b| alone(b, boxes))
        .filter(|b| !excluded.iter().any(|e| overlap(*e, b.rect)))
        .collect();
    fit.sort_by_key(|b| std::cmp::Reverse((named(b), u64::from(b.rect[2]) * u64::from(b.rect[3]))));
    fit.dedup_by_key(|b| b.rect);
    fit.into_iter().take(most).map(|b| b.number).collect()
}

/// Offered areas (from a source that says they are editable), best first:
/// the one the person named, then the largest.
pub fn ranked_offered(boxes: &[Boxed], near: Option<&str>) -> Vec<u64> {
    let wanted = near.map(words).unwrap_or_default();
    let named =
        |b: &Boxed| !wanted.is_empty() && words(&b.words).iter().any(|w| wanted.contains(w));
    let mut all: Vec<&Boxed> = boxes.iter().collect();
    all.sort_by_key(|b| std::cmp::Reverse((named(b), u64::from(b.rect[2]) * u64::from(b.rect[3]))));
    all.into_iter().map(|b| b.number).collect()
}

/// Where a pressed place to type came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FieldSource {
    /// An outlined box in the window's pixels.
    Pixels,
    /// An area another source offered (the accessibility tree).
    Offered,
    /// Both: a pixel box overlapping an offered area.
    Both,
}

/// The presses, at most `most`: a pixel box that overlaps an offered area
/// first (two sources agree), then the offered areas, then pixel boxes
/// alone, each list in its own rank order. With nothing offered this is
/// the pixel ranking unchanged.
pub fn merge(
    pixels: &[[u32; 4]],
    offered: &[[u32; 4]],
    most: usize,
) -> Vec<([u32; 4], FieldSource)> {
    let agreed = pixels
        .iter()
        .filter(|p| offered.iter().any(|o| overlap(**p, *o)))
        .map(|p| (*p, FieldSource::Both));
    let offers = offered
        .iter()
        .filter(|o| !pixels.iter().any(|p| overlap(*p, **o)))
        .map(|o| (*o, FieldSource::Offered));
    let alone = pixels
        .iter()
        .filter(|p| !offered.iter().any(|o| overlap(**p, *o)))
        .map(|p| (*p, FieldSource::Pixels));
    agreed.chain(offers).chain(alone).take(most).collect()
}

/// The best box to press ([ranked]'s first).
pub fn choose(window: [u32; 4], boxes: &[Boxed], near: Option<&str>) -> Option<u64> {
    ranked(window, boxes, near, 1).first().copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: [u32; 4] = [100, 100, 520, 370];

    fn boxed(number: u64, rect: [u32; 4], label: Option<[u32; 4]>, words: &str) -> Boxed {
        Boxed {
            number,
            rect,
            label,
            words: words.into(),
        }
    }

    #[test]
    fn a_page_textarea_is_found_and_the_browsers_own_bars_are_not() {
        // A browser window 1496 x 1076 at (52, 62), as the rig's mail page.
        let window = [52, 62, 1496, 1076];
        let address = boxed(
            1,
            [296, 156, 1080, 68],
            Some([368, 176, 272, 28]),
            "127.0.0.1/mail",
        );
        let infobar = boxed(
            2,
            [52, 242, 1496, 112],
            Some([84, 284, 1296, 32]),
            "You are using",
        );
        let body = boxed(3, [52, 356, 1496, 780], None, "");
        let textarea = boxed(4, [68, 583, 364, 74], None, "");
        let send = boxed(
            5,
            [432, 627, 170, 42],
            Some([448, 636, 138, 26]),
            "Send Reply",
        );
        let boxes = vec![address, infobar, body, textarea, send];
        assert_eq!(
            ranked(window, &boxes, None, 2),
            vec![4],
            "only the textarea"
        );
        // The rig's /t3 composer, whose resize grip at its corner was once
        // taken for a centred label (OUTCOMES' run 20261217T051116Z).
        let window = [26, 31, 748, 538];
        let composer = boxed(6, [34, 439, 425, 67], Some([448, 496, 7, 7]), "");
        let threads = boxed(
            7,
            [34, 326, 189, 30],
            Some([44, 333, 170, 16]),
            "2. Release notes",
        );
        assert_eq!(
            ranked(window, &[threads, composer], None, 2),
            vec![6],
            "the composer, grip and all"
        );
    }

    #[test]
    fn a_box_across_two_places_or_over_a_send_is_never_a_place_to_type() {
        // OUTCOMES' accept-06 run: an outlined box spanning the gap between
        // the editor and Send, its middle on Send.
        let window = [168, 99, 464, 373];
        let editor = boxed(1, [184, 198, 432, 45], None, "");
        let gap = boxed(2, [185, 242, 430, 47], None, "");
        let send = boxed(3, [184, 252, 432, 37], None, "");
        let boxes = vec![editor.clone(), gap.clone(), send.clone()];
        assert_eq!(
            ranked_with(window, &boxes, None, 4, false, &[]),
            vec![1],
            "only the editor: the gap box overlaps both"
        );
        assert_eq!(
            ranked_with(window, &boxes, None, 4, false, &[send.rect, editor.rect]),
            Vec::<u64>::new(),
            "an excluded control (and anything overlapping it) is never offered"
        );
        // A frame around an editor: the editor, not the frame's middle.
        let frame = boxed(4, [156, 204, 488, 133], None, "");
        let view = boxed(5, [157, 215, 486, 122], None, "");
        assert_eq!(
            ranked_with([138, 89, 524, 393], &[frame, view], None, 4, false, &[]),
            vec![5]
        );
    }

    #[test]
    fn the_top_band_is_kept_out_only_in_a_browsers_window() {
        // OUTCOMES' Maps window: the address entry is the window's first row.
        let window = [168, 99, 464, 373];
        let address = boxed(1, [184, 142, 432, 45], None, "");
        assert_eq!(
            ranked_with(window, std::slice::from_ref(&address), None, 2, false, &[]),
            vec![1]
        );
        assert!(ranked_with(window, &[address], None, 2, true, &[]).is_empty());
    }

    #[test]
    fn an_entry_is_chosen_and_a_button_never() {
        let entry = boxed(
            1,
            [112, 200, 496, 44],
            Some([118, 212, 210, 20]),
            "Draft agenda",
        );
        let empty = boxed(2, [112, 200, 496, 44], None, "");
        let save = boxed(3, [112, 252, 54, 36], Some([122, 262, 34, 16]), "Save");
        let wide_button = boxed(4, [112, 300, 496, 36], Some([300, 310, 80, 16]), "Continue");
        let search = boxed(5, [112, 120, 300, 30], Some([118, 126, 60, 16]), "Search");
        let narrow = boxed(7, [480, 430, 120, 28], Some([484, 436, 40, 16]), "Reply");
        let body = boxed(6, [112, 160, 496, 260], Some([118, 166, 400, 200]), "");
        for (name, boxes, near, want) in [
            (
                "an entry with its text at the left",
                vec![entry.clone(), save.clone()],
                None,
                Some(1),
            ),
            (
                "an empty entry",
                vec![empty.clone(), save.clone()],
                None,
                Some(2),
            ),
            (
                "only buttons",
                vec![save.clone(), wide_button.clone()],
                None,
                None,
            ),
            (
                "the document body before a search box",
                vec![search.clone(), body.clone()],
                None,
                Some(6),
            ),
            (
                "a narrow box the person named",
                vec![body.clone(), narrow.clone(), save.clone()],
                Some("the reply box"),
                Some(7),
            ),
            (
                "a named button is still a button",
                vec![body.clone(), save.clone()],
                Some("save"),
                Some(6),
            ),
            (
                "the one the person named",
                vec![search.clone(), body.clone()],
                Some("the search box"),
                Some(5),
            ),
            ("nothing at all", vec![], None, None),
        ] {
            assert_eq!(choose(WINDOW, &boxes, near), want, "{name}");
        }
    }
}

/// Rectangles drawn as an outline in `area` of an image (4 bytes a pixel,
/// `width` pixels a row): a top and a bottom edge of the same extent with
/// a left and a right edge between them, each a step in brightness from
/// what is beside it. An entry, a text area, a button or a card is one; the
/// caller decides which is a place to type (`ranked`). This is what a
/// page's bare text area is: one light-grey pixel of border and nothing
/// inside, which no filled-shape detector sees.
pub fn outlined(pixels: &[u8], width: u32, [ax, ay, aw, ah]: [u32; 4]) -> Vec<[u32; 4]> {
    const STEP: i32 = 24;
    const MIN_W: u32 = 60;
    const MIN_H: u32 = 16;
    let luma = |x: u32, y: u32| {
        let p = ((y * width + x) * 4) as usize;
        (i32::from(pixels[p]) + i32::from(pixels[p + 1]) + i32::from(pixels[p + 2])) / 3
    };
    let (x1, y1) = (ax + aw, ay + ah);
    if aw < MIN_W + 2 || ah < MIN_H + 2 || pixels.len() < ((y1 * width) * 4) as usize {
        return Vec::new();
    }
    // A pixel on a horizontal edge differs from the one above it (so a
    // line's top row, and the first row after it); on a vertical edge, from
    // the one to its left.
    let h_edge = |x: u32, y: u32| y > ay && (luma(x, y) - luma(x, y - 1)).abs() > STEP;
    let v_edge = |x: u32, y: u32| x > ax && (luma(x, y) - luma(x - 1, y)).abs() > STEP;
    // Horizontal runs of edge pixels, at least MIN_W long, per row.
    let mut runs: Vec<(u32, u32, u32)> = Vec::new(); // (y, x0, x1 inclusive)
    for y in ay..y1 {
        let mut start = None;
        for x in ax..=x1 {
            let on = x < x1 && h_edge(x, y);
            match (on, start) {
                (true, None) => start = Some(x),
                (false, Some(s)) => {
                    if x - s >= MIN_W {
                        runs.push((y, s, x - 1));
                    }
                    start = None;
                }
                _ => {}
            }
        }
    }
    // Rounded corners: a top edge starts a few pixels inside its sides.
    let near = |a: u32, b: u32| a.abs_diff(b) <= 5;
    let side = |x: u32, top: u32, bottom: u32| {
        let rows = bottom - top - 1;
        let hit = (top + 1..bottom)
            .filter(|&y| (x.saturating_sub(5).max(ax)..=(x + 5).min(x1 - 1)).any(|c| v_edge(c, y)))
            .count() as u32;
        rows > 0 && hit * 10 >= rows * 8
    };
    let mut found: Vec<[u32; 4]> = Vec::new();
    for (i, &(ty, tx0, tx1)) in runs.iter().enumerate() {
        // The nearest bottom edge of the same extent, far enough below.
        let bottom = runs[i + 1..]
            .iter()
            .filter(|&&(by, bx0, bx1)| by >= ty + MIN_H && near(bx0, tx0) && near(bx1, tx1))
            .map(|&(by, _, _)| by)
            .find(|&by| side(tx0, ty, by) && side(tx1, ty, by));
        if let Some(by) = bottom {
            let r = [tx0, ty, tx1 - tx0 + 1, by - ty + 1];
            // An edge two pixels thick is one box, not two.
            if !found.iter().any(|f| {
                near(f[0], r[0]) && near(f[1], r[1]) && near(f[2], r[2]) && near(f[3], r[3])
            }) {
                found.push(r);
            }
        }
    }
    found
}

#[cfg(test)]
mod merge_tests {
    use super::{FieldSource, merge};

    #[test]
    fn agreement_first_then_offered_then_pixels_alone() {
        let (a, b, c, o) = (
            [0, 0, 50, 20],
            [0, 40, 50, 20],
            [0, 80, 50, 20],
            [5, 45, 30, 10],
        );
        let far = [200, 200, 40, 20];
        for (name, pixels, offered, want) in [
            (
                "nothing offered: the pixel ranking unchanged",
                vec![a, b, c],
                vec![],
                vec![(a, FieldSource::Pixels), (b, FieldSource::Pixels)],
            ),
            (
                "a pixel box the other source agrees with goes first",
                vec![a, b, c],
                vec![o],
                vec![(b, FieldSource::Both), (a, FieldSource::Pixels)],
            ),
            (
                "an offered area before a pixel box alone",
                vec![a, b],
                vec![far],
                vec![(far, FieldSource::Offered), (a, FieldSource::Pixels)],
            ),
            (
                "only offered",
                vec![],
                vec![far],
                vec![(far, FieldSource::Offered)],
            ),
        ] {
            assert_eq!(merge(&pixels, &offered, 2), want, "{name}");
        }
    }
}

#[cfg(test)]
mod outline_tests {
    use super::outlined;

    fn image(w: u32, h: u32, boxes: &[([u32; 4], u8)]) -> Vec<u8> {
        let mut px = vec![255u8; (w * h * 4) as usize];
        for &([x, y, bw, bh], shade) in boxes {
            for yy in y..y + bh {
                for xx in x..x + bw {
                    let edge = yy == y || yy == y + bh - 1 || xx == x || xx == x + bw - 1;
                    if edge {
                        let p = ((yy * w + xx) * 4) as usize;
                        px[p..p + 3].copy_from_slice(&[shade; 3]);
                    }
                }
            }
        }
        px
    }

    #[test]
    fn a_one_pixel_light_border_is_a_box_and_a_lone_line_is_not() {
        let px = image(
            400,
            300,
            &[([20, 40, 180, 36], 200), ([20, 120, 300, 80], 120)],
        );
        let mut found = outlined(&px, 400, [0, 0, 400, 300]);
        found.sort();
        assert_eq!(
            found,
            vec![[20, 40, 180, 36], [20, 120, 300, 80]],
            "{found:?}"
        );
        // A rule across the page with nothing below it is no box.
        let mut line = vec![255u8; 400 * 300 * 4];
        for x in 20..380 {
            let p = ((150 * 400 + x) * 4) as usize;
            line[p..p + 3].copy_from_slice(&[0; 3]);
        }
        assert!(outlined(&line, 400, [0, 0, 400, 300]).is_empty());
        // Too faint to be a border (a step under 24 levels) is nothing.
        let faint = image(400, 300, &[([20, 40, 180, 36], 240)]);
        assert!(outlined(&faint, 400, [0, 0, 400, 300]).is_empty());
    }
}
