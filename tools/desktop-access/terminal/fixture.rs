// The Python launcher creates the PTY and private control socket. This driver
// uses the same Bash adapter and voice input state machine as ghostd.
#[path = "../../../crates/ghost-desktop-core/src/terminal.rs"]
mod terminal;

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::fd::FromRawFd,
    os::unix::net::UnixStream,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use terminal::{Bash, Delivery, Mutation, Outcome, Session, Shell, State, parse};

#[track_caller]
fn until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !condition() {
        if Instant::now() >= deadline {
            panic!("fixture observation timed out");
        }
        thread::sleep(Duration::from_millis(2));
    }
}

fn interrupt(group: u32) -> bool {
    Command::new("/bin/kill")
        .args(["-INT", "--", &format!("-{group}")])
        .status()
        .is_ok_and(|status| status.success())
}

fn say(session: &mut Session, bash: &mut Bash, words: &str, expected: Outcome) {
    let actual = session.handle(Some(bash), parse(words).unwrap(), &|| false);
    assert_eq!(actual, expected, "{words:?}: {}", actual.spoken());
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).is_some_and(|arg| arg == "--bashrc") {
        print!("{}", terminal::BASH_RC);
        return;
    }
    let [_, pid, pty_fd, control_fd, receipt] = args.as_slice() else {
        panic!("expected shell PID, PTY and control descriptors, and receipt path");
    };
    // These descriptors are created and transferred exclusively by the
    // launcher. The fixture is their sole new owner after exec.
    let mut pty = unsafe { File::from_raw_fd(pty_fd.parse().unwrap()) };
    let control = unsafe { UnixStream::from_raw_fd(control_fd.parse().unwrap()) };
    let mut bash = Bash::new(
        1,
        pid.parse().unwrap(),
        pty.try_clone().unwrap(),
        control,
        interrupt,
    )
    .unwrap();
    let mut session = Session::default();
    until(|| matches!(bash.state(), State::Prompt(_)));
    let command = "type command ghost_mock";
    for words in [
        "type command ghost_mock\nghost_mock",
        "type command ghost_mock\rghost_mock",
        "type command ghost_mock\x1b[201~",
    ] {
        say(&mut session, &mut bash, words, Outcome::SingleLineOnly);
    }
    say(&mut session, &mut bash, command, Outcome::Drafted);
    say(
        &mut session,
        &mut bash,
        "read command exactly",
        Outcome::Text("ghost_mock".into()),
    );
    say(
        &mut session,
        &mut bash,
        "spell command",
        Outcome::Text("g, h, o, s, t, underscore, m, o, c, k".into()),
    );
    assert!(!std::path::Path::new(receipt).exists());

    // Simulated manual input creates a new empty prompt without running the
    // staged command. Clear with Ctrl-U, then accept the empty line.
    let before = bash.state();
    pty.write_all(b"\x15\r").unwrap();
    until(|| matches!(bash.state(), State::Prompt(_)) && bash.state() != before);
    assert!(
        bash.apply(
            before,
            Mutation::Stage {
                old: "",
                line: "ghost_mock"
            },
            &|| false,
        ) == Delivery::Refused,
        "stale prompt must reject insertion"
    );
    say(&mut session, &mut bash, "run it", Outcome::Changed);
    assert!(!std::path::Path::new(receipt).exists());

    // A real foreground child takes the PTY. The mock remains unexecuted.
    pty.write_all(b"/bin/sleep 30\r").unwrap();
    until(|| matches!(bash.state(), State::Foreground { .. }));
    let State::Foreground { group, .. } = bash.state() else {
        panic!("foreground disappeared")
    };
    say(
        &mut session,
        &mut bash,
        "what is running",
        Outcome::Running(group),
    );
    say(&mut session, &mut bash, command, Outcome::Kept);
    say(&mut session, &mut bash, "run it", Outcome::Changed);
    assert!(!std::path::Path::new(receipt).exists());
    say(
        &mut session,
        &mut bash,
        "interrupt terminal",
        Outcome::InterruptSent,
    );
    until(|| matches!(bash.state(), State::Prompt(_)));

    say(&mut session, &mut bash, command, Outcome::Drafted);
    say(&mut session, &mut bash, "clear the line", Outcome::Cleared);
    say(&mut session, &mut bash, "run it", Outcome::NoDraft);
    assert!(!std::path::Path::new(receipt).exists());

    say(&mut session, &mut bash, command, Outcome::Drafted);
    pty.write_all(b" ").unwrap();
    say(&mut session, &mut bash, "run it", Outcome::Changed);
    assert!(!std::path::Path::new(receipt).exists());
    until(|| matches!(bash.state(), State::Prompt(_)));

    say(&mut session, &mut bash, command, Outcome::Drafted);
    assert!(!std::path::Path::new(receipt).exists());
    say(&mut session, &mut bash, "run it", Outcome::Started);
    say(&mut session, &mut bash, "run it", Outcome::NoDraft);
    until(|| matches!(bash.state(), State::Prompt(_)));
    assert_eq!(fs::read_to_string(receipt).unwrap(), "one execution\n");

    let mut transcript = Vec::new();
    let mut buf = [0; 1024];
    loop {
        match pty.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => transcript.extend_from_slice(&buf[..n]),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) => panic!("{error}"),
        }
    }
    let transcript = String::from_utf8_lossy(&transcript);
    for mark in [
        "\x1b]133;A\x07",
        "\x1b]133;B\x07",
        "\x1b]133;C\x07",
        "\x1b]133;D;0\x07",
    ] {
        assert!(transcript.contains(mark), "missing OSC 133 mark {mark:?}");
    }
    let output = transcript
        .rsplit_once("\x1b]133;C\x07")
        .and_then(|(_, command)| command.split_once("\x1b]133;D;"))
        .map(|(output, _)| output.trim())
        .unwrap();
    assert_eq!(output, "mock output");
    bash.record_output(output);
    say(
        &mut session,
        &mut bash,
        "read the last output",
        Outcome::Text("mock output".into()),
    );
    println!(
        "Owned Bash PTY: multiline, CR and control payloads blocked, stale prompt and foreground blocked, prompt marks and output observed, exactly one receipt."
    );
}
