//! Private Sway backend. Attach only in the dedicated seat owner before spawning
//! anything else. Capture and Stop never take the command channel's lock.
mod drawing;
mod inherit;
pub use inherit::{ABI, ENV, Seat as Descriptors, adopt, adopted, inherited, install};
mod operations;
mod search;
pub use operations::{Drag, Launch, Window, WindowOp};
pub use search::{Found, Search};
mod wire;
pub use drawing::{Drawing, Mark, Marks, Style};

use super::pointer::{Button, Capabilities, Failure, Input, Rect, Region, Seat, Target};
use super::textinput::{Key, Keyboard};
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixDatagram;
use std::sync::{Arc, Mutex};
use std::time::Duration;
pub use wire::{Geometry, Image, Observer, Receipt, Stamp, Stop, Surface, Update};

/// The local supervisor installs one checked frame for the next primitive.
/// Never give this handle to the OCR worker or a decision engine.
pub struct Permit(Arc<Mutex<Option<Stamp>>>);

impl Permit {
    pub fn arm(&self, image: &Image) {
        self.arm_stamp(image.stamp);
    }

    /// The same, from the stamp of a checked export the capture thread copied.
    pub fn arm_stamp(&self, stamp: Stamp) {
        *self.0.lock().unwrap() = Some(stamp);
    }

    pub fn clear(&self) {
        self.0.lock().unwrap().take();
    }
}

pub struct Client {
    channel: wire::Channel,
    permit: Permit,
}

pub struct Connection {
    pub client: Client,
    pub observer: Observer,
    pub permit: Permit,
    pub stop: Stop,
}

/// Takes exclusive ownership of the launcher's four descriptors in order.
/// Call at process startup. Each clone has CLOEXEC and replaces an inherited fd.
pub fn attach([control, frames, stop, pixels]: [OwnedFd; 4]) -> io::Result<Connection> {
    let channel = wire::Channel::open(
        UnixDatagram::from(control.try_clone()?),
        File::from(stop.try_clone()?),
    )?;
    let stream = UnixDatagram::from(frames.try_clone()?);
    stream.set_read_timeout(Some(Duration::from_millis(100)))?;
    let permit = Permit(Arc::new(Mutex::new(None)));
    Ok(Connection {
        observer: Observer {
            stream,
            pixels: File::from(pixels.try_clone()?),
        },
        stop: channel.stop.clone(),
        client: Client {
            channel,
            permit: Permit(permit.0.clone()),
        },
        permit,
    })
}

impl Stamp {
    /// The existing pointer grid needs exact integral logical extents.
    /// Refuse rotations and non-integral mappings in this adapter.
    pub fn region(self) -> Option<Region> {
        if self.transform != 0 || self.scale_milli == 0 || self.output == 0 {
            return None;
        }
        let [w, h] = self.size.map(|v| v.checked_mul(1000));
        let [w, h] = [w?, h?];
        if !w.is_multiple_of(self.scale_milli) || !h.is_multiple_of(self.scale_milli) {
            return None;
        }
        Some(Region {
            node: self.output.try_into().ok()?,
            stage: Rect([
                self.origin[0],
                self.origin[1],
                (w / self.scale_milli).try_into().ok()?,
                (h / self.scale_milli).try_into().ok()?,
            ]),
            device: self.output,
            eis_origin: [0, 0],
        })
    }

    fn matches(self, target: Target) -> bool {
        self.epoch == target.revision
            && self.region() == Some(target.region)
            && target.region.stage.contains(target.stage)
    }
}

impl Client {
    fn call(
        &mut self,
        op: u64,
        frame: Option<Stamp>,
        args: [i64; 2],
        text: &str,
    ) -> Result<Receipt, Failure> {
        self.request(op, frame, args, text.as_bytes())
    }

    fn request(
        &mut self,
        op: u64,
        frame: Option<Stamp>,
        args: [i64; 2],
        data: &[u8],
    ) -> Result<Receipt, Failure> {
        if self.channel.closed {
            return Err(Failure::Unavailable);
        }
        let result = self
            .channel
            .exchange(op, frame, args, data)
            .map_err(|_| Failure::Uncertain)?;
        match result.status {
            0 => Ok(result),
            1 => Err(Failure::Changed),
            2 => Err(Failure::Unavailable),
            _ => Err(Failure::Uncertain),
        }
    }

    /// A lost reply retired this connection; a new worker must attach.
    pub fn closed(&self) -> bool {
        self.channel.closed
    }

    pub fn sample(&mut self) -> Result<(), Failure> {
        self.call(1, None, [0, 0], "").map(drop)
    }

    /// PAIRED (25): one committed frame of this output with a plain twin
    /// beside it (compositor/README.md, "Same-frame inspection"). FX only;
    /// stock Sway refuses it as an unknown operation. A later request for
    /// another output replaces this one in the compositor.
    pub fn request_paired(&mut self, stamp: Stamp) -> Result<(), Failure> {
        self.call(25, Some(stamp), [0, 0], "").map(drop)
    }

    /// Only after a replacement supervisor has reconciled the heartbeat receipt
    /// and received a new local voice grant. Reobserve before arming input.
    pub fn reauthorize(&mut self, image: &Image) -> Result<(), Failure> {
        self.permit.clear();
        self.call(16, Some(image.stamp), [0, 0], "").map(drop)
    }

    pub fn inspect(&mut self, image: &Image) -> Result<Receipt, Failure> {
        self.inspect_stamp(image.stamp)
    }

    /// INSPECT an exact export: surfaces, hit, pointer and keyboard focus.
    pub fn inspect_stamp(&mut self, stamp: Stamp) -> Result<Receipt, Failure> {
        self.call(14, Some(stamp), [0, 0], "")
    }

    /// Absolute motion to buffer pixels of the armed export. Hover only:
    /// an early sample (commit zero) may carry it, never a press.
    pub fn move_to(&mut self, pixel: [u32; 2]) -> Result<Receipt, Failure> {
        let frame = self.take()?;
        if pixel[0] >= frame.size[0] || pixel[1] >= frame.size[1] {
            return Err(Failure::Changed);
        }
        self.call(3, Some(frame), pixel.map(i64::from), "")
    }

    /// One press and release of the left button where the armed export
    /// shows the pointer. The seat checks the hit again on its loop.
    pub fn click(&mut self) -> Result<Receipt, Failure> {
        let frame = self.take()?;
        if frame.commit == 0 {
            return Err(Failure::Changed);
        }
        self.call(10, Some(frame), [272, 0], "")
    }

    /// Keep the last serial even when a release may have committed a drag.
    pub fn heartbeat(&mut self) -> io::Result<Receipt> {
        self.channel.exchange(8, None, [0, 0], b"")
    }

    pub fn mark(&mut self, image: &Image, pixel: [u32; 2]) -> Result<(), Failure> {
        if pixel[0] >= image.stamp.size[0] || pixel[1] >= image.stamp.size[1] {
            return Err(Failure::Changed);
        }
        self.call(2, Some(image.stamp), pixel.map(i64::from), "")
            .map(drop)
    }

    pub fn hide(&mut self) -> Result<(), Failure> {
        self.call(9, None, [0, 0], "").map(drop)
    }

    fn take(&self) -> Result<Stamp, Failure> {
        self.permit.0.lock().unwrap().take().ok_or(Failure::Changed)
    }

    pub fn relative(&mut self, delta: [i32; 2]) -> Result<(), Failure> {
        let frame = self.take()?;
        self.call(12, Some(frame), delta.map(i64::from), "")
            .map(drop)
    }

    /// A zero delta ends the indicated continuous axis.
    pub fn axis(&mut self, horizontal: bool, delta: i32) -> Result<(), Failure> {
        let frame = self.take()?;
        self.call(
            13,
            Some(frame),
            [i64::from(horizontal), i64::from(delta)],
            "",
        )
        .map(drop)
    }

    pub fn literal(&mut self, text: &str) -> Result<(), Failure> {
        let frame = self.take()?;
        if text.is_empty() || text.len() > 4000 || text.contains('\0') {
            return Err(Failure::Unavailable);
        }
        self.call(7, Some(frame), [0, 0], text).map(drop)
    }
}

impl Seat for Client {
    fn capabilities(&self, target: Target) -> Capabilities {
        let ready = !self.channel.closed
            && self
                .permit
                .0
                .lock()
                .unwrap()
                .is_some_and(|f| f.matches(target));
        Capabilities {
            absolute: ready,
            button: ready,
            scroll: ready,
            keyboard: ready,
            escape_cancels_drag: false,
        }
    }

    fn send(
        &mut self,
        target: Target,
        require_here: bool,
        inputs: &[Input],
    ) -> Result<(), Failure> {
        let frame = self.take()?;
        if !frame.matches(target) || (require_here && frame.pointer != target.stage) {
            return Err(Failure::Changed);
        }
        let button = |b: Button| if b == Button::Left { 272 } else { 273 };
        let (op, args) = match inputs {
            [Input::Absolute { device, position }]
                if *device == frame.output && *position == target.eis() =>
            {
                let p = position.map(|v| v * f64::from(frame.scale_milli) / 1000.);
                if p.iter().any(|v| v.fract() != 0.) {
                    return Err(Failure::Unavailable);
                }
                (3, p.map(|v| v as i64))
            }
            [Input::Button(b, true), Input::Button(c, false)]
                if b == c && frame.pointer == target.stage =>
            {
                (10, [button(*b), 0])
            }
            [Input::Button(b, down)] if frame.pointer == target.stage => {
                (4, [button(*b), i64::from(*down)])
            }
            [Input::Key(code, down)] => (5, [i64::from(*code), i64::from(*down)]),
            [Input::Scroll([x, y])] if frame.pointer == target.stage && (*x == 0) != (*y == 0) => (
                6,
                [i64::from(*x != 0), i64::from(if *x != 0 { *x } else { *y })],
            ),
            _ => return Err(Failure::Unavailable),
        };
        self.call(op, Some(frame), args, "").map(drop)
    }

    fn release(&mut self, _inputs: &[Input]) -> Result<(), Failure> {
        self.permit.clear();
        self.channel.stop.signal().map_err(|_| Failure::Uncertain)?;
        let receipt = self.heartbeat().map_err(|_| Failure::Uncertain)?;
        if receipt.status == 0 {
            Ok(())
        } else {
            Err(Failure::Uncertain)
        }
    }

    fn close(&mut self) {
        self.permit.clear();
        self.channel.close();
    }
}

impl Keyboard for Client {
    async fn type_text(&mut self, literal: &str) -> bool {
        self.literal(literal).is_ok()
    }

    async fn press(&mut self, key: Key) -> bool {
        let Ok(frame) = self.take() else {
            return false;
        };
        let code = match key {
            Key::Left => 105,
            Key::Right => 106,
            Key::Backspace => 14,
        };
        self.call(11, Some(frame), [code, 0], "").is_ok()
    }

    fn release_all(&mut self) {
        self.permit.clear();
        if self.channel.stop.signal().is_err() {
            self.channel.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_only_integral_unrotated_regions() {
        for (scale, transform, expected) in [
            (2000, 0, Some(800)),
            (1000, 0, Some(1600)),
            (0, 0, None),
            (1500, 0, None),
            (1000, 1, None),
        ] {
            let stamp = Stamp {
                output: 4,
                sequence: 1,
                epoch: 2,
                generation: 3,
                sample_ns: 5,
                commit: 1,
                origin: [800, 0],
                size: [1600, 1200],
                scale_milli: scale,
                transform,
                pointer: [0., 0.],
            };
            assert_eq!(
                stamp.region().map(|r| r.stage.0[2]),
                expected,
                "scale={scale} transform={transform}"
            );
        }
    }
}
