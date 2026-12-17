//! The live desktop model on a real compositor. Runs only as the owner of a
//! disposable Ghost session (no `--demo`: the session's catalog is this
//! machine's installed applications, started under the session's own HOME).
//!
//! GHOST_ACTIONS_PREFIX=PREFIX cargo test -p ghostd --lib world_lab -- --ignored --nocapture
use super::*;

use crate::desktop::world::{self, Desktop};
use std::path::Path;
use std::process::Command;
use tokio::process::{Child, Command as App};

const MODEL: &str = "desktop::worker::desk::world_lab::the_model_follows_the_compositor";
const APPS: &str = "desktop::worker::desk::world_lab::real_apps_open_arrange_and_list";

#[test]
#[ignore = "native: set GHOST_ACTIONS_PREFIX to a lab build and use --ignored"]
fn the_model_follows_the_compositor() {
    run(MODEL);
}

#[test]
#[ignore = "native: set GHOST_ACTIONS_PREFIX to a lab build and use --ignored"]
fn real_apps_open_arrange_and_list() {
    run(APPS);
}

const LIST: &str = "desktop::worker::desk::world_lab::the_application_list_on_a_fixture_catalog";
const ANSWERS: &str = "desktop::worker::desk::world_lab::drawn_answers_in_the_compositor";
const KEYS: &str = "desktop::worker::desk::world_lab::real_editor_and_terminal_shortcuts";

/// Type, save (naming the file), edit, save, close in the real text
/// editor; a command and Enter in the session's terminal; a Save that
/// cannot complete; a site in the browser role.
#[test]
#[ignore = "native: set GHOST_ACTIONS_PREFIX to a lab build and use --ignored"]
fn real_editor_and_terminal_shortcuts() {
    run(KEYS);
}

/// The list for a screenshot that can be published: a `--demo` session
/// whose catalog is only the fixture entries written here.
#[test]
#[ignore = "native: set GHOST_ACTIONS_PREFIX to a lab build and use --ignored"]
fn the_application_list_on_a_fixture_catalog() {
    run(LIST);
}

#[test]
#[ignore = "native: set GHOST_ACTIONS_PREFIX to a lab build and use --ignored"]
fn drawn_answers_in_the_compositor() {
    run(ANSWERS);
}

const FIXTURE_APPS: &[(&str, &str, &str)] = &[
    ("calculator", "Calculator", "Utility;Calculator;"),
    ("terminal", "Terminal", "System;TerminalEmulator;"),
    ("files", "Files", "Utility;FileManager;"),
    ("editor", "Text Editor", "Utility;TextEditor;"),
    ("browser", "Web Browser", "Network;WebBrowser;"),
    ("drafts", "Drafts", "Office;"),
    ("chat", "Chat", "Network;Chat;"),
    ("board", "Board", "Office;ProjectManagement;"),
    ("calendar", "Calendar", "Office;Calendar;"),
    ("mail", "Mail", "Network;Email;"),
    ("music", "Music", "AudioVideo;Audio;"),
    ("photos", "Photos", "Graphics;Viewer;"),
    ("notes", "Notes", "Office;"),
    ("settings", "Settings", "Settings;"),
    ("clock", "Clock", "Utility;Clock;"),
    ("maps", "Maps", "Utility;Maps;"),
];

fn fixture_catalog() {
    let data = std::env::var_os("XDG_DATA_HOME").expect("--demo catalog");
    let apps = Path::new(&data).join("applications");
    std::fs::create_dir_all(&apps).unwrap();
    for (id, name, categories) in FIXTURE_APPS {
        std::fs::write(
            apps.join(format!("{id}.desktop")),
            format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\nCategories={categories}\n"
            ),
        )
        .unwrap();
    }
}

async fn list(desk: &mut Desk) {
    until(desk, "first read", Duration::from_secs(5), |_| true).await;
    desk.live.rescan();
    let d = desk.live.current().unwrap();
    // Lab log only: the session's catalog, which the screenshot shows.
    println!(
        "list: catalog {:?}",
        d.apps
            .entries
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
    );
    assert!(
        FIXTURE_APPS
            .iter()
            .all(|(_, name, _)| d.apps.entries.iter().any(|a| a.name == *name)),
        "every fixture entry is in the catalog"
    );
    // A running "Terminal": its window class is the entry's id.
    let _shell = App::new("foot")
        .args([
            "--app-id", "terminal", "--title", "Terminal", "sh", "-c", "sleep 30",
        ])
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    until(desk, "a running app", Duration::from_secs(10), |d| {
        !d.windows.is_empty()
    })
    .await;
    let mut rows = Vec::new();
    let done = ask(
        desk,
        "show my applications",
        Request::Apps(world::AppsAction::Show(0)),
        &mut rows,
    )
    .await;
    assert_eq!(done.outcome, Outcome::Verified, "{done:?}");
    assert_eq!(done.count as usize, FIXTURE_APPS.len());
    let _ = d;
    // The compositor's own word that it painted the list: every row,
    // page 1 of 1, on the person's output.
    let (d, _) = until(desk, "the list painted", Duration::from_secs(2), |d| {
        d.list_drawn.is_some()
    })
    .await;
    assert_eq!(d.list_drawn, Some([FIXTURE_APPS.len() as u32, 0, 1]));
    sleep(Duration::from_millis(400)).await;
    shot("application-list.png");
    let done = ask(
        desk,
        "hide the list",
        Request::Apps(world::AppsAction::Hide),
        &mut rows,
    )
    .await;
    assert_eq!(done.outcome, Outcome::Verified);
    let (d, _) = until(desk, "the list gone", Duration::from_secs(2), |d| {
        d.list_drawn.is_none()
    })
    .await;
    assert!(d.launcher.is_none());
    sleep(Duration::from_millis(400)).await;
    shot("application-list-hidden.png");
    // Opened from the list: the list goes away (the fixture entries start
    // nothing, so only the list is judged here).
    ask(
        desk,
        "show it again",
        Request::Apps(world::AppsAction::Show(0)),
        &mut rows,
    )
    .await;
    until(desk, "painted again", Duration::from_secs(2), |d| {
        d.list_drawn.is_some()
    })
    .await;
    let _ = ask(
        desk,
        "open number 2",
        Request::Open(world::Open {
            target: world::OpenTarget::Listed(2),
            new_window: false,
        }),
        &mut rows,
    )
    .await;
    until(desk, "gone after opening", Duration::from_secs(2), |d| {
        d.list_drawn.is_none()
    })
    .await;
    sleep(Duration::from_millis(400)).await;
    shot("application-list-after-open.png");
}

async fn answer(
    desk: &mut Desk,
    kind: world::DrawnKind,
    text: &str,
    geometry: Vec<[[u16; 2]; 2]>,
    lifetime_ms: u32,
) {
    let result = desk
        .dispatch(Request::Answer(crate::desktop::output::Drawing::Show {
            kind,
            text: text.into(),
            geometry,
            lifetime_ms,
        }))
        .await;
    let seat::Reply::Done(done) = result else {
        panic!("{kind:?} returned {result:?}")
    };
    assert_eq!(done.outcome, Outcome::Verified, "{kind:?}");
    println!(
        "draw {kind:?} submission to painted WORLD in {:.1} ms",
        ms(done.times.verified_ns.saturating_sub(done.times.permit_ns))
    );
}

async fn answers(desk: &mut Desk, repo: &Path) {
    use crate::desktop::output::Drawing;
    use seat::{Placement, TypedText, WindowAction, WindowTarget};
    use world::DrawnKind::*;

    let _drafts = App::new("/usr/bin/python3")
        .arg(repo.join("tools/desktop-access/day/fixtures/desktop.py"))
        .arg("drafts")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let (desktop, _) = until(
        desk,
        "fixture editor focused",
        Duration::from_secs(7),
        |d| {
            d.focused_window()
                .is_some_and(|w| w.app_id == "org.ghost.drafts")
                && d.field.is_some()
        },
    )
    .await;
    let id = desktop.focused.unwrap();
    let first = desktop.window(id).unwrap().output.unwrap();
    let second = desktop.outputs.iter().find(|o| o.id != first).unwrap().id;

    // The question has no expiry, and the window focus and its field stay live.
    answer(desk, Question, "Which draft should I open?", vec![], 0).await;
    let question = seen_answer(desk, Question, first).await;
    assert_eq!(question.anchor, id);
    let output = desktop.outputs.iter().find(|o| o.id == first).unwrap();
    shot_answer(output, "question");
    let typed = desk
        .dispatch(Request::Type(
            TypedText("Fixture keyboard input".into()),
            None,
        ))
        .await;
    assert!(
        matches!(typed, seat::Reply::Done(done) if done.typed.is_some()),
        "typed through the question"
    );
    assert!(
        std::fs::read_to_string("drafts.jsonl")
            .unwrap()
            .contains("Fixture keyboard input")
    );
    let moved = desk
        .dispatch(Request::ManageWindow(WindowAction::Place(
            WindowTarget::Id(id),
            Placement::OtherMonitor,
        )))
        .await;
    assert!(
        matches!(moved, seat::Reply::Done(done) if done.outcome == Outcome::Verified),
        "move the question's window"
    );
    let question = seen_answer(desk, Question, second).await;
    assert_eq!(question.anchor, id);
    shot_answer(
        desktop.outputs.iter().find(|o| o.id == second).unwrap(),
        "question",
    );
    let _ = desk.dispatch(Request::Answer(Drawing::Resolve)).await;

    for output in [second, first] {
        let screen = desktop.outputs.iter().find(|o| o.id == output).unwrap();
        for (kind, text, geometry, screenshot) in [
            (
                Note,
                "The draft is still open. The save did not complete.",
                vec![],
                "note",
            ),
            (
                Answer,
                "The next review is Friday at 10:30.",
                vec![],
                "answer",
            ),
            (Receipt, "Design review moved to Friday.", vec![], "receipt"),
            (Point, "", vec![[[124, 170], [90, 116]]], "point"),
            (
                Items,
                "",
                vec![[[40, 102], [160, 137]], [[185, 102], [275, 137]]],
                "items",
            ),
        ] {
            answer(desk, kind, text, geometry, 3600).await;
            let fact = seen_answer(desk, kind, output).await;
            if !matches!(kind, Receipt) {
                assert_eq!(fact.anchor, id, "{kind:?}");
            }
            shot_answer(screen, screenshot);
            if matches!(kind, Items) {
                click_marked_button(desk, screen, id).await;
            }
            let _ = desk.dispatch(Request::Answer(Drawing::Begin)).await;
            until(
                desk,
                "new request retired feedback",
                Duration::from_secs(2),
                |d| d.drawn_answers.iter().any(|a| a.kind == kind && !a.showing),
            )
            .await;
        }
        let _ = desk
            .dispatch(Request::Apps(world::AppsAction::Show(0)))
            .await;
        answer(
            desk,
            Applications,
            "The applications are in the drawer.",
            vec![],
            3900,
        )
        .await;
        let fact = seen_answer(desk, Applications, output).await;
        assert_eq!(fact.text, "16 installed applications");
        shot_answer(screen, "applications");
        let _ = desk.dispatch(Request::Answer(Drawing::Dismiss)).await;
        until(
            desk,
            "dismiss retired drawer and answer",
            Duration::from_secs(2),
            |d| d.list_drawn.is_none() && d.drawn_answers.iter().all(|a| !a.showing),
        )
        .await;
        if output == second {
            let moved = desk
                .dispatch(Request::ManageWindow(WindowAction::Place(
                    WindowTarget::Id(id),
                    Placement::OtherMonitor,
                )))
                .await;
            assert!(
                matches!(moved, seat::Reply::Done(done) if done.outcome == Outcome::Verified),
                "move back to 1×"
            );
        }
    }

    answer(desk, Question, "Which draft should I open?", vec![], 0).await;
    let card = seen_answer(desk, Question, first).await;
    // Put the existing speech bubble exactly where the card was. The
    // compositor should move the question away from the bubble's ink.
    let [x, y, _, _] = card.ink;
    let stamp = desk.capture.stamp(first as u32).unwrap();
    lock(&desk.client)
        .draw_at(
            stamp,
            &[compositor::Drawing::Label(
                [x as u16 + 8, y as u16 + 6],
                "These are the words Ghost heard",
            )],
        )
        .unwrap();
    until(
        desk,
        "speech bubble and card do not collide",
        Duration::from_secs(2),
        |d| {
            d.drawn_answers
                .iter()
                .any(|a| a.kind == Question && a.showing && a.ink != card.ink)
        },
    )
    .await;
    shot_answer(
        desktop.outputs.iter().find(|o| o.id == first).unwrap(),
        "question-and-bubble",
    );
    let _ = desk.dispatch(Request::Bubble(None)).await;

    answer(desk, Note, "This note fades.", vec![], 900).await;
    seen_answer(desk, Note, first).await;
    let (after, took) = until(desk, "note timed out", Duration::from_secs(3), |d| {
        d.drawn_answers.iter().any(|a| a.kind == Note && !a.showing)
    })
    .await;
    assert!(
        after
            .drawn_answers
            .iter()
            .any(|a| a.kind == Question && a.showing)
    );
    println!(
        "drawn note expired after {} ms from its first observed frame",
        took.as_millis()
    );
    desk.stop.signal_spoken().unwrap();
    let stopped = seen_answer(desk, Receipt, first).await;
    assert_eq!(stopped.text, "Stopped");
    assert!(
        desk.live
            .current()
            .unwrap()
            .drawn_answers
            .iter()
            .all(|a| !a.showing || a.text == "Stopped"),
        "Stop cleared the earlier drawings before its receipt"
    );
    shot_answer(
        desktop.outputs.iter().find(|o| o.id == first).unwrap(),
        "stopped",
    );
    until(
        desk,
        "the Stop receipt faded",
        Duration::from_secs(2),
        |d| d.drawn_answers.iter().all(|a| !a.showing),
    )
    .await;
}

async fn click_marked_button(desk: &Desk, screen: &world::Output, surface: u64) {
    let node = screen.id as u32;
    let stamp = desk
        .export(node, 0, HOVER, |s| s.commit != 0)
        .await
        .unwrap();
    let scene = lock(&desk.client).inspect_stamp(stamp).unwrap();
    let target = scene.stack.iter().find(|s| s.id == surface).unwrap();
    let scale = screen.scale_milli / 1000;
    let pixel = [
        (target.bounds[0] - screen.bounds[0] + 92) as u32 * scale,
        (target.bounds[1] - screen.bounds[1] + 116) as u32 * scale,
    ];
    let start = now_ns();
    let (_, hovered) = desk
        .submit(
            node,
            start,
            |s| s.generation == stamp.generation,
            |c| c.move_to(pixel, surface),
        )
        .await
        .expect("the marked button can receive pointer hover");
    let bind = Bind::at(surface, [pixel[0] - 8, pixel[1] - 8, 16, 16]);
    let saves = || {
        std::fs::read_to_string("drafts.jsonl")
            .unwrap()
            .lines()
            .filter(|line| line.starts_with("[\"save\","))
            .count()
    };
    let before = saves();
    let (receipt, _) = desk
        .submit(
            node,
            hovered.sample_ns,
            |s| s.generation == stamp.generation,
            |c| c.click(bind),
        )
        .await
        .expect("the marked button can receive a real click");
    assert_eq!(
        receipt.hit, surface,
        "the drawing cannot be a pointer target"
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    while saves() == before && Instant::now() < deadline {
        sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(saves(), before + 1, "one save reached the application");
}

async fn seen_answer(desk: &Desk, kind: world::DrawnKind, output: u64) -> world::DrawnAnswer {
    let (d, took) = until(desk, "answer painted", Duration::from_secs(2), |d| {
        d.drawn_answers
            .iter()
            .any(|a| a.kind == kind && a.showing && a.output == output)
    })
    .await;
    let fact = d
        .drawn_answers
        .iter()
        .find(|a| a.kind == kind && a.showing)
        .unwrap();
    assert!(fact.ink[2] > 0 && fact.ink[3] > 0, "{fact:?}");
    println!(
        "drawn {kind:?} on output {output} in {} ms at {:?}",
        took.as_millis(),
        fact.ink
    );
    fact.clone()
}

fn shot_answer(output: &world::Output, name: &str) {
    let Some(out) = std::env::var_os("GHOST_WORLD_LAB_OUT") else {
        return;
    };
    let file = Path::new(&out).join(format!("{name}-{}x.png", output.scale_milli / 1000));
    let status = Command::new("grim")
        .args(["-o", &output.name])
        .arg(file)
        .status()
        .unwrap();
    assert!(status.success(), "grim {name}");
}

const MARKS: &str = "desktop::worker::desk::world_lab::find_marks_retire_when_their_content_moves";

/// Find marks never point at what they did not match: a scroll and a
/// window move each retire them before they are reported done.
#[test]
#[ignore = "native: set GHOST_ACTIONS_PREFIX to a lab build and use --ignored"]
fn find_marks_retire_when_their_content_moves() {
    run(MARKS);
}

async fn marks(desk: &mut Desk) {
    use seat::{ScrollDirection, ScrollPage, WindowAction as Op, WindowTarget as T};
    until(desk, "first read", Duration::from_secs(5), |_| true).await;
    let _shell = terminal(&[
        "sh",
        "-c",
        "seq 1 80; printf 'GHOST ALPHA\\nfiller\\nGHOST BRAVO\\nfiller\\nGHOST CHARLIE\\n'; sleep 60",
    ]);
    let (d, _) = until(desk, "terminal", Duration::from_secs(10), |d| {
        d.windows.iter().any(|w| w.app_id == "ghost-lab-term")
    })
    .await;
    let id = d
        .windows
        .iter()
        .find(|w| w.app_id == "ghost-lab-term")
        .unwrap()
        .id;
    sleep(Duration::from_millis(800)).await;
    let world_marks = |desk: &Desk| lock(&desk.client).world().map(|w| w.marks).unwrap_or(0);
    let mut rows = Vec::new();

    let done = ask(desk, "find ghost", Request::Find("ghost".into()), &mut rows).await;
    println!(
        "marks: find -> {:?}, {} found, compositor shows {}",
        done.outcome,
        done.count,
        world_marks(desk)
    );
    assert!(done.count > 0 && world_marks(desk) > 0, "{done:?}");
    let seat::Reply::ActionView(Some(view)) = desk.dispatch(Request::ActionView(T::Id(id))).await
    else {
        panic!("a view of the terminal")
    };
    let [x, y, w, h] = view.viewport.rect;
    let done = ask(
        desk,
        "scroll up",
        Request::Scroll(ScrollPage {
            view: view.viewport,
            region: view.viewport.rect,
            pointer: [x + w / 2, y + h / 2],
            direction: ScrollDirection::Up,
            detents: 5,
        }),
        &mut rows,
    )
    .await;
    let after = world_marks(desk);
    println!("marks: scroll -> {:?}; marks left {after}", done.outcome);
    assert_eq!(after, 0, "the scroll retired the marks");

    let done = ask(
        desk,
        "find ghost again",
        Request::Find("ghost".into()),
        &mut rows,
    )
    .await;
    println!(
        "marks: find again -> {:?}, {} found",
        done.outcome, done.count
    );
    if done.count > 0 {
        assert!(world_marks(desk) > 0);
        let done = ask(
            desk,
            "move the terminal",
            Request::ManageWindow(Op::Place(T::Id(id), seat::Placement::Right)),
            &mut rows,
        )
        .await;
        let after = world_marks(desk);
        println!("marks: move -> {:?}; marks left {after}", done.outcome);
        assert_eq!(after, 0, "moving the window retired the marks");
    }
}

pub(super) fn run(test: &str) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if std::env::var_os(compositor::ENV).is_none() {
        let prefix = std::env::var_os("GHOST_ACTIONS_PREFIX").expect("lab compositor prefix");
        let status = Command::new(repo.join("compositor/session"))
            .args(if matches!(test, LIST | ANSWERS) {
                &["--demo"][..]
            } else {
                &[]
            })
            .args(["--keep-env", "GHOST_SEAT_DEBUG"])
            .args(["--keep-env", "GHOST_WORLD_LAB_OUT"])
            .arg(prefix)
            .arg(std::env::current_exe().unwrap())
            .args([test, "--exact", "--ignored", "--nocapture"])
            .status()
            .unwrap();
        assert!(status.success(), "{status}");
        return;
    }
    // The session's own HOME: a downloads folder and the person's default
    // browser, as a real desktop has them.
    if let Some(home) = std::env::var_os("HOME") {
        let home = Path::new(&home);
        let _ = std::fs::create_dir_all(home.join("Downloads"));
        let config = home.join(".config");
        let _ = std::fs::create_dir_all(&config);
        let _ = std::fs::write(
            config.join("mimeapps.list"),
            "[Default Applications]\nx-scheme-handler/https=google-chrome.desktop\n\
             x-scheme-handler/http=google-chrome.desktop\ntext/html=google-chrome.desktop\n\
             inode/directory=org.gnome.Nautilus.desktop\n",
        );
    }
    if matches!(test, LIST | ANSWERS) {
        fixture_catalog();
    }
    let fds = compositor::inherited().expect("private seat");
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut desk = Desk::start(fds).unwrap();
            match test {
                MODEL => model(&mut desk).await,
                APPS => apps(&mut desk).await,
                LIST => list(&mut desk).await,
                ANSWERS => answers(&mut desk, &repo).await,
                KEYS => shortcuts(&mut desk).await,
                MARKS => marks(&mut desk).await,
                other => panic!("unknown world lab {other}"),
            }
        });
}

/// Until the model satisfies `ready`, or a deadline; how long it took.
pub(super) async fn until(
    desk: &Desk,
    what: &str,
    limit: Duration,
    ready: impl Fn(&Desktop) -> bool,
) -> (Arc<Desktop>, Duration) {
    let start = Instant::now();
    loop {
        if let Some(d) = desk.live.current()
            && ready(&d)
        {
            return (d, start.elapsed());
        }
        assert!(
            start.elapsed() < limit,
            "{what}: the model did not show it within {limit:?}"
        );
        sleep(Duration::from_millis(1)).await;
    }
}

pub(super) fn terminal(args: &[&str]) -> Child {
    App::new("foot")
        .args(["--app-id", "ghost-lab-term"])
        .args(args)
        .kill_on_drop(true)
        .spawn()
        .expect("foot from the lab prefix")
}

async fn model(desk: &mut Desk) {
    let (first, took) = until(desk, "first read", Duration::from_secs(5), |_| true).await;
    println!("world: first model after {} ms", took.as_millis());
    assert!(!first.outputs.is_empty(), "outputs");
    assert_eq!(first.outputs.len(), 2, "the lab has two outputs");
    assert!(first.outputs.iter().any(|o| o.scale_milli == 2000));
    assert!(first.outputs.iter().all(|o| o.work_area[3] > 0));
    let installed = first.apps.entries.len();
    println!("world: {installed} installed applications in the catalog");
    assert!(installed > 0, "the session's catalog is the machine's");

    // A window opens: pushed, not polled per request.
    let started = Instant::now();
    let _shell = terminal(&[
        "--title",
        "lab first",
        "sh",
        "-c",
        "sleep 1.5; printf '\\033]2;lab renamed\\007'; sleep 30",
    ]);
    let (d, took) = until(desk, "terminal opened", Duration::from_secs(10), |d| {
        d.windows.iter().any(|w| w.app_id == "ghost-lab-term")
    })
    .await;
    let id = d
        .windows
        .iter()
        .find(|w| w.app_id == "ghost-lab-term")
        .unwrap()
        .id;
    println!(
        "world: the new window in the model {} ms after starting it",
        took.as_millis()
    );
    let w = d.window(id).unwrap();
    assert!(w.output.is_some() && !w.minimized, "shown");
    let (d, _) = until(desk, "focus", Duration::from_secs(3), |d| {
        d.focused == Some(id)
    })
    .await;
    assert!(d.window(id).unwrap().focused);
    assert_eq!(d.focused_window().map(|w| w.id), Some(id));
    assert_eq!(d.window_candidates("the terminal").best, Some(id));
    assert_eq!(d.window_candidates("this").best, Some(id));

    // A title change alone: no new scene, but the model hears it.
    until(desk, "title", Duration::from_secs(10), |d| {
        d.window(id).is_some_and(|w| w.title == "lab renamed")
    })
    .await;
    // The shell renames its window 1.5 s after starting.
    println!(
        "world: the new title in the model within {} ms of the rename",
        started
            .elapsed()
            .saturating_sub(Duration::from_millis(1500))
            .as_millis()
    );

    // The read itself, and the coordinator's read.
    let mut worst = Duration::ZERO;
    let begin = Instant::now();
    for _ in 0..200 {
        let one = Instant::now();
        lock(&desk.client).world().expect("WORLD");
        worst = worst.max(one.elapsed());
    }
    let each = begin.elapsed() / 200;
    println!(
        "world: WORLD read {} us each, worst {} us",
        each.as_micros(),
        worst.as_micros()
    );
    let begin = Instant::now();
    for _ in 0..100_000 {
        std::hint::black_box(desk.live.current());
    }
    println!(
        "world: model read {} ns each",
        begin.elapsed().as_nanos() / 100_000
    );
    let begin = Instant::now();
    for _ in 0..1000 {
        let d = desk.live.current().unwrap();
        std::hint::black_box(d.window_candidates("the terminal"));
        std::hint::black_box(d.app_candidates("the calculator"));
    }
    println!(
        "world: window and app candidates {} us per pair",
        begin.elapsed().as_micros() / 1000
    );
    if let Some(out) = std::env::var_os("GHOST_WORLD_LAB_OUT") {
        let d = desk.live.current().unwrap();
        let _ = std::fs::write(
            Path::new(&out).join("model-shape.txt"),
            format!(
                "outputs {} windows {} focused {} field {} apps {}\n",
                d.outputs.len(),
                d.windows.len(),
                d.focused.is_some(),
                d.field.is_some(),
                d.apps.entries.len()
            ),
        );
    }

    // The window goes away.
    drop(_shell);
    let (_, took) = until(desk, "closed", Duration::from_secs(5), |d| {
        d.window(id).is_none()
    })
    .await;
    println!(
        "world: the closed window left the model after {} ms",
        took.as_millis()
    );
    let _: Option<world::Launcher> = desk.live.launcher();
}

fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}

/// One request through the worker's own dispatch, timed, as the
/// coordinator sends it.
async fn ask(desk: &mut Desk, what: &str, request: Request, rows: &mut Vec<String>) -> Done {
    let began = now_ns();
    let seat::Reply::Done(done) = desk.dispatch(request).await else {
        panic!("{what}: not a Done")
    };
    let end = now_ns();
    let t = done.times;
    let input = if t.input_ns > 0 {
        ms(t.input_ns - began)
    } else {
        f64::NAN
    };
    let verified = if t.verified_ns > 0 {
        ms(t.verified_ns - began)
    } else {
        f64::NAN
    };
    let row = format!(
        "| {what} | {:?} | {input:.1} | {verified:.1} | {:.1} |",
        done.outcome,
        ms(end - began)
    );
    println!("apps: {row}");
    rows.push(row);
    done
}

fn open(name: &str) -> Request {
    Request::Open(world::Open {
        target: world::OpenTarget::Named(name.into()),
        new_window: false,
    })
}

fn shot(name: &str) {
    if let Some(out) = std::env::var_os("GHOST_WORLD_LAB_OUT") {
        let _ = std::process::Command::new("grim")
            .arg(Path::new(&out).join(name))
            .status();
    }
}

fn app_window(d: &Desktop, needle: &str) -> Option<u64> {
    d.windows
        .iter()
        .find(|w| w.app_id.to_lowercase().contains(needle))
        .map(|w| w.id)
}

async fn apps(desk: &mut Desk) {
    use seat::{Placement, WindowAction as Op, WindowTarget as T};
    until(desk, "first read", Duration::from_secs(5), |_| true).await;
    let mut rows = vec![
        "| Request | Outcome | Request to input (ms) | Request to verified (ms) | Whole request (ms) |".to_owned(),
        "|---|---|---|---|---|".to_owned(),
    ];

    // "Show me my applications": the list, numbered, in the Dracula look.
    let done = ask(
        desk,
        "show my applications",
        Request::Apps(world::AppsAction::Show(0)),
        &mut rows,
    )
    .await;
    assert_eq!(done.outcome, Outcome::Verified, "{done:?}");
    let (d, _) = until(desk, "list in the model", Duration::from_secs(2), |d| {
        d.launcher.is_some()
    })
    .await;
    let shown = d.launcher.clone().unwrap();
    assert!(!shown.shown.is_empty() && shown.shown.len() <= 24);
    sleep(Duration::from_millis(300)).await;
    shot("launcher.png");
    let done = ask(
        desk,
        "next page",
        Request::Apps(world::AppsAction::Next),
        &mut rows,
    )
    .await;
    assert_eq!(done.outcome, Outcome::Verified);
    let calc_page = {
        let apps = desk.live.apps();
        apps.entries
            .iter()
            .position(|a| a.desktop_id == "org.gnome.Calculator.desktop")
            .map(|i| (i / super::world_actions::PAGE) as u32)
            .expect("the calculator is installed")
    };
    ask(
        desk,
        "show the calculator's page",
        Request::Apps(world::AppsAction::Show(calc_page)),
        &mut rows,
    )
    .await;
    let (d, _) = until(desk, "page", Duration::from_secs(2), |d| {
        d.launcher.as_ref().is_some_and(|l| l.page == calc_page)
    })
    .await;
    let number = d
        .launcher
        .as_ref()
        .unwrap()
        .shown
        .iter()
        .position(|id| id == "org.gnome.Calculator.desktop")
        .unwrap() as u32
        + 1;

    // "Open number N": the calculator, from the list; the list goes away.
    let done = ask(
        desk,
        &format!("open number {number} (Calculator)"),
        Request::Open(world::Open {
            target: world::OpenTarget::Listed(number),
            new_window: false,
        }),
        &mut rows,
    )
    .await;
    assert_eq!(done.outcome, Outcome::Verified, "{done:?}");
    let (d, _) = until(desk, "calculator", Duration::from_secs(3), |d| {
        app_window(d, "calculator").is_some()
    })
    .await;
    let calc = app_window(&d, "calculator").unwrap();
    assert!(d.launcher.is_none(), "the list hid itself");
    assert_eq!(d.referenced, Some(calc), "that one is the calculator");

    // "Open the calculator" again: brought forward, never a second one.
    let _ = ask(desk, "start the terminal", open("the terminal"), &mut rows).await;
    let (d, _) = until(desk, "terminal", Duration::from_secs(5), |d| {
        d.focused != Some(calc)
    })
    .await;
    let term = d.focused.unwrap();
    let done = ask(
        desk,
        "open the calculator (running)",
        open("the calculator"),
        &mut rows,
    )
    .await;
    assert_eq!(done.outcome, Outcome::Verified, "{done:?}");
    let d = desk.live.current().unwrap();
    assert_eq!(
        d.windows
            .iter()
            .filter(|w| w.app_id.to_lowercase().contains("calculator"))
            .count(),
        1
    );
    assert_eq!(d.focused, Some(calc));

    // Window requests on the model, no look first.
    for (what, action) in [
        (
            "tile the calculator left",
            Op::Place(T::Named("the calculator".into()), Placement::Left),
        ),
        (
            "put the terminal on the right",
            Op::Place(T::Named("the terminal".into()), Placement::Right),
        ),
        (
            "move this to the other monitor",
            Op::Place(T::Focused, Placement::OtherMonitor),
        ),
        (
            "bring the calculator forward",
            Op::Place(T::Named("calculator".into()), Placement::Front),
        ),
        ("make it full screen", Op::Fullscreen(T::Referenced, true)),
        ("leave full screen", Op::Fullscreen(T::Referenced, false)),
        (
            "put the calculator and the terminal side by side",
            Op::Pair(T::Named("calculator".into()), T::Named("terminal".into())),
        ),
        (
            "maximize that one",
            Op::Place(T::Referenced, Placement::Full),
        ),
        ("minimize this", Op::Place(T::Focused, Placement::Minimize)),
        (
            "minimize the terminal",
            Op::Place(T::Named("the terminal".into()), Placement::Minimize),
        ),
    ] {
        let done = ask(desk, what, Request::ManageWindow(action), &mut rows).await;
        // A window wider than its tile is said with the width it kept.
        let said =
            done.outcome == Outcome::Unverified && matches!(done.reason, Some(Reason::TooWide(_)));
        assert!(
            done.outcome == Outcome::Verified || said,
            "{what}: {done:?}"
        );
    }
    // A minimized app asked for by name comes back.
    let done = ask(
        desk,
        "open the terminal (minimized)",
        open("terminal"),
        &mut rows,
    )
    .await;
    assert_eq!(done.outcome, Outcome::Verified, "{done:?}");
    assert!(!desk.live.current().unwrap().window(term).unwrap().minimized);

    // Another app's window appearing during a launch never verifies it.
    let done = ask(
        desk,
        "close the calculator",
        Request::ManageWindow(Op::Close(T::Named("calculator".into()))),
        &mut rows,
    )
    .await;
    assert_eq!(done.outcome, Outcome::Verified, "{done:?}");
    let _other = terminal(&[]);
    let done = ask(
        desk,
        "open the calculator (a terminal opens too)",
        open("calculator"),
        &mut rows,
    )
    .await;
    let d = desk.live.current().unwrap();
    if done.outcome == Outcome::Verified {
        let r = d.referenced.and_then(|id| d.window(id)).unwrap();
        assert!(
            r.app_id.to_lowercase().contains("calculator"),
            "verified by {}",
            r.app_id
        );
    }

    // A folder, a file manager, a browser and a site.
    for (what, name, needle) in [
        (
            "open my downloads folder",
            "my downloads folder",
            "nautilus",
        ),
        ("open files", "files", "nautilus"),
        ("open the browser", "the browser", "chrome"),
        ("open grok", "grok", "chrome"),
    ] {
        let windows = desk.live.current().unwrap().windows.len();
        let done = ask(desk, what, open(name), &mut rows).await;
        let d = desk.live.current().unwrap();
        let got = d
            .referenced
            .and_then(|id| d.window(id))
            .map(|w| w.app_id.clone());
        println!(
            "apps: {what}: {:?} -> {got:?} ({} windows before, {} after)",
            done.outcome,
            windows,
            d.windows.len()
        );
        // Lab log only: real applications' windows in the isolated session.
        for w in &d.windows {
            println!(
                "apps:   window {} app {:?} title {:?} entry {:?}",
                w.id, w.app_id, w.title, w.desktop_id
            );
        }
        // A browser's first window in a fresh profile can be its terms
        // dialog, whose class it sets late: the outcome is the check.
        if done.outcome == Outcome::Verified && needle != "chrome" {
            assert!(
                got.unwrap_or_default().to_lowercase().contains(needle),
                "{what}"
            );
        }
    }
    sleep(Duration::from_millis(500)).await;
    shot("desktop.png");
    if let Some(out) = std::env::var_os("GHOST_WORLD_LAB_OUT") {
        let _ = std::fs::write(Path::new(&out).join("apps.md"), rows.join("\n") + "\n");
    }
}

fn keys(window: seat::WindowTarget, chord: world::Chord) -> Request {
    Request::Keys { window, chord }
}

fn typed(text: &str) -> Request {
    Request::Type(seat::TypedText(text.into()), None)
}

async fn shortcuts(desk: &mut Desk) {
    use seat::WindowTarget as T;
    use world::Chord;
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
    until(desk, "first read", Duration::from_secs(5), |_| true).await;
    let mut rows = vec![
        "| Request | Outcome | Request to input (ms) | Request to verified (ms) | Whole request (ms) |".to_owned(),
        "|---|---|---|---|---|".to_owned(),
    ];
    let d = desk.live.current().unwrap();
    println!("keys: roles {:?}", d.apps.roles.iter().collect::<Vec<_>>());

    // The text editor: a new document, typed, saved with a name.
    let done = ask(desk, "open my editor", open("my editor"), &mut rows).await;
    assert_eq!(done.outcome, Outcome::Verified, "{done:?}");
    let (d, _) = until(desk, "editor focused", Duration::from_secs(5), |d| {
        d.focused.is_some()
    })
    .await;
    let editor = d.focused.unwrap();
    println!(
        "keys: editor title {:?}",
        d.window(editor).map(|w| w.title.clone())
    );
    until(desk, "a text field", Duration::from_secs(5), |d| {
        d.field.is_some()
    })
    .await;
    let done = ask(
        desk,
        "type a line",
        typed("Ghost real editor check"),
        &mut rows,
    )
    .await;
    println!("keys: typed {:?}", done.outcome);
    let (d, _) = until(desk, "marked unsaved", Duration::from_secs(3), |d| {
        d.window(editor).is_some_and(|w| !w.title.is_empty())
    })
    .await;
    println!(
        "keys: after typing, title {:?}",
        d.window(editor).map(|w| w.title.clone())
    );
    let done = ask(desk, "save", keys(T::Id(editor), Chord::Save), &mut rows).await;
    println!("keys: save -> {:?} {:?}", done.outcome, done.reason);
    if done.reason == Some(Reason::AsksForName) {
        let path = home.join("note.txt");
        let d = desk.live.current().unwrap();
        println!(
            "keys: dialog {:?}",
            d.focused_window()
                .map(|w| (w.app_id.clone(), w.title.clone()))
        );
        until(desk, "the name field", Duration::from_secs(5), |d| {
            d.field.is_some()
        })
        .await;
        // GTK's name field takes a whole path.
        let _ = ask(
            desk,
            "select the suggested name",
            keys(T::Focused, Chord::SelectAll),
            &mut rows,
        )
        .await;
        let done = ask(
            desk,
            "type the file name",
            typed(path.to_str().unwrap()),
            &mut rows,
        )
        .await;
        println!("keys: name typed {:?}", done.outcome);
        let done = ask(
            desk,
            "press enter in the dialog",
            keys(T::Focused, Chord::Submit),
            &mut rows,
        )
        .await;
        assert_eq!(done.outcome, Outcome::Verified, "{done:?}");
        let end = Instant::now() + Duration::from_secs(5);
        while !path.exists() && Instant::now() < end {
            sleep(Duration::from_millis(50)).await;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        println!("keys: on disk {:?}", text);
        assert!(
            text.contains("Ghost real editor check"),
            "the file holds the typed line"
        );
        let (d, _) = until(desk, "named", Duration::from_secs(5), |d| {
            d.window(editor).is_some_and(|w| w.title.contains("note"))
        })
        .await;
        println!(
            "keys: named title {:?}",
            d.window(editor).map(|w| w.title.clone())
        );
        // Edit and save again: the unsaved mark must go.
        until(desk, "the editor's field", Duration::from_secs(5), |d| {
            d.focused == Some(editor) && d.field.is_some()
        })
        .await;
        let _ = ask(desk, "type more", typed(" and more"), &mut rows).await;
        // GNOME Text Editor shows no unsaved mark in its window title:
        // Save is proved by the file its title names changing on disk.
        sleep(Duration::from_millis(300)).await;
        let d = desk.live.current().unwrap();
        println!(
            "keys: edited title {:?}",
            d.window(editor).map(|w| w.title.clone())
        );
        let done = ask(
            desk,
            "save again",
            keys(T::Id(editor), Chord::Save),
            &mut rows,
        )
        .await;
        assert_eq!(done.outcome, Outcome::Verified, "{done:?}");
        assert_eq!(done.reason, None);
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(text.contains("and more"), "saved again: {text:?}");
    }
    let done = ask(
        desk,
        "close the editor",
        keys(T::Id(editor), Chord::Close),
        &mut rows,
    )
    .await;
    println!("keys: close -> {:?} {:?}", done.outcome, done.reason);

    // An editor whose HOME is not the worker's: "~" in its title is its
    // own home, and Save is proved on that file.
    let other = home.join("other-home");
    std::fs::create_dir_all(other.join("Documents")).unwrap();
    let alt = other.join("Documents/alt.txt");
    std::fs::write(&alt, "first\n").unwrap();
    let _alt_editor = App::new("gnome-text-editor")
        .args(["--standalone", "--new-window"])
        .arg(&alt)
        .env("HOME", &other)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let (d, _) = until(desk, "the other editor", Duration::from_secs(10), |d| {
        d.windows.iter().any(|w| w.title.starts_with("alt.txt"))
    })
    .await;
    let alt_id = d
        .windows
        .iter()
        .find(|w| w.title.starts_with("alt.txt"))
        .unwrap()
        .id;
    println!(
        "keys: other-home title {:?}",
        d.window(alt_id).map(|w| w.title.clone())
    );
    let _ = ask(
        desk,
        "bring it forward",
        keys(T::Id(alt_id), Chord::Escape),
        &mut rows,
    )
    .await;
    until(desk, "its field", Duration::from_secs(5), |d| {
        d.focused == Some(alt_id) && d.field.is_some()
    })
    .await;
    let _ = ask(desk, "type in it", typed("second "), &mut rows).await;
    let done = ask(
        desk,
        "save it (another home)",
        keys(T::Id(alt_id), Chord::Save),
        &mut rows,
    )
    .await;
    let text = std::fs::read_to_string(&alt).unwrap_or_default();
    println!(
        "keys: other-home save -> {:?}; on disk {text:?}",
        done.outcome
    );
    assert!(text.contains("second"), "the editor wrote its own file");
    assert_eq!(done.outcome, Outcome::Verified, "{done:?}");

    // A Save that cannot complete: the calculator has nothing to save and
    // shows no mark, so nothing proves a write.
    let _ = ask(desk, "open the calculator", open("calculator"), &mut rows).await;
    let done = ask(
        desk,
        "save in the calculator",
        keys(T::Focused, Chord::Save),
        &mut rows,
    )
    .await;
    assert_ne!(done.outcome, Outcome::Verified, "{done:?}");
    // A terminal has no Save at all.
    let done = ask(desk, "start my terminal", open("my terminal"), &mut rows).await;
    assert_eq!(done.outcome, Outcome::Verified, "{done:?}");
    let done = ask(
        desk,
        "save in the terminal",
        keys(T::Focused, Chord::Save),
        &mut rows,
    )
    .await;
    assert_eq!(done.reason, Some(Reason::NoShortcut), "{done:?}");
    // A command and Enter.
    until(desk, "terminal focused", Duration::from_secs(5), |d| {
        d.keyboard.is_some()
    })
    .await;
    let proof = home.join("keys-proof.txt");
    let _ = ask(
        desk,
        "type a command",
        typed(&format!("echo ghost-ok > {}", proof.display())),
        &mut rows,
    )
    .await;
    let done = ask(
        desk,
        "press enter",
        keys(T::Focused, Chord::Submit),
        &mut rows,
    )
    .await;
    assert_eq!(done.outcome, Outcome::Verified, "{done:?}");
    let end = Instant::now() + Duration::from_secs(5);
    while !proof.exists() && Instant::now() < end {
        sleep(Duration::from_millis(50)).await;
    }
    let out = std::fs::read_to_string(&proof).unwrap_or_default();
    println!("keys: terminal wrote {out:?}");
    assert_eq!(out.trim(), "ghost-ok");

    // A site that cannot load (no network is used): the browser shows its
    // name in the title of its error page.
    let done = ask(
        desk,
        "open ghost-lab.invalid",
        Request::Open(world::Open {
            target: world::OpenTarget::Site("https://ghost-lab.invalid/".into()),
            new_window: false,
        }),
        &mut rows,
    )
    .await;
    let d = desk.live.current().unwrap();
    println!(
        "keys: site -> {:?}; browser titles {:?}",
        done.outcome,
        d.windows
            .iter()
            .map(|w| (w.app_id.clone(), w.title.clone()))
            .collect::<Vec<_>>()
    );
    if let Some(out) = std::env::var_os("GHOST_WORLD_LAB_OUT") {
        let _ = std::fs::write(Path::new(&out).join("keys.md"), rows.join("\n") + "\n");
    }
}
