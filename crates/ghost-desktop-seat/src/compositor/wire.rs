//! Private Linux ABI from compositor/protocol.h. Never serialize a frame or literal.
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::{fs::FileExt, net::UnixDatagram};
use std::sync::Arc;
use std::time::Duration;

const SLOT: u64 = 36 * 1024 * 1024;
/// The first wait for a reply. The compositor answers from its own event
/// loop, which a frame's render and readback of every output can hold:
/// tens of milliseconds on a GPU, several hundred on a software-rendered
/// or virtual machine (the VM round of 16 December missed 300 ms). Nothing
/// waits on this but the request itself: Stop has its own descriptor, and
/// a request is never replayed, so a generous wait costs only latency.
pub(super) const REPLY: Duration = Duration::from_secs(2);
/// The longest wait the budget adapts to (twice the slowest reply seen).
/// Past it the request is retired as uncertain and the channel carries on.
const REPLY_MOST: Duration = Duration::from_secs(6);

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
/// The plain slot's field records follow the geometry (protocol.h FIELDS_AT).
const FIELDS_AT: u64 = GEOMETRY + MAX_WINDOWS * 80;
const MAX_FIELDS: u64 = 64;
/// struct field: fourteen words.
const FIELD: usize = 112;
const HEADER: usize = 12;
const SURFACE: usize = 10;
/// Protocol v2 request header: ten words before the literal.
pub(super) const REQUEST: usize = 80;

/// What one input is bound to (protocol v2): the surface the request
/// resolved to (the keyboard destination for keys and text, the surface
/// under the pointer for a press or a scroll) and the target's box in buffer
/// pixels of the stamp's output. The compositor refuses, never redirects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bind {
    pub surface: u64,
    pub rect: [u16; 4],
}

impl Bind {
    pub fn surface(surface: u64) -> Self {
        Self {
            surface,
            rect: [0; 4],
        }
    }

    /// A box clipped to u16; an empty one is refused by a press.
    pub fn at(surface: u64, [x, y, w, h]: [u32; 4]) -> Self {
        let c = |v: u32| v.min(u32::from(u16::MAX)) as u16;
        Self {
            surface,
            rect: [c(x), c(y), c(w), c(h)],
        }
    }
}

/// A surface's text input and protection (protocol.h struct field).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub surface: u64,
    pub flags: u64,
    /// text-input-v3 content purpose: 8 password, 9 PIN.
    pub purpose: u32,
    /// text-input-v3 content hints: 64 hidden text, 128 sensitive data.
    pub hint: u32,
    /// The surface's buffer scale, in thousandths.
    pub scale_milli: u32,
    /// Visible extents, global logical: left, top, right, bottom.
    pub visible: [i32; 4],
    /// The editor's cursor rectangle, global logical x, y, width, height.
    pub cursor: [i32; 4],
}

impl Field {
    pub const TEXT_ENABLED: u64 = 1;
    pub const PROTECTED_INPUT: u64 = 2;
    pub const PROTECTED_APP: u64 = 4;
    const SURROUNDING_KNOWN: u64 = 8;
    const SURROUNDING_NONEMPTY: u64 = 16;

    /// Whether the focused editor currently reports any surrounding text.
    /// An editor can omit surrounding text, and protected inputs always do.
    pub fn nonempty(self) -> Option<bool> {
        (self.editing()
            && !self.protected_input()
            && !self.protected_app()
            && self.flags & Self::SURROUNDING_KNOWN != 0)
            .then_some(self.flags & Self::SURROUNDING_NONEMPTY != 0)
    }

    pub fn editing(&self) -> bool {
        self.flags & Self::TEXT_ENABLED != 0
    }

    pub fn protected_input(&self) -> bool {
        self.flags & Self::PROTECTED_INPUT != 0
    }

    pub fn protected_app(&self) -> bool {
        self.flags & Self::PROTECTED_APP != 0
    }
}

/// Fourteen little-endian words per field.
pub(super) fn fields(data: &[u8]) -> io::Result<Vec<Field>> {
    if !data.len().is_multiple_of(FIELD) {
        return Err(invalid());
    }
    let w = words(data)?;
    Ok(w.as_chunks::<14>()
        .0
        .iter()
        .map(|v| {
            let i = |n: usize| v[n] as i64 as i32;
            Field {
                surface: v[0],
                flags: v[1],
                purpose: v[2] as u32,
                hint: v[3] as u32,
                scale_milli: v[4].min(u64::from(u32::MAX)) as u32,
                visible: [i(6), i(7), i(8), i(9)],
                cursor: [i(10), i(11), i(12), i(13)],
            }
        })
        .collect())
}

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
    /// Text inputs and protected surfaces as of the plain view's frame.
    pub fields: Vec<Field>,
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
    /// This output's slot was overwritten before it was read: a newer
    /// export of the same output follows. Nothing else is lost.
    Superseded(u64),
}

/// A frame packet's backing bytes, copied before the exporter can replace
/// them. The disposable latency relay republishes them at delivery time.
#[cfg(any(test, feature = "test-helpers"))]
pub struct RelayPixels(Vec<(u64, Vec<u8>)>);

#[cfg(any(test, feature = "test-helpers"))]
impl RelayPixels {
    pub fn read(file: &File, packet: &[u8; 256]) -> io::Result<Self> {
        let w = words(packet)?;
        if w[0] != 1 {
            return Ok(Self(Vec::new()));
        }
        if w[6] >= OUTPUTS
            || w[14] > 16384
            || w[11] > 2160
            || w[24] > 256
            || w[25] > 256
            || w[31] > MAX_WINDOWS + 1
        {
            return Err(invalid());
        }
        let pixels = (w[14] * w[11]) as usize;
        let base = SLOT * w[6];
        let seq = w[2].to_le_bytes();
        let mut spans = Vec::new();
        let mut copy = |at, len| -> io::Result<()> {
            let mut bytes = vec![0; len];
            file.read_exact_at(&mut bytes, at)?;
            spans.push((at, bytes));
            Ok(())
        };
        let same = |at| -> io::Result<()> {
            let mut found = [0; 8];
            file.read_exact_at(&mut found, at)?;
            (found == seq).then_some(()).ok_or_else(invalid)
        };
        same(base)?;
        copy(base, pixels + 8)?;
        if w[24] * w[25] != 0 {
            copy(base + SPRITE, (4 * w[24] * w[25]) as usize)?;
        }
        if w[31] != 0 && w[3] != 0 {
            let plain = base + SLOT * OUTPUTS;
            same(plain)?;
            copy(plain, pixels + 8)?;
            copy(
                plain + GEOMETRY,
                (MAX_WINDOWS * 80 + 8 + MAX_FIELDS * FIELD as u64) as usize,
            )?;
            same(plain)?;
        }
        same(base)?;
        Ok(Self(spans))
    }

    pub fn publish(self, file: &File) -> io::Result<()> {
        // The observer checks sequences on both sides of its read. Keep a
        // slot at zero until all its bytes (including metadata) are ready.
        let mut slots = Vec::new();
        for (at, bytes) in self.0 {
            if at % SLOT == 0 {
                file.write_all_at(&[0; 8], at)?;
                file.write_all_at(&bytes[8..], at + 8)?;
                slots.push((at, bytes[..8].try_into().unwrap()));
            } else {
                file.write_all_at(&bytes, at)?;
            }
        }
        for (at, seq) in slots.into_iter().rev() {
            let seq: [u8; 8] = seq;
            file.write_all_at(&seq, at)?;
        }
        Ok(())
    }
}

/// Read on the observer thread. No control socket or input authority.
pub struct Observer {
    pub(super) stream: UnixDatagram,
    pub(super) pixels: File,
    /// Set by a WORLD_CHANGED notice on the frame line, which is consumed
    /// here and never reaches the capture thread.
    pub(super) world: super::world::Signal,
}

impl Observer {
    pub fn receive(&self) -> io::Result<Update> {
        let mut buf = [0; 257];
        let w = loop {
            let n = self.stream.recv(&mut buf)?;
            if n != 256 {
                return Err(invalid());
            }
            let w = words(&buf[..n])?;
            // The desktop changed: tell the model's reader and read on.
            if w[0] == 4 {
                self.world.notice(w[2]);
                continue;
            }
            break w;
        };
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
            return Ok(Update::Superseded(w[1]));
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
            return Ok(Update::Superseded(w[1]));
        }
        let (plain, windows, fields) =
            paired.map_or((None, vec![], vec![]), |(p, g, f)| (Some(p), g, f));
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
            fields,
        })))
    }

    /// Slot `w[6] + 4`: the plain pixels and `w[31] - 1` geometry records.
    /// A plain slot already overwritten is dropped, never mixed with
    /// another frame's pixels.
    #[allow(clippy::type_complexity)]
    fn plain(&self, w: &[u64]) -> io::Result<Option<(Vec<u8>, Vec<Geometry>, Vec<Field>)>> {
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
        let mut count = [0; 8];
        self.pixels.read_exact_at(&mut count, base + FIELDS_AT)?;
        let count = u64::from_le_bytes(count);
        if count > MAX_FIELDS {
            return Err(invalid());
        }
        let mut flagged = vec![0; count as usize * FIELD];
        self.pixels
            .read_exact_at(&mut flagged, base + FIELDS_AT + 8)?;
        if !current()? {
            return Ok(None);
        }
        Ok(Some((pixels, geometry(&records)?, fields(&flagged)?)))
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

    /// The same immediate release, with a brief receipt drawn by Sway.
    pub fn signal_spoken(&self) -> io::Result<()> {
        (&*self.0).write_all(&(1u64 << 32).to_ne_bytes())
    }
}

pub struct Channel {
    socket: UnixDatagram,
    pub(super) stop: Stop,
    permit: u64,
    pub(super) closed: bool,
    /// Replies still owed for requests whose wait ran out. The compositor
    /// answers every request exactly once, in order, on this seqpacket
    /// socket (compositor/README.md), so these are read and dropped before
    /// the next request is sent: a late reply retires its own request,
    /// never the channel, and is never read as a later request's receipt.
    owed: u32,
    /// When the oldest owed request was sent, to measure how late it was.
    owed_since: Option<std::time::Instant>,
    /// The current wait for one reply: [REPLY] at first, then twice the
    /// slowest reply seen, up to [REPLY_MOST].
    budget: Duration,
    /// The slowest recent reply in ns, decaying by a quarter per reply:
    /// how busy the compositor's loop is, for the worker's waits.
    pace: Arc<std::sync::atomic::AtomicU64>,
}

/// Why an exchange failed, for the adapter's mapping to `pointer::Failure`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lost {
    /// The request was sent and its reply did not come within the budget:
    /// whether it acted is unknown. The channel stays open.
    Late,
    /// Nothing was sent: an earlier request's reply is still owed.
    Busy,
    /// The channel is closed: the peer went away or broke the protocol.
    Closed,
}

impl Channel {
    pub fn open(socket: UnixDatagram, event: File) -> io::Result<Self> {
        Self::with_budget(socket, event, REPLY)
    }

    /// A channel whose first reply wait is `budget` (tests scale it down).
    pub(super) fn with_budget(
        socket: UnixDatagram,
        event: File,
        budget: Duration,
    ) -> io::Result<Self> {
        socket.set_write_timeout(Some(Duration::from_millis(20)))?;
        Ok(Self {
            socket,
            stop: Stop(Arc::new(event)),
            // The compositor keeps one last permit for the session. A
            // replacement worker starts above every permit before it: the
            // monotonic clock in nanoseconds only grows.
            permit: monotonic_ns(),
            closed: false,
            owed: 0,
            owed_since: None,
            budget,
            pace: Arc::default(),
        })
    }

    /// The slowest recent reply, shared so a waiter never takes the lock.
    pub fn pace(&self) -> Arc<std::sync::atomic::AtomicU64> {
        self.pace.clone()
    }

    fn replied(&self, took: Duration) {
        let took = took.as_nanos().min(u128::from(u64::MAX)) as u64;
        let _ = self.pace.fetch_update(
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
            |old| Some(took.max(old - old / 4)),
        );
    }

    /// How long the next reply may take before its request is retired.
    pub fn budget(&self) -> Duration {
        self.budget
    }

    /// Replies still owed for retired requests.
    pub fn owed(&self) -> u32 {
        self.owed
    }

    pub fn close(&mut self) {
        if !self.closed {
            self.closed = true;
            let _ = self.stop.signal();
            // Tells the compositor this connection is over: it revokes the
            // seat and asks the session supervisor for new endpoints, which
            // the owner fetches for the next worker (`inherit::renew`).
            let _ = self.socket.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Wait up to `limit` for one datagram. `Ok(None)`: none came in time.
    fn receive(&self, buf: &mut [u8], limit: Duration) -> io::Result<Option<usize>> {
        self.socket
            .set_read_timeout(Some(limit.max(Duration::from_millis(1))))?;
        match self.socket.recv(buf) {
            // A seqpacket peer that shut down reads as an empty datagram.
            Ok(0) => Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => Ok(Some(n)),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// Read and drop every reply still owed, waiting up to one budget for
    /// each. A late reply teaches the budget how slow the compositor is.
    fn settle(&mut self, buf: &mut [u8]) -> Result<(), Lost> {
        while self.owed > 0 {
            match self.receive(buf, self.budget) {
                Ok(Some(_)) => {
                    self.owed -= 1;
                    if let Some(since) = self.owed_since.take() {
                        self.learn(since.elapsed());
                    }
                    if self.owed > 0 {
                        self.owed_since = Some(std::time::Instant::now());
                    }
                }
                Ok(None) => return Err(Lost::Busy),
                Err(_) => {
                    self.close();
                    return Err(Lost::Closed);
                }
            }
        }
        Ok(())
    }

    fn learn(&mut self, took: Duration) {
        self.budget = self.budget.max((took * 2).min(REPLY_MOST));
        self.replied(took);
    }

    pub fn exchange(
        &mut self,
        op: u64,
        frame: Option<Stamp>,
        args: [i64; 2],
        bind: Bind,
        literal: &[u8],
    ) -> io::Result<Receipt> {
        self.call(op, frame, args, bind, literal)
            .map_err(|lost| match lost {
                Lost::Late => io::ErrorKind::TimedOut.into(),
                Lost::Busy => io::ErrorKind::WouldBlock.into(),
                Lost::Closed => invalid(),
            })
    }

    /// One request and its reply, with the reason when there is none.
    pub fn call(
        &mut self,
        op: u64,
        frame: Option<Stamp>,
        args: [i64; 2],
        bind: Bind,
        literal: &[u8],
    ) -> Result<Receipt, Lost> {
        if self.closed {
            return Err(Lost::Closed);
        }
        if literal.len() > 4000 {
            return Err(Lost::Busy);
        }
        let mut buf = [0; 8 * HEADER + 320 * 64 + FIELD * 128 + 1];
        self.settle(&mut buf)?;
        self.permit = self.permit.checked_add(1).ok_or(Lost::Closed)?;
        let [output, seq, epoch, generation] =
            frame.map_or([0; 4], |f| [f.output, f.sequence, f.epoch, f.generation]);
        let mut request = Vec::with_capacity(REQUEST + literal.len());
        for v in [
            op,
            output,
            seq,
            epoch,
            generation,
            self.permit,
            args[0] as u64,
            args[1] as u64,
            bind.surface,
        ] {
            request.extend_from_slice(&v.to_le_bytes());
        }
        for v in bind.rect {
            request.extend_from_slice(&v.to_le_bytes());
        }
        request.extend_from_slice(literal);
        match self.socket.send(&request) {
            Ok(n) if n == request.len() => {}
            // A seqpacket send is whole or nothing: a full queue sent nothing.
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Err(Lost::Busy);
            }
            _ => {
                self.close();
                return Err(Lost::Closed);
            }
        }
        let sent = std::time::Instant::now();
        let n = match self.receive(&mut buf, self.budget) {
            Ok(Some(n)) => {
                self.replied(sent.elapsed());
                n
            }
            Ok(None) => {
                // Retire the request, not the channel: its reply is owed
                // and dropped before the next request. It may have acted;
                // the caller says so and never replays it.
                self.owed += 1;
                self.owed_since.get_or_insert(sent);
                return Err(Lost::Late);
            }
            Err(_) => {
                self.close();
                return Err(Lost::Closed);
            }
        };
        let result = (|| {
            if matches!(op, 17 | 21 | 26 | 27 | 30 | 31) && n >= HEADER * 8 && buf[..8] == [0; 8] {
                let mut receipt = decode(&buf[..HEADER * 8])?;
                let bytes = &buf[HEADER * 8..n];
                if (op == 17 && (bytes.len() > 64 * 320 || !bytes.len().is_multiple_of(320)))
                    || (op == 21 && bytes.len() > 4000)
                    || (op == 26
                        && (bytes.len() > 128 * FIELD || !bytes.len().is_multiple_of(FIELD)))
                    || (op == 27 && bytes.len() != 40)
                    || (op == 30 && bytes.len() != 16)
                    || (op == 31 && !super::world::fits(bytes.len()))
                {
                    return Err(invalid());
                }
                receipt.payload = bytes.to_vec();
                Ok(receipt)
            } else {
                decode(&buf[..n])
            }
        })();
        // A reply that does not parse means the two sides disagree about the
        // protocol: nothing later on this connection can be trusted.
        result.map_err(|_| {
            self.close();
            Lost::Closed
        })
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
pub(super) mod tests {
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
            file.write_all_at(&1u64.to_le_bytes(), plain + FIELDS_AT)
                .unwrap();
            let mut field = Vec::new();
            for v in [42u64, 3, 8, 0, 1000, 0, 10, 20, 40, 60, 12, 24, 2, 16] {
                field.extend_from_slice(&v.to_le_bytes());
            }
            file.write_all_at(&field, plain + FIELDS_AT + 8).unwrap();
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
                world: Default::default(),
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
                let field = image.fields[0];
                assert!(field.editing() && field.protected_input() && !field.protected_app());
                assert_eq!((field.purpose, field.cursor), (8, [12, 24, 2, 16]));
            } else {
                assert!(
                    image.fields.is_empty(),
                    "plain seq {plain_seq}, word 31 {word31}"
                );
            }
        }
    }

    #[test]
    fn every_input_carries_its_binding_in_the_header() {
        let (a, b) = UnixDatagram::pair().unwrap();
        let mut channel = Channel::open(a, File::open("/dev/null").unwrap()).unwrap();
        b.send(&[0; 96]).unwrap();
        let bind = Bind::at(77, [10, 20, 30, 70_000]);
        channel.exchange(7, None, [0, 0], bind, b"hi").unwrap();
        let mut buf = [0; 128];
        let n = b.recv(&mut buf).unwrap();
        assert_eq!(n, REQUEST + 2);
        assert_eq!(u64::from_le_bytes(buf[64..72].try_into().unwrap()), 77);
        let rect: Vec<u16> = buf[72..80]
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(rect, [10, 20, 30, u16::MAX], "clipped, never wrapped");
        assert_eq!(&buf[80..82], b"hi");
    }

    #[test]
    fn only_a_supported_unprotected_editor_reports_surrounding_text() {
        for (flags, expected) in [
            (1, None),
            (9, Some(false)),
            (25, Some(true)),
            (8, None),
            (11, None),
            (29, None),
        ] {
            let payload: Vec<_> = [7, flags, 0, 0, 1000, 0, 0, 0, 100, 100, 0, 0, 0, 0]
                .into_iter()
                .flat_map(u64::to_le_bytes)
                .collect();
            assert_eq!(
                fields(&payload).unwrap()[0].nonempty(),
                expected,
                "flags={flags}"
            );
        }
    }

    #[test]
    fn fields_decode_flags_and_signed_rectangles() {
        let mut data = Vec::new();
        for v in [
            5u64,
            7,
            9,
            128,
            2000,
            0,
            (-4i64) as u64,
            2,
            300,
            40,
            10,
            12,
            2,
            18,
        ] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        let f = fields(&data).unwrap()[0];
        assert!(f.editing() && f.protected_input() && f.protected_app());
        assert_eq!((f.purpose, f.hint, f.scale_milli), (9, 128, 2000));
        assert_eq!((f.visible, f.cursor), ([-4, 2, 300, 40], [10, 12, 2, 18]));
        assert!(fields(&data[..100]).is_err());
    }

    /// A connected pair like the compositor's: seqpacket, so a shutdown
    /// reaches the other end as an empty read.
    pub(crate) fn seqpacket() -> (UnixDatagram, UnixDatagram) {
        use nix::sys::socket::{AddressFamily, SockFlag, SockType, socketpair};
        let (a, b) = socketpair(
            AddressFamily::Unix,
            SockType::SeqPacket,
            None,
            SockFlag::SOCK_CLOEXEC,
        )
        .unwrap();
        (UnixDatagram::from(a), UnixDatagram::from(b))
    }

    /// A stand-in compositor: answers every request once, in order, after
    /// `delay(marker)`, echoing the request's first argument as the serial
    /// so a test can tell whose receipt it holds.
    pub(crate) fn slow_peer(
        peer: UnixDatagram,
        delay: impl Fn(u64) -> Duration + Send + 'static,
    ) -> std::thread::JoinHandle<Vec<u64>> {
        std::thread::spawn(move || {
            let mut seen = Vec::new();
            let mut buf = [0; REQUEST + 4001];
            while let Ok(n) = peer.recv(&mut buf) {
                if n < REQUEST {
                    break;
                }
                let marker = u64::from_le_bytes(buf[48..56].try_into().unwrap());
                seen.push(marker);
                std::thread::sleep(delay(marker));
                let mut reply = [0u8; 96];
                reply[24..32].copy_from_slice(&marker.to_le_bytes());
                if peer.send(&reply).is_err() {
                    break;
                }
            }
            seen
        })
    }

    /// The VM round's bug 1: a reply later than the wait shut the socket
    /// down, and every request after it failed. Latencies are the injected
    /// 0.3, 1 and 3 s scaled to a 200 ms test budget (the real one is 2 s).
    #[test]
    fn a_late_reply_retires_its_request_not_the_channel() {
        let budget = Duration::from_millis(200);
        for (latency_ms, first_late) in [(30u64, false), (100, false), (300, true)] {
            let (a, b) = seqpacket();
            let mut channel =
                Channel::with_budget(a, File::open("/dev/null").unwrap(), budget).unwrap();
            let peer = slow_peer(b, move |_| Duration::from_millis(latency_ms));
            let mut late = 0;
            for marker in 1..=4u64 {
                match channel.call(14, None, [marker as i64, 0], Bind::default(), b"") {
                    Ok(receipt) => assert_eq!(
                        receipt.serial, marker,
                        "{latency_ms} ms: request {marker} read another request's receipt"
                    ),
                    Err(Lost::Late) => late += 1,
                    Err(other) => panic!("{latency_ms} ms: request {marker} lost: {other:?}"),
                }
                assert!(
                    !channel.closed,
                    "{latency_ms} ms: channel retired at {marker}"
                );
            }
            assert_eq!(late > 0, first_late, "{latency_ms} ms: late replies {late}");
            // A slow compositor teaches the wait: only the first is late.
            assert!(
                late <= 1,
                "{latency_ms} ms: {late} late with an adapted budget"
            );
            assert!(
                channel.budget() >= Duration::from_millis(latency_ms),
                "{latency_ms} ms"
            );
            drop(channel);
            assert_eq!(
                peer.join().unwrap(),
                vec![1, 2, 3, 4],
                "{latency_ms} ms: each once"
            );
        }
    }

    /// Nothing is sent while an earlier reply is owed, so at most one
    /// request is ever in flight and none is replayed.
    #[test]
    fn nothing_is_sent_while_a_reply_is_still_owed() {
        let budget = Duration::from_millis(40);
        let (a, b) = seqpacket();
        let mut channel =
            Channel::with_budget(a, File::open("/dev/null").unwrap(), budget).unwrap();
        // The first reply takes ten budgets: late once, then busy once.
        let peer = slow_peer(b, |m| Duration::from_millis(if m == 1 { 400 } else { 0 }));
        let call = |c: &mut Channel, m: u64| c.call(14, None, [m as i64, 0], Bind::default(), b"");
        assert_eq!(call(&mut channel, 1).err(), Some(Lost::Late));
        assert_eq!(
            call(&mut channel, 2).err(),
            Some(Lost::Busy),
            "nothing sent"
        );
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(call(&mut channel, 3).unwrap().serial, 3);
        assert!(!channel.closed);
        drop(channel);
        assert_eq!(peer.join().unwrap(), vec![1, 3], "request 2 was never sent");
    }

    #[test]
    fn lost_receipt_retires_channel() {
        let (a, b) = UnixDatagram::pair().unwrap();
        let mut channel = Channel::open(a, File::open("/dev/null").unwrap()).unwrap();
        b.send(&[0; 7]).unwrap();
        assert!(
            channel
                .exchange(3, None, [0, 0], Bind::default(), b"")
                .is_err()
        );
        assert!(channel.closed);
        assert!(
            channel
                .exchange(3, None, [0, 0], Bind::default(), b"")
                .is_err()
        );
        let mut buf = [0; 100];
        assert_eq!(b.recv(&mut buf).unwrap(), REQUEST);
        b.set_nonblocking(true).unwrap();
        assert!(!matches!(b.recv(&mut buf),Ok(n) if n>0));
    }
}
