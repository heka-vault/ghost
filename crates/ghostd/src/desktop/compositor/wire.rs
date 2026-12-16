//! Private Linux ABI from compositor/protocol.h. Never serialize a frame or literal.
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::{fs::FileExt, net::UnixDatagram};
use std::sync::Arc;
use std::time::Duration;

const SLOT: u64 = 36 * 1024 * 1024;
const REPLY: Duration = Duration::from_millis(300);

fn monotonic_ns() -> u64 {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}
const SPRITE: u64 = 4096 * 2160 * 4 + 8;
/// The plain slot's window records follow the sprite (protocol.h GEOMETRY).
const GEOMETRY: u64 = SPRITE + 256 * 256 * 4;
/// Plain slots follow the four displayed slots.
const OUTPUTS: u64 = 4;
/// At most MAX_WINDOWS records, so word 31 is at most 65.
const MAX_WINDOWS: u64 = 64;
const HEADER: usize = 12;
const SURFACE: usize = 10;

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn words(data: &[u8]) -> io::Result<Vec<u64>> {
    if !data.len().is_multiple_of(8) {
        return Err(invalid());
    }
    Ok(data
        .as_chunks::<8>()
        .0
        .iter()
        .map(|w| u64::from_le_bytes(*w))
        .collect())
}

#[derive(Clone, Copy)]
pub struct Stamp {
    pub output: u64,
    pub sequence: u64,
    pub epoch: u64,
    pub generation: u64,
    pub sample_ns: u64,
    /// Zero denotes clean pixels sampled ahead of scanout. Only hover motion
    /// can use that image. Wait for a committed image before pressing.
    pub commit: u64,
    pub origin: [i32; 2],
    pub size: [u32; 2],
    pub scale_milli: u32,
    pub transform: u32,
    pub pointer: [f64; 2],
}

/// One floating window's content as the plain view drew it, in global
/// logical pixels (compositor/README.md, "Same-frame inspection"). Join by
/// `id` with WINDOWS; the shadow is measured from the outer window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub id: u64,
    pub content: [i32; 4],
    pub radius: i32,
    /// Left, top, right and bottom shadow extents.
    pub shadow: [i32; 4],
}

pub struct Image {
    pub stamp: Stamp,
    pub stride: usize,
    pub format: u32,
    pub damage_extents: [i32; 4],
    pub skipped: u64,
    pub pixels: Vec<u8>,
    pub hotspot: [i32; 2],
    pub sprite_size: [u32; 2],
    pub sprite: Vec<u8>,
    /// The same frame without blur, shadow, rounding, cursor or Ghost's
    /// marks, at the same stride, when PAIRED asked for it (FX only).
    /// Target finding and OCR read this; the person sees `pixels`.
    pub plain: Option<Vec<u8>>,
    /// Floating windows on this output as the plain view drew them.
    pub windows: Vec<Geometry>,
}

pub enum Update {
    Scene(Box<Image>),
    Presentation {
        output: u64,
        commit: u64,
        ns: u64,
        presented: bool,
        refresh_ns: u64,
        flags: u64,
        retrace: u64,
    },
    Removed(u64),
    Superseded,
}

/// Read on the observer thread. No control socket or input authority.
pub struct Observer {
    pub(super) stream: UnixDatagram,
    pub(super) pixels: File,
}

impl Observer {
    pub fn receive(&self) -> io::Result<Update> {
        let mut buf = [0; 257];
        let n = self.stream.recv(&mut buf)?;
        if n != 256 {
            return Err(invalid());
        }
        let w = words(&buf[..n])?;
        match w[0] {
            1 => self.copy(&w),
            2 => Ok(Update::Presentation {
                output: w[1],
                commit: w[3],
                ns: w[4],
                presented: w[26] != 0,
                refresh_ns: w[27],
                flags: w[28],
                retrace: w[29],
            }),
            3 => Ok(Update::Removed(w[1])),
            _ => Err(invalid()),
        }
    }

    fn copy(&self, w: &[u64]) -> io::Result<Update> {
        if w[1] == 0
            || w[2] == 0
            || w[6] >= 4
            || !(1..=4096).contains(&w[10])
            || !(1..=2160).contains(&w[11])
            || !(1..=16000).contains(&w[12])
            || w[13] > 7
            || !(w[10] * 4..=16384).contains(&w[14])
            || !matches!(w[15], 0x34325258 | 0x34325241)
            || w[24] > 256
            || w[25] > 256
            || w[31] > MAX_WINDOWS + 1
        {
            return Err(invalid());
        }
        let base = SLOT * w[6];
        let current = || -> io::Result<bool> {
            let mut seq = [0; 8];
            self.pixels.read_exact_at(&mut seq, base)?;
            Ok(u64::from_le_bytes(seq) == w[2])
        };
        if !current()? {
            return Ok(Update::Superseded);
        }
        let mut pixels = vec![0; (w[14] * w[11]) as usize];
        let mut sprite = vec![0; (4 * w[24] * w[25]) as usize];
        self.pixels.read_exact_at(&mut pixels, base + 8)?;
        self.pixels.read_exact_at(&mut sprite, base + SPRITE)?;
        // The plain twin of a committed frame, read under the same sequence.
        let paired = if w[31] != 0 && w[3] != 0 {
            self.plain(w)?
        } else {
            None
        };
        if !current()? {
            return Ok(Update::Superseded);
        }
        let (plain, windows) = paired.map_or((None, vec![]), |(p, g)| (Some(p), g));
        let stamp = Stamp {
            output: w[1],
            sequence: w[2],
            commit: w[3],
            sample_ns: w[4],
            epoch: w[5],
            generation: w[30],
            origin: [w[8] as i32, w[9] as i32],
            size: [w[10] as u32, w[11] as u32],
            scale_milli: w[12] as u32,
            transform: w[13] as u32,
            pointer: [w[20] as i64 as f64 / 1000., w[21] as i64 as f64 / 1000.],
        };
        Ok(Update::Scene(Box::new(Image {
            stamp,
            stride: w[14] as usize,
            format: w[15] as u32,
            damage_extents: std::array::from_fn(|i| w[16 + i] as i32),
            skipped: w[7],
            pixels,
            hotspot: [w[22] as i32, w[23] as i32],
            sprite_size: [w[24] as u32, w[25] as u32],
            sprite,
            plain,
            windows,
        })))
    }

    /// Slot `w[6] + 4`: the plain pixels and `w[31] - 1` geometry records.
    /// A plain slot already overwritten is dropped, never mixed with
    /// another frame's pixels.
    fn plain(&self, w: &[u64]) -> io::Result<Option<(Vec<u8>, Vec<Geometry>)>> {
        let base = SLOT * (w[6] + OUTPUTS);
        let current = || -> io::Result<bool> {
            let mut seq = [0; 8];
            self.pixels.read_exact_at(&mut seq, base)?;
            Ok(u64::from_le_bytes(seq) == w[2])
        };
        if !current()? {
            return Ok(None);
        }
        let mut pixels = vec![0; (w[14] * w[11]) as usize];
        self.pixels.read_exact_at(&mut pixels, base + 8)?;
        let mut records = vec![0; (w[31] - 1) as usize * 80];
        self.pixels.read_exact_at(&mut records, base + GEOMETRY)?;
        if !current()? {
            return Ok(None);
        }
        Ok(Some((pixels, geometry(&records)?)))
    }
}

/// Ten little-endian words per window: unsigned id, then signed content
/// x, y, width, height, outer radius and the four shadow extents.
fn geometry(data: &[u8]) -> io::Result<Vec<Geometry>> {
    if !data.len().is_multiple_of(80) {
        return Err(invalid());
    }
    let w = words(data)?;
    Ok(w.as_chunks::<10>()
        .0
        .iter()
        .map(|v| {
            let i = |n: usize| v[n] as i64 as i32;
            Geometry {
                id: v[0],
                content: [i(1), i(2), i(3), i(4)],
                radius: i(5),
                shadow: [i(6), i(7), i(8), i(9)],
            }
        })
        .collect())
}

pub struct Surface {
    pub id: u64,
    pub commit: u64,
    pub bounds: [i32; 4],
    pub visible_extents: [i32; 4],
}

pub struct Receipt {
    pub status: u64,
    pub epoch: u64,
    pub generation: u64,
    pub serial: u64,
    pub hit: u64,
    pub keyboard: u64,
    pub pointer_focus: u64,
    pub pointer: [f64; 2],
    pub text_serial: u64,
    pub editors: u64,
    pub stack: Vec<Surface>,
    pub(super) payload: Vec<u8>,
}

fn decode(data: &[u8]) -> io::Result<Receipt> {
    let w = words(data)?;
    if w.len() < HEADER || w[0] > 3 || w[7] > 128 || w.len() != HEADER + SURFACE * w[7] as usize {
        return Err(invalid());
    }
    Ok(Receipt {
        status: w[0],
        payload: Vec::new(),
        epoch: w[1],
        generation: w[2],
        serial: w[3],
        hit: w[4],
        keyboard: w[5],
        pointer_focus: w[6],
        pointer: [w[8] as i64 as f64 / 1000., w[9] as i64 as f64 / 1000.],
        text_serial: w[10],
        editors: w[11],
        stack: w[HEADER..]
            .as_chunks::<SURFACE>()
            .0
            .iter()
            .map(|v| Surface {
                id: v[0],
                commit: v[1],
                bounds: std::array::from_fn(|i| v[2 + i] as i32),
                visible_extents: std::array::from_fn(|i| v[6 + i] as i32),
            })
            .collect(),
    })
}

#[derive(Clone)]
pub struct Stop(Arc<File>);
impl Stop {
    /// The owner's own copy of the Stop eventfd (descriptor 82), so Stop
    /// reaches the compositor without the worker or its channel.
    pub fn from_fd(fd: std::os::fd::OwnedFd) -> Self {
        Self(Arc::new(File::from(fd)))
    }

    /// Independent of observer and request locks. Read heartbeat for the last serial.
    pub fn signal(&self) -> io::Result<()> {
        (&*self.0).write_all(&1u64.to_ne_bytes())
    }
}

pub struct Channel {
    socket: UnixDatagram,
    pub(super) stop: Stop,
    permit: u64,
    pub(super) closed: bool,
}

impl Channel {
    pub fn open(socket: UnixDatagram, event: File) -> io::Result<Self> {
        socket.set_write_timeout(Some(Duration::from_millis(20)))?;
        // A reply waits for the compositor's own loop, which may be painting
        // two outputs on a loaded machine. A reply later than this retires
        // the channel, so the bound is generous; Stop never waits on it.
        socket.set_read_timeout(Some(REPLY))?;
        Ok(Self {
            socket,
            stop: Stop(Arc::new(event)),
            // The compositor keeps one last permit for the session. A
            // replacement worker starts above every permit before it: the
            // monotonic clock in nanoseconds only grows.
            permit: monotonic_ns(),
            closed: false,
        })
    }

    pub fn close(&mut self) {
        if !self.closed {
            self.closed = true;
            let _ = self.stop.signal();
            let _ = self.socket.shutdown(std::net::Shutdown::Both);
        }
    }

    pub fn exchange(
        &mut self,
        op: u64,
        frame: Option<Stamp>,
        args: [i64; 2],
        literal: &[u8],
    ) -> io::Result<Receipt> {
        if self.closed || literal.len() > 4000 {
            return Err(invalid());
        }
        self.permit = self.permit.checked_add(1).ok_or_else(invalid)?;
        let [output, seq, epoch, generation] =
            frame.map_or([0; 4], |f| [f.output, f.sequence, f.epoch, f.generation]);
        let mut request = Vec::with_capacity(64 + literal.len());
        for v in [
            op,
            output,
            seq,
            epoch,
            generation,
            self.permit,
            args[0] as u64,
            args[1] as u64,
        ] {
            request.extend_from_slice(&v.to_le_bytes());
        }
        request.extend_from_slice(literal);
        let mut buf = [0; 8 * HEADER + 320 * 64 + 1];
        let result = (|| {
            if self.socket.send(&request)? != request.len() {
                return Err(invalid());
            }
            let n = self.socket.recv(&mut buf)?;
            if matches!(op, 17 | 21) && n >= HEADER * 8 && buf[..8] == [0; 8] {
                let mut receipt = decode(&buf[..HEADER * 8])?;
                let bytes = &buf[HEADER * 8..n];
                if (op == 17 && (bytes.len() > 64 * 320 || !bytes.len().is_multiple_of(320)))
                    || (op == 21 && bytes.len() > 4000)
                {
                    return Err(invalid());
                }
                receipt.payload = bytes.to_vec();
                Ok(receipt)
            } else {
                decode(&buf[..n])
            }
        })();
        // A late reply must never be mistaken for a subsequent receipt.
        if result.is_err() {
            self.close();
        }
        result
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_truncation_excess_and_oversize() {
        for (count, n, valid) in [
            (0u64, 96, true),
            (1, 96, false),
            (1, 176, true),
            (0, 97, false),
            (129, 96, false),
            (u64::MAX, 96, false),
        ] {
            let mut data = vec![0; n];
            data[56..64].copy_from_slice(&count.to_le_bytes());
            assert_eq!(decode(&data).is_ok(), valid, "count={count} n={n}");
        }
    }

    #[test]
    fn geometry_records_decode_signed_words() {
        let mut data = Vec::new();
        for v in [7u64, (-12i64) as u64, 40, 300, 200, 10, 1, 2, 3, 4] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        let g = geometry(&data).unwrap();
        assert_eq!(
            g,
            vec![Geometry {
                id: 7,
                content: [-12, 40, 300, 200],
                radius: 10,
                shadow: [1, 2, 3, 4]
            }]
        );
        assert!(geometry(&data[..79]).is_err(), "a torn record");
        assert!(geometry(&[]).unwrap().is_empty());
    }

    /// One frame record and a pixel file laid out as compositor/ghost.c
    /// writes them: slot 1 displayed, slot 5 plain with one window.
    #[test]
    fn a_paired_frame_carries_both_views_under_one_sequence() {
        use std::os::unix::fs::FileExt as _;
        for (plain_seq, word31, expect_plain) in [
            (9u64, 2u64, true),
            (8, 2, false), // plain slot overwritten by an older pair
            (9, 0, false), // an ordinary sample
        ] {
            let file = tempfile::tempfile().unwrap();
            let (w, h, stride) = (4u64, 2u64, 16u64);
            let base = SLOT;
            file.write_all_at(&9u64.to_le_bytes(), base).unwrap();
            file.write_all_at(&[1; 32], base + 8).unwrap();
            let plain = SLOT * 5;
            file.write_all_at(&plain_seq.to_le_bytes(), plain).unwrap();
            file.write_all_at(&[2; 32], plain + 8).unwrap();
            let mut record = Vec::new();
            for v in [42u64, 10, 20, 30, 40, 8, 0, 0, 0, 0] {
                record.extend_from_slice(&v.to_le_bytes());
            }
            file.write_all_at(&record, plain + GEOMETRY).unwrap();
            let mut f = [0u64; 32];
            f[0] = 1;
            f[1] = 3;
            f[2] = 9;
            f[3] = 5;
            f[6] = 1;
            f[10] = w;
            f[11] = h;
            f[12] = 1000;
            f[14] = stride;
            f[15] = 0x34325258;
            f[31] = word31;
            let (a, _b) = UnixDatagram::pair().unwrap();
            let observer = Observer {
                stream: a,
                pixels: file,
            };
            let Update::Scene(image) = observer.copy(&f).unwrap() else {
                panic!("not a scene for {plain_seq} {word31}");
            };
            assert_eq!(image.pixels, vec![1; 32]);
            assert_eq!(
                image.plain.is_some(),
                expect_plain,
                "plain seq {plain_seq}, word 31 {word31}"
            );
            if expect_plain {
                assert_eq!(image.plain.as_deref(), Some(&[2u8; 32][..]));
                assert_eq!(image.windows[0].id, 42);
                assert_eq!(image.windows[0].content, [10, 20, 30, 40]);
            }
        }
    }

    #[test]
    fn lost_receipt_retires_channel() {
        let (a, b) = UnixDatagram::pair().unwrap();
        let mut channel = Channel::open(a, File::open("/dev/null").unwrap()).unwrap();
        b.send(&[0; 7]).unwrap();
        assert!(channel.exchange(3, None, [0, 0], b"").is_err());
        assert!(channel.closed);
        assert!(channel.exchange(3, None, [0, 0], b"").is_err());
        let mut buf = [0; 100];
        assert_eq!(b.recv(&mut buf).unwrap(), 64);
        b.set_nonblocking(true).unwrap();
        assert!(!matches!(b.recv(&mut buf),Ok(n) if n>0));
    }
}
