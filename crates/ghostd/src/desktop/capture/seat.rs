//! Frames from Ghost's own compositor session (compositor/README.md). The
//! observer thread copies each clean export into a tightly packed Frame,
//! so the evidence recorder, OCR and screen reading take them unchanged.
//! No Shell, PipeWire or portal is involved; nothing here can send input.

use std::sync::Arc;
use std::time::Duration;

use pipewire::spa::param::video::VideoFormat;

use super::super::compositor::{Field, Image as Export, Observer, Stamp, Update};
use super::{Arrival, Capture, Cursor, Frame, Image, Place, Point, Shared, Shown, State, now};

const XRGB: u32 = 0x3432_5258;

#[derive(Clone, Copy)]
pub(super) struct Output {
    /// Compositor epoch and generation: a change is a new scene.
    key: (u64, u64),
    skipped: u64,
    pub(super) stamp: Stamp,
}

/// Same output, mapping and authority: pixels may be compared directly.
pub(super) fn same_mapping(a: &Stamp, b: &Stamp) -> bool {
    a.output == b.output
        && a.epoch == b.epoch
        && a.generation == b.generation
        && a.origin == b.origin
        && a.size == b.size
        && a.scale_milli == b.scale_milli
        && a.transform == b.transform
}

/// The output's logical rectangle on the global layout.
pub(super) fn logical(stamp: &Stamp) -> [i32; 4] {
    let scale = stamp.scale_milli.max(1);
    let side = |v: u32| (u64::from(v) * 1000 / u64::from(scale)) as i32;
    let [w, h] = [side(stamp.size[0]), side(stamp.size[1])];
    if stamp.transform & 1 == 1 {
        [stamp.origin[0], stamp.origin[1], h, w]
    } else {
        [stamp.origin[0], stamp.origin[1], w, h]
    }
}

/// A global logical rectangle (left, top, right, bottom) in buffer pixels
/// of an unrotated export, clipped to it.
pub fn to_buffer(stamp: &Stamp, [l, t, r, b]: [i32; 4]) -> Option<[u32; 4]> {
    if stamp.transform != 0 || stamp.scale_milli == 0 {
        return None;
    }
    let scale = f64::from(stamp.scale_milli) / 1000.;
    let x = |v: i32| ((f64::from(v - stamp.origin[0]) * scale).max(0.0) as u32).min(stamp.size[0]);
    let y = |v: i32| ((f64::from(v - stamp.origin[1]) * scale).max(0.0) as u32).min(stamp.size[1]);
    let (x0, y0, x1, y1) = (x(l), y(t), x(r), y(b));
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// What the compositor reported as protected with this frame, in its
/// pixels. A password manager is protected whole. A protected input is
/// protected across its surface's width, from a caret height above the
/// cursor to two below (the field's own box is not in the protocol), or
/// whole when the client sent no cursor rectangle.
pub fn protected(stamp: &Stamp, fields: &[Field]) -> Vec<[u32; 4]> {
    let mut out = Vec::new();
    for f in fields {
        let [l, t, r, b] = f.visible;
        if f.protected_app() || (f.protected_input() && f.cursor[3] <= 0) {
            out.extend(to_buffer(stamp, [l, t, r, b]));
        } else if f.protected_input() {
            let [_, cy, _, ch] = f.cursor;
            let ch = ch.max(8);
            out.extend(to_buffer(
                stamp,
                [l, (cy - ch).max(t), r, (cy + 3 * ch).min(b)],
            ));
        }
    }
    out
}

/// An unrotated export only: buffer pixel to global logical coordinates.
pub(super) fn project(stamp: &Stamp, image: Image, [x, y]: [u32; 2]) -> Option<Point> {
    if stamp.transform != 0 || !image.valid() || stamp.scale_milli == 0 {
        return None;
    }
    let [_, _, w, h] = image.crop;
    if x >= w || y >= h {
        return None;
    }
    let scale = f64::from(stamp.scale_milli) / 1000.;
    let stage = [
        f64::from(stamp.origin[0]) + f64::from(x) / scale,
        f64::from(stamp.origin[1]) + f64::from(y) / scale,
    ];
    Some(Point {
        node: stamp.output as u32,
        stream: [f64::from(x), f64::from(y)],
        stage,
        // Window identity comes from INSPECT at the moment of input.
        window: String::new(),
        window_frame: stage,
    })
}

fn format(code: u32) -> VideoFormat {
    if code == XRGB {
        VideoFormat::BGRx
    } else {
        VideoFormat::BGRA
    }
}

/// Copy one export, retire older evidence on a new scene, and publish the
/// frame, its arrival and the pointer as the compositor reported them.
///
/// On FX a paired export carries a plain twin; its plain pixels become the
/// evidence frame and the displayed pixels ride along for what the person
/// sees. Once an output has a plain frame, a displayed-only export of the
/// same scene renews only the stamp and the pointer: plain and displayed
/// pixels are never compared with each other, and a displayed change marks
/// the output `behind` until the next pair.
fn accept(state: &Shared, export: &Export) -> Option<()> {
    let stamp = export.stamp;
    let node = u32::try_from(stamp.output).ok().filter(|n| *n != 0)?;
    let image = Image {
        size: stamp.size,
        crop: [0, 0, stamp.size[0], stamp.size[1]],
        transform: stamp.transform,
        format: format(export.format),
    };
    let displayed = image.copy(&export.pixels, export.stride)?;
    let plain = match &export.plain {
        Some(p) => Some(image.copy(p, export.stride)?),
        None => None,
    };
    let received = now();
    let mut state = state.lock().unwrap();
    if state.closed {
        return None;
    }
    let key = (stamp.epoch, stamp.generation);
    let previous = state.seat.get(&node).copied();
    let new_scene = previous.is_none_or(|p| p.key != key);
    let held_plain = state.latest.get(&node).filter(|f| f.plain()).cloned();
    if plain.is_none()
        && !new_scene
        && state.paired.contains(&node)
        && let Some(held) = held_plain
    {
        if held.displayed() != displayed.as_slice() {
            state.behind.insert(node);
        }
        state.seat.insert(
            node,
            Output {
                key,
                skipped: export.skipped,
                stamp,
            },
        );
        cursor(&mut state, node, &stamp, export, received);
        state.changed();
        return Some(());
    }
    if new_scene {
        state.generation += 1;
        state.sequences.remove(&node);
        state.latest.remove(&node);
        state.cursors.remove(&node);
    }
    let (pixels, shown) = match plain {
        Some(plain) => {
            state.paired.insert(node);
            state.behind.remove(&node);
            (
                plain,
                Some(Arc::new(Shown {
                    pixels: displayed,
                    windows: export.windows.clone(),
                    fields: export.fields.clone(),
                })),
            )
        }
        None => (displayed, None),
    };
    let gap = previous.is_some_and(|p| p.skipped != export.skipped) || state.gaps.remove(&node);
    let protected = protected(&stamp, &export.fields);
    // The same frame again only when everything a caller may compare is
    // the same: the evidence pixels, and with a pair the displayed pixels
    // (Ghost's own marks are only there) and the windows' geometry.
    let same_shown = match (&old_shown(&state, node), &shown) {
        (Some(a), Some(b)) => {
            a.pixels == b.pixels && a.windows == b.windows && a.fields == b.fields
        }
        (None, None) => true,
        _ => false,
    };
    let frame = match state.latest.get(&node) {
        Some(old)
            if old.image == image
                && old.pixels == pixels
                && same_shown
                && old.protected == protected
                && old.stamp().is_some_and(|s| same_mapping(&s, &stamp)) =>
        {
            old.clone()
        }
        _ => Arc::new(Frame {
            place: Place::Seat(stamp),
            image,
            pixels,
            shown,
            protected,
        }),
    };
    let generation = state.generation;
    let sequence = {
        let s = state.sequences.entry(node).or_default();
        *s += 1;
        *s
    };
    state.seat.insert(
        node,
        Output {
            key,
            skipped: export.skipped,
            stamp,
        },
    );
    state.arrivals.insert(
        node,
        Arrival {
            generation,
            sequence,
            pts: stamp.sample_ns as i64,
            received,
            gap,
            damage: None,
        },
    );
    state.latest.insert(node, frame);
    cursor(&mut state, node, &stamp, export, received);
    state.changed();
    Some(())
}

/// What the held frame of `node` showed beside its evidence, if paired.
fn old_shown(state: &State, node: u32) -> Option<Arc<Shown>> {
    state.latest.get(&node)?.shown.clone()
}

/// The pointer as the compositor reported it with this export.
fn cursor(state: &mut State, node: u32, stamp: &Stamp, export: &Export, received: i64) {
    let hotspot = export.hotspot;
    let [sw, sh] = export.sprite_size;
    // The sprite is 32-bit ARGB, little-endian: alpha is each pixel's 4th byte.
    let sprite = &export.sprite;
    let text = sprite.len() == (sw * sh * 4) as usize
        && crate::desktop::vision::cursor::is_text(sw, sh, hotspot, |x, y| {
            sprite[((y * sw + x) * 4 + 3) as usize] > 127
        });
    let [left, top, w, h] = logical(stamp);
    let [px, py] = stamp.pointer;
    let inside = px >= f64::from(left)
        && py >= f64::from(top)
        && px < f64::from(left + w)
        && py < f64::from(top + h);
    let scale = f64::from(stamp.scale_milli) / 1000.;
    let generation = state.generation;
    state.cursors.insert(
        node,
        Cursor {
            generation,
            position: inside.then(|| {
                [
                    ((px - f64::from(left)) * scale) as i32,
                    ((py - f64::from(top)) * scale) as i32,
                ]
            }),
            hotspot,
            pts: stamp.sample_ns as i64,
            received,
            text,
        },
    );
}

fn run(state: &Shared, observer: &Observer) {
    loop {
        if state.lock().unwrap().closed {
            return;
        }
        match observer.receive() {
            Ok(Update::Scene(export)) => {
                let node = u32::try_from(export.stamp.output).unwrap_or(0);
                if accept(state, &export).is_none() && node != 0 {
                    state.lock().unwrap().lose(node);
                }
            }
            Ok(Update::Presentation { .. }) => {}
            Ok(Update::Removed(output)) => {
                let mut s = state.lock().unwrap();
                if let Ok(node) = u32::try_from(output) {
                    s.lose(node);
                }
                s.changed();
            }
            // One output's slot was overwritten before it was read: a newer
            // export of that output follows. Mark the gap so incremental
            // evidence starts over on that output; nothing else is lost.
            // (Losing every output here reset the whole map, so a Look
            // waited for every output to be read again.)
            Ok(Update::Superseded(output)) => {
                let mut s = state.lock().unwrap();
                if let Ok(node) = u32::try_from(output)
                    && node != 0
                {
                    s.gaps.insert(node);
                }
                s.changed();
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            // A malformed record is a discontinuity, not the end.
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                let mut s = state.lock().unwrap();
                let nodes: Vec<u32> = s.latest.keys().copied().collect();
                for node in nodes {
                    s.lose(node);
                }
                s.changed();
            }
            Err(_) => {
                state.lock().unwrap().close();
                return;
            }
        }
    }
}

impl Capture {
    /// The same capture over Ghost's own compositor: clean exports with
    /// exact scene identity, no Shell or PipeWire. Dropping it stops the
    /// observer thread within one receive timeout.
    pub fn from_seat(observer: Observer) -> Option<Self> {
        let state = Shared::default();
        let producer = state.clone();
        std::thread::Builder::new()
            .name("desktop-seat-frames".into())
            .spawn(move || {
                run(&producer, &observer);
                producer.lock().unwrap().close();
            })
            .ok()?;
        Some(Self {
            state,
            _watch: None,
        })
    }

    /// The newest export of one output, newer than the frame the evidence
    /// map holds when pixels repeat. Only the input owner arms with it.
    pub fn stamp(&self, node: u32) -> Option<Stamp> {
        let state = self.state.lock().unwrap();
        (!state.closed).then(|| state.seat.get(&node).map(|o| o.stamp))?
    }

    /// Whether `node`'s displayed pixels changed after its plain frame was
    /// read: the worker asks for a new pair before trusting that frame.
    pub fn behind(&self, node: u32) -> bool {
        self.state.lock().unwrap().behind.contains(&node)
    }

    /// Block a worker thread until an export of `node` sampled after
    /// `after_ns` satisfies `ready`, or the limit passes.
    pub fn stamp_after(
        &self,
        node: u32,
        after_ns: u64,
        limit: Duration,
        ready: impl Fn(&Stamp) -> bool,
    ) -> Option<Stamp> {
        let end = std::time::Instant::now() + limit;
        let mut seen = 0;
        loop {
            if let Some(s) = self.stamp(node)
                && s.sample_ns > after_ns
                && ready(&s)
            {
                return Some(s);
            }
            let left = end.checked_duration_since(std::time::Instant::now())?;
            if self.closed() {
                return None;
            }
            seen = self.wait(seen, left.min(Duration::from_millis(20)));
        }
    }
}

impl State {
    #[cfg(test)]
    pub(super) fn seat_output(&self, node: u32) -> Option<Stamp> {
        self.seat.get(&node).map(|o| o.stamp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn export(generation: u64, sequence: u64, shade: u8, pointer: [f64; 2]) -> Export {
        Export {
            stamp: Stamp {
                output: 7,
                sequence,
                epoch: 3,
                generation,
                sample_ns: 1_000 + sequence,
                commit: sequence,
                origin: [800, 0],
                size: [320, 240],
                scale_milli: 2000,
                transform: 0,
                pointer,
            },
            stride: 320 * 4 + 64,
            format: XRGB,
            damage_extents: [0; 4],
            skipped: 0,
            pixels: vec![shade; (320 * 4 + 64) * 240],
            hotspot: [1, 1],
            sprite_size: [0, 0],
            sprite: vec![],
            plain: None,
            windows: vec![],
            fields: vec![],
        }
    }

    fn paired(generation: u64, sequence: u64, shown: u8, plain: u8) -> Export {
        let mut e = export(generation, sequence, shown, [0.0; 2]);
        e.plain = Some(vec![plain; e.pixels.len()]);
        e
    }

    #[test]
    fn plain_pixels_are_the_evidence_and_displayed_ones_ride_along() {
        let state = Shared::default();
        // A displayed-only export first: the frame is what was displayed.
        accept(&state, &export(1, 1, 10, [0.0; 2])).unwrap();
        assert!(!state.lock().unwrap().latest[&7].plain());
        // A pair: plain pixels for evidence, displayed for the person.
        accept(&state, &paired(1, 2, 10, 50)).unwrap();
        let held = state.lock().unwrap().latest[&7].clone();
        assert!(held.plain());
        assert!(held.pixels().iter().all(|p| *p == 50), "evidence is plain");
        assert!(held.displayed().iter().all(|p| *p == 10), "person sees FX");
        let arrival = state.lock().unwrap().arrivals[&7].clone();
        // Displayed-only exports after it, unchanged then changed: the plain
        // frame and its arrival stay; the stamp moves; a change marks it behind.
        for (sequence, shade, behind) in [(3, 10, false), (4, 11, true)] {
            accept(&state, &export(1, sequence, shade, [0.0; 2])).unwrap();
            let s = state.lock().unwrap();
            assert!(
                Arc::ptr_eq(&s.latest[&7], &held),
                "plain frame kept at {sequence}"
            );
            assert_eq!(s.arrivals[&7], arrival, "no renewal from pixels unread");
            assert_eq!(s.seat_output(7).unwrap().sequence, sequence);
            assert_eq!(s.behind.contains(&7), behind, "sequence {sequence}");
        }
        // The next pair catches up.
        accept(&state, &paired(1, 5, 11, 51)).unwrap();
        let s = state.lock().unwrap();
        assert!(s.latest[&7].pixels().iter().all(|p| *p == 51));
        assert!(!s.behind.contains(&7));
        drop(s);
        // A new scene takes whatever comes first, so the output never vanishes.
        accept(&state, &export(2, 6, 12, [0.0; 2])).unwrap();
        assert!(!state.lock().unwrap().latest[&7].plain());
    }

    #[test]
    fn exports_become_frames_with_scene_identity_and_the_pointer() {
        let state = Shared::default();
        let node = 7;
        accept(&state, &export(1, 1, 10, [900.0, 60.0])).unwrap();
        let (first, arrival, cursor) = {
            let s = state.lock().unwrap();
            (
                s.latest[&node].clone(),
                s.arrivals[&node].clone(),
                s.cursors[&node],
            )
        };
        assert_eq!(first.node(), node);
        assert_eq!(
            first.stage(),
            [800, 0, 160, 120],
            "2x scale halves the logical size"
        );
        assert_eq!(first.size(), [320, 240], "stride padding is dropped");
        assert_eq!(first.pixels().len(), 320 * 240 * 4);
        assert_eq!(
            cursor.position,
            Some([200, 120]),
            "logical (900, 60) at 2x from x=800"
        );
        let point = project(&first.stamp().unwrap(), first.image, [200, 120]).unwrap();
        assert_eq!(point.stage, [900.0, 60.0]);
        // The same pixels again: the same frame, a new arrival (renewal).
        accept(&state, &export(1, 2, 10, [0.0, 0.0])).unwrap();
        let s = state.lock().unwrap();
        assert!(Arc::ptr_eq(&s.latest[&node], &first));
        assert_eq!(s.arrivals[&node].sequence, arrival.sequence + 1);
        assert_eq!(s.cursors[&node].position, None, "pointer on another output");
        assert_eq!(s.seat_output(node).unwrap().sequence, 2);
        drop(s);
        // A new compositor generation is a new scene: a new frame and generation.
        accept(&state, &export(2, 3, 10, [0.0, 0.0])).unwrap();
        let s = state.lock().unwrap();
        assert!(!Arc::ptr_eq(&s.latest[&node], &first));
        assert!(s.arrivals[&node].generation > arrival.generation);
        assert_eq!(s.arrivals[&node].sequence, 1);
    }

    /// Item 6 of cycle 3: a static clean view with Ghost's mark drawn over
    /// it, or a window moved without changing the clean pixels, is a new
    /// pair. Reusing the old frame hid the mark from verification.
    #[test]
    fn a_pair_whose_display_or_geometry_changed_is_a_new_frame() {
        let window = |x| crate::desktop::compositor::Geometry {
            id: 9,
            content: [x, 40, 300, 200],
            radius: 8,
            shadow: [0; 4],
        };
        for (case, shown, windows, reused) in [
            ("nothing changed", 10u8, vec![window(10)], true),
            (
                "a mark drawn over the same clean pixels",
                11,
                vec![window(10)],
                false,
            ),
            ("geometry moved", 10, vec![window(12)], false),
            ("a window gone", 10, vec![], false),
        ] {
            let state = Shared::default();
            let mut first = paired(1, 1, 10, 50);
            first.windows = vec![window(10)];
            accept(&state, &first).unwrap();
            let held = state.lock().unwrap().latest[&7].clone();
            let mut next = paired(1, 2, shown, 50);
            next.windows = windows.clone();
            accept(&state, &next).unwrap();
            let s = state.lock().unwrap();
            let now = &s.latest[&7];
            assert_eq!(Arc::ptr_eq(now, &held), reused, "{case}");
            assert!(now.displayed().iter().all(|p| *p == shown), "{case}");
            assert_eq!(now.windows(), windows.as_slice(), "{case}");
        }
    }

    #[test]
    fn rotated_or_unscaled_exports_do_not_project() {
        let mut e = export(1, 1, 0, [0.0; 2]);
        e.stamp.transform = 1;
        let state = Shared::default();
        accept(&state, &e).unwrap();
        let frame = state.lock().unwrap().latest[&7].clone();
        assert!(project(&frame.stamp().unwrap(), frame.image, [1, 1]).is_none());
        let mut e = export(1, 1, 0, [0.0; 2]);
        e.stamp.output = 0;
        assert!(
            accept(&Shared::default(), &e).is_none(),
            "output zero is not an output"
        );
    }
}
