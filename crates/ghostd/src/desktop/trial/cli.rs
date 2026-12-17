//! `ghostd desktop-trace on|off|status|clear|show`: the operator's switch and
//! reader for the trial trace. Files only: the running daemon follows the
//! switch at the next request, and nothing here talks to the control API.

use std::io::Write;
use std::path::Path;

use chrono::Utc;

use super::show::{self, Filter};
use super::{
    DEFAULT_MAX_MB, SessionId, Switch, clear, read_current, read_switch, remove_switch,
    write_switch,
};

pub const USAGE: &str = "usage: ghostd desktop-trace on [--max-mb N] | off | status | clear | show [--last N] [--flagged] [--failed] [--json]";

/// A Ghost Desktop session is running: its supervisor's control socket.
fn session_running() -> bool {
    use std::os::unix::fs::FileTypeExt;
    std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|d| {
        std::fs::metadata(Path::new(&d).join("ghost-session-control.sock"))
            .is_ok_and(|m| m.file_type().is_socket())
    })
}

/// `ghostd desktop-trace`, with the folder from the environment. Its own
/// messages only: never a word the trace keeps.
pub fn main(args: &[String]) -> i32 {
    let (mut out, mut err) = (std::io::stdout(), std::io::stderr());
    match super::root() {
        Some(root) => cli(args, &root, &mut out, &mut err),
        None => {
            let _ = writeln!(err, "no home folder: set HOME or XDG_STATE_HOME");
            2
        }
    }
}

pub fn cli(args: &[String], root: &Path, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    run(args, root, session_running(), out, err)
}

pub(super) fn run(
    args: &[String],
    root: &Path,
    running: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("on") => {
            let mut max_mb = DEFAULT_MAX_MB;
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                match (a.as_str(), it.next().and_then(|v| v.parse::<u64>().ok())) {
                    ("--max-mb", Some(v)) if v >= 16 => max_mb = v,
                    _ => {
                        let _ = writeln!(
                            err,
                            "{USAGE}\n--max-mb takes a number of megabytes, 16 or more"
                        );
                        return 2;
                    }
                }
            }
            let switch = Switch {
                on_at: Utc::now(),
                max_mb,
            };
            if let Err(e) = write_switch(root, &switch) {
                let _ = writeln!(err, "could not write {}: {e}", root.display());
                return 1;
            }
            let _ = writeln!(
                out,
                "The desktop trace is on. Ghost keeps a record of each spoken request in this Ghost Desktop session, with pictures of the screen, in {} (only on this computer, at most {max_mb} MB, the oldest requests dropped first).\nIt stays on until you run `ghostd desktop-trace off` or the session ends; a new session starts with it off.\nSay \"Ghost, that was wrong\" to mark the request before it.",
                root.display()
            );
            if !running {
                let _ = writeln!(
                    out,
                    "No Ghost Desktop session is running now: the next session starts with the trace off."
                );
            }
            0
        }
        Some("off") => {
            remove_switch(root);
            let _ = writeln!(
                out,
                "The desktop trace is off. What it kept stays in {} until `ghostd desktop-trace clear`.",
                root.display()
            );
            0
        }
        Some("status") => {
            match read_switch(root) {
                Some(s) => {
                    let live =
                        read_current(root).is_some_and(|c| SessionId::alive(c.pid, c.start_ticks));
                    let _ = writeln!(
                        out,
                        "on since {} (at most {} MB){}",
                        s.on_at
                            .with_timezone(&chrono::Local)
                            .format("%H:%M %Y-%m-%d"),
                        s.max_mb,
                        if live {
                            ", recording this session"
                        } else if running {
                            "; it starts recording at the next request"
                        } else {
                            "; no Ghost Desktop session is running, and a new one starts with it off"
                        }
                    );
                }
                None => {
                    let _ = writeln!(out, "off");
                }
            }
            let sessions = show::sessions(root);
            let requests: usize = sessions.iter().map(|d| show::records(d).len()).sum();
            let _ = writeln!(
                out,
                "{requests} requests kept in {} sessions under {}",
                sessions.len(),
                root.display()
            );
            0
        }
        Some("clear") => match clear(root) {
            Ok(()) => {
                let _ = writeln!(
                    out,
                    "Removed everything the desktop trace kept, and turned it off: {}",
                    root.display()
                );
                0
            }
            Err(e) => {
                let _ = writeln!(err, "could not remove {}: {e}", root.display());
                1
            }
        },
        Some("show") => {
            let mut filter = Filter {
                last: 10,
                flagged: false,
                failed: false,
            };
            let mut json = false;
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--flagged" => filter.flagged = true,
                    "--failed" => filter.failed = true,
                    "--json" => json = true,
                    "--last" => match it.next().and_then(|v| v.parse().ok()) {
                        Some(n) => filter.last = n,
                        None => {
                            let _ = writeln!(err, "{USAGE}");
                            return 2;
                        }
                    },
                    _ => {
                        let _ = writeln!(err, "{USAGE}");
                        return 2;
                    }
                }
            }
            let chosen = show::select(root, &filter);
            if chosen.is_empty() {
                let _ = writeln!(
                    out,
                    "No requests kept{}.",
                    if read_switch(root).is_none() {
                        " (the desktop trace is off: `ghostd desktop-trace on`)"
                    } else {
                        ""
                    }
                );
                return 0;
            }
            for (dir, r) in chosen {
                if json {
                    let mut r = r;
                    r["session"] = serde_json::Value::String(dir.display().to_string());
                    r["verdict"] = serde_json::json!({
                        "stage": show::verdict(&r).stage,
                        "kind": show::verdict(&r).kind,
                        "why": show::verdict(&r).why,
                    });
                    let _ = writeln!(out, "{r}");
                } else {
                    let _ = writeln!(out, "{}", show::block(&dir, &r));
                }
            }
            0
        }
        _ => {
            let _ = writeln!(err, "{USAGE}");
            2
        }
    }
}
