//! Window names and launcher arguments are local data. Never log them.
use super::{Bind, Client, Failure, Image, Stamp};

/// Bottom to top within each output. An id of zero describes the output
/// itself, including an empty one. Hidden windows have output zero.
/// No Debug: names and titles are never logged.
#[derive(Clone)]
pub struct Window {
    pub id: u64,
    pub output: u64,
    pub focused: bool,
    pub minimized: bool,
    pub bounds: [i32; 4],
    pub output_name: String,
    pub app_id: String,
    pub title: String,
}

impl Window {
    pub(super) fn decode(bytes: &[u8]) -> Result<Self, Failure> {
        let word = |i: usize| u64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap());
        let string = |s: &[u8]| {
            let end = s.iter().position(|&v| v == 0).ok_or(Failure::Unavailable)?;
            String::from_utf8(s[..end].to_vec()).map_err(|_| Failure::Unavailable)
        };
        Ok(Self {
            id: word(0),
            output: word(1),
            focused: word(2) != 0,
            minimized: word(3) != 0,
            bounds: std::array::from_fn(|i| word(i + 4) as i32),
            output_name: string(&bytes[64..128])?,
            app_id: string(&bytes[128..192])?,
            title: string(&bytes[192..])?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowOp {
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Full,
    OtherMonitor,
    Output(u64),
    Swap(u64),
    Front,
    Minimize,
    Restore,
    Close,
    Beside(u64),
    Fullscreen(bool),
}

pub struct WorkArea {
    /// The logical output rectangle after exclusive layers have reserved space.
    pub bounds: [i32; 4],
    /// Identity of the surface occupying the actual fullscreen layer.
    pub fullscreen: u64,
}

#[derive(Clone, Copy)]
pub enum Launch<'a> {
    Desktop(&'a str),
    BrowserWindow(&'a str),
    BrowserTab(&'a str),
    File(&'a str),
    /// An http(s) address in a named desktop entry (the browser role).
    AppUri(&'a str, &'a str),
}

pub enum Drag {
    Press,
    PressAt([u16; 2]),
    Move([u16; 2]),
    Release,
    ReleaseAt([u16; 2]),
}

/// A request header that names no export, only the scene a WORLD answer
/// described (compositor/README.md, "Live desktop model").
fn modelled(epoch: u64, generation: u64) -> Stamp {
    Stamp {
        output: 0,
        sequence: 0,
        epoch,
        generation,
        sample_ns: 0,
        commit: 0,
        origin: [0, 0],
        size: [0, 0],
        scale_milli: 0,
        transform: 0,
        pointer: [0., 0.],
    }
}

impl Client {
    pub fn windows(&mut self, image: &Image) -> Result<Vec<Window>, Failure> {
        self.windows_at(image.stamp)
    }

    /// The scene's windows as of an exact export.
    pub fn windows_at(&mut self, stamp: super::Stamp) -> Result<Vec<Window>, Failure> {
        self.call(17, Some(stamp), [0, 0], "")?
            .payload
            .as_chunks::<320>()
            .0
            .iter()
            .map(|w| Window::decode(w))
            .collect()
    }

    pub fn work_area(&mut self, stamp: Stamp) -> Result<WorkArea, Failure> {
        let reply = self.call(27, Some(stamp), [0, 0], "")?;
        let (words, extra) = reply.payload.as_chunks::<8>();
        let [x, y, w, h, fullscreen] = words else {
            return Err(Failure::Unavailable);
        };
        if !extra.is_empty() {
            return Err(Failure::Unavailable);
        }
        Ok(WorkArea {
            bounds: [x, y, w, h].map(|v| i64::from_le_bytes(*v) as i32),
            fullscreen: u64::from_le_bytes(*fullscreen),
        })
    }

    /// None resolves current keyboard focus on the permitted frame.
    pub fn window(&mut self, id: Option<u64>, op: WindowOp) -> Result<(), Failure> {
        let frame = self.take()?;
        self.window_with(frame, id, op)
    }

    /// The same, bound to the epoch and generation of a WORLD answer instead
    /// of an export: the window was resolved on the live model, and any
    /// change to the scene's structure since that answer refuses it. Never
    /// for focus (`id` is required): the model named the window.
    pub fn window_on(
        &mut self,
        epoch: u64,
        generation: u64,
        id: u64,
        op: WindowOp,
    ) -> Result<(), Failure> {
        if id == 0 {
            return Err(Failure::Unavailable);
        }
        self.window_with(modelled(epoch, generation), Some(id), op)
    }

    /// LAUNCH bound to a WORLD answer's epoch and generation, no export.
    pub fn launch_on(
        &mut self,
        epoch: u64,
        generation: u64,
        target: Launch<'_>,
    ) -> Result<(), Failure> {
        self.launch_with(modelled(epoch, generation), target)
    }

    /// CHORD (33): `mods` (1 Ctrl, 2 Shift, 4 Alt, 8 Super) held around one
    /// tap of `key`, in one compositor turn, to the keyboard destination
    /// `surface` on `output`, bound to a WORLD answer's epoch. Refused,
    /// nothing sent, unless that surface is still the destination.
    pub fn chord_on(
        &mut self,
        epoch: u64,
        generation: u64,
        output: u64,
        surface: u64,
        key: u16,
        mods: u8,
    ) -> Result<(), Failure> {
        if output == 0 || surface == 0 || key == 0 || key >= 248 || mods >= 16 {
            return Err(Failure::Unavailable);
        }
        let frame = Stamp {
            output,
            ..modelled(epoch, generation)
        };
        self.bound(
            33,
            Some(frame),
            [i64::from(key), i64::from(mods)],
            super::Bind::surface(surface),
            b"",
        )
        .map(drop)
    }

    fn window_with(&mut self, frame: Stamp, id: Option<u64>, op: WindowOp) -> Result<(), Failure> {
        use WindowOp::*;
        let (code, other) = match op {
            Left => (1, 0),
            Right => (2, 0),
            TopLeft => (3, 0),
            TopRight => (4, 0),
            BottomLeft => (5, 0),
            BottomRight => (6, 0),
            Full => (7, 0),
            OtherMonitor => (8, 0),
            Output(0) | Swap(0) | Beside(0) => return Err(Failure::Unavailable),
            Output(id) => (8, id),
            Swap(id) => (9, id),
            Front => (10, 0),
            Minimize => (11, 0),
            Restore => (12, 0),
            Close => (13, 0),
            Beside(id) => (14, id),
            Fullscreen(true) => (15, 0),
            Fullscreen(false) => (16, 0),
        };
        if id == Some(0) {
            return Err(Failure::Unavailable);
        }
        self.request(
            18,
            Some(frame),
            [code, id.unwrap_or_default() as i64],
            &other.to_le_bytes(),
        )
        .map(drop)
    }

    /// Submission only. Require a matching new surface before announcing success.
    pub fn launch(&mut self, target: Launch<'_>) -> Result<(), Failure> {
        let frame = self.take()?;
        self.launch_with(frame, target)
    }

    fn launch_with(&mut self, frame: Stamp, target: Launch<'_>) -> Result<(), Failure> {
        let joined;
        let (mode, value) = match target {
            Launch::Desktop(v) => (1, v),
            Launch::BrowserWindow(v) => (2, v),
            Launch::BrowserTab(v) => (3, v),
            Launch::File(v) => (4, v),
            Launch::AppUri(app, uri) => {
                if app.contains('\n') || uri.contains('\n') {
                    return Err(Failure::Unavailable);
                }
                joined = format!("{app}\n{uri}");
                (5, joined.as_str())
            }
        };
        if value.is_empty() || value.len() > 4000 || value.contains('\0') {
            return Err(Failure::Unavailable);
        }
        self.call(19, Some(frame), [mode, 0], value).map(drop)
    }

    /// One checked step per fresh permit. Signal Stop on an abandoned sequence.
    pub fn drag(&mut self, surface: u64, step: Drag) -> Result<(), Failure> {
        let frame = self.take()?;
        let (phase, point) = match step {
            Drag::Press => (1, None),
            Drag::PressAt(p) => (1, Some(p)),
            Drag::Move(p) => (2, Some(p)),
            Drag::Release => (3, None),
            Drag::ReleaseAt(p) => (3, Some(p)),
        };
        let Some([x, y]) = point else {
            return self
                .request(23, Some(frame), [phase, surface as i64], &[])
                .map(drop);
        };
        let [x0, x1] = x.to_le_bytes();
        let [y0, y1] = y.to_le_bytes();
        self.bound(
            23,
            Some(frame),
            [phase, surface as i64],
            Bind {
                surface,
                rect: [x, y, 1, 1],
            },
            &[x0, x1, y0, y1],
        )
        .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Drawing, Permit, Stamp, Style, wire::Channel};
    use super::*;
    use std::{
        fs::File,
        os::unix::net::UnixDatagram,
        sync::{Arc, Mutex},
    };

    #[test]
    fn operations_consume_one_permit_and_preserve_binary_payloads() {
        let (a, b) = UnixDatagram::pair().unwrap();
        let mut client = Client {
            channel: Channel::open(a, File::open("/dev/null").unwrap()).unwrap(),
            permit: Permit(Arc::new(Mutex::new(None))),
        };
        let frame = Stamp {
            output: 9,
            sequence: 2,
            epoch: 3,
            generation: 4,
            sample_ns: 1,
            commit: 1,
            origin: [0, 0],
            size: [800, 600],
            scale_milli: 1000,
            transform: 0,
            pointer: [0., 0.],
        };
        for (op, kind, id, payload) in [
            (18, 14, 6, 7u64.to_le_bytes().to_vec()),
            (19, 1, 0, b"example.desktop".to_vec()),
            (20, 6, 1, vec![8, 2, 0, 0, 1, 0, 2, 0, 3, 0, 2, 0]),
            (22, 1, 0, vec![]),
            (23, 2, 6, vec![1, 1, 2, 0]),
            (24, 6, -5, vec![]),
        ] {
            *client.permit.0.lock().unwrap() = Some(frame);
            b.send(&[0; 96]).unwrap();
            match op {
                18 => client.window(Some(6), WindowOp::Beside(7)),
                19 => client.launch(Launch::Desktop("example.desktop")),
                20 => client.anchor(6, Style::Blue, &[Drawing::Underline([[1, 2], [3, 2]])]),
                22 => client.show_matches(1, &[]),
                23 => client.drag(6, Drag::Move([257, 2])),
                _ => client.scan(6, -5),
            }
            .unwrap();
            let mut data = [0; 128];
            let n = b.recv(&mut data).unwrap();
            let word = |i: usize| i64::from_le_bytes(data[i * 8..i * 8 + 8].try_into().unwrap());
            assert_eq!((word(0), word(6), word(7)), (op, kind, id), "op={op}");
            assert_eq!(&data[80..n], payload, "op={op}");
            assert_eq!(client.scan(6, -5), Err(Failure::Changed), "op={op}");
        }
    }

    #[test]
    fn windows_have_bounded_names_and_signed_geometry() {
        let mut data = [0; 320];
        data[32..40].copy_from_slice(&(-800_i64).to_le_bytes());
        data[128..131].copy_from_slice(b"app");
        let w = Window::decode(&data).unwrap();
        assert_eq!(w.bounds[0], -800);
        assert_eq!(w.app_id, "app");
        for invalid in [b'a', 0xff] {
            data[192..].fill(invalid);
            assert!(Window::decode(&data).is_err(), "byte={invalid}");
        }
    }
}
