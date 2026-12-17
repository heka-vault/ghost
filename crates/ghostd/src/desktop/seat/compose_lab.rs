//! Live text in real applications (docs/benchmarks/2026-12-17-live-text.md).
//! Runs only as the owner of a disposable Ghost session. A recorded passage
//! of partial words (`ghost-voice` example `live-text-probe`: Kokoro speech
//! read by the real Parakeet stage in real time) is replayed into the seat
//! with its own timing, as the coordinator would send it, into each
//! application's focused field. The field's text is sampled over time from
//! the application's own reports where it has them (the Electron stand-in's
//! log, a page's events) and from screenshots read by Tesseract otherwise;
//! the final text is read back from the application (its log, its saved
//! file, the terminal's input). Fixture text only.
//!
//! GHOST_ACTIONS_PREFIX=PREFIX GHOST_LIVE_TIMELINE=passage.json \
//!   GHOST_LIVE_OUT=DIR GHOST_LIVE_APPS=electron,chrome,firefox,editor,terminal \
//!   GHOST_E2E_ELECTRON=/path/to/electron \
//!   cargo test -p ghostd --lib compose_lab -- --ignored --nocapture
use super::*;

use crate::desktop::seat::{Compose, Composed, FieldRef, Heard, Reply, TypedText};
use crate::desktop::world::{Chord, Desktop};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex as StdMutex;
use tokio::process::{Child, Command as App};

const TEST: &str = "desktop::worker::desk::compose_lab::live_text_in_real_apps";

#[test]
#[ignore = "native: set GHOST_ACTIONS_PREFIX, GHOST_LIVE_TIMELINE and GHOST_LIVE_OUT and use --ignored"]
fn live_text_in_real_apps() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if std::env::var_os(compositor::ENV).is_none() {
        let prefix = std::env::var_os("GHOST_ACTIONS_PREFIX").expect("lab compositor prefix");
        let mut session = Command::new(repo.join("compositor/session"));
        for name in [
            "GHOST_SEAT_DEBUG",
            "GHOST_LIVE_TIMELINE",
            "GHOST_LIVE_OUT",
            "GHOST_LIVE_APPS",
            "GHOST_E2E_ELECTRON",
            "GHOST_LIVE_FIREFOX",
        ] {
            session.args(["--keep-env", name]);
        }
        let status = session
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
            lab(&mut desk, &repo).await;
        });
}

/// One partial-words event of the recorded passage.
struct Event {
    t: f64,
    stable: String,
    uncertain: String,
    last: bool,
}

struct Timeline {
    events: Vec<Event>,
    /// Every word as spoken, with when it ended (seconds from the start).
    spoken: Vec<(String, f64)>,
}

fn timeline() -> Timeline {
    let path = std::env::var("GHOST_LIVE_TIMELINE").expect("GHOST_LIVE_TIMELINE");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let words = |a: &Value| {
        a.as_array()
            .unwrap()
            .iter()
            .map(|w| w.as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let events = v["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| Event {
            t: e["t"].as_f64().unwrap(),
            stable: words(&e["stable"]),
            uncertain: words(&e["uncertain"]),
            last: e["final"].as_bool().unwrap(),
        })
        .collect();
    let spoken = v["segments"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["words"].as_array().unwrap().clone())
        .map(|w| (w[0].as_str().unwrap().to_owned(), w[1].as_f64().unwrap()))
        .collect();
    Timeline { events, spoken }
}

/// The application's own view of its field over time: (seconds from the
/// passage's start, the field's text, the part still being composed).
type Samples = Arc<StdMutex<Vec<(f64, String, String)>>>;

/// What one replay did, Ghost's side: (seconds, committed chars,
/// provisional chars) after each step, and how the passage ended.
struct Replay {
    steps: Vec<(f64, u32, u32)>,
    end: Composed,
    began: Composed,
    start: Instant,
}

async fn replay(
    desk: &mut Desk,
    field: FieldRef,
    tl: &Timeline,
    stop_after: Option<f64>,
) -> Replay {
    let Reply::Composed(began) = desk.dispatch(Request::Compose(Compose::Begin(field))).await
    else {
        panic!("compose reply")
    };
    println!("live: begin -> {began:?}");
    let start = Instant::now();
    let mut steps = Vec::new();
    let mut done = String::new();
    let mut end = began;
    for e in &tl.events {
        if stop_after.is_some_and(|s| e.t > s) {
            // No Finish: the caller stops here.
            return Replay {
                steps,
                end,
                began,
                start,
            };
        }
        tokio::time::sleep_until(start + Duration::from_secs_f64(e.t)).await;
        let heard = if e.last {
            if !done.is_empty() {
                done.push(' ');
            }
            done.push_str(&e.stable);
            Heard {
                stable: TypedText(done.clone()),
                tail: TypedText(String::new()),
                pause: true,
            }
        } else {
            let mut stable = done.clone();
            if !stable.is_empty() && !e.stable.is_empty() {
                stable.push(' ');
            }
            stable.push_str(&e.stable);
            Heard {
                stable: TypedText(stable),
                tail: TypedText(e.uncertain.clone()),
                pause: false,
            }
        };
        let Reply::Composed(c) = desk.dispatch(Request::Compose(Compose::Heard(heard))).await
        else {
            panic!("compose reply")
        };
        steps.push((start.elapsed().as_secs_f64(), c.committed, c.provisional));
        end = c;
        if c.ended {
            println!(
                "live: passage ended at {:.2}s: {c:?}",
                start.elapsed().as_secs_f64()
            );
            return Replay {
                steps,
                end,
                began,
                start,
            };
        }
    }
    let Reply::Composed(c) = desk.dispatch(Request::Compose(Compose::Finish)).await else {
        panic!("compose reply")
    };
    steps.push((start.elapsed().as_secs_f64(), c.committed, c.provisional));
    println!("live: finish -> {c:?}");
    end = if c.ended { c } else { end };
    Replay {
        steps,
        end,
        began,
        start,
    }
}

/// The cleaned passage, as the seat should leave it.
fn expected(tl: &Timeline) -> String {
    let finals: Vec<&str> = tl
        .events
        .iter()
        .filter(|e| e.last)
        .map(|e| e.stable.as_str())
        .collect();
    crate::dictation::cleanup::live(&finals.join(" ")).to_string()
}

fn norm_words(s: &str) -> Vec<String> {
    s.split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// Spoken-to-shown and spoken-to-committed delays, per word of the final
/// text that was spoken (matched in order to the recogniser's own reading).
fn delays(
    tl: &Timeline,
    want: &str,
    samples: &[(f64, String, String)],
    r: &Replay,
) -> (Vec<f64>, Vec<f64>) {
    let final_words = norm_words(want);
    let spoken: Vec<(String, f64)> = tl
        .spoken
        .iter()
        .map(|(w, t)| (norm_words(w).join(""), *t))
        .collect();
    // Each final word's spoken end: the next spoken word that matches it.
    let mut k = 0;
    let mut said = Vec::new();
    for w in &final_words {
        let found = spoken[k..].iter().position(|(s, _)| s == w);
        said.push(found.map(|i| {
            k += i + 1;
            spoken[k - 1].1
        }));
    }
    // Shown: the first sample whose text has this word in place.
    let mut shown = Vec::new();
    for (j, at) in said.iter().enumerate() {
        let Some(at) = at else { continue };
        let first = samples.iter().find(|(_, text, _)| {
            let words = norm_words(text);
            let tail = words.len().saturating_sub(final_words.len());
            // The passage is at the end of what the field shows.
            words.len() > j
                && words[tail..]
                    .iter()
                    .take(j + 1)
                    .eq(final_words[..=j].iter())
                || words.ends_with(&final_words[..=j])
        });
        if let Some((t, _, _)) = first {
            shown.push(t - at);
        }
    }
    // Committed: the seat's step after which the committed text covers it.
    let ends: Vec<usize> = {
        let mut out = Vec::new();
        let mut n = 0;
        for word in want.split(' ') {
            n += word.chars().count();
            out.push(n);
            n += 1;
        }
        out
    };
    let lead = r.began.committed as usize;
    let mut committed = Vec::new();
    for (j, at) in said.iter().enumerate() {
        let (Some(at), Some(end)) = (at, ends.get(j)) else {
            continue;
        };
        if let Some((t, _, _)) = r.steps.iter().find(|(_, c, _)| *c as usize >= end + lead) {
            committed.push(t - at);
        }
    }
    (shown, committed)
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p).round() as usize]
}

async fn until(
    desk: &Desk,
    what: &str,
    limit: Duration,
    ready: impl Fn(&Desktop) -> bool,
) -> Arc<Desktop> {
    let start = Instant::now();
    loop {
        if let Some(d) = desk.live.current()
            && ready(&d)
        {
            return d;
        }
        assert!(start.elapsed() < limit, "{what}: not within {limit:?}");
        sleep(Duration::from_millis(20)).await;
    }
}

fn out_dir() -> PathBuf {
    let out = PathBuf::from(std::env::var_os("GHOST_LIVE_OUT").expect("GHOST_LIVE_OUT"));
    std::fs::create_dir_all(&out).unwrap();
    out
}

/// Screenshots every 400 ms while `running`, named by milliseconds from `start`.
fn screenshots(app: &str, start: Instant, running: Arc<AtomicBool>) -> std::thread::JoinHandle<()> {
    let dir = out_dir().join(format!("{app}-shots"));
    std::fs::create_dir_all(&dir).unwrap();
    std::thread::spawn(move || {
        while running.load(Ordering::Relaxed) {
            let ms = start.elapsed().as_millis();
            let _ = Command::new("grim")
                .arg(dir.join(format!("{ms:06}.png")))
                .status();
            std::thread::sleep(Duration::from_millis(400));
        }
    })
}

/// Tesseract over each screenshot: (seconds, the lines it read).
fn read_shots(app: &str) -> Vec<(f64, String, String)> {
    let dir = out_dir().join(format!("{app}-shots"));
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    names.sort();
    names
        .iter()
        .filter_map(|p| {
            let ms: f64 = p.file_stem()?.to_str()?.parse().ok()?;
            let out = Command::new("tesseract").arg(p).arg("-").output().ok()?;
            let text = String::from_utf8_lossy(&out.stdout).replace('\n', " ");
            Some((ms / 1000.0, text, String::new()))
        })
        .collect()
}

/// A page whose field reports every change to a local listener, served by
/// that listener: (address, samples).
fn page_server(start: Arc<StdMutex<Option<Instant>>>, switch_ms: u32) -> (String, Samples) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}/", listener.local_addr().unwrap());
    let samples: Samples = Arc::default();
    let page = PAGE.replace("SWITCH_MS", &switch_ms.to_string());
    let kept = samples.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut first = String::new();
            if reader.read_line(&mut first).is_err() {
                continue;
            }
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            let mut stream = reader.into_inner();
            if first.starts_with("POST") {
                let at = start
                    .lock()
                    .unwrap()
                    .map_or(-1.0, |s| s.elapsed().as_secs_f64());
                if let Ok(v) = serde_json::from_slice::<Value>(&body) {
                    let value = v["value"].as_str().unwrap_or("").to_owned();
                    let comp = v["comp"].as_str().unwrap_or("").to_owned();
                    let kind = v["kind"].as_str().unwrap_or("").to_owned();
                    kept.lock()
                        .unwrap()
                        .push((at, value, format!("{kind}|{comp}")));
                }
                let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
            } else {
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    page.len(),
                    page
                );
            }
        }
    });
    (addr, samples)
}

const PAGE: &str = r#"<!doctype html><meta charset="utf-8"><title>Live text lab</title>
<style>body{margin:16px;background:#fff}textarea{display:block;width:92vw;height:35vh;font:22px sans-serif;margin-bottom:12px}</style>
<textarea id="a" autofocus></textarea><textarea id="b"></textarea>
<script>
const a=document.getElementById('a'),b=document.getElementById('b');let comp='',n=0;
function log(kind,el){const t=el||a;fetch('/log',{method:'POST',body:JSON.stringify({kind:kind+(t===b?'@b':''),value:t.value,comp,n:++n})});}
for(const t of [a,b]){
t.addEventListener('compositionstart',()=>log('cstart',t));
t.addEventListener('compositionupdate',e=>{comp=e.data;log('cupdate',t)});
t.addEventListener('compositionend',e=>{comp='';log('cend',t)});
t.addEventListener('input',e=>log('input:'+e.inputType,t));}
window.addEventListener('load',()=>{a.focus();log('ready');
if(SWITCH_MS>0)setTimeout(()=>{b.focus();log('switched',b)},SWITCH_MS);});
</script>"#;

/// The Electron stand-in's own log, followed as it grows: (seconds, text,
/// the last input's type and composing flag).
fn follow_log(
    path: PathBuf,
    start: Arc<StdMutex<Option<Instant>>>,
    running: Arc<AtomicBool>,
) -> Samples {
    let samples: Samples = Arc::default();
    let kept = samples.clone();
    std::thread::spawn(move || {
        let mut seen = 0;
        let mut last_input = String::new();
        while running.load(Ordering::Relaxed) {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            for line in text.lines().skip(seen) {
                seen += 1;
                let at = start
                    .lock()
                    .unwrap()
                    .map_or(-1.0, |s| s.elapsed().as_secs_f64());
                let Ok(v) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                match v["kind"].as_str() {
                    Some("input") => {
                        last_input = format!(
                            "{}|{}",
                            v["type"].as_str().unwrap_or(""),
                            v["composing"].as_bool().unwrap_or(false)
                        )
                    }
                    Some("text") => kept.lock().unwrap().push((
                        at,
                        v["text"].as_str().unwrap_or("").to_owned(),
                        last_input.clone(),
                    )),
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    samples
}

/// The focused field once `app` has focus and an editor: (window, field).
async fn focused_field(desk: &Desk, app: &str) -> Option<(u64, FieldRef)> {
    let start = Instant::now();
    let d = loop {
        if let Some(d) = desk.live.current()
            && d.field.is_some_and(|f| !f.protected)
            && d.focused_window().is_some()
        {
            break d;
        }
        if start.elapsed() > Duration::from_secs(40) {
            println!("live: {app}: no focused field within 40 s");
            return None;
        }
        sleep(Duration::from_millis(20)).await;
    };
    let f = d.field.unwrap();
    let w = d.focused_window().unwrap();
    println!("live: {app}: field in {:?} ({:?})", w.app_id, w.title);
    Some((
        w.id,
        FieldRef {
            surface: f.surface,
            protected: f.protected,
        },
    ))
}

struct Row {
    app: &'static str,
    inline: String,
    replaced: String,
    once: String,
    focus: String,
    shown: (f64, f64),
    committed: (f64, f64),
    growth: usize,
}

async fn lab(desk: &mut Desk, repo: &Path) {
    until(desk, "first read", Duration::from_secs(5), |_| true).await;
    let tl = timeline();
    let want = expected(&tl);
    println!("live: expected {want:?}");
    let apps = std::env::var("GHOST_LIVE_APPS")
        .unwrap_or_else(|_| "electron,chrome,firefox,editor,terminal".into());
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let mut rows = Vec::new();
    for app in apps.split(',') {
        if app == "fixture" || app == "unknown" {
            rows.push(noon_case(desk, repo, app).await);
            continue;
        }
        let started: Arc<StdMutex<Option<Instant>>> = Arc::default();
        let running = Arc::new(AtomicBool::new(true));
        let (child, samples, kind): (Child, Option<Samples>, &'static str) = match app {
            "electron" | "electron-stop" => {
                let log = out_dir().join(format!("{app}.jsonl"));
                let _ = std::fs::remove_file(&log);
                let child =
                    App::new(std::env::var("GHOST_E2E_ELECTRON").expect("GHOST_E2E_ELECTRON"))
                        .args([
                            "--no-sandbox",
                            "--ozone-platform=wayland",
                            "--enable-wayland-ime",
                            "--wayland-text-input-version=3",
                        ])
                        .arg(repo.join("tools/desktop-access/electron/main.js"))
                        .env("LAB_PAGE", "threads.html")
                        .env("LAB_WIDTH", "760")
                        .env("LAB_HEIGHT", "540")
                        .env("LAB_LOG", &log)
                        .stdin(std::process::Stdio::piped())
                        .stdout(std::process::Stdio::null())
                        .kill_on_drop(true)
                        .spawn()
                        .unwrap();
                let s = follow_log(log, started.clone(), running.clone());
                (child, Some(s), "electron")
            }
            "chrome" | "chrome-switch" => {
                let switch = if app == "chrome-switch" { 3000 } else { 0 };
                let (addr, s) = page_server(started.clone(), switch);
                let profile = home.join(format!("chrome-{app}"));
                let child = App::new("google-chrome")
                    .args([
                        "--ozone-platform=wayland",
                        "--enable-wayland-ime",
                        "--wayland-text-input-version=3",
                        "--no-first-run",
                        "--no-default-browser-check",
                        "--disable-sync",
                        "--password-store=basic",
                    ])
                    .arg(format!("--user-data-dir={}", profile.display()))
                    .arg(format!("--app={addr}"))
                    .kill_on_drop(true)
                    .spawn()
                    .unwrap();
                (child, Some(s), "chrome")
            }
            "firefox" => {
                let (addr, s) = page_server(started.clone(), 0);
                let profile = home.join("firefox-profile");
                std::fs::create_dir_all(&profile).unwrap();
                std::fs::write(
                    profile.join("user.js"),
                    "user_pref(\"browser.shell.checkDefaultBrowser\", false);\n\
                     user_pref(\"browser.aboutwelcome.enabled\", false);\n\
                     user_pref(\"datareporting.policy.dataSubmissionEnabled\", false);\n\
                     user_pref(\"toolkit.telemetry.reportingpolicy.firstRun\", false);\n\
                     user_pref(\"browser.startup.homepage_override.mstone\", \"ignore\");\n",
                )
                .unwrap();
                let child = App::new(
                    std::env::var("GHOST_LIVE_FIREFOX").unwrap_or_else(|_| "firefox".into()),
                )
                .args(["--new-instance", "--no-remote", "--profile"])
                .arg(&profile)
                .arg(&addr)
                .env("MOZ_ENABLE_WAYLAND", "1")
                .kill_on_drop(true)
                .spawn()
                .unwrap();
                (child, Some(s), "firefox")
            }
            "editor" => {
                let file = home.join("live-note.txt");
                std::fs::write(&file, "").unwrap();
                let child = App::new("gnome-text-editor")
                    .arg("--standalone")
                    .arg(&file)
                    .kill_on_drop(true)
                    .spawn()
                    .unwrap();
                (child, None, "editor")
            }
            "terminal" => {
                let log = out_dir().join("terminal-input.log");
                let _ = std::fs::remove_file(&log);
                let child = App::new("foot")
                    .args(["--app-id", "ghost-lab-term", "/usr/bin/python3", "-IBuc"])
                    .arg(TERMINAL_READER)
                    .arg(&log)
                    .kill_on_drop(true)
                    .spawn()
                    .unwrap();
                (child, None, "terminal")
            }
            other => panic!("unknown app {other}"),
        };
        let Some((window, field)) = focused_field(desk, app).await else {
            running.store(false, Ordering::Relaxed);
            drop(child);
            continue;
        };
        sleep(Duration::from_millis(800)).await;
        let start_hold = Instant::now();
        *started.lock().unwrap() = Some(start_hold);
        let shots = screenshots(app, start_hold, running.clone());
        let switch = app == "chrome-switch";
        // Stop mid-passage: the pre-edit goes, committed text stays. Ghost's
        // Stop reaches the compositor first and revokes the seat, so this
        // variant runs last.
        let stopping = app == "electron-stop";
        let r = replay(desk, field, &tl, stopping.then_some(6.0)).await;
        if stopping {
            desk.stop.signal().unwrap();
            println!(
                "live: {app}: Stop at {:.2}s after {} committed, {} provisional",
                r.start.elapsed().as_secs_f64(),
                r.end.committed,
                r.end.provisional
            );
        }
        sleep(Duration::from_millis(600)).await;
        // A correction of committed text: "Bob." taken back for "Alice.",
        // by surrounding text where the editor has it, else Backspace.
        let mut correction = "not run".to_owned();
        if !r.end.moved && !stopping {
            let _ = desk.dispatch(Request::Compose(Compose::Begin(field))).await;
            let show = |replace: u32, commit: &str| {
                Request::Compose(Compose::Show {
                    replace,
                    commit: TypedText(commit.into()),
                    provisional: TypedText(String::new()),
                })
            };
            let first = desk.dispatch(show(0, " Send it to Bob.")).await;
            sleep(Duration::from_millis(300)).await;
            let second = desk.dispatch(show(5, " Alice.")).await;
            let end = desk.dispatch(Request::Compose(Compose::Finish)).await;
            correction = match (&first, &second) {
                (Reply::Composed(f), Reply::Composed(c)) if !f.ended && !c.ended => {
                    "confirmed".into()
                }
                (_, Reply::Composed(c)) if c.unconfirmed => "unconfirmed".into(),
                _ => "refused".into(),
            };
            println!("live: {app}: correction {correction}: {second:?} {end:?}");
            sleep(Duration::from_millis(500)).await;
        }
        running.store(false, Ordering::Relaxed);
        let _ = shots.join();
        // The final text, from the application.
        let final_text = match kind {
            "editor" => {
                let done = desk
                    .dispatch(Request::Keys {
                        window: seat::WindowTarget::Id(window),
                        chord: Chord::Save,
                    })
                    .await;
                println!("live: editor save -> {done:?}");
                sleep(Duration::from_millis(500)).await;
                std::fs::read_to_string(home.join("live-note.txt")).unwrap_or_default()
            }
            "terminal" => {
                let log = std::fs::read_to_string(out_dir().join("terminal-input.log"))
                    .unwrap_or_default();
                let raw = log
                    .lines()
                    .filter_map(|l| l.split_once(' ').map(|(_, b)| b.to_owned()))
                    .collect::<Vec<_>>()
                    .concat();
                let mut text = String::new();
                for c in raw.chars() {
                    if c == '\u{7f}' || c == '\u{8}' {
                        text.pop();
                    } else {
                        text.push(c);
                    }
                }
                text
            }
            _ => samples
                .as_ref()
                .and_then(|s| {
                    s.lock()
                        .unwrap()
                        .iter()
                        .rev()
                        .find(|(_, _, k)| !k.contains("@b") || !switch)
                        .map(|(_, v, _)| v.clone())
                })
                .unwrap_or_default(),
        };
        let timeline_samples = match &samples {
            Some(s) => s.lock().unwrap().clone(),
            None => read_shots(app),
        };
        // Growth: distinct texts the application showed while the passage ran.
        let mut growth = 0;
        let mut last = String::new();
        for (_, text, _) in &timeline_samples {
            if *text != last && !text.trim().is_empty() {
                growth += 1;
                last = text.clone();
            }
        }
        let composing = timeline_samples.iter().any(|(_, _, k)| {
            k.contains("cupdate") || k.contains("|true") || k.contains("Composition")
        });
        let (mut shown, mut committed) = delays(&tl, &want, &timeline_samples, &r);
        let shown_final = final_text.trim_end_matches('\n').trim();
        // Exact: the passage, then the correction confirmed, or stopped
        // where it could not be confirmed. Never "Bob" and "Alice" together.
        let corrected = shown_final.ends_with(&format!("{want} Send it to Alice."));
        // Unconfirmed: stopped with the old tail gone, or left untouched.
        let stopped = correction == "unconfirmed"
            && (shown_final.ends_with(&format!("{want} Send it to"))
                || shown_final.ends_with(&format!("{want} Send it to Bob.")));
        let once = shown_final.matches(want.as_str()).count() == 1
            && (shown_final.ends_with(&want) || corrected || stopped)
            && !shown_final.contains("Bob. Alice")
            && !shown_final.contains("Bob Alice");
        let row = Row {
            app: match app {
                "electron" => "Electron (T3 stand-in)",
                "electron-stop" => "Electron, Stop mid-passage",
                "chrome" => "Chrome",
                "chrome-switch" => "Chrome, focus moves mid-passage",
                "firefox" => "Firefox",
                "editor" => "GNOME Text Editor",
                _ => "foot terminal",
            },
            inline: format!("{}", r.began.inline && (composing || samples.is_none())),
            replaced: format!("{} ({correction})", if corrected { "yes" } else { "no" }),
            once: format!("{once}"),
            focus: format!("ended={} moved={}", r.end.ended, r.end.moved),
            shown: (pct(&mut shown, 0.5), pct(&mut shown, 0.9)),
            committed: (pct(&mut committed, 0.5), pct(&mut committed, 0.9)),
            growth,
        };
        println!(
            "live: {app}: final {:?}\nlive: {app}: once={} growth={} shown p50/p90 {:.2}/{:.2} s, committed {:.2}/{:.2} s",
            final_text,
            row.once,
            growth,
            row.shown.0,
            row.shown.1,
            row.committed.0,
            row.committed.1
        );
        let mut dump = String::new();
        for (t, text, k) in &timeline_samples {
            dump.push_str(&format!("{t:7.3}\t{k}\t{text}\n"));
        }
        std::fs::write(out_dir().join(format!("{app}-samples.tsv")), dump).unwrap();
        let mut steps = String::new();
        for (t, c, p) in &r.steps {
            steps.push_str(&format!("{t:7.3}\t{c}\t{p}\n"));
        }
        std::fs::write(out_dir().join(format!("{app}-steps.tsv")), steps).unwrap();
        let _ = r.start;
        rows.push(row);
        drop(child);
        sleep(Duration::from_millis(800)).await;
    }
    let mut table = String::from(
        "| Application | Provisional inline | Correction of committed text | Final exact, once | End | Visible steps | Spoken→shown p50/p90 (s) | Spoken→committed p50/p90 (s) |\n|---|---|---|---|---|---|---|---|\n",
    );
    for r in &rows {
        table.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {:.2} / {:.2} | {:.2} / {:.2} |\n",
            r.app,
            r.inline,
            r.replaced,
            r.once,
            r.focus,
            r.growth,
            r.shown.0,
            r.shown.1,
            r.committed.0,
            r.committed.1
        ));
    }
    println!("{table}");
    std::fs::write(out_dir().join("table.md"), &table).unwrap();
}

/// The terminal's input, raw: every read with its monotonic time, echoed
/// back so the committed text is on screen.
const TERMINAL_READER: &str = r#"
import os, sys, termios, time, tty
log = open(sys.argv[1], "a")
tty.setraw(0)
while True:
    b = os.read(0, 4096)
    if not b:
        break
    log.write("%.6f %s\n" % (time.monotonic(), b.decode("utf-8", "replace")))
    log.flush()
    os.write(1, b)
"#;

/// The rig's correction (run 20261217T051116Z): "Meet Alex at noon."
/// committed at a pause, then the passage goes on and its tail is replaced
/// by "noon to review the release checklist." In the rig's own GTK fixture
/// (application id without a GTK or GNOME name) and a GTK text view under
/// an unknown application id. The field's own log is the evidence: the
/// final text ends exactly with the passage, once, and no text it held
/// ever had the old tail and the new one together.
async fn noon_case(desk: &mut Desk, repo: &Path, app: &str) -> Row {
    let log = out_dir().join(format!("{app}.jsonl"));
    let _ = std::fs::remove_file(&log);
    let child = match app {
        "fixture" => App::new("/usr/bin/python3")
            .arg("-IBu")
            .arg(repo.join("tools/desktop-access/day/fixtures/doc_editor.py"))
            .arg("--log")
            .arg(&log)
            .env("GTK_A11Y", "none")
            .kill_on_drop(true)
            .spawn()
            .unwrap(),
        _ => App::new("/usr/bin/python3")
            .args(["-IBuc", UNKNOWN_EDITOR])
            .arg(&log)
            .env("GTK_A11Y", "none")
            .kill_on_drop(true)
            .spawn()
            .unwrap(),
    };
    let row = |once: String, replaced: String, focus: String| Row {
        app: if app == "fixture" {
            "Rig GTK fixture (org.ghost.fixture.DocEditor), noon correction"
        } else {
            "GTK text view, unknown id (lab.unknown.notes), noon correction"
        },
        inline: "true".into(),
        replaced,
        once,
        focus,
        shown: (f64::NAN, f64::NAN),
        committed: (f64::NAN, f64::NAN),
        growth: 0,
    };
    if app == "fixture" {
        // The fixture clears its initial focus: Tab puts the cursor in the
        // Notes field, as a person would by voice.
        let d = until(
            desk,
            "the fixture's windows",
            Duration::from_secs(20),
            |d| d.windows.iter().any(|w| w.title.starts_with("Notes")),
        )
        .await;
        let notes = d
            .windows
            .iter()
            .find(|w| w.title.starts_with("Notes"))
            .unwrap()
            .id;
        sleep(Duration::from_millis(800)).await;
        let tab = desk
            .dispatch(Request::Keys {
                window: seat::WindowTarget::Id(notes),
                chord: Chord::NextField,
            })
            .await;
        println!("live: {app}: tab -> {tab:?}");
    }
    let Some((_, field)) = focused_field(desk, app).await else {
        return row("no field".into(), "not run".into(), String::new());
    };
    sleep(Duration::from_millis(500)).await;
    let mut replies = Vec::new();
    let heard = |stable: &str| {
        Request::Compose(Compose::Heard(Heard {
            stable: TypedText(stable.into()),
            tail: TypedText(String::new()),
            pause: true,
        }))
    };
    for request in [
        Request::Compose(Compose::Begin(field)),
        heard("Meet Alex at noon."),
        heard("Meet Alex at noon to review the release checklist."),
        Request::Compose(Compose::Finish),
    ] {
        let reply = desk.dispatch(request).await;
        println!("live: {app}: {reply:?}");
        if let Reply::Composed(c) = reply {
            replies.push(c);
        }
        sleep(Duration::from_millis(400)).await;
    }
    // A correction forced into committed text: "five." taken back for
    // "five thirty." only once the field shows it gone (`seat::correct`).
    let show = |replace: u32, commit: &str| {
        Request::Compose(Compose::Show {
            replace,
            commit: TypedText(commit.into()),
            provisional: TypedText(String::new()),
        })
    };
    let mut forced = Vec::new();
    for request in [
        Request::Compose(Compose::Begin(field)),
        show(0, " Call Sam at five."),
        show(6, " five thirty."),
        Request::Compose(Compose::Finish),
    ] {
        let reply = desk.dispatch(request).await;
        println!("live: {app}: forced {reply:?}");
        if let Reply::Composed(c) = reply {
            forced.push(c);
        }
        sleep(Duration::from_millis(400)).await;
    }
    sleep(Duration::from_millis(600)).await;
    // Every text the field held, from its own log.
    let texts: Vec<String> = std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| {
            v["state"]["notes_body"]
                .as_str()
                .or(v["text"].as_str())
                .map(str::to_owned)
        })
        .collect();
    let mut kept = texts.clone();
    kept.dedup();
    println!("live: {app}: the field held {kept:?}");
    let last = texts.last().cloned().unwrap_or_default();
    let unconfirmed = replies.iter().chain(&forced).any(|c| c.unconfirmed);
    let want = if unconfirmed {
        "Meet Alex at noon to review the release checklist. Call Sam at"
    } else {
        "Meet Alex at noon to review the release checklist. Call Sam at five thirty."
    };
    let both = kept.iter().any(|t| {
        t.contains("noon noon")
            || t.contains("noon. noon")
            || t.contains("five five")
            || t.contains("five. five")
    });
    let once = last.trim_end().ends_with(want) && last.matches("Meet Alex").count() == 1 && !both;
    println!("live: {app}: final {last:?} once={once} both={both} unconfirmed={unconfirmed}");
    drop(child);
    sleep(Duration::from_millis(500)).await;
    row(
        format!("{once}"),
        format!(
            "{} (old and new together: {both})",
            if unconfirmed { "unconfirmed" } else { "yes" }
        ),
        format!(
            "ended={} moved={}",
            replies.last().is_some_and(|c| c.ended),
            replies.iter().any(|c| c.moved)
        ),
    )
}

/// A GTK 4 text view under an application id no table knows, logging its
/// text on every change: one JSON object a line.
const UNKNOWN_EDITOR: &str = r#"
import json, sys, time
import gi
gi.require_version("Gtk", "4.0")
from gi.repository import Gtk
log = open(sys.argv[1], "a")
app = Gtk.Application(application_id="lab.unknown.notes")
def activate(app):
    win = Gtk.ApplicationWindow(application=app, title="Notes", default_width=640, default_height=360)
    view = Gtk.TextView(wrap_mode=Gtk.WrapMode.WORD)
    buf = view.get_buffer()
    buf.set_text("Agenda:")
    def changed(b):
        text = b.get_text(b.get_start_iter(), b.get_end_iter(), False)
        log.write(json.dumps({"t": time.monotonic(), "text": text}) + chr(10))
        log.flush()
    buf.connect("changed", changed)
    win.set_child(view)
    win.present()
    view.grab_focus()
    buf.place_cursor(buf.get_end_iter())
app.connect("activate", activate)
app.run([])
"#;
