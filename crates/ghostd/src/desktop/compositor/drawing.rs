//! Literal labels and buffer-pixel paths. Never format the payload for logging.
use super::{Bind, Client, Failure, Image, Stamp};
use crate::desktop::output::{self, Drawing as Answer};
use crate::desktop::world::DrawnKind;

impl Client {
    pub(crate) fn answer(
        &mut self,
        stamp: Stamp,
        anchor: u64,
        command: &Answer,
    ) -> Result<u64, Failure> {
        let (args, payload) = match command {
            Answer::Begin => ([0, 0], Vec::new()),
            Answer::Dismiss => ([-1, 0], Vec::new()),
            Answer::Resolve => ([-2, 0], Vec::new()),
            Answer::Show {
                kind,
                text,
                geometry,
                lifetime_ms,
            } if text.len() <= output::MAX_TEXT && geometry.len() <= output::MAX_ITEMS => {
                let mut payload = Vec::with_capacity(1 + 8 * geometry.len() + text.len());
                payload.push(geometry.len() as u8);
                for rect in geometry {
                    for point in rect {
                        for coordinate in point {
                            payload.extend(coordinate.to_le_bytes());
                        }
                    }
                }
                payload.extend(text.as_bytes());
                debug_assert_eq!(*lifetime_ms == 0, *kind == DrawnKind::Question);
                ([*kind as i64, i64::from(*lifetime_ms)], payload)
            }
            _ => return Err(Failure::Unavailable),
        };
        self.bound(37, Some(stamp), args, Bind::surface(anchor), &payload)
            .map(|reply| reply.text_serial)
    }
}

pub enum Drawing<'a> {
    Underline([[u16; 2]; 2]),
    Box([[u16; 2]; 2]),
    Facts([[u16; 2]; 2], &'a str),
    Number([u16; 2], u8),
    Highlight([[u16; 2]; 2]),
    Circle([[u16; 2]; 2]),
    Arrow([[u16; 2]; 2]),
    Ink(&'a [[u16; 2]]),
    Label([u16; 2], &'a str),
    /// Oldest first. The final sample is the visible Ghost cursor.
    Cursor(&'a [[u16; 2]]),
}

fn encode(size: [u32; 2], list: &[Drawing<'_>]) -> Option<Vec<u8>> {
    if !(1..=64).contains(&list.len()) {
        return None;
    }
    let mut data = Vec::new();
    for item in list {
        use Drawing::*;
        let (kind, points, number, text): (u8, &[[u16; 2]], u8, &str) = match item {
            Underline(p) => (8, p, 0, ""),
            Box(p) => (9, p, 0, ""),
            Facts(p, s)
                if !s.is_empty() && !s.contains('\0') && p[0][0] < p[1][0] && p[0][1] < p[1][1] =>
            {
                (10, p, 0, s)
            }
            Number(p, n) if *n != 0 => (1, std::slice::from_ref(p), *n, ""),
            Highlight(p) => (2, p, 0, ""),
            Circle(p) => (3, p, 0, ""),
            Arrow(p) => (4, p, 0, ""),
            Ink(p) if p.len() >= 2 => (5, p, 0, ""),
            Label(p, s) if !s.is_empty() && !s.contains('\0') => (6, std::slice::from_ref(p), 0, s),
            Cursor(p) if !p.is_empty() => (7, p, 0, ""),
            _ => return None,
        };
        if points.len() > 128
            || text.len() > 255
            || data.len() + 4 + points.len() * 4 + text.len() > 4000
        {
            return None;
        }
        data.extend([kind, points.len() as u8, number, text.len() as u8]);
        for &[x, y] in points {
            if u32::from(x) >= size[0] || u32::from(y) >= size[1] {
                return None;
            }
            data.extend(x.to_le_bytes());
            data.extend(y.to_le_bytes());
        }
        data.extend(text.as_bytes());
    }
    Some(data)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Coral,
    Blue,
}

/// An owned list in surface-local logical coordinates. Edit the points,
/// text or style and submit the entire revised list atomically.
pub struct Marks {
    pub style: Style,
    pub items: Vec<Mark>,
}

#[derive(PartialEq, Eq)]
pub struct Mark {
    pub brush: u8,
    pub points: Vec<[u16; 2]>,
    pub number: u8,
    pub text: String,
}

impl Mark {
    pub fn drawing(&self) -> Option<Drawing<'_>> {
        let p = &self.points[..];
        Some(match self.brush {
            1 => Drawing::Number(*p.first()?, self.number),
            2 => Drawing::Highlight(p.try_into().ok()?),
            3 => Drawing::Circle(p.try_into().ok()?),
            4 => Drawing::Arrow(p.try_into().ok()?),
            5 => Drawing::Ink(p),
            6 => Drawing::Label(*p.first()?, &self.text),
            7 => Drawing::Cursor(p),
            8 => Drawing::Underline(p.try_into().ok()?),
            9 => Drawing::Box(p.try_into().ok()?),
            10 => Drawing::Facts(p.try_into().ok()?, &self.text),
            _ => return None,
        })
    }
}

impl Marks {
    fn decode(mut data: &[u8], style: u64) -> Option<Self> {
        let mut items = Vec::new();
        while !data.is_empty() {
            let [brush, n, number, len] = *data.first_chunk::<4>()?;
            let end = 4 + usize::from(n) * 4;
            let points = data
                .get(4..end)?
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| {
                    [
                        u16::from_le_bytes([p[0], p[1]]),
                        u16::from_le_bytes([p[2], p[3]]),
                    ]
                })
                .collect();
            let text = std::str::from_utf8(data.get(end..end + usize::from(len))?).ok()?;
            if items.len() >= 64 || !(1..=128).contains(&n) {
                return None;
            }
            items.push(Mark {
                brush,
                points,
                number,
                text: text.to_owned(),
            });
            data = &data[end + text.len()..];
        }
        Some(Self {
            style: if style == 1 {
                Style::Blue
            } else {
                Style::Coral
            },
            items,
        })
    }
}

impl Client {
    pub fn marks(&mut self, image: &Image, id: u64) -> Result<Marks, Failure> {
        self.marks_at(image.stamp, id)
    }

    pub fn marks_at(&mut self, stamp: super::Stamp, id: u64) -> Result<Marks, Failure> {
        let reply = self.call(21, Some(stamp), [id as i64, 0], "")?;
        Marks::decode(&reply.payload, reply.editors).ok_or(Failure::Unavailable)
    }

    pub fn anchor(&mut self, id: u64, style: Style, list: &[Drawing<'_>]) -> Result<(), Failure> {
        let frame = self.take()?;
        let bytes = if list.is_empty() {
            Vec::new()
        } else {
            encode([65536; 2], list).ok_or(Failure::Unavailable)?
        };
        self.request(
            20,
            Some(frame),
            [id as i64, i64::from(style == Style::Blue)],
            &bytes,
        )
        .map(drop)
    }

    /// Hide speech feedback while keeping the operator's annotations visible.
    pub fn hide_drawing(&mut self) -> Result<(), Failure> {
        self.call(28, None, [0, 0], "").map(drop)
    }

    pub fn clear_annotations(&mut self) -> Result<(), Failure> {
        let stamp = self.take()?;
        self.call(29, Some(stamp), [0, 0], "").map(drop)
    }

    /// Annotation layer count and strokes actually painted for this anchor.
    pub fn rendered_marks(&mut self, stamp: super::Stamp, id: u64) -> Result<[u64; 2], Failure> {
        let reply = self.call(30, Some(stamp), [id as i64, 0], "")?;
        render_counts(&reply)
    }

    /// Strokes and the last painted label's bounds in output buffer pixels,
    /// from the same compositor commit.
    pub fn rendered_note(
        &mut self,
        stamp: super::Stamp,
        id: u64,
    ) -> Result<(u64, Option<[u32; 4]>), Failure> {
        let reply = self.call(30, Some(stamp), [id as i64, 1], "")?;
        let [_, painted] = render_counts(&reply)?;
        let rect = [
            reply.hit,
            reply.keyboard,
            reply.pointer_focus,
            reply.text_serial,
        ];
        let [x, y, w, h] = rect.map(|n| u32::try_from(n).unwrap_or(u32::MAX));
        let [width, height] = stamp.size;
        let ink =
            (w != 0 && h != 0 && w <= width.saturating_sub(x) && h <= height.saturating_sub(y))
                .then_some([x, y, w, h]);
        Ok((painted, ink))
    }

    /// Atomically replace the overlay on one output. No input permit is issued.
    pub fn draw(&mut self, image: &Image, list: &[Drawing<'_>]) -> Result<(), Failure> {
        self.draw_at(image.stamp, list)
    }

    /// The same, on the output and mapping of an export's stamp.
    pub fn draw_at(&mut self, stamp: super::Stamp, list: &[Drawing<'_>]) -> Result<(), Failure> {
        let bytes = encode(stamp.size, list).ok_or(Failure::Unavailable)?;
        self.request(15, Some(stamp), [0, 0], &bytes).map(drop)
    }
}

fn render_counts(reply: &super::Receipt) -> Result<[u64; 2], Failure> {
    let (chunks, extra) = reply.payload.as_chunks::<8>();
    let [layers, painted] = chunks else {
        return Err(Failure::Unavailable);
    };
    if !extra.is_empty() {
        return Err(Failure::Unavailable);
    }
    Ok([u64::from_le_bytes(*layers), u64::from_le_bytes(*painted)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_and_move() {
        let bytes = encode(
            [800, 600],
            &[
                Drawing::Facts([[1, 1], [60, 100]], "one\ntwo\nthree"),
                Drawing::Circle([[50, 100], [70, 100]]),
            ],
        )
        .unwrap();
        let mut list = Marks::decode(&bytes, 1).unwrap();
        assert!(list.style == Style::Blue);
        list.items[1].points[0][0] += 1;
        let updated = list
            .items
            .iter()
            .map(Mark::drawing)
            .collect::<Option<Vec<_>>>()
            .unwrap();
        assert_ne!(encode([800, 600], &updated).unwrap(), bytes);
        for len in [1, 3, 5, bytes.len() - 1] {
            assert!(Marks::decode(&bytes[..len], 0).is_none(), "len={len}");
        }
    }

    #[test]
    fn bounded_display_list() {
        let path = [[1, 2]; 129];
        for (i, item) in [
            Drawing::Number([0, 0], 0),
            Drawing::Label([0, 0], "a\0b"),
            Drawing::Cursor(&[]),
            Drawing::Ink(&path),
            Drawing::Ink(&path[..1]),
            Drawing::Arrow([[1, 2], [10, 0]]),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(encode([10, 10], &[item]).is_none(), "invalid drawing {i}");
        }
        assert_eq!(
            encode([10, 10], &[Drawing::Label([1, 2], "é")]).unwrap(),
            [6, 1, 0, 2, 1, 0, 2, 0, 195, 169]
        );
    }
}
