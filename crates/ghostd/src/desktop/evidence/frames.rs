//! Saved plain frames through the real evidence map and the real OCR: what
//! a Look would have offered as labels on that frame. A diagnostic for the
//! seeing stage of the scenario runs, never part of the default suite.
//!
//! ```sh
//! GHOST_FRAMES="/tmp/ghost-e2e/RUN/frames/after-look-…-3.png …" \
//!   cargo test -p ghostd --lib desktop::evidence::frames -- --ignored --nocapture
//! ```
//!
//! Frames come only from disposable sessions with fixture applications.

use std::sync::{Arc, Mutex};

use super::map::{Arrival, Layout, Map, Mark, TextCoverage};
use crate::desktop::capture::Frame;
use crate::desktop::compositor::Stamp;
use crate::desktop::perception::Index;

/// Decode a saved RGB or RGBA PNG into a test frame of packed BGRx.
pub(super) fn load(path: &str) -> Option<Arc<Frame>> {
    let bytes = std::fs::read(path).ok()?;
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let step = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        _ => return None,
    };
    let mut px = Vec::with_capacity((info.width * info.height * 4) as usize);
    for p in buf[..info.buffer_size()].chunks_exact(step) {
        px.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    let size = [info.width, info.height];
    Some(Frame::for_test(stamp(size), px, Vec::new()))
}

fn stamp(size: [u32; 2]) -> Stamp {
    Stamp {
        output: 3,
        sequence: 1,
        epoch: 1,
        generation: 1,
        sample_ns: 1,
        commit: 1,
        origin: [0, 0],
        size,
        scale_milli: 1000,
        transform: 0,
        pointer: [0., 0.],
    }
}

/// One frame read as a Look reads it: shapes, then the production OCR job
/// (the page, then the controls it left unread). The map's text lines and
/// the snapshot.
pub(super) async fn read(frame: &Arc<Frame>) -> super::Snapshot {
    let mark = Mark {
        generation: 1,
        sequence: 1,
        pts: 1,
    };
    let [w, h] = frame.size();
    let map: Mutex<Map<Frame>> = Mutex::new(Map::default());
    map.lock().unwrap().consume(
        Arrival {
            node: 3,
            mark,
            layout: Layout {
                stage: [0, 0, w as i32, h as i32],
                transform: 0,
            },
            image: frame.clone(),
            damage: None,
            gap: false,
        },
        &|| false,
    );
    let mut index = Index::default();
    let mut known = super::Known::new();
    super::read_once(&map, &mut index, &mut known, 3, mark, frame, [0, 0, w, h])
        .await
        .expect("an OCR job");
    let snap = map
        .lock()
        .unwrap()
        .snapshot(3, Some(mark), 1)
        .expect("a snapshot");
    assert_eq!(snap.coverage.text, TextCoverage::Current);
    snap
}

#[tokio::test]
#[ignore = "native: needs Tesseract and saved frames in GHOST_FRAMES"]
async fn saved_frames_read_as_a_look_reads_them() {
    let paths = std::env::var("GHOST_FRAMES").unwrap_or_default();
    for path in paths.split_whitespace() {
        let Some(frame) = load(path) else {
            println!("{path}: not a readable RGB(A) PNG");
            continue;
        };
        let started = std::time::Instant::now();
        let snap = read(&frame).await;
        println!("== {path} ({} ms)", started.elapsed().as_millis());
        for c in snap.candidates.iter().filter(|c| c.words.is_some()) {
            println!(
                "  shape {:?} {:?} twins {} label {:?} words {:?}",
                c.kind,
                c.rect,
                c.twins,
                c.label,
                c.words.as_ref().map(|w| w.0.as_str())
            );
        }
    }
}
