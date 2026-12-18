//! The trial trace through the real seat worker, in a disposable session: a
//! password field has the keyboard, the trace is on, and a look, a type and
//! the trace's question at a request's end go through `Desk::handle` and
//! the work after each reply. No picture may be kept, every step leaves a
//! withheld marker, the type is refused as protected and the moment is
//! judged protected. Fixture content only.
//!
//! GHOST_ACTIONS_PREFIX=PREFIX cargo test -p ghostd --lib trace_lab -- --ignored --nocapture
use super::*;

use crate::desktop::seat::{Reply, TypedText};
use crate::desktop::trial;
use std::path::Path;
use std::process::Command;
use tokio::process::Command as App;

const TEST: &str = "desktop::worker::desk::trace_lab::trace_keeps_nothing_of_a_password_field";

const PASSWORD: &str = r#"
import gi
gi.require_version("Gtk", "4.0")
from gi.repository import Gtk
def activate(app):
    w = Gtk.ApplicationWindow(application=app, title="Sign in (Fixture)")
    w.set_default_size(420, 140)
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
    box.append(Gtk.Label(label="Password"))
    e = Gtk.PasswordEntry()
    box.append(e)
    w.set_child(box)
    w.present()
    e.grab_focus()
app = Gtk.Application(application_id="org.ghost.TracePassword")
app.connect("activate", activate)
app.run([])
"#;

#[test]
#[ignore = "native: GHOST_ACTIONS_PREFIX=PREFIX cargo test -p ghostd --lib trace_lab -- --ignored --nocapture"]
fn trace_keeps_nothing_of_a_password_field() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if std::env::var_os(compositor::ENV).is_none() {
        let prefix = std::env::var_os("GHOST_ACTIONS_PREFIX").expect("lab compositor prefix");
        let status = Command::new(repo.join("compositor/session"))
            .args(["--keep-env", "GHOST_SEAT_DEBUG"])
            .arg(prefix)
            .arg(std::env::current_exe().unwrap())
            .args([TEST, "--exact", "--ignored", "--nocapture"])
            .status()
            .unwrap();
        assert!(status.success(), "{status}");
        return;
    }
    // The trace's folder in this session, before anything reads it.
    let state = std::env::temp_dir().join(format!("ghost-trace-lab-{}", std::process::id()));
    // SAFETY: before the runtime starts, on the test's only thread of work.
    unsafe { std::env::set_var("XDG_STATE_HOME", &state) };
    let root = trial::root().unwrap();
    let session = trial::SessionId::detect().unwrap();
    trial::write_switch(
        &root,
        &trial::Switch {
            on_at: chrono::Utc::now(),
            max_mb: trial::DEFAULT_MAX_MB,
            session: Some(session.key()),
        },
    )
    .unwrap();
    let mut t = trial::Trial::new(root.clone(), session);
    assert_eq!(t.poll(), trial::Change::TurnedOn);
    let frames = t.session_dir().join(trial::FRAMES);
    let fds = compositor::inherited().expect("private seat");
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut desk = Desk::start(fds).unwrap();
            lab(&mut desk, &frames, &state).await;
        });
    let _ = std::fs::remove_dir_all(&state);
}

fn names(frames: &Path) -> Vec<String> {
    let mut n: Vec<String> = std::fs::read_dir(frames)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    n.sort();
    n
}

async fn lab(desk: &mut Desk, frames: &Path, state: &Path) {
    let script = state.join("password.py");
    std::fs::write(&script, PASSWORD).unwrap();
    let _app = App::new("/usr/bin/python3")
        .args(["-IBu"])
        .arg(&script)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    // The password field has the keyboard: the model says so.
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if desk
            .model_now()
            .and_then(|d| d.field)
            .is_some_and(|f| f.protected)
        {
            break;
        }
        assert!(Instant::now() < until, "no focused password field");
        sleep(Duration::from_millis(50)).await;
    }
    // A look, then its trace work after the reply.
    let look = desk.handle(Request::LookFocused).await;
    assert!(matches!(look, Reply::Look(_)), "{look:?}");
    desk.after_reply().await;
    let after_look = names(frames);
    println!("after the look: {after_look:?}");
    assert!(
        after_look
            .iter()
            .any(|n| n.starts_with("look-") && n.ends_with(trial::WITHHELD)),
        "the look leaves a withheld marker: {after_look:?}"
    );
    // A type: refused as protected, and its moment withheld.
    let typed = desk
        .handle(Request::Type(TypedText("hunter2-lab".into()), None))
        .await;
    match &typed {
        Reply::Done(d) => assert_eq!(
            d.reason,
            Some(crate::desktop::seat::Reason::Protected),
            "{d:?}"
        ),
        other => panic!("{other:?}"),
    }
    desk.after_reply().await;
    // The trace's question at the request's end: protected.
    let moment = desk.handle(Request::TraceMoment).await;
    match &moment {
        Reply::Done(d) => assert_eq!(
            d.reason,
            Some(crate::desktop::seat::Reason::Protected),
            "{d:?}"
        ),
        other => panic!("{other:?}"),
    }
    // Let the encoder finish anything it might have been given.
    sleep(Duration::from_secs(2)).await;
    let all = names(frames);
    println!("at the end: {all:?}");
    assert!(
        all.iter()
            .any(|n| n.starts_with("after-type") && n.ends_with(trial::WITHHELD)),
        "the type leaves a withheld marker: {all:?}"
    );
    assert!(
        !all.iter()
            .any(|n| n.ends_with(".png") || n.ends_with(trial::PENDING)),
        "no picture of a password field: {all:?}"
    );
    println!("trace lab: no picture, every step withheld");
}
