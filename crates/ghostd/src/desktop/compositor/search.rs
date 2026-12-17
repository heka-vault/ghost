//! One bounded scan per output. Feed only current, verified perception
//! lines in reading order. OCR and scroll settling stay off the event loop.
use super::super::perception::Line;
use super::{Bind, Client, Failure, Stamp};

pub struct Found {
    pub text: String,
    pub rect: [u32; 4],
    pub output: u64,
    pub page: usize,
}

pub struct Search {
    query: Vec<String>,
    previous: Vec<Vec<String>>,
    pages: usize,
    source: Option<(u64, u64)>,
    hits: Vec<Found>,
}

fn normalized(s: &str) -> String {
    s.trim_matches(|c: char| c.is_ascii_punctuation())
        .to_lowercase()
}

/// Ignore stationary chrome, then require an unambiguous suffix/prefix
/// inside the scrolling region. Identical rows can support several scroll
/// distances. Picking the longest in that case could hide a real hit.
fn new_rows<T: Eq>(before: &[T], after: &[T]) -> Result<std::ops::Range<usize>, Failure> {
    let top = before.iter().zip(after).take_while(|(a, b)| a == b).count();
    let old = &before[top..];
    let new = &after[top..];
    let bottom = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let old = &old[..old.len() - bottom];
    let new = &new[..new.len() - bottom];
    // There must be both a row that left and a row that joined. A mere
    // insertion/removal, or a repaint of a stationary header, isn't a scroll.
    let mut overlaps = (1..old.len().min(new.len())).filter(|&n| old.ends_with(&new[..n]));
    let n = overlaps.next().ok_or(Failure::Changed)?;
    if overlaps.next().is_some() {
        return Err(Failure::Changed);
    }
    Ok(top + n..after.len() - bottom)
}

impl Search {
    pub fn new(query: &str) -> Option<Self> {
        let words: Vec<_> = query.split_whitespace().map(normalized).collect();
        if query.len() > 256 || words.is_empty() || words.iter().any(String::is_empty) {
            return None;
        }
        Some(Self {
            query: words,
            previous: vec![],
            pages: 0,
            source: None,
            hits: vec![],
        })
    }

    pub fn results(&self) -> &[Found] {
        &self.hits
    }

    /// Equal messages outside the overlap count separately. Never advance
    /// on missing or ambiguous overlap, or on an unchanged page.
    pub fn page(&mut self, stamp: Stamp, lines: &[Line]) -> Result<&[Found], Failure> {
        let source = (stamp.output, stamp.generation);
        if self.source.is_some_and(|old| old != source) || self.pages >= 32 || stamp.transform != 0
        {
            return Err(Failure::Changed);
        }
        let rows: Vec<Vec<String>> = lines
            .iter()
            .map(|l| l.words.iter().map(|w| normalized(&w.text)).collect())
            .collect();
        let fresh = if self.pages == 0 {
            0..rows.len()
        } else {
            new_rows(&self.previous, &rows)?
        };
        let mut hits = vec![];
        for (row, line) in rows[fresh.clone()].iter().zip(&lines[fresh]) {
            for (i, words) in row.windows(self.query.len()).enumerate() {
                if words != self.query {
                    continue;
                }
                let group = &line.words[i..i + words.len()];
                let mut left = u32::MAX;
                let mut top = u32::MAX;
                let mut right = 0;
                let mut bottom = 0;
                for word in group {
                    let [x, y, w, h] = word.rect;
                    left = left.min(x);
                    top = top.min(y);
                    right = right.max(x.saturating_add(w));
                    bottom = bottom.max(y.saturating_add(h));
                }
                if right > stamp.size[0]
                    || bottom > stamp.size[1]
                    || hits.len() == 32
                    || self.hits.len() + hits.len() >= 255
                {
                    return Err(Failure::Unavailable);
                }
                hits.push(Found {
                    text: group
                        .iter()
                        .map(|w| w.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                    rect: [left, top, right - left, bottom - top],
                    output: stamp.output,
                    page: self.pages,
                });
            }
        }
        self.source = Some(source);
        self.previous = rows;
        self.pages += 1;
        let first = self.hits.len();
        self.hits.extend(hits);
        Ok(&self.hits[first..])
    }
}

impl Client {
    /// Arm only after comparing the OCR source pixels to the fresh image.
    pub fn show_matches(&mut self, first: u8, hits: &[Found]) -> Result<(), Failure> {
        let frame = self.take()?;
        if hits.len() > 32 || first == 0 || usize::from(first) + hits.len() > 256 {
            return Err(Failure::Unavailable);
        }
        let mut bytes = Vec::new();
        for hit in hits {
            if hit.output != frame.output {
                return Err(Failure::Changed);
            }
            for v in hit.rect {
                bytes.extend(
                    u16::try_from(v)
                        .map_err(|_| Failure::Unavailable)?
                        .to_le_bytes(),
                );
            }
        }
        self.request(22, Some(frame), [i64::from(first), 0], &bytes)
            .map(drop)
    }

    /// Positive down, negative back toward the first matching page.
    pub fn scan(&mut self, surface: u64, steps: i32) -> Result<(), Failure> {
        let frame = self.take()?;
        if steps == 0 {
            return Err(Failure::Unavailable);
        }
        self.call(24, Some(frame), [surface as i64, i64::from(steps)], "")
            .map(drop)
    }

    /// Require the pointer to remain inside the intended scrolling region.
    pub fn scan_in(&mut self, bind: Bind, detents: i32) -> Result<(), Failure> {
        let frame = self.take()?;
        if bind.surface == 0
            || bind.rect[2] == 0
            || bind.rect[3] == 0
            || detents == 0
            || !(-100..=100).contains(&detents)
        {
            return Err(Failure::Unavailable);
        }
        self.bound(
            24,
            Some(frame),
            [bind.surface as i64, i64::from(detents)],
            bind,
            &[],
        )
        .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::perception::Word;
    use super::*;

    #[test]
    fn align_only_the_scrolling_region() {
        let first = ["Title", "Search", "old", "a", "b", "Footer"];
        let next = ["Title", "Search", "a", "b", "new", "Footer"];
        assert_eq!(new_rows(&first, &next).unwrap(), 4..5);
        assert!(new_rows(&first, &first).is_err());
        assert!(new_rows(&first, &["Title", "Search", "x", "y", "Footer"]).is_err());
        // Both a one-row and a two-row overlap fit the same observations.
        assert!(new_rows(&["old", "yes", "yes"], &["yes", "yes", "new"]).is_err());
        assert!(new_rows(&["yes"; 6], &["yes"; 6]).is_err());
    }

    #[test]
    fn count_only_new_rows_and_keep_repetitions() {
        let stamp = Stamp {
            output: 4,
            sequence: 1,
            epoch: 2,
            generation: 3,
            sample_ns: 5,
            commit: 1,
            origin: [0, 0],
            size: [800, 600],
            scale_milli: 1000,
            transform: 0,
            pointer: [0., 0.],
        };
        let mut search = Search::new("ghost").unwrap();
        for (page, count) in [
            ("A Ghost, ghost B", Some(2)),
            ("ghost B C ghost", Some(1)),
            ("ghost B C ghost", None),
            ("D E", None),
        ] {
            let lines: Vec<_> = page
                .split_whitespace()
                .map(|s| Line {
                    words: vec![Word {
                        text: s.to_string(),
                        rect: [10, 20, 30, 40],
                        confidence: 90.,
                    }],
                    rect: [10, 20, 30, 40],
                    confidence: 90.,
                })
                .collect();
            assert_eq!(
                search.page(stamp, &lines).ok().map(<[_]>::len),
                count,
                "{page}"
            );
        }
        assert_eq!(search.results().len(), 3);
    }
}
