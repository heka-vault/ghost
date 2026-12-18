//! Private Sway backend. Attach only in the dedicated seat owner before spawning
//! anything else. Capture and Stop never take the command channel's lock.
mod compose;
pub use compose::Opened;
mod drawing;
mod inherit;
pub use inherit::{
    ABI, ENV, RENEWED, Seat as Descriptors, adopt, adopted, inherited, install, install_line,
    renew, renewed,
};
mod operations;
mod search;
pub use operations::{Drag, Launch, Window, WindowOp};
pub use search::{Found, Search};
mod wire;
mod world;
pub use drawing::{Drawing, Mark, Marks, Style};
#[cfg(any(test, feature = "test-helpers"))]
pub use wire::RelayPixels;
pub use world::{FieldMatch, Signal as WorldSignal, World, WorldOutput, WorldWindow};

use super::pointer::{Button, Capabilities, Failure, Input, Rect, Region, Seat, Target};
use super::textinput::{Key, Keyboard};
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixDatagram;
use std::sync::{Arc, Mutex};
use std::time::Duration;
pub use wire::{Bind, Field, Geometry, Image, Observer, Receipt, Stamp, Stop, Surface, Update};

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
    /// Raised when the compositor reports its desktop changed.
    pub world: WorldSignal,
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
    let world = WorldSignal::default();
    Ok(Connection {
        observer: Observer {
            stream,
            pixels: File::from(pixels.try_clone()?),
            world: world.clone(),
        },
        world,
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
        self.bound(op, frame, args, Bind::default(), data)
    }

    /// One request bound to a surface and a target box (protocol v2).
    fn bound(
        &mut self,
        op: u64,
        frame: Option<Stamp>,
        args: [i64; 2],
        bind: Bind,
        data: &[u8],
    ) -> Result<Receipt, Failure> {
        if self.channel.closed {
            return Err(Failure::Unavailable);
        }
        let result = self
            .channel
            .call(op, frame, args, bind, data)
            .map_err(|lost| match lost {
                // Sent, and its reply is late: it may have acted. Never
                // replayed; the channel stays open for the next request.
                wire::Lost::Late => Failure::Uncertain,
                // Nothing sent: an earlier reply is still owed.
                wire::Lost::Busy => Failure::Busy,
                // The connection is over (its reply, if any, is lost too).
                wire::Lost::Closed => Failure::Uncertain,
            })?;
        match result.status {
            0 => Ok(result),
            1 => Err(Failure::Changed),
            2 => Err(Failure::Unavailable),
            _ => Err(Failure::Uncertain),
        }
    }

    /// The connection is over (the peer went away or broke the protocol);
    /// a new worker must attach on new endpoints (`renew`). A late reply
    /// no longer does this: it retires only its own request.
    pub fn closed(&self) -> bool {
        self.channel.closed
    }

    /// The slowest recent reply in ns, decaying (`wire::Channel::pace`).
    pub fn reply_pace(&self) -> std::sync::Arc<std::sync::atomic::AtomicU64> {
        self.channel.pace()
    }

    /// How long the next reply may take, and how many are still owed.
    pub fn reply_budget(&self) -> (std::time::Duration, u32) {
        (self.channel.budget(), self.channel.owed())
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

    /// PAIRED for every output in one request: the next committed frame of
    /// each output carries its plain twin. Only the generation is checked.
    pub fn request_paired_all(&mut self, generation: u64) -> Result<(), Failure> {
        let any = Stamp {
            output: 0,
            sequence: 0,
            epoch: 0,
            generation,
            sample_ns: 0,
            commit: 0,
            origin: [0, 0],
            size: [0, 0],
            scale_milli: 0,
            transform: 0,
            pointer: [0., 0.],
        };
        self.call(25, Some(any), [0, 0], "").map(drop)
    }

    /// FIELDS (26) of an exact export: every surface's text input, content
    /// purpose and hints, buffer scale and protection, in INSPECT's order.
    pub fn fields_at(&mut self, stamp: Stamp) -> Result<Vec<Field>, Failure> {
        let receipt = self.call(26, Some(stamp), [0, 0], "")?;
        wire::fields(&receipt.payload).map_err(|_| Failure::Unavailable)
    }

    /// Only after a replacement supervisor has reconciled the heartbeat receipt
    /// and received a new local voice grant. Reobserve before arming input.
    pub fn reauthorize(&mut self, image: &Image) -> Result<(), Failure> {
        self.reauthorize_at(image.stamp)
    }

    /// The same, from the stamp of a committed export the capture copied.
    pub fn reauthorize_at(&mut self, stamp: Stamp) -> Result<(), Failure> {
        self.permit.clear();
        self.call(16, Some(stamp), [0, 0], "").map(drop)
    }

    pub fn inspect(&mut self, image: &Image) -> Result<Receipt, Failure> {
        self.inspect_stamp(image.stamp)
    }

    /// INSPECT an exact export: surfaces, hit, pointer and keyboard focus.
    pub fn inspect_stamp(&mut self, stamp: Stamp) -> Result<Receipt, Failure> {
        self.call(14, Some(stamp), [0, 0], "")
    }

    /// Absolute motion to buffer pixels of the armed export. Hover only:
    /// an early sample (commit zero) may carry it, never a press. With a
    /// surface, the compositor moves only if that surface is at the pixel.
    pub fn move_to(&mut self, pixel: [u32; 2], surface: u64) -> Result<Receipt, Failure> {
        self.move_to_bound(pixel, Bind::surface(surface))
    }

    /// Hover over a checked target. Damage over its box invalidates the
    /// move; the compositor also checks the destination surface.
    pub fn move_to_bound(&mut self, pixel: [u32; 2], bind: Bind) -> Result<Receipt, Failure> {
        let frame = self.take()?;
        if pixel[0] >= frame.size[0] || pixel[1] >= frame.size[1] {
            return Err(Failure::Changed);
        }
        self.bound(3, Some(frame), pixel.map(i64::from), bind, b"")
    }

    /// One press and release of the left button where the armed export
    /// shows the pointer, bound to the surface the target resolved to and
    /// its box: the seat checks both again on its loop, and refuses.
    pub fn click(&mut self, bind: Bind) -> Result<Receipt, Failure> {
        let frame = self.take()?;
        if frame.commit == 0 || bind.surface == 0 || bind.rect[2] == 0 || bind.rect[3] == 0 {
            return Err(Failure::Changed);
        }
        self.bound(10, Some(frame), [272, 0], bind, b"")
    }

    /// Keep the last serial even when a release may have committed a drag.
    pub fn heartbeat(&mut self) -> io::Result<Receipt> {
        self.channel.exchange(8, None, [0, 0], Bind::default(), b"")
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

    /// The surface under the pointer and the keyboard destination of the
    /// armed export, for the generic adapters below, which resolve at the
    /// moment of input.
    fn resolved(&mut self, frame: Stamp) -> Result<Receipt, Failure> {
        self.inspect_stamp(frame)
    }

    pub fn relative(&mut self, delta: [i32; 2]) -> Result<(), Failure> {
        let frame = self.take()?;
        self.call(12, Some(frame), delta.map(i64::from), "")
            .map(drop)
    }

    /// A zero delta ends the indicated continuous axis.
    pub fn axis(&mut self, horizontal: bool, delta: i32) -> Result<(), Failure> {
        let frame = self.take()?;
        let hit = self.resolved(frame)?.hit;
        self.bound(
            13,
            Some(frame),
            [i64::from(horizontal), i64::from(delta)],
            Bind::surface(hit),
            b"",
        )
        .map(drop)
    }

    /// Literal text to `surface`, the keyboard destination the request
    /// resolved to. The compositor refuses when focus is anywhere else.
    pub fn literal(&mut self, text: &str, surface: u64) -> Result<(), Failure> {
        let frame = self.take()?;
        if text.is_empty() || text.len() > 4000 || text.contains('\0') || surface == 0 {
            return Err(Failure::Unavailable);
        }
        self.bound(
            7,
            Some(frame),
            [0, 0],
            Bind::surface(surface),
            text.as_bytes(),
        )
        .map(drop)
    }

    /// One key tapped into `surface`, the resolved keyboard destination.
    pub fn tap(&mut self, code: u16, surface: u64) -> Result<(), Failure> {
        let frame = self.take()?;
        if surface == 0 {
            return Err(Failure::Unavailable);
        }
        self.bound(
            11,
            Some(frame),
            [i64::from(code), 0],
            Bind::surface(surface),
            b"",
        )
        .map(drop)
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
        // The generic adapter resolves the binding on the armed export: the
        // surface under the pointer, or the keyboard destination.
        let pressing = !matches!(inputs, [Input::Absolute { .. }]);
        let receipt = if pressing {
            Some(self.resolved(frame)?)
        } else {
            None
        };
        let scale = f64::from(frame.scale_milli) / 1000.;
        let here = [
            ((frame.pointer[0] - f64::from(frame.origin[0])) * scale).max(0.) as u32,
            ((frame.pointer[1] - f64::from(frame.origin[1])) * scale).max(0.) as u32,
        ];
        let pointer = Bind::at(
            receipt.as_ref().map_or(0, |r| r.hit),
            [here[0], here[1], 1, 1],
        );
        let keyboard = Bind::surface(receipt.as_ref().map_or(0, |r| r.keyboard));
        let (op, args, bind) = match inputs {
            [Input::Absolute { device, position }]
                if *device == frame.output && *position == target.eis() =>
            {
                let p = position.map(|v| v * f64::from(frame.scale_milli) / 1000.);
                if p.iter().any(|v| v.fract() != 0.) {
                    return Err(Failure::Unavailable);
                }
                (3, p.map(|v| v as i64), Bind::default())
            }
            [Input::Button(b, true), Input::Button(c, false)]
                if b == c && frame.pointer == target.stage =>
            {
                (10, [button(*b), 0], pointer)
            }
            [Input::Button(b, down)] if frame.pointer == target.stage => {
                (4, [button(*b), i64::from(*down)], pointer)
            }
            [Input::Key(code, down)] => (5, [i64::from(*code), i64::from(*down)], keyboard),
            [Input::Scroll([x, y])] if frame.pointer == target.stage && (*x == 0) != (*y == 0) => (
                6,
                [i64::from(*x != 0), i64::from(if *x != 0 { *x } else { *y })],
                pointer,
            ),
            _ => return Err(Failure::Unavailable),
        };
        self.bound(op, Some(frame), args, bind, b"").map(drop)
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
    /// The generic adapter binds to the keyboard destination of the armed
    /// export: resolution and delivery are one checked frame apart.
    async fn type_text(&mut self, literal: &str) -> bool {
        let Some(frame) = *self.permit.0.lock().unwrap() else {
            return false;
        };
        let Ok(focus) = self.resolved(frame).map(|r| r.keyboard) else {
            return false;
        };
        self.literal(literal, focus).is_ok()
    }

    async fn press(&mut self, key: Key) -> bool {
        let Some(frame) = *self.permit.0.lock().unwrap() else {
            return false;
        };
        let Ok(focus) = self.resolved(frame).map(|r| r.keyboard) else {
            return false;
        };
        let code = match key {
            Key::Left => 105,
            Key::Right => 106,
            Key::Backspace => 14,
        };
        self.tap(code, focus).is_ok()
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
