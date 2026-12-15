//! A small, deliberately narrow template for high-contrast monochrome icons.
//! Match both the empty lens and a diagonal handle. Meaning remains a guess.
use super::Rect;

pub(super) fn magnifier(pixels: &[u8], stride: u32, [x, y, w, h]: Rect) -> bool {
    if !(20..=256).contains(&w) || !(20..=256).contains(&h) {
        return false;
    }
    // Sum of the three color channels works for both RGB and BGR.
    let shade = |i, j| {
        let offset = (((j + y) * stride + i + x) * 4) as usize;
        pixels[offset..offset + 3]
            .iter()
            .map(|&v| i32::from(v))
            .sum::<i32>()
    };
    let bg = shade(4, 4);
    let ink = |i, j| (shade(i, j) - bg).abs() > 240;
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
    for j in 4..h - 4 {
        for i in 4..w - 4 {
            if ink(i, j) {
                left = left.min(i);
                top = top.min(j);
                right = right.max(i);
                bottom = bottom.max(j);
            }
        }
    }
    let size = right.saturating_sub(left);
    if size < 12 || size.abs_diff(bottom.saturating_sub(top)) > size / 8 {
        return false;
    }
    let mut intersection = 0;
    let mut union = 0;
    for j in top..=bottom {
        for i in left..=right {
            let a = (i - left) as i32 * 50 / size as i32;
            let b = (j - top) as i32 * 50 / size as i32;
            let radius = (a - 16).pow(2) + (b - 16).pow(2);
            let template = (121..=289).contains(&radius) || (a >= 26 && (a - b).abs() <= 3);
            let actual = ink(i, j);
            intersection += i32::from(template && actual);
            union += i32::from(template || actual);
        }
    }
    intersection * 100 >= union * 65
}
