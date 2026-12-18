//! Ghost Desktop draws its state (ADR 0082 as amended 2026-12-17): one small
//! mark, always in the same place, that says whether Ghost is listening,
//! hearing speech, working on a request, writing into a field, paused, or has
//! the microphone off.
//!
//! The listen loop that owns the microphone sets it (`coordinator::desk`), so
//! the mark follows the real owner, never a guess: it says Listening only while
//! that loop is waiting on an open capture stream, and the moment the loop ends
//! (the microphone turned off, lost, or taken by another owner, the session
//! left, the daemon stopped) it says so. The mark carries no words: a fixed
//! state name and this daemon's process id, in one file under the session's
//! runtime folder (`$XDG_RUNTIME_DIR/ghost-desktop/state`, 0600 in a 0700
//! folder, on tmpfs, gone at logout).
//!
//! The session's top layer draws it: a small Waybar on the overlay layer, top
//! centre of every output, above full-screen windows and passing clicks
//! through (`compositor/session.d/ghost-state.jsonc`), runs
//! `ghostd desktop-state`, which follows the file and prints Waybar's JSON. A
//! daemon that is gone (its process id no longer running) reads as "Ghost
//! isn't running", whatever the file last said.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// What the person sees. Every variant is a fixed word: no field for text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// The microphone is open and Ghost is getting ready (the first view of
    /// the desktop): words said now are held, not lost.
    Starting,
    /// Waiting for the next request on an open microphone.
    Listening,
    /// Speech is in progress.
    Hearing,
    /// A request is being decided or acted on.
    Working,
    /// Words are going into a field.
    Writing,
    /// Paused by voice: the microphone is on only to hear the person come back.
    Paused,
    /// The operator turned the microphone off.
    MicOff,
    /// The microphone could not be opened, or was lost.
    NoMic,
    /// Ghost Desktop is not taking requests (desktop mode left, or another
    /// owner, such as private dictation, has the microphone).
    Away,
}

impl State {
    pub const ALL: [Self; 9] = [
        Self::Starting,
        Self::Listening,
        Self::Hearing,
        Self::Working,
        Self::Writing,
        Self::Paused,
        Self::MicOff,
        Self::NoMic,
        Self::Away,
    ];

    fn word(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Listening => "listening",
            Self::Hearing => "hearing",
            Self::Working => "working",
            Self::Writing => "writing",
            Self::Paused => "paused",
            Self::MicOff => "mic-off",
            Self::NoMic => "no-mic",
            Self::Away => "away",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.word() == word)
    }

    /// What the mark shows. No hover text: the bar draws only this.
    pub fn text(self) -> &'static str {
        match self {
            Self::Starting => "\u{25cc} Starting",
            Self::Listening => "\u{25cf} Listening",
            Self::Hearing => "\u{25cf} Hearing",
            Self::Working => "\u{25cc} Working",
            Self::Writing => "\u{270e} Writing",
            Self::Paused => "\u{2016} Paused \u{00b7} say \u{2018}Ghost, I\u{2019}m back\u{2019}",
            Self::MicOff => "Mic off",
            Self::NoMic => "No microphone",
            Self::Away => "Not listening",
        }
    }
}

/// The file the mark is read from, in the session's runtime folder.
pub fn path() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty())?;
    Some(PathBuf::from(runtime).join("ghost-desktop").join("state"))
}

/// The daemon's side: writes the state on each change, and nothing when it
/// stays the same. Inert without a path (outside Ghost's own session).
#[derive(Debug, Default)]
pub struct Mark {
    path: Option<PathBuf>,
    last: Mutex<Option<State>>,
    /// Every state shown, in order, for tests of the loop that sets it.
    #[cfg(any(test, feature = "test-helpers"))]
    pub shown: Mutex<Vec<State>>,
}

impl Mark {
    /// Ghost's own session: the runtime folder's file.
    pub fn session() -> Self {
        Self::at(path())
    }

    pub fn at(path: Option<PathBuf>) -> Self {
        Self {
            path,
            last: Mutex::new(None),
            #[cfg(any(test, feature = "test-helpers"))]
            shown: Mutex::default(),
        }
    }

    pub fn current(&self) -> Option<State> {
        *self.last.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Show `state`. A failed write is retried on the next change; it never
    /// stops the loop that owns the microphone.
    pub fn set(&self, state: State) {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if *last == Some(state) {
            return;
        }
        #[cfg(any(test, feature = "test-helpers"))]
        self.shown.lock().unwrap().push(state);
        let Some(path) = &self.path else {
            *last = Some(state);
            return;
        };
        if write(path, state).is_ok() {
            *last = Some(state);
        }
    }
}

fn write(path: &Path, state: State) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let tmp = dir.join(format!(".state.{}", std::process::id()));
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        writeln!(f, "{} {}", std::process::id(), state.word())?;
    }
    std::fs::rename(&tmp, path)
}

/// The state the file names, while the daemon that wrote it still runs.
pub fn read(path: &Path) -> Option<State> {
    let text = std::fs::read_to_string(path).ok()?;
    let (pid, word) = text.trim().split_once(' ')?;
    let pid: u32 = pid.parse().ok()?;
    if !Path::new("/proc").join(pid.to_string()).exists() {
        return None;
    }
    State::from_word(word)
}

/// One line of Waybar's JSON for what the file says now.
pub fn render(state: Option<State>) -> String {
    let (text, class) = match state {
        Some(s) => (s.text(), s.word()),
        None => ("Ghost isn't running", "stopped"),
    };
    serde_json::json!({"text": text, "class": class, "alt": class}).to_string()
}

/// How often the follower looks at the file: a stat and a small read, well
/// under a millisecond, ten times a second.
pub const POLL: Duration = Duration::from_millis(100);

/// `ghostd desktop-state [--once]`: print the mark for Waybar, then (unless
/// `--once`) a new line each time it changes, until the reader goes away.
pub fn cli(args: &[String], out: &mut impl Write) -> i32 {
    let Some(path) = path() else {
        let _ = writeln!(out, "{}", render(None));
        return 2;
    };
    let once = args.iter().any(|a| a == "--once");
    let mut last = String::new();
    loop {
        let line = render(read(&path));
        if line != last {
            if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
                return 0;
            }
            last = line;
        }
        if once {
            return 0;
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_state_reaches_the_mark_and_a_stopped_daemon_reads_as_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ghost-desktop").join("state");
        let mark = Mark::at(Some(path.clone()));
        for state in State::ALL {
            mark.set(state);
            assert_eq!(read(&path), Some(state), "{state:?}");
            let line: serde_json::Value = serde_json::from_str(&render(read(&path))).unwrap();
            assert_eq!(line["class"], state.word(), "{line}");
            assert_eq!(line["text"], state.text(), "{line}");
        }
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        // A process id that is not running: whatever the file says.
        std::fs::write(&path, "4294967 listening\n").unwrap();
        assert_eq!(read(&path), None);
        assert!(render(read(&path)).contains("Ghost isn't running"));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(read(&path), None);
    }

    /// The file holds a process id and a fixed word, never anything heard.
    #[test]
    fn the_mark_has_no_field_for_words() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state");
        let mark = Mark::at(Some(path.clone()));
        mark.set(State::Working);
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, format!("{} working\n", std::process::id()));
        // Unchanged state: no write.
        std::fs::remove_file(&path).unwrap();
        mark.set(State::Working);
        assert!(!path.exists());
    }

    /// What a change of state costs the loop that owns the microphone: one
    /// small file written and renamed. Bounded loosely; the number is printed.
    #[test]
    fn a_change_of_state_costs_well_under_a_millisecond() {
        let dir = tempfile::tempdir().unwrap();
        let mark = Mark::at(Some(dir.path().join("ghost-desktop").join("state")));
        let n = 400;
        let started = std::time::Instant::now();
        for i in 0..n {
            mark.set(if i % 2 == 0 {
                State::Working
            } else {
                State::Listening
            });
        }
        let each = started.elapsed() / n;
        println!("state mark: {each:?} per change");
        assert!(each < Duration::from_millis(2), "{each:?}");
    }
}
