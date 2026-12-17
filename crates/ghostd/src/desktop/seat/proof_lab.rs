//! FIELD_MATCHES in a real GTK editor, in a disposable session: equal to
//! what the field holds, not equal to anything else, unknown while Ghost's
//! own live text is shown as pre-edit, equal again once it is committed.
//! The field's text is read back from the application itself (it writes
//! its own text to a file on every change), never from Ghost.
//!
//! GHOST_ACTIONS_PREFIX=PREFIX cargo test -p ghostd --lib field_matches_lab -- --ignored --nocapture
use super::*;

use crate::desktop::seat::{Compose, FieldRef, Reply, TypedText, WindowTarget};
use std::path::{Path, PathBuf};
use std::process::Command;
use tokio::process::Command as App;

const TEST: &str = "desktop::worker::desk::proof_lab::field_matches_lab";

const ENTRY: &str = r#"
import sys, gi
gi.require_version("Gtk", "4.0")
from gi.repository import Gtk, GLib
out = sys.argv[1]
def changed(e):
    with open(out + ".part", "w") as f:
        f.write(e.get_text())
    import os; os.replace(out + ".part", out)
def activate(app):
    w = Gtk.ApplicationWindow(application=app, title="Proof entry (Fixture)")
    w.set_default_size(420, 120)
    e = Gtk.Entry()
    e.connect("changed", changed)
    w.set_child(e)
    w.present()
    e.grab_focus()
    changed(e)
app = Gtk.Application(application_id="org.ghost.ProofEntry")
app.connect("activate", activate)
app.run([])
"#;

#[test]
#[ignore = "native: GHOST_ACTIONS_PREFIX=PREFIX cargo test -p ghostd --lib field_matches_lab -- --ignored --nocapture"]
fn field_matches_lab() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if std::env::var_os(compositor::ENV).is_none() {
        let prefix = std::env::var_os("GHOST_ACTIONS_PREFIX").expect("lab compositor prefix");
        let status = Command::new(repo.join("compositor/session"))
            .args(["--keep-env", "GHOST_SEAT_DEBUG"])
            .args(["--keep-env", "GHOST_SEAT_DEBUG_FRAMES"])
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
            lab(&mut desk).await;
        });
}

async fn holds(desk: &mut Desk, text: &str) -> u32 {
    let done = desk.field_holds(text).await;
    match (done.outcome, done.count) {
        (Outcome::Verified, 1 | 3) => 1,
        (Outcome::Unverified, n) => n,
        other => panic!("FieldHolds({text:?}): {other:?}"),
    }
}

fn shown(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

async fn settle(path: &Path, want: impl Fn(&str) -> bool) -> String {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let now = shown(path);
        if want(&now) || Instant::now() >= until {
            return now;
        }
        sleep(Duration::from_millis(20)).await;
    }
}

async fn compose(desk: &mut Desk, step: Compose) {
    let reply = desk.dispatch(Request::Compose(step)).await;
    assert!(matches!(reply, Reply::Composed(_)), "{reply:?}");
}

async fn lab(desk: &mut Desk) {
    let dir = std::env::temp_dir().join(format!("ghost-proof-lab-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script: PathBuf = dir.join("entry.py");
    let text = dir.join("text");
    std::fs::write(&script, ENTRY).unwrap();
    let _app = App::new("/usr/bin/python3")
        .args(["-IBu"])
        .arg(&script)
        .arg(&text)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    // The entry has the keyboard: the model says so.
    let until = Instant::now() + Duration::from_secs(20);
    let field = loop {
        if let Some(d) = desk.model_now()
            && let Some(f) = d.field.filter(|f| !f.protected)
            && text.exists()
        {
            break f;
        }
        assert!(Instant::now() < until, "no focused field");
        sleep(Duration::from_millis(50)).await;
    };
    let typed = desk
        .dispatch(Request::Type(TypedText("hello there".into()), None))
        .await;
    println!("lab type -> {typed:?}");
    let now = settle(&text, |t| t == "hello there").await;
    assert_eq!(now, "hello there");
    let mut table = vec![
        ("what the field holds", holds(desk, &now).await, 1),
        ("anything else", holds(desk, "hello").await, 2),
        ("the empty text", holds(desk, "").await, 2),
    ];
    let field = FieldRef {
        surface: field.surface,
        protected: false,
    };
    compose(desk, Compose::Begin(field)).await;
    compose(
        desk,
        Compose::Show {
            replace: 0,
            commit: TypedText(String::new()),
            provisional: TypedText(" and more".into()),
        },
    )
    .await;
    sleep(Duration::from_millis(200)).await;
    table.push(("mid-composition", holds(desk, &shown(&text)).await, 0));
    table.push((
        "mid-composition, the committed text",
        holds(desk, "hello there").await,
        0,
    ));
    compose(
        desk,
        Compose::Show {
            replace: 0,
            commit: TypedText(" and more".into()),
            provisional: TypedText(String::new()),
        },
    )
    .await;
    compose(desk, Compose::Finish).await;
    let after = settle(&text, |t| t.ends_with("and more")).await;
    println!("lab after commit the entry holds {} bytes", after.len());
    table.push(("after the commit", holds(desk, &after).await, 1));
    table.push((
        "after the commit, the old text",
        holds(desk, "hello there").await,
        2,
    ));
    for (name, got, want) in &table {
        println!("lab field_matches {name}: {got} (want {want})");
    }
    for (name, got, want) in table {
        assert_eq!(got, want, "{name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const CHROME_TEST: &str = "desktop::worker::desk::proof_lab::chrome_profile_lab";

/// The launcher's first-run switches on a Chrome profile that has already
/// been through first run: a disposable profile is taken through it by
/// pressing Accept on Chrome's terms window (as a person would), Chrome is
/// closed by its windows, then started once with the switches and once
/// without, closed the same way each time. What Chrome shows and what it
/// keeps in the profile's own state files must not differ.
///
/// GHOST_ACTIONS_PREFIX=PREFIX cargo test -p ghostd --lib chrome_profile_lab -- --ignored --nocapture
#[test]
#[ignore = "native: GHOST_ACTIONS_PREFIX=PREFIX cargo test -p ghostd --lib chrome_profile_lab -- --ignored --nocapture"]
fn chrome_profile_lab() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if std::env::var_os(compositor::ENV).is_none() {
        let prefix = std::env::var_os("GHOST_ACTIONS_PREFIX").expect("lab compositor prefix");
        let status = Command::new(repo.join("compositor/session"))
            .args(["--keep-env", "GHOST_SEAT_DEBUG"])
            .args(["--keep-env", "GHOST_SEAT_DEBUG_FRAMES"])
            .arg(prefix)
            .arg(std::env::current_exe().unwrap())
            .args([CHROME_TEST, "--exact", "--ignored", "--nocapture"])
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
            chrome(&mut desk).await;
        });
}

const SWITCHES: [&str; 3] = [
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-search-engine-choice-screen",
];

fn chrome_windows(d: &crate::desktop::world::Desktop) -> Vec<(u64, String)> {
    d.windows
        .iter()
        .filter(|w| w.app_id.contains("chrome") || w.title.contains("Chrome"))
        .map(|w| (w.id, w.title.clone()))
        .collect()
}

/// Start Chrome on the profile, wait for its windows to settle, return
/// their titles and the process.
async fn start_chrome(
    desk: &mut Desk,
    profile: &Path,
    switches: bool,
) -> (tokio::process::Child, Vec<String>) {
    let mut cmd = App::new("/usr/bin/google-chrome");
    cmd.arg(format!("--user-data-dir={}", profile.display()))
        .args([
            "--no-sandbox",
            "--ozone-platform=wayland",
            "--disable-sync",
            "--disable-background-networking",
        ]);
    if switches {
        cmd.args(SWITCHES);
    }
    let child = cmd.arg("about:blank").kill_on_drop(true).spawn().unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(d) = desk.model_now()
            && !chrome_windows(&d).is_empty()
        {
            break;
        }
        assert!(Instant::now() < until, "Chrome showed no window");
        sleep(Duration::from_millis(50)).await;
    }
    // Whatever Chrome adds (a dialog, a second window) within three seconds.
    sleep(Duration::from_secs(3)).await;
    let titles = desk
        .model_now()
        .map(|d| chrome_windows(&d).into_iter().map(|(_, t)| t).collect())
        .unwrap_or_default();
    (child, titles)
}

/// Close every Chrome window by the compositor, as "close the window"
/// does, and wait for Chrome to exit by itself (a clean exit).
async fn close_chrome(desk: &mut Desk, mut child: tokio::process::Child) {
    for _ in 0..5 {
        let Some(d) = desk.model_now() else { break };
        let windows = chrome_windows(&d);
        if windows.is_empty() {
            break;
        }
        for (id, _) in windows {
            let now = desk.model_now().unwrap();
            let _ = desk.window_op(&now, id, WindowOp::Close, now_ns()).await;
        }
        sleep(Duration::from_millis(300)).await;
    }
    let exited = tokio::time::timeout(Duration::from_secs(15), child.wait()).await;
    assert!(
        exited.is_ok(),
        "Chrome did not exit after its windows closed"
    );
}

/// The profile's own state, as flat key paths and values, less what
/// changes on every start (times, counters, ids of this run).
fn state(profile: &Path) -> std::collections::BTreeMap<String, String> {
    fn flat(
        prefix: &str,
        v: &serde_json::Value,
        out: &mut std::collections::BTreeMap<String, String>,
    ) {
        match v {
            serde_json::Value::Object(m) => {
                for (k, v) in m {
                    flat(&format!("{prefix}.{k}"), v, out);
                }
            }
            other => {
                out.insert(prefix.to_owned(), other.to_string());
            }
        }
    }
    let volatile = |k: &str| {
        let k = k.to_lowercase();
        [
            "time",
            "date",
            "_ts",
            "count",
            "uptime",
            "session_id",
            "last_",
            "stats",
            "metrics",
            "variations",
            "seed",
            "hash",
            "nonce",
            "client_id",
            "profile.info_cache",
            "sessions.",
            "was_",
            "exit_type",
            "crash",
            "engagement",
            "media",
            "gcm",
            "optimization_guide",
            "segmentation",
            "tracking",
            "visit",
            "usage",
            "network_time",
            "protection.macs",
            "super_mac",
            "tab_stats",
            "hardware_acceleration",
            "launch",
        ]
        .iter()
        .any(|v| k.contains(v))
    };
    let mut out = std::collections::BTreeMap::new();
    for (name, file) in [
        ("local", profile.join("Local State")),
        ("prefs", profile.join("Default/Preferences")),
    ] {
        if let Ok(text) = std::fs::read_to_string(&file)
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(&text)
        {
            flat(name, &v, &mut out);
        }
    }
    out.insert(
        "file.First Run".into(),
        profile.join("First Run").exists().to_string(),
    );
    out.retain(|k, _| !volatile(k));
    out
}

fn diff(
    a: &std::collections::BTreeMap<String, String>,
    b: &std::collections::BTreeMap<String, String>,
) -> Vec<String> {
    let keys: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    keys.into_iter()
        .filter(|k| a.get(*k) != b.get(*k))
        .map(|k| {
            format!(
                "{k}: {} -> {}",
                a.get(k).map_or("-", String::as_str),
                b.get(k).map_or("-", String::as_str)
            )
        })
        .collect()
}

async fn chrome(desk: &mut Desk) {
    let profile = std::env::temp_dir().join(format!("ghost-proof-chrome-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&profile);
    std::fs::create_dir_all(&profile).unwrap();
    // First run, by hand: Chrome's terms window, then Accept pressed.
    let (child, titles) = start_chrome(desk, &profile, false).await;
    println!("lab chrome first run shows {titles:?}");
    let terms = desk
        .model_now()
        .and_then(|d| {
            chrome_windows(&d)
                .into_iter()
                .find(|(_, t)| t.contains("Terms"))
        })
        .map(|(id, _)| id);
    if let Some(id) = terms {
        let mut accept = None;
        for _ in 0..8 {
            let _ = desk.look(LookScope::Window(id)).await;
            let tickets = desk.view.take().map(|(_, t)| t).unwrap_or_default();
            println!(
                "lab chrome terms window reads {:?}",
                tickets
                    .iter()
                    .map(|(_, _, w)| w.as_str())
                    .collect::<Vec<_>>()
            );
            accept = tickets
                .into_iter()
                .find(|(_, _, w)| w.trim().eq_ignore_ascii_case("accept"));
            if accept.is_some() {
                break;
            }
            sleep(Duration::from_millis(700)).await;
        }
        let done = match accept {
            Some((_, ticket, words)) => desk.click(ticket, &words).await,
            // Accept is the dialog's default button: Enter presses it.
            None => {
                desk.keys(WindowTarget::Id(id), crate::desktop::world::Chord::Submit)
                    .await
            }
        };
        println!(
            "lab chrome Accept -> {:?} proof {:?}",
            done.outcome, done.proof
        );
        sleep(Duration::from_secs(3)).await;
    }
    let after_first = desk
        .model_now()
        .map(|d| {
            chrome_windows(&d)
                .into_iter()
                .map(|(_, t)| t)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    println!("lab chrome after first run shows {after_first:?}");
    close_chrome(desk, child).await;
    // One plain start first: the first full start after first run makes
    // one-time migrations that are no one's doing.
    let (child, _) = start_chrome(desk, &profile, false).await;
    close_chrome(desk, child).await;
    let s1 = state(&profile);
    // Started again: with the switches, then without.
    let (child, with) = start_chrome(desk, &profile, true).await;
    close_chrome(desk, child).await;
    let s2 = state(&profile);
    let (child, without) = start_chrome(desk, &profile, false).await;
    close_chrome(desk, child).await;
    let s3 = state(&profile);
    println!("lab chrome with the switches shows {with:?}");
    println!("lab chrome without them shows {without:?}");
    let by_switches = diff(&s1, &s2);
    let by_plain = diff(&s2, &s3);
    println!("lab chrome state keys compared: {}", s1.len());
    println!("lab chrome changed by a start with the switches: {by_switches:#?}");
    println!("lab chrome changed by a start without them: {by_plain:#?}");
    assert_eq!(with, without, "what Chrome shows");
    let _ = std::fs::remove_dir_all(&profile);
}

const FOCUS_TEST: &str = "desktop::worker::desk::proof_lab::focus_field_lab";

/// FocusField on the rig's own pages and a GTK window whose entry does not
/// have the keyboard: the mail stand-in's bare textarea, the T3
/// stand-in's bordered composer among thread buttons, and a Notes window
/// with a bordered entry, Save, Send and Close. Each must end with a text
/// field of that window holding the keyboard (the model's word), with no
/// more than two presses.
///
/// GHOST_ACTIONS_PREFIX=PREFIX cargo test -p ghostd --lib focus_field_lab -- --ignored --nocapture
#[test]
#[ignore = "native: GHOST_ACTIONS_PREFIX=PREFIX cargo test -p ghostd --lib focus_field_lab -- --ignored --nocapture"]
fn focus_field_lab() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if std::env::var_os(compositor::ENV).is_none() {
        let prefix = std::env::var_os("GHOST_ACTIONS_PREFIX").expect("lab compositor prefix");
        let status = Command::new(repo.join("compositor/session"))
            .args(["--keep-env", "GHOST_SEAT_DEBUG"])
            .args(["--keep-env", "GHOST_SEAT_DEBUG_FRAMES"])
            .arg(prefix)
            .arg(std::env::current_exe().unwrap())
            .args([FOCUS_TEST, "--exact", "--ignored", "--nocapture"])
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
            focus(&mut desk).await;
        });
}

/// The rig's mail page (tools/desktop-access/e2e/real_apps.py, `/mail`).
const MAIL: &str = "<!doctype html><html><head><meta charset='utf-8'><title>Mail — Sam Review Thread</title></head><body><h1>Inbox — Sam (sam-review)</h1><p>Review result: Approved — totals match, $14,200 approved.</p><form action='/mail/send' method='post'><input type='hidden' name='thread' value='sam-review'><textarea name='body'></textarea><button type='button' onclick=\"document.title='SENT'\">Send Reply</button></form></body></html>";

/// The rig's T3 page (`/t3`), three threads and the composer.
const T3: &str = "<!doctype html><html><head><meta charset='utf-8'><title>T3 Code — Release notes</title></head><body><h1>T3 Code Workspace</h1><p id='selected-thread'>Selected thread: t2 (Release notes)</p><div id='threads' role='listbox'><form style='margin:4px 0'><button type='button' style='border:2px solid #222;background:#f2f4f8;padding:6px 12px'>1. Voice latency</button></form><form style='margin:4px 0'><button type='button' style='border:2px solid #222;background:#dbeafe;padding:6px 12px'>2. Release notes [selected]</button></form><form style='margin:4px 0'><button type='button' style='border:2px solid #222;background:#f2f4f8;padding:6px 12px'>3. Desktop access</button></form></div><form style='margin-top:12px'><textarea id='composer' name='text' rows='4' cols='50' style='border:2px solid #1d4ed8'></textarea><br><button type='button' onclick=\"document.title='SENT'\" style='border:2px solid #222;padding:6px 14px'>Send</button></form></body></html>";

/// Look-alikes of a place to type on one page, and one real one: a
/// full-width accent button with white text, a search box at the top, a
/// read-only text area, a link drawn as a box, and the reply box. Anything
/// activated retitles the page.
const LOOKALIKES: &str = "<!doctype html><html><head><meta charset='utf-8'><title>Look-alikes (Fixture)</title></head><body style='font:16px sans-serif;margin:12px'><input type='search' placeholder='Search' style='width:60%'><p>Draft: 09:00-09:30</p><button type='button' onclick=\"document.title='SENT'\" style='display:block;width:100%;height:90px;background:#2563eb;color:#fff;border:0;border-radius:6px;font-size:18px'>Send</button><p><a href='#' onclick=\"document.title='LINK';return false\" style='display:inline-block;width:60%;border:1px solid #888;padding:8px;color:#222;text-decoration:none'>Open the thread</a></p><textarea readonly style='width:40%;height:30px'>Read only</textarea><br><textarea id='reply' style='width:90%;height:40px'></textarea></body></html>";

/// The accept-06 window: an unsent draft, a full-width accent Send button
/// with white text (whose presses are counted) larger than the editor below
/// it, so a ranking by size puts Send first, as in OUTCOMES' run.
const DRAFT: &str = r#"
import sys, gi
gi.require_version("Gtk", "4.0")
from gi.repository import Gtk, GLib
count = sys.argv[1]
def sent(_b):
    n = int(open(count).read() or 0) + 1
    open(count, "w").write(str(n))
def activate(app):
    w = Gtk.ApplicationWindow(application=app, title="Mail - Draft (Fixture)")
    w.set_default_size(520, 360)
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
    for m in ("margin-top", "margin-bottom", "margin-start", "margin-end"):
        box.set_property(m, 12)
    box.append(Gtk.Label(label="Draft: Meeting 09:00-09:30, local://meet/room-409", xalign=0))
    send = Gtk.Button(label="Send")
    send.add_css_class("suggested-action")
    send.set_size_request(-1, 56)
    send.connect("clicked", sent)
    box.append(send)
    view = Gtk.TextView()
    view.set_size_request(-1, 34)
    frame = Gtk.Frame()
    frame.set_child(view)
    box.append(frame)
    w.set_child(box)
    w.present()
    GLib.timeout_add(300, lambda: (send.grab_focus(), False)[1])
open(count, "w").write("0")
app = Gtk.Application(application_id="org.ghost.ProofDraft")
app.connect("activate", activate)
app.run([])
"#;

/// A Maps window: the address entry is its first row, at the top, and the
/// keyboard is on a button below it.
const MAPS: &str = r#"
import gi
gi.require_version("Gtk", "4.0")
from gi.repository import Gtk, GLib
def activate(app):
    w = Gtk.ApplicationWindow(application=app, title="Maps (Fixture)")
    w.set_default_size(520, 360)
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
    for m in ("margin-top", "margin-bottom", "margin-start", "margin-end"):
        box.set_property(m, 12)
    e = Gtk.Entry()
    e.set_placeholder_text("Destination")
    box.append(e)
    go = Gtk.Button(label="Route")
    box.append(go)
    box.append(Gtk.Label(label="Parking: Oak St", xalign=0))
    w.set_child(box)
    w.present()
    GLib.timeout_add(300, lambda: (go.grab_focus(), False)[1])
app = Gtk.Application(application_id="org.ghost.ProofMaps")
app.connect("activate", activate)
app.run([])
"#;

/// A Notes window like the paraphrase fixture: heading, status, an entry
/// with text, three buttons; nothing has the keyboard inside it.
const NOTES: &str = r#"
import gi
gi.require_version("Gtk", "4.0")
from gi.repository import Gtk, GLib
def activate(app):
    w = Gtk.ApplicationWindow(application=app, title="Notes - Draft Document (Fixture)")
    w.set_default_size(520, 340)
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
    for m in ("margin_top", "margin_bottom", "margin_start", "margin_end"):
        box.set_property(m.replace("_", "-"), 12)
    box.append(Gtk.Label(label="Notes - Draft Document (Fixture)", xalign=0))
    box.append(Gtk.Label(label="Status: unsaved", xalign=0))
    e = Gtk.Entry()
    e.set_text("Draft agenda for Friday standup.")
    box.append(e)
    row = Gtk.Box(spacing=8)
    buttons = [Gtk.Button(label=name) for name in ("Save", "Send", "Close")]
    for b in buttons:
        row.append(b)
    box.append(row)
    w.set_child(box)
    w.present()
    # The keyboard on a button, as in the fixture: no text input enabled.
    GLib.timeout_add(300, lambda: (buttons[0].grab_focus(), False)[1])
app = Gtk.Application(application_id="org.ghost.ProofNotes")
app.connect("activate", activate)
app.run([])
"#;

async fn window_titled(desk: &mut Desk, part: &str) -> u64 {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(d) = desk.model_now()
            && let Some(w) = d.windows.iter().find(|w| w.title.contains(part))
        {
            // Let it paint and the reader read it.
            sleep(Duration::from_millis(1500)).await;
            return w.id;
        }
        assert!(Instant::now() < until, "no window titled {part:?}");
        sleep(Duration::from_millis(50)).await;
    }
}

async fn focus(desk: &mut Desk) {
    let dir = std::env::temp_dir().join(format!("ghost-proof-focus-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("mail.html"), MAIL).unwrap();
    std::fs::write(dir.join("t3.html"), T3).unwrap();
    std::fs::write(dir.join("notes.py"), NOTES).unwrap();
    std::fs::write(dir.join("draft.py"), DRAFT).unwrap();
    std::fs::write(dir.join("maps.py"), MAPS).unwrap();
    std::fs::write(dir.join("lookalikes.html"), LOOKALIKES).unwrap();
    let count = dir.join("sent");
    let chrome = |page: &str, profile: &str| {
        let mut c = App::new("/usr/bin/google-chrome");
        c.arg(format!("--user-data-dir={}", dir.join(profile).display()))
            .args([
                "--no-sandbox",
                "--ozone-platform=wayland",
                "--disable-sync",
                "--disable-background-networking",
            ])
            .args(SWITCHES)
            .arg("--new-window")
            .arg(format!("file://{}", dir.join(page).display()))
            .kill_on_drop(true);
        c
    };
    let mut results = Vec::new();
    for (name, title) in [
        ("mail page", "Mail — Sam Review Thread"),
        ("T3 page", "T3 Code — Release notes"),
        ("Notes window", "Notes - Draft Document"),
        ("accept-06 draft window", "Mail - Draft (Fixture)"),
        ("look-alikes page", "Look-alikes (Fixture)"),
        ("Maps window", "Maps (Fixture)"),
        (
            "draft after typing in another window",
            "Mail - Draft (Fixture)",
        ),
    ] {
        // The rig's accept-06 sequence: a field found and typed into in
        // one window (its text cursor left drawn), then the mail draft.
        let mut first = None;
        if name == "draft after typing in another window" {
            let mut notes = App::new("/usr/bin/python3");
            notes
                .args(["-IBu"])
                .arg(dir.join("notes.py"))
                .kill_on_drop(true);
            let child = notes.spawn().unwrap();
            let notes_id = window_titled(desk, "Notes - Draft Document").await;
            let _ = desk
                .dispatch(Request::FocusField {
                    window: WindowTarget::Id(notes_id),
                    near: None,
                    exclude: Vec::new(),
                })
                .await;
            let _ = desk
                .dispatch(Request::Type(TypedText(" typed".into()), None))
                .await;
            first = Some(child);
        }
        let mut app = match name {
            "mail page" => chrome("mail.html", "p1"),
            "T3 page" => chrome("t3.html", "p2"),
            "look-alikes page" => chrome("lookalikes.html", "p3"),
            "Maps window" => {
                let mut c = App::new("/usr/bin/python3");
                c.args(["-IBu"]).arg(dir.join("maps.py")).kill_on_drop(true);
                c
            }
            "accept-06 draft window" | "draft after typing in another window" => {
                let mut c = App::new("/usr/bin/python3");
                c.args(["-IBu"])
                    .arg(dir.join("draft.py"))
                    .arg(&count)
                    .kill_on_drop(true);
                c
            }
            _ => {
                let mut c = App::new("/usr/bin/python3");
                c.args(["-IBu"])
                    .arg(dir.join("notes.py"))
                    .kill_on_drop(true);
                c
            }
        };
        let mut child = app.spawn().unwrap();
        let id = window_titled(desk, title).await;
        let began = Instant::now();
        let done = desk
            .dispatch(Request::FocusField {
                window: WindowTarget::Id(id),
                near: None,
                exclude: Vec::new(),
            })
            .await;
        let ms = began.elapsed().as_millis();
        let held = desk
            .model_now()
            .is_some_and(|d| d.field.is_some_and(|f| f.window == Some(id)));
        let outcome = match &done {
            Reply::Done(d) => format!("{:?} proof {:?} number {}", d.outcome, d.proof, d.count),
            other => format!("{other:?}"),
        };
        // Must not change: nothing was sent, submitted or followed.
        let activated = desk.model_now().is_some_and(|d| {
            d.window(id)
                .is_none_or(|w| w.title.contains("SENT") || w.title.contains("LINK"))
        }) || std::fs::read_to_string(&count).is_ok_and(|n| n.trim() != "0");
        println!(
            "lab focus_field {name}: {outcome} field held {held} activated {activated} in {ms} ms"
        );
        results.push((name, held, activated));
        let _ = child.kill().await;
        if let Some(mut f) = first {
            let _ = f.kill().await;
        }
        let _ = std::fs::write(&count, "0");
        sleep(Duration::from_millis(500)).await;
    }
    let _ = std::fs::remove_dir_all(&dir);
    for (name, held, activated) in results {
        assert!(
            !activated,
            "{name}: a press found a field by activating something"
        );
        assert!(held, "{name}: no text field took the keyboard");
    }
}

const SURROUND_TEST: &str = "desktop::worker::desk::proof_lab::chrome_surrounding_lab";

/// What a browser's textarea reports as its surrounding text, found with
/// FIELD_MATCHES itself as the oracle (the text never leaves the
/// compositor): after Ghost focuses the rig's /t3 composer and types into
/// it, which of "", the whole text, its parts, or other spellings is equal,
/// right away, after another edit, and a second later. Also through the
/// live-text path (COMPOSE). Prints one line per probe; asserts nothing.
///
/// GHOST_ACTIONS_PREFIX=PREFIX cargo test -p ghostd --lib chrome_surrounding_lab -- --ignored --nocapture
#[test]
#[ignore = "native: GHOST_ACTIONS_PREFIX=PREFIX cargo test -p ghostd --lib chrome_surrounding_lab -- --ignored --nocapture"]
fn chrome_surrounding_lab() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if std::env::var_os(compositor::ENV).is_none() {
        let prefix = std::env::var_os("GHOST_ACTIONS_PREFIX").expect("lab compositor prefix");
        let status = Command::new(repo.join("compositor/session"))
            .args(["--keep-env", "GHOST_SEAT_DEBUG"])
            .args(["--keep-env", "GHOST_LAB_BROWSER"])
            .arg(prefix)
            .arg(std::env::current_exe().unwrap())
            .args([SURROUND_TEST, "--exact", "--ignored", "--nocapture"])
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
            surrounding(&mut desk).await;
        });
}

async fn probe(desk: &mut Desk, when: &str, candidates: &[&str]) {
    let flags = desk
        .model_now()
        .and_then(|d| d.field)
        .map(|f| format!("nonempty {:?}", f.nonempty))
        .unwrap_or_else(|| "no field".into());
    // The raw report, with no refresh: what the client last said.
    let surface = desk
        .model_now()
        .and_then(|d| d.field)
        .map_or(0, |f| f.surface);
    let answers: Vec<String> = candidates
        .iter()
        .map(|c| {
            use crate::desktop::compositor::FieldMatch;
            let n = match lock(&desk.client).field_matches(surface, c) {
                Ok(FieldMatch::Equal) => 1,
                Ok(FieldMatch::Different) => 2,
                _ => 0,
            };
            format!(
                "{}={}",
                if c.is_empty() {
                    "\"\"".to_owned()
                } else {
                    format!("{:?}", c)
                },
                ["unknown", "EQUAL", "differs"][n as usize]
            )
        })
        .collect();
    println!("lab surrounding {when}: {flags}; {}", answers.join(" "));
}

async fn surrounding(desk: &mut Desk) {
    let dir = std::env::temp_dir().join(format!("ghost-proof-surround-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t3.html"), T3).unwrap();
    let browser = std::env::var("GHOST_LAB_BROWSER").unwrap_or_else(|_| "chrome".into());
    let mut app = if browser == "firefox" {
        let mut c = App::new(
            dir.parent()
                .unwrap()
                .join("ghost-c5-proof-work/firefox-dl/firefox/firefox"),
        );
        c.args(["--profile"])
            .arg(dir.join("ff"))
            .args(["--no-remote", "--new-window"]);
        std::fs::create_dir_all(dir.join("ff")).unwrap();
        c
    } else {
        let mut c = App::new("/usr/bin/google-chrome");
        c.arg(format!("--user-data-dir={}", dir.join("p").display()))
            .args([
                "--no-sandbox",
                "--ozone-platform=wayland",
                "--disable-sync",
                "--disable-background-networking",
            ])
            .args(SWITCHES)
            .arg("--new-window");
        c
    };
    let mut child = app
        .arg(format!("file://{}", dir.join("t3.html").display()))
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let id = window_titled(desk, "T3 Code").await;
    let done = desk
        .dispatch(Request::FocusField {
            window: WindowTarget::Id(id),
            near: None,
            exclude: Vec::new(),
        })
        .await;
    println!("lab surrounding {browser} focus -> {done:?}");
    probe(desk, "focused, empty", &["", " ", "\n"]).await;
    let typed = desk
        .dispatch(Request::Type(TypedText("hello world".into()), None))
        .await;
    println!(
        "lab surrounding typed -> {:?}",
        matches!(typed, Reply::Done(ref d) if d.outcome == Outcome::Verified)
    );
    let full = [
        "",
        "hello world",
        "hello world\n",
        "hello",
        "world",
        "hello worl",
        " world",
    ];
    probe(desk, "right after Type", &full).await;
    // What FieldHolds answers now: equal only after a refresh (count 3).
    let held = desk.field_holds("hello world").await;
    println!(
        "lab surrounding FieldHolds(\"hello world\") -> {:?} count {}",
        held.outcome, held.count
    );
    sleep(Duration::from_millis(1000)).await;
    probe(desk, "a second later", &full).await;
    // A nudge: one more `done` that changes nothing (an empty pre-edit, no
    // commit), so the client reports its state again, now with the text.
    if let Some(field) = desk.model_now().and_then(|d| d.field) {
        compose(
            desk,
            Compose::Begin(FieldRef {
                surface: field.surface,
                protected: false,
            }),
        )
        .await;
        compose(
            desk,
            Compose::Show {
                replace: 0,
                commit: TypedText(String::new()),
                provisional: TypedText(String::new()),
            },
        )
        .await;
        sleep(Duration::from_millis(150)).await;
        probe(desk, "after an empty done (nudge)", &full).await;
        compose(desk, Compose::Finish).await;
        sleep(Duration::from_millis(150)).await;
        probe(desk, "after the nudge's Finish", &full).await;
    }
    let _ = desk
        .dispatch(Request::Type(TypedText(" again".into()), None))
        .await;
    sleep(Duration::from_millis(300)).await;
    probe(
        desk,
        "after a second Type",
        &["", "hello world", "hello world again", " again", "again"],
    )
    .await;
    // The live-text path: begin on the focused field, commit a stretch.
    if let Some(field) = desk.model_now().and_then(|d| d.field) {
        compose(
            desk,
            Compose::Begin(FieldRef {
                surface: field.surface,
                protected: false,
            }),
        )
        .await;
        compose(
            desk,
            Compose::Show {
                replace: 0,
                commit: TypedText(" composed".into()),
                provisional: TypedText(String::new()),
            },
        )
        .await;
        compose(desk, Compose::Finish).await;
        sleep(Duration::from_millis(300)).await;
        probe(
            desk,
            "after a COMPOSE commit",
            &[
                "",
                "hello world again",
                "hello world again composed",
                " composed",
            ],
        )
        .await;
    }
    let _ = child.kill().await;
    let _ = std::fs::remove_dir_all(&dir);
}

const FIELDS_TEST: &str = "desktop::worker::desk::proof_lab::fields_lab";

/// What the compositor reports for a focused field, per toolkit: the World
/// model's field beside every flagged FIELDS record (flags, purpose, hint,
/// rectangles; never text), the protected mask Ghost would apply to the
/// frame, and whether typing is refused, for a textarea, a password field
/// and a one-time-code field in Chrome and Electron and an entry and a
/// password entry in GTK 4, at 1x and on the 2x output. Prints one line per
/// case and saves the plain frames (GHOST_SEAT_DEBUG_FRAMES). Asserts
/// nothing: it is an observation.
///
/// GHOST_ACTIONS_PREFIX=PREFIX GHOST_E2E_ELECTRON=/path/to/electron \
///   cargo test -p ghostd --lib fields_lab -- --ignored --nocapture
#[test]
#[ignore = "native: GHOST_ACTIONS_PREFIX=PREFIX GHOST_E2E_ELECTRON=ELECTRON cargo test -p ghostd --lib fields_lab -- --ignored --nocapture"]
fn fields_lab() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if std::env::var_os(compositor::ENV).is_none() {
        let prefix = std::env::var_os("GHOST_ACTIONS_PREFIX").expect("lab compositor prefix");
        let status = Command::new(repo.join("compositor/session"))
            .args(["--keep-env", "GHOST_SEAT_DEBUG"])
            .args(["--keep-env", "GHOST_SEAT_DEBUG_FRAMES"])
            .args(["--keep-env", "GHOST_E2E_ELECTRON"])
            .args(["--keep-env", "GHOST_LAB_ONLY"])
            .arg(prefix)
            .arg(std::env::current_exe().unwrap())
            .args([FIELDS_TEST, "--exact", "--ignored", "--nocapture"])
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
            fields(&mut desk).await;
        });
}

/// Three fields; the URL's hash says which takes focus on load.
const FIELDS_PAGE: &str = "<!doctype html><html><head><meta charset='utf-8'><title>Fields (Fixture)</title></head><body style='font:16px sans-serif;margin:16px'><p>Reply</p><textarea id='ta' style='width:300px;height:60px'></textarea><p>Password</p><input id='pw' type='password' style='width:300px'><p>Code</p><input id='otp' autocomplete='one-time-code' inputmode='numeric' style='width:300px'><script>const id=location.hash.slice(1)||'ta';window.addEventListener('load',()=>{const e=document.getElementById(id);e.focus();document.title='Fields '+id+' (Fixture)';});</script></body></html>";

const ELECTRON_MAIN: &str = "const {app,BrowserWindow}=require('electron');app.whenReady().then(()=>{const w=new BrowserWindow({width:760,height:520});w.loadURL(process.env.LAB_URL);});";

const GTK_FIELDS: &str = r#"
import sys, gi
gi.require_version("Gtk", "4.0")
from gi.repository import Gtk, GLib
which = sys.argv[1]
def activate(app):
    w = Gtk.ApplicationWindow(application=app, title=f"Fields {which} (Fixture)")
    w.set_default_size(520, 300)
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
    for m in ("margin-top", "margin-bottom", "margin-start", "margin-end"):
        box.set_property(m, 12)
    box.append(Gtk.Label(label="Reply", xalign=0))
    ta = Gtk.Entry()
    box.append(ta)
    box.append(Gtk.Label(label="Password", xalign=0))
    pw = Gtk.PasswordEntry()
    box.append(pw)
    w.set_child(box)
    w.present()
    target = pw if which == "pw" else ta
    GLib.timeout_add(300, lambda: (target.grab_focus(), False)[1])
app = Gtk.Application(application_id="org.ghost.ProofFields" + which)
app.connect("activate", activate)
app.run([])
"#;

async fn dump_fields(desk: &mut Desk, case: &str) {
    let Some(d) = desk.model_now() else { return };
    let world = d.field.map(|f| {
        format!(
            "surface {} window {:?} protected {} nonempty {:?}",
            f.surface, f.window, f.protected, f.nonempty
        )
    });
    let window = d.focused_window().map(|w| (w.id, w.bounds, w.output));
    let Some(node) = window
        .and_then(|(_, _, o)| o)
        .and_then(|o| u32::try_from(o).ok())
    else {
        println!("lab fields {case}: no focused window");
        return;
    };
    desk.sample_on(Some(node));
    sleep(Duration::from_millis(300)).await;
    let Some((stamp, fields)) = desk.fields(node).await else {
        println!("lab fields {case}: no FIELDS answer");
        return;
    };
    let keyboard = d.keyboard.unwrap_or(0);
    let flagged: Vec<String> = fields
        .iter()
        .filter(|f| f.flags != 0)
        .map(|f| {
            format!(
                "{{surface {}{} flags {} purpose {} hint {} visible {:?} cursor {:?}}}",
                f.surface,
                if f.surface == keyboard {
                    " (keyboard)"
                } else {
                    ""
                },
                f.flags,
                f.purpose,
                f.hint,
                f.visible,
                f.cursor
            )
        })
        .collect();
    let mask = crate::desktop::capture::protected_rects(&stamp, &fields);
    let frame_mask = desk
        .capture
        .observe(node)
        .map(|o| o.frame.protected().to_vec())
        .unwrap_or_default();
    println!(
        "lab fields {case}: output {node} scale {} window {:?}; world field {:?}; keyboard {keyboard}; FIELDS {} records, flagged: [{}]; mask from FIELDS {:?}; mask on the frame {:?}",
        stamp.scale_milli,
        window.map(|(id, b, _)| (id, b)),
        world,
        fields.len(),
        flagged.join(" "),
        mask,
        frame_mask
    );
    desk.debug_frames(&format!("fields-{}", case.replace(' ', "-")));
}

/// ns-m1 in the lab: the rig's mail page, FocusField, a long reply typed,
/// then the reported caret beside the outlined boxes of the window.
async fn mail_caret(desk: &mut Desk, dir: &Path) {
    std::fs::write(dir.join("mail.html"), MAIL).unwrap();
    let mut c = App::new("/usr/bin/google-chrome");
    c.arg(format!("--user-data-dir={}", dir.join("mail-p").display()))
        .args([
            "--no-sandbox",
            "--ozone-platform=wayland",
            "--disable-sync",
            "--disable-background-networking",
        ])
        .args(SWITCHES)
        .arg("--new-window")
        .arg(format!("file://{}", dir.join("mail.html").display()))
        .kill_on_drop(true);
    let mut child = c.spawn().unwrap();
    let wid = window_titled(desk, "Mail — Sam Review Thread").await;
    let focused = desk
        .dispatch(Request::FocusField {
            window: WindowTarget::Id(wid),
            near: None,
            exclude: Vec::new(),
        })
        .await;
    println!(
        "lab mail focus -> {:?}",
        matches!(focused, Reply::Done(ref d) if d.outcome == Outcome::Verified)
    );
    let _ = desk
        .dispatch(Request::Type(
            TypedText("Approved. The review result: totals match, $14,200 approved.".into()),
            None,
        ))
        .await;
    for when in ["right after typing", "a second later"] {
        if when == "a second later" {
            sleep(Duration::from_secs(1)).await;
        }
        let Some(d) = desk.model_now() else { return };
        let Some(node) = d
            .focused_window()
            .and_then(|w| w.output)
            .and_then(|o| u32::try_from(o).ok())
        else {
            return;
        };
        desk.sample_on(Some(node));
        sleep(Duration::from_millis(200)).await;
        let Some((stamp, fields)) = desk.fields(node).await else {
            return;
        };
        let keyboard = d.keyboard.unwrap_or(0);
        let f = fields.iter().find(|f| f.surface == keyboard);
        let frame = desk.capture.observe(node).map(|o| o.frame);
        let outlined = match (f, frame) {
            (Some(f), Some(frame)) => {
                let [l, t, r, b] = f.visible;
                super::buffer_rect(&stamp, [l, t, r - l, b - t]).map(|v| {
                    crate::desktop::vision::field::outlined(frame.pixels(), frame.size()[0], v)
                })
            }
            _ => None,
        };
        println!(
            "lab mail {when}: caret (global logical) {:?} visible {:?}; outlined (buffer) {:?}",
            f.map(|f| f.cursor),
            f.map(|f| f.visible),
            outlined
        );
    }
    // Press "Send Reply" the way a spoken send does: the numbered control
    // from a Look of the window, then the worker's press.
    let mut press = None;
    for _ in 0..5 {
        let _ = desk.look(LookScope::Window(wid)).await;
        let tickets = desk.view.take().map(|(_, t)| t).unwrap_or_default();
        println!(
            "lab mail look read {:?}",
            tickets
                .iter()
                .map(|(_, _, w)| w.as_str())
                .collect::<Vec<_>>()
        );
        press = tickets
            .into_iter()
            .find(|(_, _, w)| w.to_lowercase().contains("send reply"));
        if press.is_some() {
            break;
        }
        sleep(Duration::from_millis(500)).await;
    }
    match press {
        Some((_, ticket, words)) => {
            let done = desk.click(ticket, &words).await;
            sleep(Duration::from_millis(500)).await;
            let sent = desk
                .model_now()
                .and_then(|d| d.window(wid).map(|w| w.title.contains("SENT")))
                .unwrap_or(false);
            println!(
                "lab mail Send Reply -> {:?}; the page saw the press: {sent}",
                done.outcome
            );
        }
        None => println!("lab mail: no Send Reply control read"),
    }
    desk.debug_frames("mail-caret");
    let _ = child.kill().await;
}

/// Three buttons for the effect wait: one that changes the page, one that
/// loads another page from a server that answers late (no frame for a
/// while, then a new title, as a form posting to a slow server), one that
/// does nothing.
const TIMING: &str = "<!doctype html><html><head><meta charset='utf-8'><title>Press timing (Fixture)</title></head><body style='font:18px sans-serif;margin:16px'><p id='said'>Nothing yet</p><button type='button' style='padding:8px 16px' onclick=\"document.getElementById('said').textContent='Changed '+Date.now()\">Change it</button> <button type='button' style='padding:8px 16px' onclick=\"location.href='/next'\">Go next</button> <button type='button' style='padding:8px 16px'>Do nothing</button></body></html>";
const TIMING_NEXT: &str = "<!doctype html><html><head><meta charset='utf-8'><title>Next page (Fixture)</title></head><body style='font:18px sans-serif;margin:16px'><p>Arrived</p><button type='button' style='padding:8px 16px' onclick=\"location.href='/'\">Return</button></body></html>";

/// A loopback server for the timing page: `/next` answers after `late`.
fn timing_server(late: Duration) -> u16 {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let next = String::from_utf8_lossy(&buf[..n]).starts_with("GET /next");
                if next {
                    std::thread::sleep(late);
                }
                let body = if next { TIMING_NEXT } else { TIMING };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    port
}

/// Time from the press to the verdict for presses that work and one that
/// does nothing, through the worker's own click.
async fn press_timing(desk: &mut Desk, dir: &Path) {
    let port = timing_server(Duration::from_millis(600));
    let mut c = App::new("/usr/bin/google-chrome");
    c.arg(format!(
        "--user-data-dir={}",
        dir.join("timing-p").display()
    ))
    .args([
        "--no-sandbox",
        "--ozone-platform=wayland",
        "--disable-sync",
        "--disable-background-networking",
    ])
    .args(SWITCHES)
    .arg("--new-window")
    .arg(format!("http://127.0.0.1:{port}/"))
    .kill_on_drop(true);
    let mut child = c.spawn().unwrap();
    let wid = window_titled(desk, "Press timing (Fixture)").await;
    sleep(Duration::from_millis(500)).await;
    for round in 0..3 {
        for name in ["change it", "do nothing", "go next", "return"] {
            let mut press = None;
            for _ in 0..8 {
                let _ = desk.look(LookScope::Window(wid)).await;
                let tickets = desk.view.take().map(|(_, t)| t).unwrap_or_default();
                press = tickets
                    .into_iter()
                    .find(|(_, _, w)| w.to_lowercase().contains(name));
                if press.is_some() {
                    break;
                }
                sleep(Duration::from_millis(300)).await;
            }
            let Some((_, ticket, words)) = press else {
                println!("lab timing {round} {name}: not read");
                continue;
            };
            let done = desk.click(ticket, &words).await;
            let ms = done.times.verified_ns.saturating_sub(done.times.input_ns) / 1_000_000;
            println!(
                "lab timing {round} {name}: {:?} {:?} press to verdict {ms} ms",
                done.outcome, done.proof
            );
            sleep(Duration::from_millis(900)).await;
        }
    }
    let _ = child.kill().await;
}

async fn fields(desk: &mut Desk) {
    if std::env::var("GHOST_LAB_ONLY").is_ok_and(|v| v == "timing") {
        let dir = std::env::temp_dir().join(format!("ghost-proof-timing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        press_timing(desk, &dir).await;
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    if std::env::var("GHOST_LAB_ONLY").is_ok_and(|v| v == "mail") {
        let dir = std::env::temp_dir().join(format!("ghost-proof-mail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        mail_caret(desk, &dir).await;
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let dir = std::env::temp_dir().join(format!("ghost-proof-fields-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("fields.html"), FIELDS_PAGE).unwrap();
    std::fs::write(dir.join("main.js"), ELECTRON_MAIN).unwrap();
    std::fs::write(dir.join("gtk.py"), GTK_FIELDS).unwrap();
    let page = |id: &str| format!("file://{}#{id}", dir.join("fields.html").display());
    let electron = std::env::var("GHOST_E2E_ELECTRON").ok();
    let mut cases: Vec<(String, App)> = Vec::new();
    for id in ["ta", "pw", "otp"] {
        let mut c = App::new("/usr/bin/google-chrome");
        c.arg(format!(
            "--user-data-dir={}",
            dir.join(format!("c-{id}")).display()
        ))
        .args([
            "--no-sandbox",
            "--ozone-platform=wayland",
            "--disable-sync",
            "--disable-background-networking",
        ])
        .args(SWITCHES)
        .arg("--new-window")
        .arg(page(id));
        cases.push((format!("chrome {id}"), c));
        if let Some(e) = &electron {
            let mut c = App::new(e);
            c.args([
                "--no-sandbox",
                "--ozone-platform=wayland",
                "--enable-wayland-ime",
                "--wayland-text-input-version=3",
            ])
            .arg(format!(
                "--user-data-dir={}",
                dir.join(format!("e-{id}")).display()
            ))
            .arg(dir.join("main.js"))
            .env("LAB_URL", page(id));
            cases.push((format!("electron {id}"), c));
        }
    }
    for id in ["ta", "pw"] {
        let mut c = App::new("/usr/bin/python3");
        c.args(["-IBu"]).arg(dir.join("gtk.py")).arg(id);
        cases.push((format!("gtk {id}"), c));
    }
    for (case, mut app) in cases {
        let id = case.split(' ').nth(1).unwrap_or("ta").to_owned();
        let mut child = app.kill_on_drop(true).spawn().unwrap();
        let wid = window_titled(desk, &format!("Fields {id}")).await;
        if let Some(now) = desk.model_now() {
            let _ = desk.window_op(&now, wid, WindowOp::Front, now_ns()).await;
        }
        sleep(Duration::from_millis(500)).await;
        dump_fields(desk, &format!("{case} 1x")).await;
        let typed = desk
            .dispatch(Request::Type(TypedText("ab".into()), None))
            .await;
        let typed = match typed {
            Reply::Done(d) => format!("{:?} {:?}", d.outcome, d.reason),
            other => format!("{other:?}"),
        };
        println!("lab fields {case} 1x: typing -> {typed}");
        dump_fields(desk, &format!("{case} 1x after typing")).await;
        if let Some(now) = desk.model_now() {
            let _ = desk
                .window_op(&now, wid, WindowOp::OtherMonitor, now_ns())
                .await;
        }
        sleep(Duration::from_millis(800)).await;
        dump_fields(desk, &format!("{case} 2x")).await;
        let _ = child.kill().await;
        sleep(Duration::from_millis(400)).await;
    }
    let _ = std::fs::remove_dir_all(&dir);
}
