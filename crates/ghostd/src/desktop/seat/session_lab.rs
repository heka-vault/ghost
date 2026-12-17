//! Session robustness lab (cycle 3): a real compositor made slow on purpose.
//! Runs only as the owner of a disposable lab session; see
//! docs/benchmarks/2026-12-16-session-robustness.md for how and the results.
use super::*;

use crate::desktop::seat::{Placement, WindowAction, WindowTarget};
use std::path::{Path, PathBuf};
use std::process::Command;
use tokio::process::{Child, Command as App};

const SLOW: &str = "desktop::worker::desk::session_lab::slow_compositor_lab";
const KILLED: &str = "desktop::worker::desk::session_lab::killed_worker_lab";
const WORKER: &str = "desktop::worker::desk::session_lab::lab_worker";

/// Each latency in its own disposable session. Prints one line per action:
/// `lab <profile> <action> <outcome> <ms> closed=<bool>`.
#[test]
#[ignore = "requires a lab build: GHOST_ACTIONS_PREFIX=PREFIX cargo test -p ghostd --lib slow_compositor_lab -- --ignored --nocapture"]
fn slow_compositor_lab() {
    if std::env::var_os(compositor::ENV).is_none() {
        // Reply delays as the brief asks, and the VM's profile: Mesa's
        // software renderer with every export 150 ms late.
        let only = std::env::var("GHOST_LAB_PROFILES").unwrap_or_default();
        for (profile, env) in [
            ("reply-0ms", vec![("GHOST_LAB_REPLY_DELAY_MS", "0")]),
            ("reply-300ms", vec![("GHOST_LAB_REPLY_DELAY_MS", "300")]),
            ("reply-1s", vec![("GHOST_LAB_REPLY_DELAY_MS", "1000")]),
            ("reply-3s", vec![("GHOST_LAB_REPLY_DELAY_MS", "3000")]),
            // HARNESS's `run.sh --slow` profile (docs/benchmarks/
            // 2026-12-16-slow-machine.md), so the numbers compare.
            (
                "harness-slow",
                vec![
                    ("GHOST_LAB_REPLY_DELAY_MS", "350"),
                    ("GHOST_LAB_FRAME_DELAY_MS", "1100"),
                    ("LIBGL_ALWAYS_SOFTWARE", "1"),
                    ("GALLIUM_DRIVER", "llvmpipe"),
                ],
            ),
        ] {
            if !only.is_empty() && !only.split(',').any(|p| p == profile) {
                continue;
            }
            let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
            println!(
                "lab {profile} load {}",
                load.split(' ').next().unwrap_or("?")
            );
            assert!(session(SLOW, profile, &env), "{profile}");
        }
        return;
    }
    let profile = std::env::var("GHOST_LAB_PROFILE").unwrap_or_default();
    let fds = compositor::inherited().expect("private seat");
    runtime().block_on(async {
        let repo = repo();
        let mut desk = Desk::start(fds).unwrap();
        let fixture = repo.join("tools/desktop-access/day/fixtures/desktop.py");
        let _board = open(&fixture, "board").await;
        let _chat = open(&fixture, "chat").await;
        let board = || WindowTarget::Named("board".into());
        let chat = || WindowTarget::Named("chat".into());
        for round in 0..2 {
            let look = timed(desk.look(LookScope::All)).await;
            report(
                &profile,
                &format!("look{round}"),
                if look.0.as_ref().is_some_and(|v| !v.labels.is_empty()) {
                    "Verified"
                } else {
                    "None"
                },
                look.1,
                &desk,
            );
            for (name, action) in [
                ("tile-left", WindowAction::Place(board(), Placement::Left)),
                ("tile-right", WindowAction::Place(chat(), Placement::Right)),
                ("raise", WindowAction::Place(board(), Placement::Front)),
            ] {
                let (done, ms) = timed(desk.window_action(action, false)).await;
                report(
                    &profile,
                    &format!("{name}{round}"),
                    &format!("{:?}", done.outcome),
                    ms,
                    &desk,
                );
            }
        }
    });
}

/// A worker killed with a request in flight, then its replacement. Prints
/// `lab killed <step> <outcome> <ms> ...`.
#[test]
#[ignore = "requires a lab build: GHOST_ACTIONS_PREFIX=PREFIX cargo test -p ghostd --lib killed_worker_lab -- --ignored --nocapture"]
fn killed_worker_lab() {
    if std::env::var_os(compositor::ENV).is_none() {
        assert!(session(
            KILLED,
            "killed",
            &[("GHOST_LAB_REPLY_DELAY_MS", "400")]
        ));
        return;
    }
    let fds = compositor::inherited().expect("private seat");
    compositor::install(fds);
    runtime().block_on(async {
        let repo = repo();
        let fixture = repo.join("tools/desktop-access/day/fixtures/desktop.py");
        let _board = open(&fixture, "board").await;
        // A worker process on a copy of the endpoints, acting in a loop.
        let seat = compositor::adopted().unwrap();
        let mut worker = Command::new(std::env::current_exe().unwrap());
        worker
            .args([WORKER, "--exact", "--ignored", "--nocapture"])
            .env(compositor::ENV, "1");
        unsafe {
            use std::os::unix::process::CommandExt;
            worker.pre_exec(move || seat.place_in_child());
        }
        let mut worker = worker.spawn().unwrap();
        // Let it attach and send requests; each reply takes 400 ms.
        sleep(Duration::from_millis(2500)).await;
        worker.kill().unwrap();
        worker.wait().unwrap();
        println!("lab killed worker-killed - 0");
        let began = Instant::now();
        let renewed = tokio::task::spawn_blocking(compositor::renew)
            .await
            .unwrap();
        println!(
            "lab killed renew {} {}",
            if renewed.is_ok() {
                "Verified"
            } else {
                "Failed"
            },
            began.elapsed().as_millis()
        );
        let mut desk = Desk::resume(compositor::adopted().unwrap()).await.unwrap();
        for round in 0..3 {
            let (done, ms) = timed(desk.window_action(
                WindowAction::Place(
                    WindowTarget::Named("board".into()),
                    if round % 2 == 0 {
                        Placement::Left
                    } else {
                        Placement::Right
                    },
                ),
                false,
            ))
            .await;
            report(
                "killed",
                &format!("replacement-tile{round}"),
                &format!("{:?}", done.outcome),
                ms,
                &desk,
            );
        }
    });
}

/// The killed worker's body: tile back and forth until killed.
#[test]
#[ignore = "started by killed_worker_lab"]
fn lab_worker() {
    let Some(fds) = compositor::inherited() else {
        return;
    };
    runtime().block_on(async {
        let mut desk = Desk::start(fds).unwrap();
        // Until killed by killed_worker_lab.
        let mut round = 0u64;
        loop {
            round += 1;
            let place = if round.is_multiple_of(2) {
                Placement::Left
            } else {
                Placement::Right
            };
            let _ = desk
                .window_action(
                    WindowAction::Place(WindowTarget::Named("board".into()), place),
                    false,
                )
                .await;
        }
    });
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// One disposable lab session running `test` as its owner.
fn session(test: &str, profile: &str, env: &[(&str, &str)]) -> bool {
    let prefix = std::env::var_os("GHOST_ACTIONS_PREFIX").expect("lab compositor prefix");
    let mut command = Command::new(repo().join("compositor/session"));
    command
        .arg("--demo")
        .args([
            "--keep-env",
            "GHOST_LAB_PROFILE",
            "--keep-env",
            "GHOST_SEAT_DEBUG",
        ])
        .arg(prefix)
        .arg(std::env::current_exe().unwrap())
        .args([test, "--exact", "--ignored", "--nocapture"])
        .env("GHOST_LAB_PROFILE", profile);
    for (k, v) in env {
        command.env(k, v);
    }
    command.status().unwrap().success()
}

async fn timed<T>(f: impl std::future::Future<Output = T>) -> (T, u128) {
    let began = Instant::now();
    let out = f.await;
    (out, began.elapsed().as_millis())
}

fn report(profile: &str, action: &str, outcome: &str, ms: u128, desk: &Desk) {
    let (budget, owed) = lock(&desk.client).reply_budget();
    println!(
        "lab {profile} {action} {outcome} {ms} closed={} budget_ms={} owed={owed} pace_ms={}",
        desk.closed(),
        budget.as_millis(),
        desk.pace_ns
            .load(Ordering::Relaxed)
            .max(desk.reply_ns.load(Ordering::Relaxed))
            / 1_000_000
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
    let until = Instant::now() + Duration::from_secs(20);
    while std::fs::read_to_string(format!("{kind}.jsonl"))
        .unwrap_or_default()
        .lines()
        .all(|l| !l.contains("paint"))
    {
        assert!(Instant::now() < until, "{kind} did not paint");
        sleep(Duration::from_millis(15)).await;
    }
    child
}
