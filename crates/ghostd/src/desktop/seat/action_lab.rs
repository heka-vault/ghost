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
const NOTE_TEST: &str = "desktop::worker::desk::action_lab::checked_note_beside_debate";
const LOOK_TEST: &str =
    "desktop::worker::desk::action_lab::look_reacquires_resized_and_covered_controls";

#[test]
#[ignore = "requires a lab build: GHOST_ACTIONS_PREFIX=PREFIX cargo test -p ghostd --lib checked_actions_in_compositor_stack -- --ignored --nocapture"]
fn checked_actions_in_compositor_stack() {
    run_lab(TEST);
}

#[test]
#[ignore = "native: set GHOST_ACTIONS_PREFIX to a lab build and use --ignored"]
fn checked_note_beside_debate() {
    run_lab(NOTE_TEST);
}

#[test]
#[ignore = "native: set GHOST_ACTIONS_PREFIX to a lab build and use --ignored"]
fn look_reacquires_resized_and_covered_controls() {
    run_lab(LOOK_TEST);
}

fn run_lab(test: &str) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if std::env::var_os(compositor::ENV).is_none() {
        let prefix = std::env::var_os("GHOST_ACTIONS_PREFIX").expect("lab compositor prefix");
        let status = Command::new(repo.join("compositor/session"))
            .arg("--demo")
            .args(["--keep-env", "GHOST_SEAT_DEBUG"])
            .arg(prefix)
            .arg(std::env::current_exe().unwrap())
            .args([test, "--exact", "--ignored", "--nocapture"])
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
            match test {
                NOTE_TEST => debate_note(&mut desk, &repo).await,
                LOOK_TEST => look_lab(&mut desk, &repo).await,
                _ => lab(&mut desk, repo).await,
            }
        });
}

async fn look_lab(desk: &mut Desk, repo: &Path) {
    use crate::desktop::vision::describe;
    use WindowAction as Op;
    use WindowTarget::{Focused, Named};

    let fixture = repo.join("tools/desktop-access/day/fixtures/desktop.py");
    let board = open(&fixture, "board").await;
    let view = wait_for_look(desk, |view| {
        view.labels.iter().any(|l| l.words == "Review card")
    })
    .await;
    let card = describe::candidates(&view, "Open Review card");
    assert_eq!(card.first().map(|c| c.label.as_str()), Some("Review card"));
    let chat = open(&fixture, "chat").await;
    let view = wait_for_look(desk, |view| {
        describe::covered(view, "Review card").is_some()
    })
    .await;
    let behind = describe::covered(&view, "Review card").unwrap();
    assert!(
        behind.contains("behind") && behind.contains("Chat"),
        "{behind}"
    );
    assert!(describe::candidates(&view, "Review card").is_empty());
    drop((board, chat));

    let _calendar = App::new("/usr/bin/python3")
        .args(["-IBu"])
        .arg(repo.join("tools/desktop-access/day/fixtures/calendar_app.py"))
        .args(["--log", "calendar.jsonl", "--lag-ms", "300"])
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let heading = |view: &View| view.readings.iter().any(|l| l == "December 2026");
    let view = wait_for_look(desk, heading).await;
    let next_month = |view: &View| {
        view.labels
            .iter()
            .find_map(|l| (l.words == "Next month").then_some(l.number))
    };
    let before = view
        .controls
        .iter()
        .find(|c| Some(c.number) == next_month(&view))
        .unwrap();
    verified(
        "calendar to 2×",
        desk.window_action(
            Op::Place(Named("Calendar".into()), seat::Placement::OtherMonitor),
            false,
        )
        .await,
    );
    verified(
        "calendar resized",
        desk.window_action(Op::Fullscreen(Focused, true), false)
            .await,
    );
    let view = wait_for_look(desk, |view| heading(view) && next_month(view).is_some()).await;
    let number = next_month(&view).unwrap();
    let after = view.controls.iter().find(|c| c.number == number).unwrap();
    assert_ne!(before.output, after.output);
    assert_ne!(before.rect, after.rect);
    assert!(view.deadline_ns >= view.frame_ns || view.partial);

    let seat::Reply::Done(done) = desk
        .dispatch(Request::Click {
            view: view.view,
            number,
        })
        .await
    else {
        panic!("calendar click reply")
    };
    assert!(done.times.input_ns > 0, "one calendar action: {done:?}");
    let view = wait_for_look(desk, |view| {
        view.readings.iter().any(|l| l == "February 2026")
    })
    .await;
    assert!(
        !heading(&view),
        "old heading remained after the delayed redraw"
    );
    println!(
        "calendar look read the heading at 1×, after a resize at 2×, and after the delayed redraw"
    );
}

async fn wait_for_look(desk: &mut Desk, ready: impl Fn(&View) -> bool) -> View {
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        if let seat::Reply::Look(Some(view)) = desk.dispatch(Request::Look).await
            && ready(&view)
        {
            return view;
        }
        assert!(Instant::now() < end, "expected evidence did not arrive");
    }
}

async fn debate_note(desk: &mut Desk, repo: &Path) {
    use crate::desktop::vision::annotation;
    use WindowTarget::Named;
    let _board = open(
        &repo.join("tools/desktop-access/day/fixtures/desktop.py"),
        "board",
    )
    .await;
    let board_target = Named("board".into());
    verified(
        "prior board mark",
        desk.mark_action(MarkAction::Add(
            board_target.clone(),
            vec![Annotation::Number([50, 80], 1)],
        ))
        .await,
    );
    let found = desk.find("Review card").await;
    assert!(found.count > 0, "prior Find marks: {found:?}");
    let board = desk
        .action_view(board_target)
        .await
        .unwrap()
        .viewport
        .surface;
    let debate = App::new("/usr/bin/python3")
        .args(["-IBu"])
        .arg(repo.join("tools/desktop-access/day/fixtures/demo_debate_video.py"))
        .args(["--log", "debate.jsonl"])
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    wait_until(|| std::fs::metadata("debate.jsonl").is_ok_and(|m| m.len() > 0)).await;
    let target = Named("Debate Live".into());
    // The fixture opens its log before the compositor has mapped the window.
    speaker_view(desk, &target).await;
    verified(
        "debate to 2×",
        desk.window_action(
            WindowAction::Place(target.clone(), seat::Placement::OtherMonitor),
            false,
        )
        .await,
    );
    let text = "Inflation fell to 2.4%, jobs grew 210k, energy costs dropped 9%.";
    let (view, speaker) = speaker_view(desk, &target).await;
    let place = |view: &ActionView, speaker| {
        annotation::place(view, speaker, text).unwrap_or_else(|| {
            panic!(
                "free patch beside the speaker at {:?} in {:?}",
                view.labels[speaker].rect, view.note_space
            )
        })
    };
    let mut stale = place(&view, speaker);
    stale.view.generation -= 1;
    desk.action_view.as_mut().unwrap().key.generation = stale.view.generation;
    let refused = request_note(desk, target.clone(), stale).await;
    assert_eq!(refused.outcome, Outcome::Changed, "old generation cache");
    assert_eq!(refused.times.input_ns, 0);

    let (view, speaker) = speaker_view(desk, &target).await;
    let note = place(&view, speaker);
    let Annotation::PlacedNote([x, y], _) = &note.note else {
        panic!("expected an exact note")
    };
    // Independent bounds from demo_debate_video.py plus its GTK margin.
    assert!(
        *x >= 600 && *y >= 30 && *y < 278,
        "claims in side panel at {x}, {y}"
    );
    let node = view.viewport.output;
    let id = view.viewport.surface;
    let before_ink = screenshot("HEADLESS-2");
    let done = request_note(desk, target.clone(), note).await;
    assert_eq!(done.count, 1, "the caption rendered exactly once: {done:?}");
    verified("claims beside the speaker", done);
    verify_side_panel_pixels(&view, &before_ink, &screenshot("HEADLESS-2"));

    // Pause only the fixture child while checking individual layer receipts.
    use nix::{
        sys::signal::{Signal, kill},
        unistd::Pid,
    };
    let pid = Pid::from_raw(debate.id().unwrap() as i32);
    kill(pid, Signal::SIGSTOP).unwrap();

    let marks = |stamp, id| lock(&desk.client).marks_at(stamp, id).unwrap().items.len();
    let (stamp, _) = desk.action_frame(node, 0, EFFECT).await.unwrap();
    let [layers, painted] = lock(&desk.client).rendered_marks(stamp, id).unwrap();
    assert_eq!(painted, 1);
    let (new_count, ink) = lock(&desk.client).rendered_note(stamp, id).unwrap();
    assert_eq!(
        new_count, painted,
        "the original two-word reply still counts the same ink"
    );
    assert!(
        ink.is_some_and(|[x, y, w, h]| x + w <= stamp.size[0] && y + h <= stamp.size[1]),
        "the recorded ink bounds are in output pixels: {ink:?}"
    );
    assert!(layers >= 3, "board annotation, Find and the debate note");
    assert_eq!(marks(stamp, board), 1);
    let (_, submitted) = desk
        .submit(
            node,
            stamp.sample_ns,
            |s| s.generation == stamp.generation && s.epoch == stamp.epoch,
            |client| client.anchor(id, compositor::Style::Coral, &[]),
        )
        .await
        .unwrap();
    let (fresh, _) = desk
        .action_frame(node, submitted.sample_ns, EFFECT)
        .await
        .unwrap();
    assert_eq!(marks(fresh, id), 0);
    assert_eq!(marks(fresh, board), 1);
    assert_eq!(
        lock(&desk.client).rendered_marks(fresh, id).unwrap(),
        [layers - 1, 0]
    );

    // This caption needs more vertical space than the observed side panel.
    // There is no safe drawable rectangle and no operation is submitted.
    let oversized = "Inflation jobs costs ".repeat(11);
    assert!(
        annotation::place(&view, speaker, &oversized).is_none(),
        "no free space for full note"
    );
    assert_eq!(marks(fresh, id), 0);

    // The clean export stays identical when a new caption is added to
    // the presented output of the paused fixture.
    let (view, speaker) = speaker_view(desk, &target).await;
    let before = desk.action_view.as_ref().unwrap().frame.clone();
    let before_ink = screenshot("HEADLESS-2");
    let done = request_note(desk, target, place(&view, speaker)).await;
    verified("note on a static surface", done);
    let (_, after) = desk
        .action_frame(node, view.viewport.frame_ns, EFFECT)
        .await
        .unwrap();
    assert!(
        before.pixels() == after.pixels(),
        "the paused fixture kept its clean pixels"
    );
    verify_side_panel_pixels(&view, &before_ink, &screenshot("HEADLESS-2"));
    kill(pid, Signal::SIGCONT).unwrap();
}

async fn speaker_view(desk: &mut Desk, target: &WindowTarget) -> (ActionView, usize) {
    let end = Instant::now() + Duration::from_secs(6);
    loop {
        if let Some(view) = desk.action_view(target.clone()).await
            && let Some(i) = view
                .labels
                .iter()
                .position(|l| l.text.0.contains("Speaker A"))
        {
            return (view, i);
        }
        assert!(Instant::now() < end, "the speaker was not read");
        sleep(Duration::from_millis(50)).await;
    }
}

async fn request_note(
    desk: &mut Desk,
    target: WindowTarget,
    placement: crate::desktop::vision::annotation::Placement,
) -> Done {
    match desk
        .dispatch(Request::Annotate(MarkAction::PlaceNote(target, placement)))
        .await
    {
        seat::Reply::Done(done) => done,
        reply => panic!("unexpected note reply: {reply:?}"),
    }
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

fn screenshot(output: &str) -> (png::OutputInfo, Vec<u8>) {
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
    (info, pixels)
}

fn screenshot_pixel(output: &str, x: usize, y: usize) -> [u8; 3] {
    let (info, pixels) = screenshot(output);
    let offset = (y * info.width as usize + x) * info.color_type.samples();
    pixels[offset..offset + 3].try_into().unwrap()
}

fn verify_side_panel_pixels(
    view: &ActionView,
    before: &(png::OutputInfo, Vec<u8>),
    after: &(png::OutputInfo, Vec<u8>),
) {
    assert_eq!(before.0.width, after.0.width);
    assert_eq!(before.0.height, after.0.height);
    assert_eq!(before.0.color_type, after.0.color_type);
    let width = after.0.width as usize;
    let channels = after.0.color_type.samples();
    let [ox, oy] = view.surface_origin;
    // The fixture's side panel starts beyond all four content rectangles.
    let side = ox + 2 * 593..ox + 2 * 810;
    let height = oy + 2 * 25..oy + 2 * 278;
    let mut added = 0;
    let mut outside = 0;
    for (i, (old, new)) in before.1[..before.0.buffer_size()]
        .chunks_exact(channels)
        .zip(after.1[..after.0.buffer_size()].chunks_exact(channels))
        .enumerate()
    {
        let cyan = [139, 233, 253];
        if new[..3] == cyan && old[..3] != cyan {
            added += 1;
            let x = (i % width) as i32;
            let y = (i / width) as i32;
            outside += usize::from(!side.contains(&x) || !height.contains(&y));
        }
    }
    assert!(added >= 16, "grim did not see the caption border");
    assert_eq!(outside, 0, "caption border outside the side panel");
    println!("grim: {added} new caption border pixels, all inside the side panel");
}
