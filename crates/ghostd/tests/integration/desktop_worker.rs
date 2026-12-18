//! Only private sockets and synthetic targets. Faults run in a copy of
//! this test binary, never behind a switch in the shipped daemon.
use std::fs;
use std::io::{self, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use ghostd::desktop::targets::{Candidate, Context, Evidence, Outcome};
use ghostd::desktop::windows;
use ghostd::desktop::worker::{Backend, Deadlines, Failure, ObservationError, Worker, serve};
use ghostd::desktop::{edit, overlay};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::time::timeout;

const GHOSTD: &str = env!("CARGO_BIN_EXE_ghostd");
const LIMIT: Duration = Duration::from_secs(5);

fn fixture(dir: &Path, mode: &str) -> Command {
    fs::write(dir.join("mode"), mode).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--ignored", "--exact", "desktop_worker::child"])
        .current_dir(dir);
    command
}

fn assert_reaped(dir: &Path) {
    let pid = fs::read_to_string(dir.join("pid")).unwrap();
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "worker {pid} left behind"
    );
}

#[test]
#[ignore = "subprocess fixture for the desktop worker tests"]
fn child() {
    if std::env::var_os("GHOST_DESKTOP_OWNER").is_none() {
        return;
    }
    let mode = fs::read_to_string("mode").unwrap();
    fs::write("pid", std::process::id().to_string()).unwrap();
    let invalid: &[u8] = match mode.as_str() {
        "version" => &[0, 2],
        "oversized" => &[0, 1, 255, 255, 255, 255],
        "malformed" => &[0, 1, 0, 0, 0, 1, b'{'],
        _ => return serve(Script { mode, reads: 0 }).unwrap(),
    };
    let mut stream = UnixStream::from(io::stdin().as_fd().try_clone_to_owned().unwrap());
    stream.write_all(invalid).unwrap();
}

struct Script {
    mode: String,
    reads: usize,
}

async fn hang() -> ! {
    std::os::unix::net::UnixDatagram::unbound()
        .unwrap()
        .send_to(b"!", "entered")
        .unwrap();
    std::future::pending().await
}

impl Backend for Script {
    async fn edit(&mut self, command: edit::Command) -> edit::Outcome {
        assert_eq!(command, edit::parse("write this café 東京").unwrap());
        // A crash after an effect must not trigger a second transmission.
        fs::File::create_new("edited").unwrap();
        std::process::exit(42)
    }

    async fn windows(&mut self) -> Result<windows::Menu, windows::Failure> {
        Ok(windows::Menu {
            places: vec![],
            previous: None,
        })
    }

    async fn navigate(&mut self, command: windows::Command) -> Result<(), windows::Failure> {
        assert!(matches!(command, windows::Command::Open(id) if id == "editor.desktop"));
        fs::File::create_new("launched").unwrap();
        Ok(())
    }

    async fn observe(&mut self) -> Result<(Context, Vec<Candidate>), ObservationError> {
        self.reads += 1;
        let (mut context, mut targets) = (
            Context {
                session: "fixture".into(),
                window: "editor".into(),
                focus_generation: 1,
                modal: None,
            },
            vec![Candidate {
                object: "editor/review".into(),
                name: "Review".into(),
                role: "button".into(),
                verbs: ["click".into()].into(),
                modal: None,
                visible: true,
                enabled: true,
                label_for: None,
            }],
        );
        if self.mode == "duplicates" || (self.mode == "new_match" && self.reads == 2) {
            for i in 1..=10 {
                targets.push(Candidate {
                    object: format!("item-{i}"),
                    name: if i % 2 == 0 {
                        "Review".into()
                    } else {
                        "Send".into()
                    },
                    ..targets[0].clone()
                });
            }
        }
        if self.reads == 2 {
            match self.mode.as_str() {
                "changed" => context.focus_generation += 1,
                "unavailable" => return Err(ObservationError::NoFocus),
                "hung" => hang().await,
                _ => {}
            }
        }
        Ok((context, targets))
    }

    async fn perform(&mut self, _: &Candidate, _: &str) -> Evidence {
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("writes")
            .unwrap()
            .write_all(b"!")
            .unwrap();
        match self.mode.as_str() {
            "crash" => std::process::exit(42),
            "hung_action" => hang().await,
            "unknown" => Evidence::Unknown,
            _ => Evidence::EffectObserved,
        }
    }
}

#[tokio::test]
async fn bad_startup_frames_are_rejected_and_reaped() {
    let dir = tempfile::tempdir().unwrap();
    for mode in ["version", "oversized", "malformed"] {
        let result = Worker::start(fixture(dir.path(), mode), Deadlines::default()).await;
        assert!(
            matches!(result, Err(e) if e.kind() == io::ErrorKind::InvalidData),
            "{mode}"
        );
        assert_reaped(dir.path());
    }
}

#[tokio::test]
async fn internal_child_uses_only_the_current_observation_once() {
    let dir = tempfile::tempdir().unwrap();
    let worker = Worker::start(fixture(dir.path(), "normal"), Deadlines::default())
        .await
        .unwrap();
    let old = worker.observe().await.unwrap();
    let current = worker.observe().await.unwrap();
    let number = current.choices[0].number;
    assert_eq!(old.choices, current.choices);
    assert_eq!(
        worker
            .present(old.id, overlay::Command::Show)
            .await
            .unwrap_err(),
        overlay::Failure::Changed
    );
    let page = worker
        .present(current.id, overlay::Command::Buttons)
        .await
        .unwrap();
    assert_eq!(page.items[0].number, number);
    assert!(page.drawn.is_empty());
    assert_eq!(
        worker.perform(old.id, number, "click").await,
        Outcome::TargetChanged
    );
    assert_eq!(
        worker.perform(current.id, number, "delete").await,
        Outcome::Blocked
    );
    let id = worker.observe().await.unwrap().id;
    assert_eq!(worker.perform(id, number, "click").await, Outcome::Done);
    assert_eq!(
        worker.perform(id, number, "click").await,
        Outcome::TargetChanged
    );
    worker.shutdown().await.unwrap();
}

#[tokio::test]
async fn controls_and_windows_replace_each_other_and_launch_only_once() {
    let dir = tempfile::tempdir().unwrap();
    let worker = Worker::start(fixture(dir.path(), "normal"), Deadlines::default())
        .await
        .unwrap();
    let open = || windows::Command::Open("editor.desktop".into());
    let (old, _) = worker.windows().await.unwrap();
    let buttons = worker.observe().await.unwrap();
    for id in [old, buttons.id] {
        assert_eq!(
            worker.navigate(id, open()).await,
            Err(windows::Failure::Changed)
        );
    }
    let (current, _) = worker.windows().await.unwrap();
    for id in [buttons.id, current] {
        assert_eq!(
            worker.perform(id, buttons.choices[0].number, "click").await,
            Outcome::TargetChanged
        );
    }
    worker.navigate(current, open()).await.unwrap();
    assert_eq!(
        worker.navigate(current, open()).await,
        Err(windows::Failure::Changed)
    );
    worker.shutdown().await.unwrap();
    assert!(dir.path().join("launched").exists());
    assert!(!dir.path().join("writes").exists());
}

#[tokio::test]
async fn losing_the_desktop_retires_the_view_before_reconnecting() {
    let dir = tempfile::tempdir().unwrap();
    let worker = Worker::start(fixture(dir.path(), "unavailable"), Deadlines::default())
        .await
        .unwrap();
    let old = worker.observe().await.unwrap();
    assert_eq!(
        worker.observe().await.unwrap_err(),
        Failure::Unavailable(ObservationError::NoFocus)
    );
    let number = old.choices[0].number;
    assert_eq!(
        worker.perform(old.id, number, "click").await,
        Outcome::TargetChanged
    );
    let fresh = worker.observe().await.unwrap();
    assert_ne!(fresh.choices[0].number, number);
    worker.shutdown().await.unwrap();
    assert!(!dir.path().join("writes").exists());
}

#[tokio::test]
async fn a_focus_change_or_unknown_effect_never_allows_replay() {
    for (mode, expected, writes) in [
        ("changed", Outcome::TargetChanged, b"".as_slice()),
        ("unavailable", Outcome::Blocked, b""),
        ("unknown", Outcome::Uncertain, b"!"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let worker = Worker::start(fixture(dir.path(), mode), Deadlines::default())
            .await
            .unwrap();
        let view = worker.observe().await.unwrap();
        let number = view.choices[0].number;
        assert_eq!(
            worker.perform(view.id, number, "click").await,
            expected,
            "{mode}"
        );
        assert_eq!(
            worker.perform(view.id, number, "click").await,
            Outcome::TargetChanged,
            "{mode}"
        );
        worker.shutdown().await.unwrap();
        assert_eq!(
            fs::read(dir.path().join("writes")).unwrap_or_default(),
            writes,
            "{mode}"
        );
    }
}

#[tokio::test]
async fn crash_after_dispatch_requires_fresh_identity_even_for_the_same_number() {
    let dir = tempfile::tempdir().unwrap();
    let worker = Worker::start(fixture(dir.path(), "crash"), Deadlines::default())
        .await
        .unwrap();
    let old = worker.observe().await.unwrap();
    let number = old.choices[0].number;
    assert_eq!(
        worker.perform(old.id, number, "click").await,
        Outcome::Uncertain
    );
    worker.shutdown().await.unwrap();
    assert_reaped(dir.path());

    let worker = Worker::start(fixture(dir.path(), "normal"), Deadlines::default())
        .await
        .unwrap();
    let fresh = worker.observe().await.unwrap();
    assert_eq!(fresh.choices[0].number, number);
    assert_ne!(old.id, fresh.id);
    assert_ne!(old.context.session, fresh.context.session);
    assert_eq!(
        worker.perform(old.id, number, "click").await,
        Outcome::TargetChanged
    );
    assert_eq!(fs::read(dir.path().join("writes")).unwrap(), b"!");
    assert_eq!(
        worker.perform(fresh.id, number, "click").await,
        Outcome::Done
    );
    worker.shutdown().await.unwrap();
    assert_reaped(dir.path());
    assert_eq!(fs::read(dir.path().join("writes")).unwrap(), b"!!");
}

#[tokio::test]
async fn saturation_coalesces_reads_and_stop_bypasses_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let entered = tokio::net::UnixDatagram::bind(dir.path().join("entered")).unwrap();
    let worker = Worker::start(
        fixture(dir.path(), "hung"),
        Deadlines {
            observe: Duration::from_secs(60),
            ..Deadlines::default()
        },
    )
    .await
    .unwrap();
    let view = worker.observe().await.unwrap();
    {
        let mut hung = std::pin::pin!(worker.observe());
        assert!(futures::poll!(&mut hung).is_pending());
        timeout(LIMIT, entered.recv(&mut [0]))
            .await
            .unwrap()
            .unwrap();
        let mut earlier = std::pin::pin!(worker.observe());
        let mut latest = std::pin::pin!(worker.observe());
        assert!(futures::poll!(&mut earlier).is_pending());
        assert!(futures::poll!(&mut latest).is_pending());
        assert_eq!(earlier.await.unwrap_err(), Failure::Superseded);
        assert_eq!(
            worker
                .perform(view.id, view.choices[0].number, "click")
                .await,
            Outcome::Blocked
        );
        worker.cancel();
        assert_eq!(
            timeout(LIMIT, hung).await.unwrap().unwrap_err(),
            Failure::Lost
        );
        assert_eq!(latest.await.unwrap_err(), Failure::Stopped);
    }
    worker.shutdown().await.unwrap();
    assert_reaped(dir.path());
    assert!(!dir.path().join("writes").exists());
}

#[tokio::test]
async fn each_operation_has_its_own_deadline() {
    let deadlines = Deadlines::default();
    for (mode, budget) in [
        ("hung", deadlines.observe),
        ("hung_action", deadlines.perform),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let entered = tokio::net::UnixDatagram::bind(dir.path().join("entered")).unwrap();
        let worker = Worker::start(fixture(dir.path(), mode), deadlines)
            .await
            .unwrap();
        let view = worker.observe().await.unwrap();
        {
            let mut request = std::pin::pin!(async {
                if mode == "hung" {
                    assert_eq!(worker.observe().await.unwrap_err(), Failure::TimedOut);
                } else {
                    assert_eq!(
                        worker
                            .perform(view.id, view.choices[0].number, "click")
                            .await,
                        Outcome::Uncertain
                    );
                }
            });
            assert!(futures::poll!(&mut request).is_pending(), "{mode}");
            timeout(LIMIT, entered.recv(&mut [0]))
                .await
                .unwrap()
                .unwrap();
            tokio::time::pause();
            timeout(budget + Duration::from_millis(100), request)
                .await
                .unwrap_or_else(|_| panic!("{mode} exceeded its deadline"));
            tokio::time::resume();
        }
        worker.shutdown().await.unwrap();
        assert_reaped(dir.path());
    }
}

#[tokio::test]
async fn owner_death_stops_the_child_even_when_the_socket_stays_open() {
    use nix::sys::prctl::{get_child_subreaper, set_child_subreaper};
    use nix::sys::signal::Signal;
    use nix::sys::wait::{WaitStatus, waitpid};
    use nix::unistd::Pid;

    // Adopt and reap this orphan ourselves, including in containers without init.
    let previous = get_child_subreaper().unwrap();
    set_child_subreaper(true).unwrap();
    let (parent, child) = UnixStream::pair().unwrap();
    parent.set_nonblocking(true).unwrap();
    let mut socket = tokio::net::UnixStream::from_std(parent).unwrap();
    let mut owner = Command::new("sh")
        .arg("-c")
        .arg(
            r#"exec 3<&0
GHOST_DESKTOP_OWNER=$$ "$0" --desktop-worker <&3 3<&- &
echo $!
exec sleep 60"#,
        )
        .arg(GHOSTD)
        .stdin(Stdio::from(OwnedFd::from(child)))
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut line = String::new();
    let mut stdout = BufReader::new(owner.stdout.take().unwrap());
    timeout(LIMIT, stdout.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    let pid = Pid::from_raw(line.trim().parse().unwrap());
    // A complete Ready proves the child armed owner-death before the kill.
    timeout(LIMIT, async {
        // The private wire's version; it moves with the protocol.
        assert_ne!(socket.read_u16().await.unwrap(), 0);
        let size = socket.read_u32().await.unwrap();
        assert!(size < 128);
        socket
            .read_exact(&mut vec![0; size as usize])
            .await
            .unwrap();
    })
    .await
    .unwrap();
    owner.kill().await.unwrap();
    assert_eq!(
        timeout(LIMIT, socket.read(&mut [0]))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    assert_eq!(
        waitpid(pid, None).unwrap(),
        WaitStatus::Signaled(pid, Signal::SIGKILL, false)
    );
    set_child_subreaper(previous).unwrap();
}

#[tokio::test]
async fn a_failed_read_retires_numbers_and_a_lost_edit_acknowledgement_stops_the_worker() {
    let dir = tempfile::tempdir().unwrap();
    let worker = Worker::start(fixture(dir.path(), "normal"), Deadlines::default())
        .await
        .unwrap();
    let controls = worker.observe().await.unwrap();
    assert_eq!(
        worker.reading().await.unwrap_err(),
        ObservationError::Unavailable
    );
    assert_eq!(
        worker
            .perform(controls.id, controls.choices[0].number, "click")
            .await,
        Outcome::TargetChanged
    );
    let command = edit::parse("write this café 東京").unwrap();
    assert_eq!(worker.edit(command).await, edit::Outcome::Uncertain);
    assert_eq!(worker.observe().await.unwrap_err(), Failure::Stopped);
    worker.shutdown().await.unwrap();
    assert_reaped(dir.path());
    assert!(dir.path().join("edited").exists());
    assert!(!dir.path().join("writes").exists());
}

#[tokio::test]
async fn only_matching_controls_are_offered_and_an_extra_match_revokes_dispatch() {
    for mode in ["duplicates", "new_match"] {
        let dir = tempfile::tempdir().unwrap();
        let worker = Worker::start(fixture(dir.path(), mode), Deadlines::default())
            .await
            .unwrap();
        let view = worker.lookup(Some("review")).await.unwrap();
        if mode == "duplicates" {
            let mut numbers = Vec::new();
            for command in [overlay::Command::Show, overlay::Command::Next] {
                let page = worker.present(view.id, command).await.unwrap();
                numbers.extend(page.items.iter().map(|item| item.number));
            }
            assert_eq!(numbers, [1, 3, 5, 7, 9, 11]);
            assert_eq!(
                worker.perform(view.id, 2, "click").await,
                Outcome::TargetChanged
            );
        } else {
            assert_eq!(view.choices.len(), 1);
            assert_eq!(
                worker.perform(view.id, 1, "click").await,
                Outcome::TargetChanged
            );
        }
        worker.shutdown().await.unwrap();
        assert!(!dir.path().join("writes").exists());
    }
}
