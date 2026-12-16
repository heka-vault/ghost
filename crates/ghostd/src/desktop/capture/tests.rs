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
