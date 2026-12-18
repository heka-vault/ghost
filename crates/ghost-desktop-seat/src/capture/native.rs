//! All PipeWire objects and buffer borrows stay on one non-realtime thread.
//! The only connection is the FD from OpenPipeWireRemote. Never reconnect a
//! disappearing source or let PipeWire choose a default node.

use std::io::Cursor;
use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};

use pipewire as pw;
use pw::properties::properties;
use pw::spa::buffer::{
    DataType,
    meta::{
        MetaCursor, MetaHeader, MetaHeaderFlags, MetaRegion, MetaVideoCrop, MetaVideoDamage,
        MetaVideoTransform, Metadata,
    },
};
use pw::spa::param::format::{FormatProperties as Key, MediaSubtype, MediaType};
use pw::spa::param::video::{VideoFlags, VideoFormat, VideoInfoRaw, VideoInterlaceMode};
use pw::spa::param::{ParamType, format_utils};
use pw::spa::pod::{
    ChoiceValue, Object, Pod, Property, Value, object, property, serialize::PodSerializer,
};
use pw::spa::sys;
use pw::spa::utils::{
    Choice, ChoiceEnum, ChoiceFlags, Direction, Fraction, Id, Rectangle, SpaTypes,
};
use pw::stream::{Stream, StreamBox, StreamFlags, StreamState};

use super::{Facts, Image, MAX_SIDE, Screen, Shared, now, publish_buffer};

/// Damage rectangles kept per buffer, as Mutter offers.
const MAX_DAMAGE: usize = 16;
/// Largest cursor bitmap Mutter may send, as it offers.
const MAX_CURSOR: usize = 384;

fn serialize(object: Object) -> Option<Vec<u8>> {
    Some(
        PodSerializer::serialize(Cursor::new(Vec::new()), &Value::Object(object))
            .ok()?
            .0
            .into_inner(),
    )
}

fn format() -> Option<Vec<u8>> {
    serialize(object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        property!(Key::MediaType, Id, MediaType::Video),
        property!(Key::MediaSubtype, Id, MediaSubtype::Raw),
        property!(
            Key::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRx,
            VideoFormat::BGRx,
            VideoFormat::BGRA,
            VideoFormat::RGBx,
            VideoFormat::RGBA
        ),
        property!(
            Key::VideoSize,
            Choice,
            Range,
            Rectangle,
            Rectangle {
                width: 1920,
                height: 1080
            },
            Rectangle {
                width: 1,
                height: 1
            },
            Rectangle {
                width: MAX_SIDE,
                height: MAX_SIDE
            }
        ),
        property!(
            Key::VideoFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: 0, denom: 1 },
            Fraction { num: 0, denom: 1 },
            Fraction { num: 60, denom: 1 }
        ),
        property!(
            Key::VideoMaxFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: 15, denom: 1 },
            Fraction { num: 1, denom: 1 },
            Fraction { num: 15, denom: 1 }
        ),
    ))
}

fn metadata<T: Metadata>() -> Option<Vec<u8>> {
    serialize(object!(
        SpaTypes::ObjectParamMeta,
        ParamType::Meta,
        Property::new(sys::SPA_PARAM_META_type, Value::Id(Id(T::META_TYPE))),
        Property::new(sys::SPA_PARAM_META_size, Value::Int(size_of::<T>() as i32)),
    ))
}

/// A metadata block whose size the producer picks within a range: damage
/// and cursor carry variable payloads, so a fixed size would not intersect
/// what Mutter offers.
fn metadata_range(kind: u32, default: usize, min: usize, max: usize) -> Option<Vec<u8>> {
    let int = |v: usize| i32::try_from(v).ok();
    serialize(object!(
        SpaTypes::ObjectParamMeta,
        ParamType::Meta,
        Property::new(sys::SPA_PARAM_META_type, Value::Id(Id(kind))),
        Property::new(
            sys::SPA_PARAM_META_size,
            Value::Choice(ChoiceValue::Int(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Range {
                    default: int(default)?,
                    min: int(min)?,
                    max: int(max)?,
                },
            ))),
        ),
    ))
}

fn damage_metadata() -> Option<Vec<u8>> {
    let region = size_of::<sys::spa_meta_region>();
    metadata_range(
        sys::SPA_META_VideoDamage,
        region * MAX_DAMAGE,
        region,
        region * MAX_DAMAGE,
    )
}

fn cursor_metadata() -> Option<Vec<u8>> {
    let size = |side: usize| {
        size_of::<sys::spa_meta_cursor>() + size_of::<sys::spa_meta_bitmap>() + side * side * 4
    };
    metadata_range(sys::SPA_META_Cursor, size(64), size(1), size(MAX_CURSOR))
}

fn region(r: &MetaRegion) -> (i32, i32, u32, u32) {
    let p = r.position();
    let size = r.size();
    (p.x, p.y, size.width, size.height)
}

/// A damage region (buffer x, y, width, height) relative to the crop, or
/// None outside it.
fn damaged((x, y, w, h): (i32, i32, u32, u32), [cx, cy, cw, ch]: [u32; 4]) -> Option<[u32; 4]> {
    let (cx, cy) = (i64::from(cx), i64::from(cy));
    let left = i64::from(x).max(cx);
    let top = i64::from(y).max(cy);
    let right = (i64::from(x) + i64::from(w)).min(cx + i64::from(cw));
    let bottom = (i64::from(y) + i64::from(h)).min(cy + i64::from(ch));
    (left < right && top < bottom).then_some([
        u32::try_from(left - cx).ok()?,
        u32::try_from(top - cy).ok()?,
        u32::try_from(right - left).ok()?,
        u32::try_from(bottom - top).ok()?,
    ])
}

fn configure(stream: &Stream, param: &Pod) -> Option<Image> {
    if format_utils::parse_format(param).ok()? != (MediaType::Video, MediaSubtype::Raw) {
        return None;
    }
    let mut raw = VideoInfoRaw::new();
    raw.parse(param).ok()?;
    let format = raw.format();
    let aspect = raw.pixel_aspect_ratio();
    if !matches!(
        format,
        VideoFormat::BGRx | VideoFormat::BGRA | VideoFormat::RGBx | VideoFormat::RGBA
    ) || raw.flags().contains(VideoFlags::MODIFIER)
        || raw.interlace_mode() != VideoInterlaceMode::Progressive
        || (aspect.num != 0 && aspect.num != aspect.denom)
    {
        return None;
    }
    let Rectangle { width, height } = raw.size();
    let image = Image {
        size: [width, height],
        crop: [0, 0, width, height],
        transform: 0,
        format,
    };
    if !image.valid() {
        return None;
    }
    let types = (1 << sys::SPA_DATA_MemFd) | (1 << sys::SPA_DATA_MemPtr);
    let buffers = serialize(object!(
        SpaTypes::ObjectParamBuffers,
        ParamType::Buffers,
        Property::new(
            sys::SPA_PARAM_BUFFERS_dataType,
            Value::Choice(ChoiceValue::Int(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Flags {
                    default: types,
                    flags: vec![]
                }
            )))
        ),
    ))?;
    let header = metadata::<MetaHeader>()?;
    let crop = metadata::<MetaVideoCrop>()?;
    let transform = metadata::<MetaVideoTransform>()?;
    // Damage and cursor are separate observations. Cursor metadata arrives
    // only when the portal session selected cursor_mode 4 (metadata).
    let damage = damage_metadata()?;
    let cursor = cursor_metadata()?;
    stream
        .update_params(&mut [
            Pod::from_bytes(&buffers)?,
            Pod::from_bytes(&header)?,
            Pod::from_bytes(&crop)?,
            Pod::from_bytes(&transform)?,
            Pod::from_bytes(&damage)?,
            Pod::from_bytes(&cursor)?,
        ])
        .ok()?;
    Some(image)
}

struct Feed {
    screen: Screen,
    state: Shared,
    format: Option<Image>,
    last_pts: i64,
    last_seq: Option<u64>,
    streaming: bool,
}

impl Feed {
    fn clear(&self) {
        self.state.lock().unwrap().lose(self.screen.node);
    }

    /// `skipped`: this thread dropped older queued buffers to reach this one.
    fn receive(&mut self, buffer: &mut pw::buffer::Buffer<'_>, skipped: bool) -> Option<()> {
        let mut image = self.format?;
        let header = buffer.find_meta::<MetaHeader>()?;
        let pts = header.pts();
        let seq = header.seq();
        let flags = header.flags();
        if !self.streaming
            || pts <= self.last_pts
            || pts > now()
            || flags.intersects(
                MetaHeaderFlags::CORRUPTED | MetaHeaderFlags::GAP | MetaHeaderFlags::DELTA_UNIT,
            )
        {
            return None;
        }
        let received = now();
        self.last_pts = pts;
        // A producer that leaves seq at zero gives no gap evidence; skipped
        // buffers and discontinuities still do.
        let mut gap = skipped
            || self
                .last_seq
                .is_some_and(|last| (seq != 0 || last != 0) && seq != last.wrapping_add(1));
        self.last_seq = Some(seq);
        if flags.contains(MetaHeaderFlags::DISCONT) {
            self.clear();
            gap = true;
        }
        // The cursor is its own observation and never renews the image.
        if let Some(cursor) = buffer.find_meta::<MetaCursor>() {
            let position = cursor.is_valid().then(|| {
                let p = cursor.position();
                [p.x, p.y]
            });
            let h = cursor.hotspot();
            self.state.lock().unwrap().cursor(
                self.screen.node,
                super::Cursor {
                    generation: 0,
                    position,
                    hotspot: [h.x, h.y],
                    pts,
                    received,
                    text: false,
                },
            );
        }
        if let Some(crop) = buffer.find_meta::<MetaVideoCrop>() {
            let region = crop.meta_region();
            let p = region.position();
            image.crop = [
                p.x.try_into().ok()?,
                p.y.try_into().ok()?,
                region.size().width,
                region.size().height,
            ];
        }
        if let Some(transform) = buffer.find_meta::<MetaVideoTransform>() {
            image.transform = transform.transform().as_raw();
        }
        let damage = buffer.find_meta::<MetaVideoDamage>().map(|meta| {
            meta.iter()
                .take(MAX_DAMAGE)
                .filter_map(|r| damaged(region(r), image.crop))
                .collect::<Vec<_>>()
        });
        let [plane] = buffer.datas_mut() else {
            return None;
        };
        if !matches!(plane.type_(), DataType::MemFd | DataType::MemPtr)
            || plane.as_raw().chunk.is_null()
        {
            return None;
        }
        let chunk = plane.chunk();
        // Mutter sends cursor-only buffers with an empty chunk. Keep the
        // image, unless a skipped buffer may have carried a new one.
        if chunk.size() == 0 {
            return (!skipped && !gap).then_some(());
        }
        if !chunk.flags().is_empty() {
            return None;
        }
        let stride = usize::try_from(chunk.stride()).ok()?;
        let start = chunk.offset() as usize;
        let end = start.checked_add(chunk.size() as usize)?;
        let data = plane.data()?.get(start..end)?;
        let facts = Facts {
            pts,
            received,
            gap,
            damage,
        };
        publish_buffer(&self.state, self.screen, image, facts, data, stride)
    }
}

pub(super) fn run(fd: OwnedFd, screens: &[Screen], state: &Shared) -> Option<()> {
    pw::init();
    let main = pw::main_loop::MainLoopRc::new(None).ok()?;
    let context = pw::context::ContextRc::new(&main, None).ok()?;
    let core = context.connect_fd_rc(fd, None).ok()?;
    let errors = state.clone();
    let _listener = core
        .add_listener_local()
        .error(move |_, _, _, _| errors.lock().unwrap().close())
        .register();
    let params = format()?;
    let mut streams = Vec::new();
    for &screen in screens {
        let stream = StreamBox::new(
            &core,
            "Ghost desktop",
            properties! {
                *pw::keys::MEDIA_TYPE => "Video",
                *pw::keys::MEDIA_CATEGORY => "Capture",
                *pw::keys::MEDIA_ROLE => "Screen",
            },
        )
        .ok()?;
        let feed = Feed {
            screen,
            state: state.clone(),
            format: None,
            last_pts: 0,
            last_seq: None,
            streaming: false,
        };
        let listener = stream
            .add_local_listener_with_user_data(feed)
            .state_changed(|_, feed, _, new| {
                feed.streaming = new == StreamState::Streaming;
                if !feed.streaming {
                    feed.clear();
                }
                if matches!(new, StreamState::Error(_) | StreamState::Unconnected) {
                    feed.state.lock().unwrap().close();
                }
            })
            .param_changed(|stream, feed, id, param| {
                if id == ParamType::Format.as_raw() {
                    feed.clear();
                    feed.format = param.and_then(|p| configure(stream, p));
                }
            })
            .process(|stream, feed| {
                // Return old buffers immediately, even when a slow consumer
                // has held its last image for many producer cycles.
                let Some(mut latest) = stream.dequeue_buffer() else {
                    return;
                };
                let mut skipped = false;
                // Bound even a producer that continuously refills its queue.
                for _ in 0..16 {
                    let Some(newer) = stream.dequeue_buffer() else {
                        if feed.receive(&mut latest, skipped).is_none() {
                            feed.clear();
                        }
                        return;
                    };
                    latest = newer;
                    skipped = true;
                }
                feed.clear();
            })
            .register()
            .ok()?;
        stream
            .connect(
                Direction::Input,
                Some(screen.node),
                StreamFlags::AUTOCONNECT
                    | StreamFlags::MAP_BUFFERS
                    | StreamFlags::DONT_RECONNECT
                    | StreamFlags::INACTIVE,
                &mut [Pod::from_bytes(&params)?],
            )
            .ok()?;
        // Unregister the listener before destroying its stream.
        streams.push((listener, stream));
    }
    // A damage-driven source can go quiet after the very frame we had to
    // discard during a move. Reactivate for a fresh image, keeping the same
    // granted node and connection. Stay inactive while Ghost marks are up.
    // The same reactivation answers Capture::refresh on a quiet screen, at
    // most every 50 ms, so evidence can be renewed by a genuinely fresh
    // buffer instead of expiring.
    let mut active = None;
    let mut refreshed = 0;
    let mut toggled = Instant::now();
    loop {
        let (generation, refresh) = {
            let state = state.lock().unwrap();
            let scene = state.scene.as_ref()?;
            (
                (!scene.overlay_visible).then_some(state.since),
                state.refresh,
            )
        };
        let wanted = refresh != refreshed && toggled.elapsed() >= Duration::from_millis(50);
        if active != generation || (generation.is_some() && wanted) {
            for (_, stream) in &streams {
                if active.is_some() {
                    stream.set_active(false).ok()?;
                }
                if generation.is_some() {
                    stream.set_active(true).ok()?;
                }
            }
            active = generation;
            refreshed = refresh;
            toggled = Instant::now();
        }
        if main
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(25)))
            < 0
        {
            break;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_negotiation_requests_bounded_raw_images_and_geometry_metadata() {
        let bytes = format().unwrap();
        let pod = Pod::from_bytes(&bytes).unwrap();
        assert_eq!(
            format_utils::parse_format(pod).unwrap(),
            (MediaType::Video, MediaSubtype::Raw)
        );
        let format = pod.as_object().unwrap();
        for key in [Key::VideoSize, Key::VideoFormat, Key::VideoMaxFramerate] {
            assert!(format.find_prop(Id(key.as_raw())).is_some(), "{key:?}");
        }
        for (bytes, kind) in [
            (damage_metadata(), sys::SPA_META_VideoDamage),
            (cursor_metadata(), sys::SPA_META_Cursor),
            (metadata::<MetaHeader>(), sys::SPA_META_Header),
            (metadata::<MetaVideoCrop>(), sys::SPA_META_VideoCrop),
            (
                metadata::<MetaVideoTransform>(),
                sys::SPA_META_VideoTransform,
            ),
        ] {
            let bytes = bytes.unwrap();
            let obj = Pod::from_bytes(&bytes).unwrap().as_object().unwrap();
            let id = obj
                .find_prop(Id(sys::SPA_PARAM_META_type))
                .unwrap()
                .value()
                .get_id()
                .unwrap();
            assert_eq!(id, Id(kind));
        }
    }

    #[test]
    fn damage_is_clipped_to_the_crop_and_made_relative() {
        for ((x, y, w, h), crop, want) in [
            ((0, 0, 10, 10), [0, 0, 100, 100], Some([0, 0, 10, 10])),
            ((5, 5, 10, 10), [10, 10, 100, 100], Some([0, 0, 5, 5])),
            ((-5, 0, 10, 4), [0, 0, 100, 100], Some([0, 0, 5, 4])),
            ((200, 0, 10, 4), [0, 0, 100, 100], None),
            ((0, 0, 0, 4), [0, 0, 100, 100], None),
        ] {
            assert_eq!(
                damaged((x, y, w, h), crop),
                want,
                "{x} {y} {w} {h} {crop:?}"
            );
        }
    }
}
