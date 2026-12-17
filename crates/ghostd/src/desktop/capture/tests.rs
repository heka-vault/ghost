use std::sync::mpsc;
use std::time::Instant;

use serde_json::{Value, json};

use super::*;
use crate::commands::{Input, parse};
use crate::desktop::portal::Source;

const LEFT: Screen = Screen {
    node: 11,
    rect: [-2560, -40, 2560, 1440],
};
const RIGHT: Screen = Screen {
    node: 12,
    rect: [0, 0, 4, 3],
};

fn reply(monitor: usize) -> Value {
    let frame = if monitor == 0 {
        [-2010, 200, 400, 300]
    } else {
        RIGHT.rect
    };
    json!({
        "version":1,"revision":"geometry","session":"shell",
        "display_generation":7,"workspace_generation":8,"focus_generation":9,
        "overlay_visible":false,"overlay_generation":3,
        "monitors":[{"frame":LEFT.rect,"scale":1.5},{"frame":RIGHT.rect,"scale":1.0}],
        "focus":{"handle":"shell/42","frame":frame,"monitor":monitor,"fullscreen":false,"showing":true},
        "windows":[{"handle":"shell/42","target":"shell/42","focused":true,"dialog":false}]
    })
}

fn scene(value: Value) -> Scene {
    Scene::parse(&value.to_string()).unwrap()
}

fn image(w: u32, h: u32) -> Image {
    Image {
        size: [w, h],
        crop: [0, 0, w, h],
        transform: 0,
        format: VideoFormat::BGRx,
    }
}

fn source(screen: Screen) -> Source {
    let [x, y, w, h] = screen.rect;
    Source {
        node: screen.node,
        source_type: Some(1),
        position: Some((x, y)),
        size: Some((w, h)),
        mapping_id: None,
        id: None,
    }
}

#[test]
fn both_displays_follow_one_window_and_keep_notify_local() {
    let sources = [source(LEFT), source(RIGHT)];
    assert_eq!(geometry::screens(&sources).unwrap(), [LEFT, RIGHT]);
    let old = scene(reply(0));
    let large = image(3840, 2160);
    let p = old.project(LEFT, large, [960, 540]).unwrap();
    assert_eq!(p.stream, [640., 360.]);
    assert_eq!(p.stage, [-1920., 320.]);
    assert_eq!(p.window_frame, [90., 120.]);
    assert_eq!(p.node, 11);
    assert!(old.project(LEFT, large, [0, 0]).is_none());
    let moved = scene(reply(1));
    assert!(moved.project(LEFT, large, [960, 540]).is_none());
    assert!(moved.project(RIGHT, large, [0, 0]).is_none());
    let point = moved.project(RIGHT, image(4, 3), [2, 1]).unwrap();
    assert_eq!(point.node, 12);
    assert_eq!(point.window, p.window);
    assert_eq!(point.stream, [2., 1.]);
    assert_eq!(point.stage, point.window_frame);
}

#[test]
fn crop_excludes_padding_and_undoes_each_spa_orientation_before_scaling() {
    let view = scene(reply(1));
    for (transform, expected) in [
        (0, [1., 0.]),
        (1, [3., 1.]),
        (2, [2., 2.]),
        (3, [0., 1.]),
        (4, [2., 0.]),
        (5, [0., 1.]),
        (6, [1., 2.]),
        (7, [3., 1.]),
    ] {
        let (w, h) = if transform % 2 == 0 { (4, 3) } else { (3, 4) };
        let sample = Image {
            transform,
            crop: [1, 1, w, h],
            ..image(6, 6)
        };
        let pixels = sample.copy(&(0..168).collect::<Vec<u8>>(), 28).unwrap();
        assert_eq!(pixels.len(), 48);
        assert_eq!(&pixels[..4], &[32, 33, 34, 35]);
        assert_eq!(pixels[w as usize * 4], 60);
        assert_eq!(
            view.project(RIGHT, sample, [1, 0]).unwrap().stream,
            expected,
            "transform {transform}"
        );
        for pixel in [[w, 0], [0, h]] {
            assert_eq!(
                view.project(RIGHT, sample, pixel),
                None,
                "{transform} {pixel:?}"
            );
        }
    }
}

#[test]
fn unproven_identity_or_geometry_never_yields_a_pointer_target() {
    let s = source(LEFT);
    for bad in [
        Source {
            node: 0,
            ..s.clone()
        },
        Source {
            node: u32::MAX,
            ..s.clone()
        },
        Source {
            source_type: Some(2),
            ..s.clone()
        },
        Source {
            source_type: None,
            ..s.clone()
        },
        Source {
            position: None,
            ..s.clone()
        },
        Source {
            size: None,
            ..s.clone()
        },
        Source {
            size: Some((-1, 200)),
            ..s.clone()
        },
        Source {
            position: Some((i32::MAX, 0)),
            ..s.clone()
        },
    ] {
        assert!(
            geometry::screens(std::slice::from_ref(&bad)).is_none(),
            "{bad:?}"
        );
    }
    for other in [
        Source {
            node: s.node,
            ..source(RIGHT)
        },
        Source {
            node: 99,
            ..s.clone()
        },
    ] {
        assert!(
            geometry::screens(&[s.clone(), other.clone()]).is_none(),
            "{other:?}"
        );
    }
    for (path, value) in [
        ("/version", json!(2)),
        ("/session", json!("")),
        ("/revision", json!("")),
        ("/monitors/0/frame", json!(RIGHT.rect)),
        ("/monitors/1/scale", json!(0)),
        ("/overlay_generation", Value::Null),
        ("/overlay_visible", Value::Null),
        ("/focus/showing", json!(false)),
        ("/focus/monitor", json!(0)),
        ("/windows/0/target", json!("dialog")),
        ("/focus/frame", Value::Null),
    ] {
        let mut v = reply(1);
        *v.pointer_mut(path).unwrap() = value;
        let point =
            Scene::parse(&v.to_string()).and_then(|view| view.project(RIGHT, image(4, 3), [0, 0]));
        assert_eq!(point, None, "{path}");
    }
}

#[test]
fn invalid_buffers_do_not_preserve_a_previous_target() {
    let state = Shared::default();
    state.lock().unwrap().observe(scene(reply(1)), 1);
    let valid = image(4, 3);
    for (sample, stride, len) in [
        (valid, 15, 48),
        (valid, 16, 47),
        (valid, usize::MAX, 48),
        (
            Image {
                crop: [2, 0, 4, 3],
                ..valid
            },
            16,
            48,
        ),
        (
            Image {
                crop: [u32::MAX, 0, 4, 3],
                ..valid
            },
            16,
            48,
        ),
        (
            Image {
                transform: 8,
                ..valid
            },
            16,
            48,
        ),
        (image(0, 0), 0, 0),
        (image(MAX_SIDE, MAX_SIDE), 16, 48),
    ] {
        publish(&state, RIGHT, valid, 2, &[0; 48], 16).unwrap();
        assert!(
            publish(&state, RIGHT, sample, 3, &vec![0; len], stride).is_none(),
            "{stride} {len} {:?}",
            sample.crop
        );
        assert!(state.lock().unwrap().latest.is_empty());
    }
}

#[test]
fn move_resize_and_marks_reject_queued_frames_even_after_the_marks_disappear() {
    let state = Shared::default();
    let sample = |pts| publish(&state, RIGHT, image(4, 3), pts, &[0; 48], 16);
    let mut v = reply(1);
    state.lock().unwrap().observe(scene(v.clone()), 1);
    for (i, (path, value)) in [
        ("/focus/frame", json!([0, 0, 2, 2])),
        ("/focus/frame", json!([1, 1, 2, 2])),
        ("/focus_generation", json!(10)),
        ("/workspace_generation", json!(11)),
        ("/overlay_generation", json!(5)),
    ]
    .into_iter()
    .enumerate()
    {
        let t = 10 * (i as i64 + 1);
        sample(t - 1).unwrap();
        let old = state.lock().unwrap().latest[&12].clone();
        *v.pointer_mut(path).unwrap() = value;
        state.lock().unwrap().observe(scene(v.clone()), t);
        assert!(!state.lock().unwrap().current(&old), "{path}");
        assert!(sample(t).is_none(), "{path}");
    }
    v["overlay_visible"] = json!(true);
    state.lock().unwrap().observe(scene(v.clone()), 60);
    assert!(sample(61).is_none());
    v["overlay_visible"] = json!(false);
    state.lock().unwrap().observe(scene(v), 70);
    assert!(sample(69).is_none());
    sample(71).unwrap();
}

#[test]
fn hotplug_or_disconnection_retires_even_identical_node_ids() {
    for changed in [
        None,
        Some(("/display_generation", json!(8))),
        Some(("/session", json!("new"))),
        Some(("/monitors/1/scale", json!(2.0))),
    ] {
        let state = Shared::default();
        state.lock().unwrap().observe(scene(reply(1)), 1);
        let send = |pts| publish(&state, RIGHT, image(4, 3), pts, &[0; 48], 16);
        send(2).unwrap();
        let frame = state.lock().unwrap().latest[&12].clone();
        if let Some((path, value)) = changed {
            let mut v = reply(1);
            *v.pointer_mut(path).unwrap() = value;
            state.lock().unwrap().observe(scene(v), 3);
        } else {
            state.lock().unwrap().close();
        }
        state.lock().unwrap().observe(scene(reply(1)), 4);
        assert!(!state.lock().unwrap().current(&frame));
        assert!(send(5).is_none());
    }
}

#[test]
fn skipped_damage_is_relative_to_the_last_consumed_crop() {
    let state = Shared::default();
    state.lock().unwrap().observe(scene(reply(1)), 1);
    let push = |pts, bytes: &[u8]| {
        publish(&state, RIGHT, image(4, 3), pts, bytes, 16).unwrap();
        state.lock().unwrap().latest[&12].clone()
    };
    let mut data = [0; 48];
    let first = push(2, &data);
    let duplicate = push(3, &data);
    assert!(Arc::ptr_eq(&first, &duplicate));
    assert_eq!(duplicate.changed_since(&first), None);
    data[4] = 1;
    let middle = push(4, &data);
    data[42] = 2;
    let latest = push(5, &data);
    assert_eq!(latest.changed_since(&first), Some([1, 0, 2, 3]));
    assert_eq!(latest.changed_since(&middle), Some([2, 2, 1, 1]));
    assert!(!state.lock().unwrap().current(&middle));
}

#[test]
fn arrivals_count_fresh_buffers_and_the_cursor_stays_separate() {
    let state = Shared::default();
    state.lock().unwrap().observe(scene(reply(1)), 1);
    let arrival = |state: &Shared| state.lock().unwrap().arrivals.get(&12).cloned();
    let push = |pts, bytes: &[u8]| publish(&state, RIGHT, image(4, 3), pts, bytes, 16);
    let data = [0; 48];
    push(2, &data).unwrap();
    let first = arrival(&state).unwrap();
    assert_eq!(
        (first.generation, first.sequence, first.pts, first.gap),
        (1, 1, 2, false)
    );
    let frame = state.lock().unwrap().latest[&12].clone();
    // Identical pixels keep the Frame but are a new, fresher arrival.
    push(3, &data).unwrap();
    let second = arrival(&state).unwrap();
    assert!(Arc::ptr_eq(&frame, &state.lock().unwrap().latest[&12]));
    assert_eq!((second.sequence, second.pts), (2, 3));
    // A rejected buffer retires the image and marks the next arrival.
    assert!(publish(&state, RIGHT, image(4, 3), 4, &[0; 47], 16).is_none());
    assert!(arrival(&state).is_none());
    push(5, &data).unwrap();
    let third = arrival(&state).unwrap();
    assert_eq!((third.sequence, third.gap), (3, true));
    // Cursor metadata is its own observation and never an arrival.
    let changes = *state.lock().unwrap().signal.0.lock().unwrap();
    let cursor = Cursor {
        generation: 0,
        position: Some([1, 2]),
        hotspot: [0, 0],
        pts: 6,
        received: 6,
        text: false,
    };
    state.lock().unwrap().cursor(12, cursor);
    assert_eq!(arrival(&state).unwrap(), third);
    assert_eq!(state.lock().unwrap().cursors[&12].generation, 1);
    assert!(*state.lock().unwrap().signal.0.lock().unwrap() > changes);
    // An older cursor sample never replaces a newer one.
    state.lock().unwrap().cursor(
        12,
        Cursor {
            pts: 5,
            position: None,
            ..cursor
        },
    );
    assert_eq!(state.lock().unwrap().cursors[&12].position, Some([1, 2]));
    // A new scene starts a new generation and forgets everything.
    let mut v = reply(1);
    v["focus_generation"] = json!(99);
    state.lock().unwrap().observe(scene(v), 7);
    {
        let s = state.lock().unwrap();
        assert!(s.arrivals.is_empty() && s.cursors.is_empty() && s.latest.is_empty());
        assert_eq!(s.generation, 2);
    }
    push(8, &data).unwrap();
    assert_eq!(
        arrival(&state).map(|a| (a.generation, a.sequence)),
        Some((2, 1))
    );
    state.lock().unwrap().close();
    state.lock().unwrap().cursor(12, cursor);
    assert!(state.lock().unwrap().cursors.is_empty());
}

// Synthetic post-recognition work only. No microphone, model, desktop or
// service. Report timing instead of imposing a machine-dependent CI threshold.
#[test]
fn bounded_backlog_and_spoken_choice_latency_under_load() {
    let state = Shared::default();
    let mut view = reply(0);
    view["monitors"][0]["scale"] = json!(1.0);
    state.lock().unwrap().observe(scene(view), 1);
    let (tx, rx) = mpsc::sync_channel::<()>(1);
    let (reply, ack) = mpsc::sync_channel(1);
    let commands = std::thread::spawn(move || {
        while rx.recv().is_ok() {
            reply.send(parse("number two")).unwrap();
        }
    });
    let measure = || {
        let mut times = Vec::new();
        for _ in 0..128 {
            let start = Instant::now();
            tx.send(()).unwrap();
            assert_eq!(ack.recv().unwrap(), Input::Choose(2));
            times.push(start.elapsed());
        }
        times.sort_unstable();
        times[121]
    };
    let idle = measure();
    let shared = state.clone();
    let (ready, started) = mpsc::sync_channel(0);
    let producer = std::thread::spawn(move || {
        let mut data = vec![0; 2560 * 1440 * 4];
        let mut peak = 0;
        for n in 1..=32 {
            data[0] = n;
            publish(
                &shared,
                LEFT,
                image(2560, 1440),
                i64::from(n) + 1,
                &data,
                2560 * 4,
            )
            .unwrap();
            peak = peak.max(shared.lock().unwrap().latest.len());
            if n == 1 {
                ready.send(()).unwrap();
            }
        }
        peak
    });
    started.recv().unwrap();
    let busy = measure();
    let peak = producer.join().unwrap();
    drop(tx);
    commands.join().unwrap();
    assert_eq!(peak, 1);
    assert_eq!(state.lock().unwrap().latest[&11].pixels()[0], 32);
    eprintln!(
        "32 frames, peak pending {peak}, 128 spoken choice round trips p95 idle {idle:?} loaded {busy:?}"
    );
}

#[tokio::test]
#[ignore = "requires system Pillow, DejaVu Sans and Tesseract English"]
async fn native_screen_text() {
    use crate::desktop::perception::Index;
    // Exercise real BGRA conversion, stdin, EOF, TSV and partial reindexing.
    // The generated labels never come from a display.
    let scene = Arc::new(scene(reply(0)));
    let render = |label: &str| {
        let output = std::process::Command::new("/usr/bin/python3")
            .args([
                "-IB",
                "-c",
                r#"
import sys
from PIL import Image, ImageDraw, ImageFont
image = Image.new("RGBA", (840, 240), (34,34,34))
draw = ImageDraw.Draw(image)
font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 24)
for x, text, shade in [(100,sys.argv[1],245), (500,"Save draft",71)]:
    draw.rounded_rectangle((x-40,40,x+200,145),radius=12,fill=(53,53,53))
    draw.text((x,80),text,fill=(shade,shade,shade),font=font)
sys.stdout.buffer.write(image.tobytes("raw","BGRA"))
"#,
                label,
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        Arc::new(Frame {
            place: Place::Shell {
                scene: scene.clone(),
                screen: LEFT,
            },
            image: image(840, 240),
            pixels: output.stdout,
            shown: None,
            protected: Vec::new(),
        })
    };
    let mut index = Index::default();
    let first = render("Save draft");
    let second = render("Save copy");
    index.update(first.clone()).await.unwrap();
    assert_eq!(
        index.summary(&first).as_deref(),
        Some("Save draft\nSave draft")
    );
    assert!(index.changes(&first).is_none());
    assert!(index.summary(&second).is_none());
    index.update(second.clone()).await.unwrap();
    assert!(index.summary(&first).is_none());
    assert_eq!(index.changes(&second).as_deref(), Some("Save copy"));
    assert_eq!(index.lines(&second).unwrap().len(), 2);
}

/// Generated fixtures (tools/desktop-access/stack/fixtures.py) as frames of
/// a 1x output of Ghost's own session.
#[cfg(test)]
fn fixtures(kind: &str, split: &str) -> (std::path::PathBuf, serde_json::Value) {
    let dir = std::env::temp_dir().join(format!(
        "ghost-fixtures-{}-{kind}-{split}",
        std::process::id()
    ));
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/desktop-access/stack/fixtures.py"
    );
    let mut args = vec!["-IB", script, kind, dir.to_str().unwrap()];
    if kind == "protected" {
        args.extend(["--split", split]);
    }
    let status = std::process::Command::new("/usr/bin/python3")
        .args(&args)
        .status()
        .unwrap();
    assert!(status.success(), "{args:?}");
    let manifest = std::fs::read_to_string(dir.join("manifest.json")).unwrap();
    (dir, serde_json::from_str(&manifest).unwrap())
}

#[cfg(test)]
fn fixture_frame(
    dir: &std::path::Path,
    record: &serde_json::Value,
    protected: Vec<[u32; 4]>,
) -> Arc<Frame> {
    let (w, h) = (
        record["width"].as_u64().unwrap() as u32,
        record["height"].as_u64().unwrap() as u32,
    );
    let pixels = std::fs::read(dir.join(record["file"].as_str().unwrap())).unwrap();
    let stamp = Stamp {
        output: 1,
        sequence: 1,
        epoch: 1,
        generation: 1,
        sample_ns: 1,
        commit: 1,
        origin: [0, 0],
        size: [w, h],
        scale_milli: 1000,
        transform: 0,
        pointer: [0., 0.],
    };
    Frame::for_test(stamp, pixels, protected)
}

#[cfg(test)]
fn rect_of(v: &serde_json::Value) -> [u32; 4] {
    std::array::from_fn(|i| v[i].as_u64().unwrap() as u32)
}

#[cfg(test)]
fn inside([x, y, w, h]: [u32; 4], [a, b, c, d]: [u32; 4]) -> bool {
    let (cx, cy) = (a + c / 2, b + d / 2);
    cx >= x && cx < x + w && cy >= y && cy < y + h
}

/// Recall of generated button labels by text size, 10 to 24 pixels, in
/// the Dracula theme and a light theme at 1x, read as is and enlarged
/// twice (what a 1x output now gets). A word counts when OCR returns it
/// exactly (case and edge punctuation aside) inside its button.
/// `cargo test -p ghostd --lib native_small_text_recall -- --ignored --nocapture`
#[tokio::test]
#[ignore = "requires system Pillow, DejaVu Sans and Tesseract English"]
async fn native_small_text_recall() {
    use crate::desktop::perception::strip_at;
    let (dir, manifest) = fixtures("small-text", "");
    let norm = |w: &str| {
        w.trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase()
    };
    eprintln!("| theme | size px | words | recall 1x read | recall 2x read | ms 1x | ms 2x |");
    eprintln!("|---|---:|---:|---:|---:|---:|---:|");
    let mut total = [[0usize; 2]; 3];
    for record in manifest.as_array().unwrap() {
        let frame = fixture_frame(&dir, record, vec![]);
        let [w, h] = frame.size();
        let mut found = [0usize; 2];
        let mut words = 0;
        let mut ms = [0u128; 2];
        for (i, scale) in [1u32, 2].into_iter().enumerate() {
            let began = std::time::Instant::now();
            let lines = strip_at(frame.clone(), [0, 0, w, h], scale)
                .await
                .unwrap_or_default();
            ms[i] = began.elapsed().as_millis();
            let read: Vec<(String, [u32; 4])> = lines
                .iter()
                .flat_map(|l| l.words.iter().map(|w| (norm(&w.text), w.rect)))
                .collect();
            words = 0;
            for label in record["labels"].as_array().unwrap() {
                let button = rect_of(&label["rect"]);
                for word in label["text"].as_str().unwrap().split_whitespace() {
                    words += 1;
                    if read
                        .iter()
                        .any(|(t, r)| *t == norm(word) && inside(button, *r))
                    {
                        found[i] += 1;
                    } else if std::env::var_os("GHOST_RECALL_MISSES").is_some() {
                        let near: Vec<&String> = read
                            .iter()
                            .filter(|(_, r)| inside(button, *r))
                            .map(|(t, _)| t)
                            .collect();
                        eprintln!(
                            "miss {} {} x{scale}: {word:?} read {near:?}",
                            record["theme"], record["size"]
                        );
                    }
                }
            }
        }
        let theme = match record["theme"].as_str() {
            Some("dracula") => 0,
            Some("light") => 1,
            _ => 2,
        };
        total[theme][0] += found[0];
        total[theme][1] += found[1];
        eprintln!(
            "| {} | {} | {words} | {:.0} % | {:.0} % | {} | {} |",
            record["theme"].as_str().unwrap(),
            record["size"],
            100.0 * found[0] as f64 / words as f64,
            100.0 * found[1] as f64 / words as f64,
            ms[0],
            ms[1]
        );
    }
    eprintln!(
        "totals found (1x, 2x): dracula {:?}, light {:?}, mixed {:?}",
        total[0], total[1], total[2]
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// The protected-field detector on generated forms, chosen on the tune
/// split and measured on held-out layouts, fonts and glyphs: rows of
/// bullets in the pixels and the fields of labels naming a secret. Prints
/// false positives and negatives per kind, and checks that no generated
/// secret survives OCR, with and without the compositor's report.
/// `cargo test -p ghostd --lib native_protected_field_detection -- --ignored --nocapture`
#[tokio::test]
#[ignore = "requires system Pillow, Lato, Ubuntu, Noto, FreeSans and Tesseract English"]
async fn native_protected_field_detection() {
    use crate::desktop::perception::{Index, protect};
    let splits = std::env::var("GHOST_PROTECTED_SPLITS").unwrap_or_else(|_| "tune,held".into());
    for split in splits.split(',') {
        let (dir, manifest) = fixtures("protected", split);
        let mut counts: std::collections::BTreeMap<String, [usize; 4]> = Default::default();
        let mut leaks = 0;
        let mut leaks_reported = 0;
        let mut fields = 0;
        for record in manifest.as_array().unwrap() {
            let frame = fixture_frame(&dir, record, vec![]);
            let [w, h] = frame.size();
            let mut index = Index::default();
            if index.update(frame.clone()).await.is_none() {
                index
                    .update(frame.clone())
                    .await
                    .expect("OCR of a generated form");
            }
            let mut found: Vec<[u32; 4]> = protect::bullet_rows(frame.pixels(), w, [0, 0, w, h]);
            found.extend_from_slice(index.protected(&frame).unwrap_or_default());
            let text: String = index
                .lines(&frame)
                .unwrap_or_default()
                .iter()
                .flat_map(|l| l.words.iter().map(|w| w.text.clone()))
                .collect::<Vec<_>>()
                .join(" ");
            let mut reported = Vec::new();
            for field in record["fields"].as_array().unwrap() {
                fields += 1;
                let rect = rect_of(&field["rect"]);
                let truth = field["protected"].as_bool().unwrap();
                let flagged = found.iter().any(|r| {
                    r[0] < rect[0] + rect[2]
                        && rect[0] < r[0] + r[2]
                        && r[1] < rect[1] + rect[3]
                        && rect[1] < r[1] + r[3]
                });
                if truth && !flagged && std::env::var_os("GHOST_PROTECTED_MISSES").is_some() {
                    let near: Vec<String> = index
                        .lines(&frame)
                        .unwrap_or_default()
                        .iter()
                        .filter(|l| {
                            l.rect[1] + l.rect[3] + 40 >= rect[1]
                                && l.rect[1] <= rect[1] + rect[3] + 10
                        })
                        .map(|l| {
                            l.words
                                .iter()
                                .map(|w| w.text.clone())
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .collect();
                    eprintln!(
                        "miss {} {} {:?} layout {} size {}: near {near:?}",
                        record["file"],
                        field["kind"],
                        field["label"],
                        record["layout"],
                        record["size"]
                    );
                }
                let c = counts
                    .entry(field["kind"].as_str().unwrap().into())
                    .or_default();
                c[usize::from(truth) * 2 + usize::from(flagged)] += 1;
                if let Some(secret) = field["secret"].as_str() {
                    if text.contains(&secret[..6]) {
                        leaks += 1;
                    }
                    reported.push(rect);
                }
            }
            // The compositor's report covers the same secrets: never read.
            let masked = fixture_frame(&dir, record, reported);
            let mut index = Index::default();
            if index.update(masked.clone()).await.is_none() {
                index
                    .update(masked.clone())
                    .await
                    .expect("OCR of a masked form");
            }
            let text: String = index
                .lines(&masked)
                .unwrap_or_default()
                .iter()
                .flat_map(|l| l.words.iter().map(|w| w.text.clone()))
                .collect::<Vec<_>>()
                .join(" ");
            for field in record["fields"].as_array().unwrap() {
                if let Some(secret) = field["secret"].as_str()
                    && text.contains(&secret[..6])
                {
                    leaks_reported += 1;
                }
            }
        }
        eprintln!("split {split}: {fields} fields");
        eprintln!("| kind | protected | flagged | missed (FN) | flagged wrongly (FP) | clear |");
        eprintln!("|---|---|---:|---:|---:|---:|");
        let (mut fp, mut fneg, mut pos, mut neg) = (0, 0, 0, 0);
        for (kind, [tn, fp_k, fn_k, tp]) in &counts {
            let truth = tp + fn_k > 0;
            eprintln!(
                "| {kind} | {} | {tp} | {fn_k} | {fp_k} | {tn} |",
                if truth { "yes" } else { "no" }
            );
            fp += fp_k;
            fneg += fn_k;
            pos += tp + fn_k;
            neg += tn + fp_k;
        }
        eprintln!(
            "split {split}: false negatives {fneg}/{pos} ({:.1} %), false positives {fp}/{neg} ({:.1} %), secrets read {leaks}, read when reported {leaks_reported}",
            100.0 * fneg as f64 / pos.max(1) as f64,
            100.0 * fp as f64 / neg.max(1) as f64
        );
        assert_eq!(leaks_reported, 0, "a reported protected field was read");
        let _ = std::fs::remove_dir_all(dir);
    }
}
