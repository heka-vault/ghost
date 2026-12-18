use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::json;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

use super::*;

/// Minimal valid 1x1 PNG file (67 bytes, valid signature + 13-byte IHDR 640x480).
fn fake_png_bytes(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(48);
    bytes.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    // IHDR chunk length = 13
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    // bit depth, color type, compression, filter, interlace
    bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
    // Placeholder CRC + IEND
    bytes.extend_from_slice(&[0, 0, 0, 0]);
    bytes.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0, 0, 0, 0]);
    bytes
}

fn fixture_dirs() -> Vec<SearchDir> {
    let root =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/desktop-access/shell/entries");
    vec![
        SearchDir {
            source: EntrySource::User,
            path: root.join("user/applications"),
        },
        SearchDir {
            source: EntrySource::System,
            path: root.join("system/applications"),
        },
        SearchDir {
            source: EntrySource::Flatpak,
            path: root.join("flatpak/applications"),
        },
        SearchDir {
            source: EntrySource::Snap,
            path: root.join("snap/applications"),
        },
    ]
}

fn fixture_catalog() -> Catalog {
    Catalog::load_from_dirs(&fixture_dirs(), &LoadOptions::default())
}

fn snap(
    revision: &str,
    workspace: u32,
    workspace_count: u32,
    focused_handle: &str,
    windows: Vec<(&str, &str, u32, bool)>,
) -> Snapshot {
    let places: Vec<_> = windows
        .into_iter()
        .map(|(handle, app_id, ws, dialog)| {
            json!({
                "handle": handle,
                "target": handle,
                "app_id": app_id,
                "workspace": ws,
                "focused": handle == focused_handle,
                "dialog": dialog,
            })
        })
        .collect();
    serde_json::from_value(json!({
        "version": 1,
        "session": "sess-1",
        "revision": revision,
        "focus_generation": 1,
        "workspace_generation": 1,
        "display_generation": 1,
        "workspace": workspace,
        "workspace_count": workspace_count,
        "monitors": [
            {"frame": [0, 0, 1920, 1080], "scale": 1.0},
            {"frame": [1920, 0, 1280, 720], "scale": 1.0}
        ],
        "focus": {
            "handle": focused_handle,
            "frame": [100, 120, 800, 600],
            "monitor": 0,
            "fullscreen": false,
            "showing": true
        },
        "work_area": [0, 32, 1920, 1048],
        "windows": places,
    }))
    .unwrap()
}

#[derive(Default)]
struct FakeState {
    views: VecDeque<Snapshot>,
    locked_sequence: VecDeque<Option<bool>>,
    shell_calls: Vec<String>,
    focus_reply: Option<ShellCallResult>,
    switch_reply: Option<ShellCallResult>,
    move_reply: Option<ShellCallResult>,
}

struct FakeShell {
    state: Arc<Mutex<FakeState>>,
}

#[async_trait]
impl ShellPort for FakeShell {
    async fn windows(&self) -> Option<Snapshot> {
        let mut st = self.state.lock().unwrap();
        if st.views.len() > 1 {
            st.views.pop_front()
        } else {
            st.views.front().cloned()
        }
    }

    async fn screen_locked(&self) -> Option<bool> {
        let mut st = self.state.lock().unwrap();
        if st.locked_sequence.len() > 1 {
            st.locked_sequence.pop_front().unwrap()
        } else {
            st.locked_sequence.front().copied().unwrap_or(Some(false))
        }
    }

    async fn focus(&self, revision: &str, handle: &str) -> ShellCallResult {
        let mut st = self.state.lock().unwrap();
        st.shell_calls.push(format!("focus {revision} {handle}"));
        st.focus_reply.unwrap_or(ShellCallResult::Accepted)
    }

    async fn switch_workspace(&self, revision: &str, index: u32) -> ShellCallResult {
        let mut st = self.state.lock().unwrap();
        st.shell_calls.push(format!("switch {revision} {index}"));
        st.switch_reply.unwrap_or(ShellCallResult::Accepted)
    }

    async fn move_to_workspace(&self, revision: &str, index: u32) -> ShellCallResult {
        let mut st = self.state.lock().unwrap();
        st.shell_calls.push(format!("move {revision} {index}"));
        st.move_reply.unwrap_or(ShellCallResult::Accepted)
    }
}

struct FakeProcess {
    statuses: VecDeque<LaunchStatus>,
}

impl LaunchedProcess for FakeProcess {
    fn try_status(&mut self) -> LaunchStatus {
        if self.statuses.len() > 1 {
            self.statuses.pop_front().unwrap()
        } else {
            self.statuses
                .front()
                .copied()
                .unwrap_or(LaunchStatus::Running)
        }
    }
}

#[derive(Default)]
struct FakeLauncherState {
    spawned: Vec<Vec<String>>,
    fail_spawn: bool,
    child_statuses: Vec<LaunchStatus>,
}

struct FakeLauncher {
    state: Arc<Mutex<FakeLauncherState>>,
}

#[async_trait]
impl AppLauncher for FakeLauncher {
    async fn spawn(&self, entry: &AppEntry) -> Result<Box<dyn LaunchedProcess>, LaunchStatus> {
        let mut st = self.state.lock().unwrap();
        st.spawned.push(entry.argv.clone());
        if st.fail_spawn {
            return Err(LaunchStatus::Failed(None));
        }
        Ok(Box::new(FakeProcess {
            statuses: st.child_statuses.clone().into(),
        }))
    }
}

enum FakeScreenshotBehavior {
    WriteDestination {
        width: u32,
        height: u32,
    },
    WritePortalFile {
        dir: PathBuf,
        width: u32,
        height: u32,
    },
    Error(CaptureError),
}

struct FakeScreenshotState {
    requests: Vec<CaptureRequest>,
    behavior: FakeScreenshotBehavior,
}

struct FakeScreenshot {
    state: Arc<Mutex<FakeScreenshotState>>,
}

#[async_trait]
impl ScreenshotPort for FakeScreenshot {
    async fn capture(
        &self,
        request: &CaptureRequest,
        destination: &Path,
        _cancel: &CancellationToken,
    ) -> Result<CapturedFile, CaptureError> {
        let mut st = self.state.lock().unwrap();
        st.requests.push(request.clone());
        match &st.behavior {
            FakeScreenshotBehavior::WriteDestination { width, height } => {
                fs::write(destination, fake_png_bytes(*width, *height)).unwrap();
                Ok(CapturedFile::AtDestination)
            }
            FakeScreenshotBehavior::WritePortalFile { dir, width, height } => {
                let portal_path = dir.join("portal-raw.png");
                fs::write(&portal_path, fake_png_bytes(*width, *height)).unwrap();
                Ok(CapturedFile::PortalFile(portal_path))
            }
            FakeScreenshotBehavior::Error(err) => Err(*err),
        }
    }
}

#[derive(Default)]
struct FakeClipboard {
    copies: Arc<Mutex<Vec<PathBuf>>>,
    succeed: bool,
}

#[async_trait]
impl ClipboardPort for FakeClipboard {
    async fn copy_png(&self, path: &Path) -> bool {
        self.copies.lock().unwrap().push(path.to_path_buf());
        self.succeed
    }
}

struct FixedStamp(&'static str);

impl TimestampSource for FixedStamp {
    fn now_stamp(&self) -> String {
        self.0.to_owned()
    }
}

#[test]
fn parser_table_covers_apps_workspaces_screenshots_and_rejects_collisions() {
    let cases: &[(&str, Option<Command>)] = &[
        (
            "open Settings",
            Some(Command::OpenApp {
                action: AppAction::Open,
                query: "Settings".into(),
            }),
        ),
        (
            "please open Chrome.",
            Some(Command::OpenApp {
                action: AppAction::Open,
                query: "Chrome".into(),
            }),
        ),
        (
            "launch Firefox!",
            Some(Command::OpenApp {
                action: AppAction::Launch,
                query: "Firefox".into(),
            }),
        ),
        (
            "go to workspace 2",
            Some(Command::SwitchWorkspace(WorkspaceTarget::Index(1))),
        ),
        (
            "go to workspace two",
            Some(Command::SwitchWorkspace(WorkspaceTarget::Index(1))),
        ),
        (
            "switch to the third workspace",
            Some(Command::SwitchWorkspace(WorkspaceTarget::Index(2))),
        ),
        (
            "next workspace",
            Some(Command::SwitchWorkspace(WorkspaceTarget::Next)),
        ),
        (
            "go to the next workspace",
            Some(Command::SwitchWorkspace(WorkspaceTarget::Next)),
        ),
        (
            "previous workspace",
            Some(Command::SwitchWorkspace(WorkspaceTarget::Previous)),
        ),
        (
            "move this window to workspace 3",
            Some(Command::MoveWindowToWorkspace(WorkspaceTarget::Index(2))),
        ),
        (
            "move to workspace two",
            Some(Command::MoveWindowToWorkspace(WorkspaceTarget::Index(1))),
        ),
        (
            "move this window to the next workspace",
            Some(Command::MoveWindowToWorkspace(WorkspaceTarget::Next)),
        ),
        (
            "move this window to previous workspace",
            Some(Command::MoveWindowToWorkspace(WorkspaceTarget::Previous)),
        ),
        ("which workspace", Some(Command::CurrentWorkspace)),
        (
            "take a screenshot",
            Some(Command::Screenshot {
                target: ScreenshotTarget::Desktop,
                copy_to_clipboard: false,
            }),
        ),
        (
            "take a screenshot of this window",
            Some(Command::Screenshot {
                target: ScreenshotTarget::Window,
                copy_to_clipboard: false,
            }),
        ),
        (
            "take a screenshot of this screen",
            Some(Command::Screenshot {
                target: ScreenshotTarget::Screen { monitor: None },
                copy_to_clipboard: false,
            }),
        ),
        (
            "take a screenshot of monitor two",
            Some(Command::Screenshot {
                target: ScreenshotTarget::Screen { monitor: Some(1) },
                copy_to_clipboard: false,
            }),
        ),
        (
            "take a screenshot of the whole desktop",
            Some(Command::Screenshot {
                target: ScreenshotTarget::Desktop,
                copy_to_clipboard: false,
            }),
        ),
        (
            "take a screenshot of cell 5",
            Some(Command::Screenshot {
                target: ScreenshotTarget::GridCell(5),
                copy_to_clipboard: false,
            }),
        ),
        (
            "take a screenshot of this window and copy it",
            Some(Command::Screenshot {
                target: ScreenshotTarget::Window,
                copy_to_clipboard: true,
            }),
        ),
        (
            "where did the screenshot go?",
            Some(Command::WhereScreenshot),
        ),
        ("where is the screenshot", Some(Command::WhereScreenshot)),
        // Must not steal browser, window, or Ghost quick-intent phrases.
        ("open tab Release notes", None),
        ("open link Docs", None),
        ("open Docs link", None),
        ("open the app", None),
        ("move to monitor two", None),
        ("go back", None),
        ("next tab", None),
        ("go to workspace 0", None),
        ("go to workspace zero", None),
        ("take a screenshot of cell 0", None),
        ("take a screenshot of cell 10", None),
        ("open ", None),
        ("open bad\ncontrol", None),
    ];

    for (input, expected) in cases {
        assert_eq!(parse(input), *expected, "input={input:?}");
    }

    // Redacted Debug: spoken app query must not appear in Debug output.
    let secret_cmd = parse("open SecretFinanceApp").unwrap();
    let dbg = format!("{secret_cmd:?}");
    assert!(
        !dbg.contains("SecretFinanceApp"),
        "debug leaked query: {dbg}"
    );
}

/// Exec line, name, icon or other field, and the expected argv.
type EntryCase<'a> = (&'a str, &'a str, Option<&'a str>, Option<Vec<&'a str>>);

#[test]
fn desktop_entry_field_codes_and_quoting() {
    let path = Path::new("/usr/share/applications/demo.desktop");
    let cases: &[EntryCase] = &[
        (
            "gnome-text-editor %U",
            "Text Editor",
            None,
            Some(vec!["gnome-text-editor"]),
        ),
        ("gnome-notes %f", "Notes", None, Some(vec!["gnome-notes"])),
        (
            "gnome-calculator --title %c %i --ratio=100%% %f",
            "Calculator",
            Some("org.gnome.Calculator"),
            Some(vec![
                "gnome-calculator",
                "--title",
                "Calculator",
                "--icon",
                "org.gnome.Calculator",
                "--ratio=100%",
            ]),
        ),
        (
            "app --file=%f --keep %u --end",
            "App",
            None,
            Some(vec!["app", "--keep", "--end"]),
        ),
        (
            "\"/opt/My Tool/bin/tool\" --label \"Hello \\\\\"World\\\\\"\" --entry=%k %U",
            "Quoted Tool",
            None,
            Some(vec![
                "/opt/My Tool/bin/tool",
                "--label",
                "Hello \"World\"",
                "--entry=/usr/share/applications/demo.desktop",
            ]),
        ),
        (
            "/usr/bin/flatpak run --file-forwarding com.example.Notes @@u %U @@",
            "Notes",
            None,
            Some(vec![
                "/usr/bin/flatpak",
                "run",
                "--file-forwarding",
                "com.example.Notes",
                "@@u",
                "@@",
            ]),
        ),
        // Unclosed quote rejected cleanly.
        ("app \"unterminated", "Bad", None, None),
        // Only field codes leaving empty argv rejected cleanly.
        ("%U %f", "Bad", None, None),
    ];

    for (raw, name, icon, expected) in cases {
        let got = expand_exec(raw, name, *icon, Some(path));
        let exp = expected
            .as_ref()
            .map(|v| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        assert_eq!(got, exp, "raw={raw:?}");
    }
}

#[test]
fn fixture_directory_honours_hidden_nodisplay_overrides_and_collisions() {
    let catalog = fixture_catalog();

    // Hidden user override masks system entry; NoDisplay, OnlyShowIn, NotShowIn, Type=Link excluded.
    for excluded in [
        "com.example.HiddenOverride.desktop",
        "com.example.Helper.desktop",
        "com.example.KdeOnly.desktop",
        "com.example.NotGnome.desktop",
        "com.example.LinkEntry.desktop",
    ] {
        assert!(
            catalog.get(excluded).is_none(),
            "excluded entry should not appear: {excluded}"
        );
    }

    // Unique matches across exact Name, whole-word Name, and GenericName.
    for (query, expected_id) in [
        ("Settings", "org.gnome.Settings.desktop"),
        ("Chrome", "google-chrome.desktop"),
        ("Google Chrome", "google-chrome.desktop"),
        ("the editor", "org.gnome.TextEditor.desktop"),
        ("file manager", "org.gnome.Nautilus.desktop"),
        ("Firefox", "org.mozilla.firefox.desktop"),
        ("Slack", "slack_slack.desktop"),
        ("Scratchpad", "dev.heka.UserScratchpad.desktop"),
    ] {
        match catalog.resolve(query) {
            Resolution::Unique(entry) => {
                assert_eq!(entry.desktop_id, expected_id, "query={query:?}");
            }
            other => panic!("query={query:?} expected Unique({expected_id}), got {other:?}"),
        }
    }

    // Two colliding "Notes" entries (system + Flatpak).
    match catalog.resolve("Notes") {
        Resolution::Ambiguous(entries) => {
            assert_eq!(entries.len(), 2);
            let ids: Vec<&str> = entries.iter().map(|e| e.desktop_id.as_str()).collect();
            assert_eq!(
                ids,
                ["org.gnome.Notes.desktop", "com.example.Notes.desktop"]
            );
        }
        other => panic!("expected Ambiguous for Notes, got {other:?}"),
    }

    // Unknown application -> NotFound.
    assert_eq!(catalog.resolve("Nonexistent App"), Resolution::NotFound);

    // Calculator field codes expanded cleanly.
    let calc = catalog.get("org.gnome.Calculator.desktop").unwrap();
    assert_eq!(
        calc.argv,
        [
            "gnome-calculator",
            "--title",
            "Calculator",
            "--icon",
            "org.gnome.Calculator",
            "--ratio=100%"
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn colliding_application_names_offer_numbered_choices_and_launch_chosen_entry() {
    let tmp = TempDir::new().unwrap();
    let before = snap(
        "rev-1",
        0,
        2,
        "w1",
        vec![("w1", "org.gnome.Terminal.desktop", 0, false)],
    );
    let after = snap(
        "rev-2",
        0,
        2,
        "w2",
        vec![
            ("w1", "org.gnome.Terminal.desktop", 0, false),
            ("w2", "example-notes", 0, false),
        ],
    );
    let shell_state = Arc::new(Mutex::new(FakeState {
        views: vec![before.clone(), before, after].into(),
        ..Default::default()
    }));
    let launcher_state = Arc::new(Mutex::new(FakeLauncherState {
        child_statuses: vec![LaunchStatus::Running],
        ..Default::default()
    }));
    let shot_state = Arc::new(Mutex::new(FakeScreenshotState {
        requests: vec![],
        behavior: FakeScreenshotBehavior::Error(CaptureError::Unavailable),
    }));

    let mut ctrl = ShellController::new(
        Box::new(FakeShell {
            state: shell_state.clone(),
        }),
        Box::new(FakeLauncher {
            state: launcher_state.clone(),
        }),
        Box::new(FakeScreenshot { state: shot_state }),
        Box::new(NoopClipboard),
        Box::new(FixedStamp("2026-12-15-14-30-00")),
        fixture_catalog(),
        tmp.path().join("Screenshots"),
    );

    let cancel = CancellationToken::new();
    let first = ctrl.handle(parse("open Notes").unwrap(), &cancel).await;
    let menu = match first {
        Outcome::AppChoices(menu) => menu,
        other => panic!("expected AppChoices, got {other:?}"),
    };
    let spoken = Outcome::AppChoices(menu.clone()).spoken();
    assert!(
        spoken.contains("Number 1, Notes, system."),
        "spoken={spoken}"
    );
    assert!(
        spoken.contains("Number 2, Notes, Flatpak."),
        "spoken={spoken}"
    );
    assert!(launcher_state.lock().unwrap().spawned.is_empty());

    // Operator picks choice 2 (Flatpak Notes).
    let chosen = ctrl.choose_app(&menu, 2, &cancel).await;
    assert_eq!(
        chosen,
        Outcome::AppOpened {
            name: "Notes".into(),
            desktop_id: "com.example.Notes.desktop".into(),
            launched: true,
        }
    );
    // Launched directly as argv without a shell and with %U removed.
    let spawned = launcher_state.lock().unwrap().spawned.clone();
    assert_eq!(spawned.len(), 1);
    assert_eq!(
        spawned[0],
        [
            "/usr/bin/flatpak",
            "run",
            "--branch=stable",
            "--arch=x86_64",
            "--file-forwarding",
            "com.example.Notes",
            "@@u",
            "@@",
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn application_launch_failure_and_timeout_report_plainly_without_retry() {
    let tmp = TempDir::new().unwrap();
    let cancel = CancellationToken::new();

    // Case 1: Immediate spawn error.
    let before = snap(
        "rev-1",
        0,
        2,
        "w1",
        vec![("w1", "org.gnome.Terminal.desktop", 0, false)],
    );
    let shell_state = Arc::new(Mutex::new(FakeState {
        views: vec![before.clone()].into(),
        ..Default::default()
    }));
    let launcher_state = Arc::new(Mutex::new(FakeLauncherState {
        fail_spawn: true,
        ..Default::default()
    }));
    let shot_state = Arc::new(Mutex::new(FakeScreenshotState {
        requests: vec![],
        behavior: FakeScreenshotBehavior::Error(CaptureError::Unavailable),
    }));
    let mut ctrl = ShellController::new(
        Box::new(FakeShell { state: shell_state }),
        Box::new(FakeLauncher {
            state: launcher_state.clone(),
        }),
        Box::new(FakeScreenshot { state: shot_state }),
        Box::new(NoopClipboard),
        Box::new(FixedStamp("2026-12-15-14-30-00")),
        fixture_catalog(),
        tmp.path().join("Screenshots"),
    );
    let out = ctrl
        .handle(parse("open Broken App").unwrap(), &cancel)
        .await;
    assert_eq!(
        out,
        Outcome::AppFailedToStart {
            name: "Broken App".into()
        }
    );
    assert_eq!(launcher_state.lock().unwrap().spawned.len(), 1);

    // Case 2: Process spawns, then exits non-zero without opening a window.
    let shell_state2 = Arc::new(Mutex::new(FakeState {
        views: vec![before.clone()].into(),
        ..Default::default()
    }));
    let launcher_state2 = Arc::new(Mutex::new(FakeLauncherState {
        child_statuses: vec![LaunchStatus::Running, LaunchStatus::Failed(Some(1))],
        ..Default::default()
    }));
    let shot_state2 = Arc::new(Mutex::new(FakeScreenshotState {
        requests: vec![],
        behavior: FakeScreenshotBehavior::Error(CaptureError::Unavailable),
    }));
    let mut ctrl2 = ShellController::new(
        Box::new(FakeShell {
            state: shell_state2,
        }),
        Box::new(FakeLauncher {
            state: launcher_state2.clone(),
        }),
        Box::new(FakeScreenshot { state: shot_state2 }),
        Box::new(NoopClipboard),
        Box::new(FixedStamp("2026-12-15-14-30-00")),
        fixture_catalog(),
        tmp.path().join("Screenshots"),
    );
    let out2 = ctrl2
        .handle(parse("open Broken App").unwrap(), &cancel)
        .await;
    assert_eq!(
        out2,
        Outcome::AppFailedToStart {
            name: "Broken App".into()
        }
    );
    assert_eq!(launcher_state2.lock().unwrap().spawned.len(), 1);

    // Case 3: Process runs (or exits 0) but never opens a window -> simulated 5s timeout, no retry.
    let shell_state3 = Arc::new(Mutex::new(FakeState {
        views: vec![before].into(),
        ..Default::default()
    }));
    let launcher_state3 = Arc::new(Mutex::new(FakeLauncherState {
        child_statuses: vec![LaunchStatus::ExitedZero],
        ..Default::default()
    }));
    let shot_state3 = Arc::new(Mutex::new(FakeScreenshotState {
        requests: vec![],
        behavior: FakeScreenshotBehavior::Error(CaptureError::Unavailable),
    }));
    let mut ctrl3 = ShellController::new(
        Box::new(FakeShell {
            state: shell_state3,
        }),
        Box::new(FakeLauncher {
            state: launcher_state3.clone(),
        }),
        Box::new(FakeScreenshot { state: shot_state3 }),
        Box::new(NoopClipboard),
        Box::new(FixedStamp("2026-12-15-14-30-00")),
        fixture_catalog(),
        tmp.path().join("Screenshots"),
    );
    let out3 = ctrl3.handle(parse("open Settings").unwrap(), &cancel).await;
    assert_eq!(
        out3,
        Outcome::AppNotStarted {
            name: "Settings".into()
        }
    );
    assert_eq!(launcher_state3.lock().unwrap().spawned.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn workspace_switch_move_and_nonexistent_workspace_are_checked_once() {
    let tmp = TempDir::new().unwrap();
    let cancel = CancellationToken::new();

    let ws0 = snap(
        "rev-1",
        0,
        3,
        "w1",
        vec![("w1", "org.gnome.Settings.desktop", 0, false)],
    );
    let ws1 = snap(
        "rev-2",
        1,
        3,
        "w1",
        vec![("w1", "org.gnome.Settings.desktop", 0, false)],
    );
    let moved = snap(
        "rev-3",
        0,
        3,
        "w1",
        vec![("w1", "org.gnome.Settings.desktop", 1, false)],
    );

    let shell_state = Arc::new(Mutex::new(FakeState {
        views: vec![
            ws0.clone(), // nonexistent workspace 5 -> no D-Bus call
            ws0.clone(), // previous on workspace 1 -> AtFirstWorkspace, no D-Bus call
            ws0.clone(), // switch to workspace 2 (before)
            ws0.clone(), // first poll (not yet switched)
            ws1.clone(), // second poll (confirmed on workspace 1)
            ws0.clone(), // move to workspace 2 (before)
            moved,       // poll (confirmed window on workspace 1)
        ]
        .into(),
        ..Default::default()
    }));
    let launcher_state = Arc::new(Mutex::new(FakeLauncherState::default()));
    let shot_state = Arc::new(Mutex::new(FakeScreenshotState {
        requests: vec![],
        behavior: FakeScreenshotBehavior::Error(CaptureError::Unavailable),
    }));

    let mut ctrl = ShellController::new(
        Box::new(FakeShell {
            state: shell_state.clone(),
        }),
        Box::new(FakeLauncher {
            state: launcher_state,
        }),
        Box::new(FakeScreenshot { state: shot_state }),
        Box::new(NoopClipboard),
        Box::new(FixedStamp("2026-12-15-14-30-00")),
        fixture_catalog(),
        tmp.path().join("Screenshots"),
    );

    // Workspace 5 does not exist when workspace_count is 3.
    let missing = ctrl
        .handle(parse("go to workspace 5").unwrap(), &cancel)
        .await;
    assert_eq!(
        missing,
        Outcome::NoSuchWorkspace {
            requested: 5,
            count: Some(3),
        }
    );
    assert!(missing.spoken().contains("does not exist"));

    // Previous on workspace 1 refused without calling Shell.
    let first = ctrl
        .handle(parse("previous workspace").unwrap(), &cancel)
        .await;
    assert_eq!(first, Outcome::AtFirstWorkspace);
    assert!(shell_state.lock().unwrap().shell_calls.is_empty());

    // Switch to workspace 2 confirmed on second poll.
    let switched = ctrl
        .handle(parse("go to workspace two").unwrap(), &cancel)
        .await;
    assert_eq!(switched, Outcome::WorkspaceSwitched { workspace: 2 });
    assert!(switched.spoken().contains("workspace 2"));

    // Move focused window to workspace 2 confirmed in window list.
    let move_out = ctrl
        .handle(parse("move to workspace two").unwrap(), &cancel)
        .await;
    assert_eq!(move_out, Outcome::WindowMovedToWorkspace { workspace: 2 });
    assert!(move_out.spoken().contains("workspace 2"));

    assert_eq!(
        shell_state.lock().unwrap().shell_calls,
        ["switch rev-1 1", "move rev-1 1"]
    );
}

#[tokio::test(start_paused = true)]
async fn screenshot_portal_success_refusal_locked_and_clipboard_policy() {
    let tmp = TempDir::new().unwrap();
    let shots_dir = tmp.path().join("Screenshots");
    let portal_tmp = tmp.path().join("portal");
    fs::create_dir_all(&portal_tmp).unwrap();
    let cancel = CancellationToken::new();

    // 1. Portal refuses screenshot -> clean ScreenshotRefused, no file, no clipboard.
    let before = snap(
        "rev-1",
        0,
        2,
        "w1",
        vec![("w1", "org.gnome.Settings.desktop", 0, false)],
    );
    let shell_state = Arc::new(Mutex::new(FakeState {
        views: vec![before.clone()].into(),
        locked_sequence: vec![Some(false)].into(),
        ..Default::default()
    }));
    let shot_state = Arc::new(Mutex::new(FakeScreenshotState {
        requests: vec![],
        behavior: FakeScreenshotBehavior::Error(CaptureError::Refused),
    }));
    let clipboard_calls = Arc::new(Mutex::new(Vec::new()));
    let mut ctrl = ShellController::new(
        Box::new(FakeShell {
            state: shell_state.clone(),
        }),
        Box::new(FakeLauncher {
            state: Arc::new(Mutex::new(FakeLauncherState::default())),
        }),
        Box::new(FakeScreenshot {
            state: shot_state.clone(),
        }),
        Box::new(FakeClipboard {
            copies: clipboard_calls.clone(),
            succeed: true,
        }),
        Box::new(FixedStamp("2026-12-15-14-30-00")),
        fixture_catalog(),
        shots_dir.clone(),
    );

    let refused = ctrl
        .handle(parse("take a screenshot").unwrap(), &cancel)
        .await;
    assert_eq!(refused, Outcome::ScreenshotRefused);
    assert_eq!(
        ctrl.handle(parse("where did the screenshot go").unwrap(), &cancel)
            .await,
        Outcome::NoScreenshotYet
    );
    assert!(clipboard_calls.lock().unwrap().is_empty());

    // 2. Portal succeeds -> moved into Screenshots, PNG verified, clipboard NOT touched.
    shot_state.lock().unwrap().behavior = FakeScreenshotBehavior::WritePortalFile {
        dir: portal_tmp.clone(),
        width: 1920,
        height: 1080,
    };
    let saved = match ctrl
        .handle(
            parse("take a screenshot of the whole desktop").unwrap(),
            &cancel,
        )
        .await
    {
        Outcome::ScreenshotSaved(s) => s,
        other => panic!("expected ScreenshotSaved, got {other:?}"),
    };
    assert_eq!(saved.filename, "screenshot-desktop-2026-12-15-14-30-00.png");
    assert_eq!(saved.folder_name, "Screenshots");
    assert_eq!((saved.width, saved.height), (1920, 1080));
    assert!(!saved.copied_to_clipboard);
    assert!(saved.path.is_file());
    assert!(clipboard_calls.lock().unwrap().is_empty());

    let where_out = ctrl
        .handle(parse("where did the screenshot go").unwrap(), &cancel)
        .await;
    assert!(
        where_out.spoken().contains(&saved.filename),
        "spoken={}",
        where_out.spoken()
    );

    // 3. Window screenshot with explicit "and copy it" -> requests exact window frame and copies once.
    shot_state.lock().unwrap().behavior = FakeScreenshotBehavior::WriteDestination {
        width: 800,
        height: 600,
    };
    let win_saved = match ctrl
        .handle(
            parse("take a screenshot of this window and copy it").unwrap(),
            &cancel,
        )
        .await
    {
        Outcome::ScreenshotSaved(s) => s,
        other => panic!("expected ScreenshotSaved, got {other:?}"),
    };
    assert!(win_saved.copied_to_clipboard);
    assert_eq!(clipboard_calls.lock().unwrap().len(), 1);
    assert_eq!(
        shot_state.lock().unwrap().requests.last(),
        Some(&CaptureRequest::Window {
            revision: "rev-1".into(),
            frame: [100, 120, 800, 600],
        })
    );

    // 4. Grid cell 5 screenshot computes exact center cell of monitor 0 ([0,0,1920,1080]).
    let _ = ctrl
        .handle(parse("take a screenshot of cell 5").unwrap(), &cancel)
        .await;
    assert_eq!(
        shot_state.lock().unwrap().requests.last(),
        Some(&CaptureRequest::Area {
            revision: "rev-1".into(),
            rect: [640, 360, 640, 360],
        })
    );

    // 5. Locked screen refuses BEFORE calling screenshot backend.
    let before_calls = shot_state.lock().unwrap().requests.len();
    shell_state.lock().unwrap().locked_sequence = vec![Some(true)].into();
    let locked = ctrl
        .handle(parse("take a screenshot of this window").unwrap(), &cancel)
        .await;
    assert_eq!(locked, Outcome::ScreenshotLocked);
    assert_eq!(shot_state.lock().unwrap().requests.len(), before_calls);

    // 6. Screen locks mid-capture -> file discarded and ScreenshotLocked returned.
    shell_state.lock().unwrap().locked_sequence = vec![Some(false), Some(true)].into();
    let mid_lock = ctrl
        .handle(parse("take a screenshot of this screen").unwrap(), &cancel)
        .await;
    assert_eq!(mid_lock, Outcome::ScreenshotLocked);
    assert!(
        !shots_dir
            .join("screenshot-screen-2026-12-15-14-30-00.png")
            .exists()
    );
}

#[test]
fn file_uri_and_user_dirs_and_grid_helpers() {
    assert_eq!(
        file_uri_to_path("file:///home/user/Pictures/My%20Shot.png"),
        Some(PathBuf::from("/home/user/Pictures/My Shot.png"))
    );
    assert_eq!(
        file_uri_to_path("file://localhost/tmp/a.png"),
        Some(PathBuf::from("/tmp/a.png"))
    );
    assert_eq!(file_uri_to_path("file://evil.host/tmp/a.png"), None);
    assert_eq!(file_uri_to_path("https://example.com/a.png"), None);

    let home = Path::new("/home/operator");
    let dirs = "# comment\nXDG_PICTURES_DIR=\"$HOME/Photos\"\n";
    assert_eq!(
        native::parse_user_dirs_pictures(dirs, home),
        Some(PathBuf::from("/home/operator/Photos"))
    );

    assert_eq!(
        grid_cell_rect([0, 0, 1920, 1080], 1),
        Some([0, 0, 640, 360])
    );
    assert_eq!(
        grid_cell_rect([0, 0, 1920, 1080], 9),
        Some([1280, 720, 640, 360])
    );
    assert_eq!(grid_cell_rect([0, 0, 1920, 1080], 0), None);
    assert_eq!(grid_cell_rect([0, 0, 1920, 1080], 10), None);
}

#[tokio::test]
#[ignore = "requires a disposable GNOME Wayland session with dev.heka.Ghost.Desktop and xdg-desktop-portal; run with `cargo nextest run --workspace --run-ignored only -E 'test(=desktop::shell::tests::native_session_smoke)'`"]
async fn native_session_smoke() {
    let bus = zbus::Connection::session().await.unwrap();
    let mut ctrl = ShellController::native(bus).expect("HOME must be set");
    let cancel = CancellationToken::new();
    let ws = ctrl.handle(Command::CurrentWorkspace, &cancel).await;
    assert!(matches!(ws, Outcome::CurrentWorkspace { .. }), "got {ws:?}");
}

#[test]
fn an_explicit_data_path_is_the_whole_catalog() {
    use super::entries::{XdgEnv, default_search_dirs};
    let system = |dirs: &[super::entries::SearchDir]| {
        dirs.iter()
            .filter(|d| d.path.starts_with("/var/lib"))
            .count()
    };
    let unset = XdgEnv {
        home: Some("/home/person".into()),
        ..XdgEnv::default()
    };
    assert_eq!(
        system(&default_search_dirs(&unset)),
        2,
        "unset: Flatpak and Snap"
    );
    let private = XdgEnv {
        xdg_data_dirs: Some("/tmp/session/catalog".into()),
        ..unset.clone()
    };
    let dirs = default_search_dirs(&private);
    assert_eq!(system(&dirs), 0, "{dirs:?}");
    assert!(
        dirs.iter()
            .any(|d| d.path.starts_with("/tmp/session/catalog"))
    );
}
