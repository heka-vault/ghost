//! 64-pixel tiles over one tightly packed 4-byte-per-pixel image. A tile is
//! compared byte for byte against the last image the map consumed, never
//! against the producer's damage alone: damage of skipped buffers is lost.

pub const TILE: u32 = 64;

/// Left, top, width and height in image pixels.
pub type Rect = [u32; 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub width: u32,
    pub height: u32,
    pub cols: u32,
    pub rows: u32,
}

impl Grid {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            cols: width.div_ceil(TILE),
            rows: height.div_ceil(TILE),
        }
    }

    /// Number of tiles.
    pub fn tiles(&self) -> usize {
        (self.cols * self.rows) as usize
    }

    pub fn rect(&self, tile: usize) -> Rect {
        let col = tile as u32 % self.cols;
        let row = tile as u32 / self.cols;
        let x = col * TILE;
        let y = row * TILE;
        [x, y, TILE.min(self.width - x), TILE.min(self.height - y)]
    }

    /// Every tile any pixel of the rectangle falls in.
    pub fn covering(&self, [x, y, w, h]: Rect) -> impl Iterator<Item = usize> + '_ {
        let right = (x.saturating_add(w)).min(self.width);
        let bottom = (y.saturating_add(h)).min(self.height);
        let (c0, r0) = (x / TILE, y / TILE);
        let (c1, r1) = if right > x && bottom > y {
            ((right - 1) / TILE + 1, (bottom - 1) / TILE + 1)
        } else {
            (c0, r0)
        };
        (r0..r1).flat_map(move |r| (c0..c1).map(move |c| (r * self.cols + c) as usize))
    }
}

/// A set of tiles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tiles {
    bits: Vec<u64>,
    len: usize,
}

impl Tiles {
    pub fn new(len: usize) -> Self {
        Self {
            bits: vec![0; len.div_ceil(64)],
            len,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn set(&mut self, i: usize) {
        self.bits[i / 64] |= 1 << (i % 64);
    }

    pub fn get(&self, i: usize) -> bool {
        i < self.len && self.bits[i / 64] & (1 << (i % 64)) != 0
    }

    pub fn count(&self) -> usize {
        self.bits.iter().map(|b| b.count_ones() as usize).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.bits.iter().all(|&b| b == 0)
    }

    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.len).filter(|&i| self.get(i))
    }

    pub fn touches(&self, grid: &Grid, rect: Rect) -> bool {
        grid.covering(rect).any(|i| self.get(i))
    }
}

/// What one comparison found and how much the producer's damage hint missed.
pub struct Diff {
    pub changed: Tiles,
    /// Changed tiles the damage hint did not name. Nonzero means damage
    /// alone would have left stale evidence.
    pub outside_hint: usize,
}

fn same_tile(grid: &Grid, old: &[u8], new: &[u8], tile: usize) -> bool {
    let [x, y, w, h] = grid.rect(tile);
    let stride = grid.width as usize * 4;
    (y..y + h).all(|row| {
        let start = row as usize * stride + x as usize * 4;
        let end = start + w as usize * 4;
        old[start..end] == new[start..end]
    })
}

/// Compare every tile. Tiles under the damage hint go first so a caller that
/// publishes invalidation early can do so, but the hint never skips a tile.
pub fn diff(grid: &Grid, old: &[u8], new: &[u8], hint: &[Rect]) -> Diff {
    let len = grid.tiles();
    let mut changed = Tiles::new(len);
    let mut hinted = Tiles::new(len);
    for &rect in hint {
        for tile in grid.covering(rect) {
            hinted.set(tile);
        }
    }
    for tile in hinted.iter().chain((0..len).filter(|&t| !hinted.get(t))) {
        if !same_tile(grid, old, new, tile) {
            changed.set(tile);
        }
    }
    let outside_hint = changed.iter().filter(|&t| !hinted.get(t)).count();
    Diff {
        changed,
        outside_hint,
    }
}

/// A cheap 64-bit digest of a rectangle's pixels: appearance and effect
/// baselines. Equal digests are treated as equal appearance only together
/// with equal size; a collision can at worst merge two duplicates, which
/// makes the map more careful, never less.
pub fn digest(pixels: &[u8], width: u32, [x, y, w, h]: Rect) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325 ^ (u64::from(w) << 32 | u64::from(h));
    let stride = width as usize * 4;
    for row in y..y + h {
        let start = row as usize * stride + x as usize * 4;
        let (words, rest) = pixels[start..start + w as usize * 4].as_chunks::<8>();
        for word in words {
            hash = (hash ^ u64::from_le_bytes(*word)).wrapping_mul(0x0000_0100_0000_01b3);
            hash ^= hash >> 29;
        }
        for &byte in rest {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

pub fn overlaps([x, y, w, h]: Rect, [a, b, c, d]: Rect) -> bool {
    x < a + c && a < x + w && y < b + d && b < y + h
}

pub fn contains([x, y, w, h]: Rect, [a, b, c, d]: Rect) -> bool {
    a >= x && b >= y && a + c <= x + w && b + d <= y + h
}

pub fn union([x, y, w, h]: Rect, [a, b, c, d]: Rect) -> Rect {
    let left = x.min(a);
    let top = y.min(b);
    [
        left,
        top,
        (x + w).max(a + c) - left,
        (y + h).max(b + d) - top,
    ]
}

/// Grow by a margin, clamped to the image.
pub fn pad([x, y, w, h]: Rect, margin: u32, grid: &Grid) -> Rect {
    let left = x.saturating_sub(margin);
    let top = y.saturating_sub(margin);
    [
        left,
        top,
        (x + w + margin).min(grid.width) - left,
        (y + h + margin).min(grid.height) - top,
    ]
}
