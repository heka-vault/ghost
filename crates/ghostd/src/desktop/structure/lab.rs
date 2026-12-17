//! Accessibility as evidence, measured (docs/benchmarks/2026-12-17-accessibility-evidence.md).
//! Runs only as the owner of a disposable Ghost session with fixture
//! content; included in the worker's `Desk` so it can Look and press the
//! way the worker does. Prints and writes numbers and kinds, never a name.
//!
//! GHOST_ACTIONS_PREFIX=PREFIX GHOST_DESKTOP_ACCESSIBILITY=on|off \
//!   GHOST_STRUCTURE_LAB_OUT=/tmp/x.jsonl [GHOST_STRUCTURE_LAB_APPS=a,b] \
//!   [GHOST_LAB_REPLY_DELAY_MS=150 GHOST_LAB_FRAME_DELAY_MS=1100 LIBGL_ALWAYS_SOFTWARE=1] \
//!   cargo test -p ghostd --lib structure_lab -- --ignored --nocapture

use super::*;

use crate::desktop::seat::{Placement, WindowAction, WindowTarget};
use crate::desktop::structure::{self, Kind, Structure};
use crate::desktop::world::Desktop;
use serde_json::json;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use tokio::process::{Child, Command as App};

const TEST: &str = "desktop::worker::desk::structure_lab::accessibility_as_evidence";

#[test]
#[ignore = "native: set GHOST_ACTIONS_PREFIX to a lab build and use --ignored"]
fn accessibility_as_evidence() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if std::env::var_os(compositor::ENV).is_none() {
        let prefix = std::env::var_os("GHOST_ACTIONS_PREFIX").expect("lab compositor prefix");
        let began = std::time::SystemTime::now();
        let status = Command::new(repo.join("compositor/session"))
            .args(["--keep-env", "GHOST_STRUCTURE_LAB_OUT"])
            .args(["--keep-env", "GHOST_STRUCTURE_LAB_APPS"])
            .args(["--keep-env", "GHOST_STRUCTURE_LAB_BEGAN"])
            .args(["--keep-env", "GHOST_SEAT_DEBUG"])
            .args(["--keep-env", "GHOST_E2E_ELECTRON"])
            .env(
                "GHOST_STRUCTURE_LAB_BEGAN",
                began
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_micros()
                    .to_string(),
            )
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

fn record(value: serde_json::Value) {
    println!("structure-lab {value}");
    if let Some(path) = std::env::var_os("GHOST_STRUCTURE_LAB_OUT") {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        writeln!(f, "{value}").unwrap();
    }
}

fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 10_000.0).round() / 10.0
}

struct Case {
    key: &'static str,
    /// The window's application id contains this.
    app: &'static str,
    argv: Vec<String>,
    env: Vec<(&'static str, String)>,
}

fn cases(repo: &Path, port: u16) -> Vec<Case> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let on = structure::enabled();
    let s = |v: &str| v.to_string();
    let fixture = |name: &str, extra: &[&str]| {
        let mut argv = vec![
            s("/usr/bin/python3"),
            repo.join("tools/desktop-access/day/fixtures")
                .join(name)
                .display()
                .to_string(),
            s("--log"),
            home.join(format!("{name}.jsonl")).display().to_string(),
            s("--state-out"),
            home.join(format!("{name}.json")).display().to_string(),
        ];
        argv.extend(extra.iter().map(|a| a.to_string()));
        argv
    };
    let chrome = |profile: &str, url: String| {
        let mut argv = vec![
            s("google-chrome"),
            format!("--user-data-dir={}", home.join(profile).display()),
            s("--no-first-run"),
            s("--no-default-browser-check"),
            s("--disable-search-engine-choice-screen"),
            s("--ozone-platform=wayland"),
            s("--window-size=780,560"),
        ];
        // As Ghost's launcher (compositor/open.c) starts a Chromium browser.
        if on {
            argv.push(s("--force-renderer-accessibility"));
        }
        argv.push(url);
        argv
    };
    let electron = std::env::var("GHOST_E2E_ELECTRON").unwrap_or_default();
    let mut threads = vec![
        electron,
        s("--no-sandbox"),
        s("--ozone-platform=wayland"),
        s("--enable-wayland-ime"),
        s("--wayland-text-input-version=3"),
    ];
    if on {
        threads.push(s("--force-renderer-accessibility"));
    }
    threads.push(
        repo.join("tools/desktop-access/electron/main.js")
            .display()
            .to_string(),
    );
    let _ = std::fs::create_dir_all(home.join("Documents"));
    for (name, body) in [
        ("notes.txt", "Fixture notes\n"),
        ("plan.md", "# Fixture plan\n"),
    ] {
        let _ = std::fs::write(home.join("Documents").join(name), body);
    }
    vec![
        Case {
            key: "text-editor",
            app: "text-editor",
            argv: vec![s("gnome-text-editor"), s("--standalone")],
            env: vec![],
        },
        Case {
            key: "calculator",
            app: "Calculator",
            argv: vec![s("gnome-calculator")],
            env: vec![],
        },
        Case {
            key: "files",
            app: "nautilus",
            argv: vec![
                s("nautilus"),
                s("--new-window"),
                home.join("Documents").display().to_string(),
            ],
            env: vec![],
        },
        Case {
            key: "chrome-mail",
            app: "chrome",
            argv: chrome("chrome-a", format!("http://127.0.0.1:{port}/mail")),
            env: vec![],
        },
        Case {
            key: "chrome-form",
            app: "chrome",
            argv: chrome(
                "chrome-b",
                format!(
                    "file://{}",
                    repo.join("tools/desktop-access/web/form.html")
                        .canonicalize()
                        .unwrap()
                        .display()
                ),
            ),
            env: vec![],
        },
        Case {
            key: "electron-threads",
            app: "",
            argv: threads,
            env: vec![
                ("LAB_PAGE", s("threads.html")),
                ("LAB_WIDTH", s("760")),
                ("LAB_HEIGHT", s("540")),
                ("LAB_LOG", home.join("threads.jsonl").display().to_string()),
            ],
        },
        Case {
            key: "foot",
            app: "foot",
            argv: vec![s("foot")],
            env: vec![],
        },
        Case {
            key: "gtk-drafts",
            app: "drafts",
            argv: vec![
                s("/usr/bin/python3"),
                repo.join("tools/desktop-access/day/fixtures/desktop.py")
                    .display()
                    .to_string(),
                s("drafts"),
            ],
            env: vec![],
        },
        Case {
            key: "gtk-mail",
            app: "",
            argv: fixture("mail_drafts.py", &[]),
            env: vec![],
        },
        Case {
            key: "gtk-checkout",
            app: "",
            argv: fixture("checkout_cart.py", &[]),
            env: vec![],
        },
        Case {
            key: "gtk-t3",
            app: "",
            argv: fixture("t3_threads.py", &[]),
            env: vec![],
        },
        Case {
            key: "gtk-doc",
            app: "",
            argv: fixture("doc_editor.py", &[]),
            env: vec![],
        },
    ]
}

fn start(case: &Case) -> Option<Child> {
    let mut app = App::new(&case.argv[0]);
    app.args(&case.argv[1..])
        .envs(case.env.iter().map(|(k, v)| (*k, v.as_str())))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .stdin(std::process::Stdio::piped())
        .kill_on_drop(true)
        .process_group(0);
    app.spawn().ok()
}

fn stop(child: &mut Child) {
    if let Some(pid) = child.id() {
        // The whole group: browsers and Electron start helpers.
        let _ = Command::new("/bin/kill")
            .args(["-TERM", "--", &format!("-{pid}")])
            .status();
    }
}

/// The local mail stand-in the rig serves (tools/desktop-access/e2e/real_apps.py).
fn pages(repo: &Path) -> (std::process::Child, u16) {
    let dir = PathBuf::from(std::env::var_os("HOME").unwrap()).join("pages");
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = json!({
        "pages": {"/mail": "local-mail"},
        "state_dir": dir,
        "seed": {"mail": {"thread": "sam-review"}, "review": {"verdict": "Approved", "amount": "$14,200"}},
    });
    std::fs::write(dir.join("http.pages.json"), cfg.to_string()).unwrap();
    let mut child = Command::new("/usr/bin/python3")
        .arg("-B")
        .arg(repo.join("tools/desktop-access/e2e/real_apps.py"))
        .args(["serve", "--pages-file"])
        .arg(dir.join("http.pages.json"))
        .arg("--log")
        .arg(dir.join("http.jsonl"))
        .arg("--port-file")
        .arg(dir.join("http.port"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..200 {
        if let Ok(p) = std::fs::read_to_string(dir.join("http.port"))
            && let Ok(port) = p.trim().parse()
        {
            return (child, port);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = child.kill();
    let _ = child.wait();
    panic!("local pages did not start");
}

/// CPU seconds (user + system) and resident kB of a process and its descendants.
fn usage(root: u32) -> (f64, u64) {
    let mut parents = HashMap::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            && let Some(rest) = stat.rsplit_once(')').map(|(_, r)| r.to_string())
        {
            let f: Vec<&str> = rest.split_whitespace().collect();
            let ppid: u32 = f[1].parse().unwrap_or(0);
            let cpu = f[11].parse::<f64>().unwrap_or(0.0) + f[12].parse::<f64>().unwrap_or(0.0);
            parents.insert(pid, (ppid, cpu));
        }
    }
    let mut tree = vec![root];
    let mut i = 0;
    while i < tree.len() {
        let p = tree[i];
        tree.extend(
            parents
                .iter()
                .filter(|(_, (pp, _))| *pp == p)
                .map(|(c, _)| *c),
        );
        i += 1;
    }
    let tick = 100.0;
    let cpu = tree
        .iter()
        .filter_map(|p| parents.get(p))
        .map(|(_, c)| c / tick)
        .sum();
    let rss = tree
        .iter()
        .filter_map(|p| std::fs::read_to_string(format!("/proc/{p}/status")).ok())
        .filter_map(|s| {
            s.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        })
        .sum();
    (cpu, rss)
}

/// The session's own accessibility bus and registry, by their command
/// lines and environment (the session started them, not this owner).
fn bus_processes() -> Vec<u32> {
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let cmd = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        let cmd = String::from_utf8_lossy(&cmd);
        let env = std::fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
        let ours = String::from_utf8_lossy(&env).contains(&format!("XDG_RUNTIME_DIR={runtime}\0"));
        if ours && (cmd.contains("at-spi-bus.conf") || cmd.contains("at-spi2-registryd")) {
            found.push(pid);
        }
    }
    found
}

fn overlap(a: [u32; 4], b: [u32; 4]) -> f64 {
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = (a[0] + a[2]).min(b[0] + b[2]);
    let y1 = (a[1] + a[3]).min(b[1] + b[3]);
    if x1 <= x0 || y1 <= y0 {
        return 0.0;
    }
    f64::from((x1 - x0) * (y1 - y0)) / f64::from(a[2] * a[3]).max(1.0)
}

fn stats(v: &[f64]) -> serde_json::Value {
    if v.is_empty() {
        return json!(null);
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |q: f64| s[((s.len() - 1) as f64 * q).round() as usize];
    json!({"n": s.len(), "median": at(0.5), "p95": at(0.95), "max": s[s.len() - 1]})
}

/// What the tree offers in kinds and counts, and how its editable areas and
/// controls line up with the Look's pixel evidence on the window's output.
fn coverage(
    s: &Structure,
    f: &structure::Facts,
    view: Option<&crate::desktop::seat::View>,
    id: u64,
) -> serde_json::Value {
    let editable: Vec<_> = s
        .items
        .iter()
        .filter(|i| matches!(i.kind, Kind::Editable { .. }))
        .collect();
    let controls: Vec<_> = s.items.iter().filter(|i| i.kind == Kind::Control).collect();
    let mut names: HashMap<&str, Vec<&str>> = HashMap::new();
    for c in &controls {
        if !c.name.is_empty() {
            names
                .entry(c.name.as_str())
                .or_default()
                .push(c.parent.as_str());
        }
    }
    let duplicated: Vec<&Vec<&str>> = names.values().filter(|p| p.len() > 1).collect();
    let told_apart = duplicated
        .iter()
        .filter(|parents| {
            let mut p = parents.to_vec();
            p.sort();
            p.dedup();
            p.len() == parents.len()
        })
        .count();
    let mine: Vec<&crate::desktop::seat::ControlEvidence> = view
        .map(|v| v.controls.iter().filter(|c| c.window == Some(id)).collect())
        .unwrap_or_default();
    // An editable area seen by pixels: a boxed control of that window
    // covering at least half of the area, or any control inside it.
    let areas: Vec<serde_json::Value> = editable
        .iter()
        .filter_map(|e| {
            let b = structure::to_output(e.rect, f)?;
            let boxed = mine.iter().any(|c| c.boxed && overlap(b, c.rect) > 0.5);
            let any = mine.iter().filter(|c| overlap(c.rect, b) > 0.8).count();
            Some(json!({
                "role": e.role, "multi_line": matches!(e.kind, Kind::Editable { multi_line: true }),
                "named": !e.name.is_empty(), "focused": e.focused,
                "logical": [e.rect[2], e.rect[3]], "pixel_box": boxed, "pixel_labels_inside": any,
            }))
        })
        .collect();
    // A named control with no pixel label inside its box: the tree gives a
    // name to something the pixels show no words for (an icon).
    let icon_only = controls
        .iter()
        .filter(|c| !c.name.is_empty())
        .filter_map(|c| structure::to_output(c.rect, f))
        .filter(|b| !mine.iter().any(|m| overlap(m.rect, *b) > 0.6))
        .count();
    json!({
        "nodes": s.nodes, "dropped": s.dropped, "dialog": s.dialog,
        "editable": areas,
        "protected": s.items.iter().filter(|i| i.kind == Kind::Protected).count(),
        "controls": controls.len(),
        "controls_unnamed": controls.iter().filter(|c| c.name.is_empty()).count(),
        "duplicate_labels": duplicated.len(), "duplicates_told_apart_by_parent": told_apart,
        "icon_only_named": icon_only,
        "rows": s.items.iter().filter(|i| i.kind == Kind::Row).count(),
        "look_controls": mine.len(), "look_boxed": mine.iter().filter(|c| c.boxed).count(),
    })
}

impl Desk {
    /// Lab only: press a structural area once through the seat, as a click
    /// does, and report whether the compositor's model then shows a text
    /// field of the window holding the keyboard. PROOF's `focus_field_among`
    /// does this in the product.
    async fn lab_press(&mut self, d: &Desktop, id: u64, area: [i32; 4]) -> &'static str {
        let Some(node) = d.windows.iter().find(|w| w.id == id).and_then(|w| w.output) else {
            return "no output";
        };
        let node = node as u32;
        let Some((stamp, receipt)) = self.inspect(node).await else {
            return "no export";
        };
        let Some(rect) = buffer_rect(&stamp, area) else {
            return "off the export";
        };
        let Some(interior @ [x, y, w, h]) = evidence::map::interior(rect) else {
            return "too small";
        };
        let pixel = [x + w / 2, y + h / 2];
        let target = logical(&stamp, pixel);
        let top = receipt
            .stack
            .iter()
            .rev()
            .find(|s| contains(s.visible_extents, target) || contains(s.bounds, target));
        let Some(top) = top.map(|s| s.id) else {
            return "no surface";
        };
        if top != id {
            return "another surface on top";
        }
        let bind = Bind::at(id, interior);
        let Ok((_, moved)) = self
            .submit(
                node,
                stamp.sample_ns.saturating_sub(1),
                |_| true,
                |c| c.move_to_bound(pixel, bind),
            )
            .await
        else {
            return "motion refused";
        };
        let at = |s: &Stamp| {
            (s.pointer[0] - target[0]).abs() < 1.0 && (s.pointer[1] - target[1]).abs() < 1.0
        };
        let Some(hovered) = self
            .export(node, moved.sample_ns, HOVER, |s| s.commit != 0 && at(s))
            .await
        else {
            return "hover not seen";
        };
        let pressed = now_ns();
        if self
            .submit(node, hovered.sample_ns.saturating_sub(1), at, |c| {
                c.click(bind)
            })
            .await
            .is_err()
        {
            return "press refused";
        }
        let end = Instant::now() + Duration::from_millis(800);
        while Instant::now() < end {
            if let Some(now) = self.model_now()
                && now.taken_ns > pressed
                && now.field.is_some_and(|f| f.window == Some(id))
            {
                return "field took the keyboard";
            }
            sleep(Duration::from_millis(5)).await;
        }
        "no field took the keyboard"
    }
}

async fn measure(desk: &mut Desk, case: &Case, id: u64, output: &str) -> serde_json::Value {
    let on = structure::enabled();
    let d = desk.model_now().unwrap();
    let (surface, content) = desk.window_rects(&d, id).await;
    let f = structure::facts(&d, id, surface, content);
    let mut looks = Vec::new();
    let mut view = None;
    for _ in 0..5 {
        let t = Instant::now();
        view = desk.look(LookScope::Window(id)).await;
        looks.push(ms(t.elapsed()));
    }
    let mut reads = Vec::new();
    let mut agreed = 0;
    let mut last = None;
    if let (true, Some(f)) = (on, f.as_ref()) {
        let source = structure::shared().unwrap();
        for _ in 0..15 {
            let t = Instant::now();
            let s = source.window(f, Duration::from_secs(3)).await;
            reads.push(ms(t.elapsed()));
            if s.is_some() {
                agreed += 1;
                last = s;
            }
        }
    }
    let mut fast = Vec::new();
    let mut fast_areas = None;
    if let (true, Some(f)) = (on, f.as_ref()) {
        let source = structure::shared().unwrap();
        for _ in 0..15 {
            let t = Instant::now();
            let s = source.editables(f, Duration::from_secs(3)).await;
            fast.push(ms(t.elapsed()));
            if let Some(s) = s {
                fast_areas = Some(structure::areas(&s).len());
            }
        }
    }
    let mut row = json!({
        "editables_ms": stats(&fast), "editables_found": fast_areas,
        "app": case.key, "output": output, "accessibility": on,
        "scale_milli": f.map(|f| f.scale_milli), "look_ms": stats(&looks), "look_first_ms": looks.first(),
        "read_ms": stats(&reads), "reads_agreed": agreed, "reads": reads.len(),
    });
    if let (true, None, Some(f)) = (on, last.as_ref(), f.as_ref()) {
        row["disagreed"] = structure::shared().unwrap().explain(f).await;
    }
    if let Some((s, f)) = last.as_ref().and_then(|s| Some((s, s.bound?))) {
        let f = &f;
        row["bound_to"] = json!(if Some(f.bounds) == surface {
            "surface"
        } else if Some(f.bounds) == content {
            "content"
        } else {
            "model"
        });
        row["page_scaled"] =
            json!(s.items.iter().any(|i| i.parent == "document web") && f.scale_milli > 1000);
        row["coverage"] = coverage(s, f, view.as_ref(), id);
        let field_had_keyboard = d.field.is_some_and(|x| x.window == Some(id));
        row["field_had_keyboard"] = json!(field_had_keyboard);
        let areas = structure::areas(s);
        if !field_had_keyboard && let Some(a) = areas.first() {
            let t = Instant::now();
            row["press"] = json!(desk.lab_press(&d, id, a.bounds).await);
            row["press_ms"] = json!(ms(t.elapsed()));
        }
    }
    row
}

/// The product's own `FocusField` on the window, timed from the request to
/// the press, with where the pressed place came from; then, for the pages
/// and stand-ins with a text area, three Types with the window's CPU while
/// they run (what --force-renderer-accessibility costs while composing).
async fn focus_and_type(desk: &mut Desk, case: &Case, id: u64, pid: u32) -> serde_json::Value {
    let had = desk
        .model_now()
        .is_some_and(|d| d.field.is_some_and(|f| f.window == Some(id)));
    let asked = now_ns();
    let t = Instant::now();
    let reply = desk
        .dispatch(Request::FocusField {
            window: WindowTarget::Id(id),
            near: None,
            exclude: Vec::new(),
        })
        .await;
    let total = ms(t.elapsed());
    let seat::Reply::Done(done) = reply else {
        return json!({"reply": "not done"});
    };
    let to_press =
        (done.times.input_ns > asked).then(|| (done.times.input_ns - asked) as f64 / 1e6);
    let mut out = json!({
        "had_keyboard": had, "outcome": format!("{:?}", done.outcome),
        "field_source": done.field_source.map(|f| format!("{f:?}")),
        "proof": done.proof.map(|p| format!("{p:?}")),
        "request_to_press_ms": to_press, "total_ms": total,
    });
    let typing = ["chrome-mail", "chrome-form", "electron-threads", "gtk-mail"];
    if done.outcome == Outcome::Verified && typing.contains(&case.key) {
        let (cpu0, _) = usage(pid);
        let began = Instant::now();
        let mut each = Vec::new();
        for _ in 0..3 {
            let t = Instant::now();
            let typed = desk
                .dispatch(Request::Type(
                    seat::TypedText("Fixture words typed to measure the cost. ".into()),
                    None,
                ))
                .await;
            let ok = matches!(typed, seat::Reply::Done(ref d) if d.typed.is_some());
            each.push(if ok { ms(t.elapsed()) } else { -1.0 });
        }
        let secs = began.elapsed().as_secs_f64();
        let (cpu1, rss) = usage(pid);
        out["type_ms"] = json!(each);
        out["type_cpu_pct"] = json!(((cpu1 - cpu0) / secs * 1000.0).round() / 10.0);
        out["type_rss_kb"] = json!(rss);
    }
    out
}

async fn lab(desk: &mut Desk, repo: &Path) {
    let on = structure::enabled();
    let began: u128 = std::env::var("GHOST_STRUCTURE_LAB_BEGAN")
        .unwrap()
        .parse()
        .unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_micros();
    record(
        json!({"session_start_ms": (now - began) as f64 / 1000.0, "accessibility": on,
        "reply_delay": std::env::var("GHOST_LAB_REPLY_DELAY_MS").ok()}),
    );
    if on {
        assert!(
            structure::shared()
                .unwrap()
                .ready(Duration::from_secs(5))
                .await,
            "bus"
        );
    }
    let (mut server, port) = pages(repo);
    let only: Option<Vec<String>> = std::env::var("GHOST_STRUCTURE_LAB_APPS")
        .ok()
        .map(|s| s.split(',').map(String::from).collect());
    let _ = super::world_lab::until(desk, "first read", Duration::from_secs(5), |_| true).await;
    for case in cases(repo, port) {
        if only
            .as_ref()
            .is_some_and(|o| !o.iter().any(|k| k == case.key))
        {
            continue;
        }
        if case.argv[0].is_empty() {
            record(json!({"app": case.key, "skipped": "not available"}));
            continue;
        }
        let before: Vec<u64> = desk
            .model_now()
            .unwrap()
            .windows
            .iter()
            .map(|w| w.id)
            .collect();
        let t = Instant::now();
        let Some(mut child) = start(&case) else {
            record(json!({"app": case.key, "skipped": "did not start"}));
            continue;
        };
        let pid = child.id().unwrap_or(0);
        let mut id = None;
        while t.elapsed() < Duration::from_secs(30) && id.is_none() {
            if let Some(d) = desk.model_now() {
                id = d
                    .windows
                    .iter()
                    .find(|w| {
                        !before.contains(&w.id)
                            && w.app_id.to_lowercase().contains(&case.app.to_lowercase())
                    })
                    .map(|w| w.id);
            }
            sleep(Duration::from_millis(5)).await;
        }
        let Some(id) = id else {
            let seen: Vec<String> = desk
                .model_now()
                .map(|d| d.windows.iter().map(|w| w.app_id.clone()).collect())
                .unwrap_or_default();
            record(
                json!({"app": case.key, "skipped": "no window in 30 s", "windows": seen,
                "exited": child.try_wait().ok().flatten().map(|s| s.to_string())}),
            );
            stop(&mut child);
            continue;
        };
        let start_ms = ms(t.elapsed());
        // Settled: a page loaded, the toolkit's tree built.
        sleep(Duration::from_millis(2500)).await;
        let (cpu0, _) = usage(pid);
        sleep(Duration::from_secs(5)).await;
        let (cpu1, rss) = usage(pid);
        let focus = focus_and_type(desk, &case, id, pid).await;
        let mut row = measure(desk, &case, id, "first").await;
        row["focus_field"] = focus;
        row["start_ms"] = json!(start_ms);
        row["idle_cpu_pct"] = json!(((cpu1 - cpu0) / 5.0 * 1000.0).round() / 10.0);
        row["rss_kb"] = json!(rss);
        record(row);
        let moved = desk
            .dispatch(Request::ManageWindow(WindowAction::Place(
                WindowTarget::Id(id),
                Placement::OtherMonitor,
            )))
            .await;
        if matches!(moved, seat::Reply::Done(ref done) if done.outcome == Outcome::Verified) {
            sleep(Duration::from_millis(1200)).await;
            record(measure(desk, &case, id, "moved").await);
        } else {
            record(json!({"app": case.key, "output": "2x", "skipped": "not moved"}));
        }
        stop(&mut child);
        sleep(Duration::from_millis(1500)).await;
    }
    if on {
        let buses = bus_processes();
        let before: Vec<(f64, u64)> = buses.iter().map(|p| usage(*p)).collect();
        sleep(Duration::from_secs(10)).await;
        let after: Vec<(f64, u64)> = buses.iter().map(|p| usage(*p)).collect();
        let cpu: f64 = after.iter().zip(&before).map(|(a, b)| a.0 - b.0).sum();
        record(
            json!({"bus_processes": buses.len(), "bus_idle_cpu_pct": (cpu / 10.0 * 1000.0).round() / 10.0,
            "bus_rss_kb": after.iter().map(|a| a.1).sum::<u64>()}),
        );
    }
    let _ = server.kill();
    let _ = server.wait();
}
