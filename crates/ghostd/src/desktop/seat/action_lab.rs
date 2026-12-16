//! Native stack proof. Runs only as the owner of a disposable Ghost session.
use super::*;

use crate::desktop::seat::{
    ActionView, Annotation, DragAction, DragEffect, MarkAction, Placement, ScrollDirection,
    ScrollPage, TypedText, WindowAction, WindowTarget,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use tokio::process::{Child, Command as App};

const TEST: &str = "desktop::worker::desk::action_lab::checked_actions_in_compositor_stack";

#[test]
#[ignore = "requires a lab build: GHOST_ACTIONS_PREFIX=PREFIX cargo test -p ghostd --lib checked_actions_in_compositor_stack -- --ignored --nocapture"]
fn checked_actions_in_compositor_stack() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if std::env::var_os(compositor::ENV).is_none() {
        let prefix = std::env::var_os("GHOST_ACTIONS_PREFIX").expect("lab compositor prefix");
        let status = Command::new(repo.join("compositor/session"))
            .arg("--demo")
            .args(["--keep-env", "GHOST_SEAT_DEBUG"])
            .arg(prefix)
            .arg(std::env::current_exe().unwrap())
            .args([TEST, "--exact", "--ignored", "--nocapture"])
            .status()
            .unwrap();
        assert!(status.success(), "{status}");
        return;
    }
    let fds = compositor::inherited().expect("private seat");
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut desk = Desk::start(fds).unwrap();
            lab(&mut desk, repo).await;
        });
}

async fn lab(desk: &mut Desk, repo: PathBuf) {
    use WindowAction as Op;
    use WindowTarget::{Focused, Named, Referenced};

    let fixture = repo.join("tools/desktop-access/day/fixtures/desktop.py");
    let board = open(&fixture, "board").await;
    let chat = open(&fixture, "chat").await;
    let (left, right) = (Named("board".into()), Named("chat".into()));

    for (name, op) in [
        ("left", Op::Place(left.clone(), Placement::Left)),
        ("right", Op::Place(right.clone(), Placement::Right)),
        ("pair", Op::Pair(left.clone(), right.clone())),
        ("raise named", Op::Place(right.clone(), Placement::Front)),
        ("fullscreen", Op::Fullscreen(Focused, true)),
        ("leave fullscreen", Op::Fullscreen(Referenced, false)),
        (
            "move to 2×",
            Op::Place(left.clone(), Placement::OtherMonitor),
        ),
        (
            "move back to 1×",
            Op::Place(Referenced, Placement::OtherMonitor),
        ),
        (
            "give board room for its columns",
            Op::Place(left.clone(), Placement::Full),
        ),
    ] {
        verified(name, desk.window_action(op, false).await);
    }

    let view = desk.action_view(Focused).await.expect("board action view");
    let drag = board_drag(&view, 900);
    let interrupted = interrupted_drag(desk, drag, wait_event("board", "press")).await;
    assert_eq!(interrupted.outcome, Outcome::Uncertain, "interrupted drag");
    wait_event("board", "release").await;
    assert!(
        event("board", "release").contains("false"),
        "drop after Stop"
    );
    let view = desk
        .action_view(Focused)
        .await
        .expect("new board action view");
    verified(
        "long-press drag",
        desk.drag_path(board_drag(&view, 650)).await,
    );
    assert!(event("board", "release").contains("true"), "completed drop");

    // Place a side note and distinct shapes on one anchor. Its mark stays
    // outside the clean view and follows the window to the scaled monitor.
    let marks = vec![
        Annotation::Note([[45, 45], [155, 94]], TypedText("Check the board".into())),
        Annotation::Ring([[115, 200], [150, 200]]),
        Annotation::Arrow([[90, 270], [145, 255]]),
        Annotation::Number([190, 300], 1),
    ];
    verified(
        "note, ring, arrow and number",
        desk.mark_action(MarkAction::Add(left.clone(), marks)).await,
    );
    verified(
        "move the marked window",
        desk.window_action(Op::Place(left.clone(), Placement::OtherMonitor), false)
            .await,
    );
    let view = desk
        .action_view(Focused)
        .await
        .expect("scaled marked window");
    assert_eq!(view.scale_milli, 2000);
    let (_, frame) = desk
        .action_frame(view.viewport.output, view.viewport.frame_ns, EFFECT)
        .await
        .unwrap();
    let point = |view: &ActionView, x: i32, y: i32| {
        let [ox, oy] = view.surface_origin;
        [ox + 2 * x, oy + 2 * y].map(|v| v as usize)
    };
    let [px, py] = point(&view, 150, 200);
    let clean = &frame.pixels()[(py * frame.size()[0] as usize + px) * 4..][..3];
    assert_eq!(clean, [255, 255, 255], "clean window contains a mark");
    assert_eq!(
        screenshot_pixel("HEADLESS-2", px, py),
        [255, 121, 198],
        "ring on the scaled presented window"
    );
    verified(
        "clear the annotations",
        desk.mark_action(MarkAction::Clear).await,
    );
    assert_eq!(
        screenshot_pixel("HEADLESS-2", px, py),
        [255, 255, 255],
        "presented ring after clear"
    );

    verified(
        "raise chat",
        desk.window_action(Op::Place(right.clone(), Placement::Front), false)
            .await,
    );
    for (page, expected) in [(1, 1), (2, 1), (3, 0)] {
        let view = desk
            .action_view(Focused)
            .await
            .expect("chat action view")
            .viewport;
        let [x, y, w, h] = view.rect;
        let done = desk
            .scroll_page(ScrollPage {
                view,
                region: view.rect,
                pointer: [x + w / 2, y + h / 2],
                direction: ScrollDirection::Down,
                detents: 10,
            })
            .await;
        assert_eq!(done.count, expected, "page {page}: {done:?}");
        verified("one page, then no movement", done);
    }
    assert!(
        event("chat", "scroll").contains("20"),
        "the fixture reached its last page"
    );

    verified(
        "close only the named board",
        desk.window_action(Op::Close(left), false).await,
    );
    assert!(
        desk.action_view(right).await.is_some(),
        "chat after closing board"
    );
    native_drop(desk, &repo).await;
    drop((board, chat));
}

async fn native_drop(desk: &mut Desk, repo: &Path) {
    let _fixture = App::new("/usr/bin/python3")
        .args(["-IBu"])
        .arg(repo.join("compositor/action-drag-fixture.py"))
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    wait_until(|| drag_events().lines().any(|e| e == "open")).await;
    let target = WindowTarget::Named("native drop lab".into());
    let view = observe_native_drag(desk, &target).await;
    let interrupted = interrupted_drag(
        desk,
        data_path(&view),
        wait_until(|| drag_events().lines().any(|e| e == "drag-begin")),
    )
    .await;
    assert_eq!(
        interrupted.outcome,
        Outcome::Uncertain,
        "interrupted data-device drag"
    );
    assert!(
        !drag_events().lines().any(|e| e == "drop"),
        "data drop after Stop"
    );
    let view = observe_native_drag(desk, &target).await;
    verified(
        "Wayland data drop after Stop",
        desk.drag_path(data_path(&view)).await,
    );
    assert_eq!(drag_events().lines().filter(|e| *e == "drop").count(), 1);
}

async fn observe_native_drag(desk: &mut Desk, target: &WindowTarget) -> ActionView {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(view) = desk.action_view(target.clone()).await
            && view
                .labels
                .iter()
                .any(|a| a.text.0.eq_ignore_ascii_case("Move card"))
            && view
                .labels
                .iter()
                .any(|a| a.text.0.eq_ignore_ascii_case("Drop here"))
        {
            return view;
        }
        assert!(
            Instant::now() < until,
            "native drag surface did not show both labels"
        );
        sleep(Duration::from_millis(20)).await;
    }
}

fn drag_events() -> String {
    std::fs::read_to_string("data-drag.jsonl").unwrap_or_default()
}

async fn interrupted_drag(
    desk: &mut Desk,
    request: DragAction,
    ready: impl Future<Output = ()>,
) -> Done {
    let stop = desk.stop.clone();
    let action = desk.drag_path(request);
    tokio::pin!(action);
    tokio::select! {
        result = &mut action => panic!("drag returned before Stop: {result:?}"),
        () = ready => {
            stop.signal().unwrap();
            action.await
        }
    }
}

fn data_path(view: &ActionView) -> DragAction {
    let rect = |text| {
        view.labels
            .iter()
            .find(|a| a.text.0.eq_ignore_ascii_case(text))
            .expect("visible drop target")
            .rect
    };
    let [x, y, w, h] = rect("Move card");
    let [a, b, c, d] = rect("Drop here");
    let (start, end) = (x + w / 2, a + c / 2);
    let path = (0..=12)
        .map(|n| [start + (end - start) * n / 12, y + h / 2])
        .collect();
    DragAction {
        view: view.viewport,
        hold_ms: 0,
        label: "Move card".into(),
        path,
        effect: DragEffect::Inside([a - 8, b - 8, c + 16, d + 16]),
    }
}

fn board_drag(view: &ActionView, hold_ms: u16) -> DragAction {
    let source = view
        .labels
        .iter()
        .find(|a| a.text.0 == "Review card")
        .expect("visible item");
    let [x, y, w, h] = source.rect;
    let [x, y] = [x + w / 2, y + h / 2];
    DragAction {
        view: view.viewport,
        hold_ms,
        path: (0..=5).map(|n| [x + n * 62, y]).collect(),
        label: "Review card".into(),
        effect: DragEffect::Inside([x + 285, y - 25, 55, 50]),
    }
}

fn verified(name: &str, done: Done) {
    assert_eq!(done.outcome, Outcome::Verified, "{name}: {done:?}");
    assert!(
        done.times.fresh_ns > done.times.input_ns,
        "{name}: {done:?}"
    );
    println!(
        "{name}: {} ms from submission to fresh verification",
        (done.times.verified_ns - done.times.input_ns) / 1_000_000
    );
}

async fn open(fixture: &Path, kind: &str) -> Child {
    let child = App::new("/usr/bin/python3")
        .args(["-IBu"])
        .arg(fixture)
        .arg(kind)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    wait_event(kind, "paint").await;
    child
}

async fn wait_event(kind: &str, name: &str) {
    wait_until(|| !event(kind, name).is_empty()).await;
}

async fn wait_until(ready: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(7);
    while !ready() {
        assert!(
            Instant::now() < until,
            "the fixture did not report the expected event"
        );
        sleep(Duration::from_millis(15)).await;
    }
}

fn event(kind: &str, name: &str) -> String {
    std::fs::read_to_string(format!("{kind}.jsonl"))
        .unwrap_or_default()
        .lines()
        .rev()
        .find(|row| row.starts_with(&format!("[\"{name}\",")))
        .unwrap_or_default()
        .to_owned()
}

fn screenshot_pixel(output: &str, x: usize, y: usize) -> [u8; 3] {
    let shot = Command::new("grim")
        .args(["-o", output, "-"])
        .output()
        .unwrap();
    assert!(shot.status.success(), "grim failed");
    let read = png::Decoder::new(std::io::Cursor::new(shot.stdout));
    let mut reader = read.read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert!(matches!(
        info.color_type,
        png::ColorType::Rgb | png::ColorType::Rgba
    ));
    let offset = (y * info.width as usize + x) * info.color_type.samples();
    pixels[offset..offset + 3].try_into().unwrap()
}
