//! Voice-driven desktop shell actions (ADR 0082, issue #255):
//! - Launch or focus any installed application by its visible desktop-entry
//!   name, offering numbered choices on collision and confirming a new window.
//! - Switch workspaces and move the focused window between workspaces, each
//!   performed once against a Shell revision and verified in the window list.
//! - Take screenshots of a window, monitor, grid cell, or whole desktop through
//!   the screenshot portal or GNOME Shell helper, saved to `Screenshots` with
//!   the filename spoken back, never writing to the clipboard unless asked and
//!   never capturing a locked screen.

pub mod entries;
pub mod native;
pub mod parse;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::time::{sleep, timeout};
use tokio_util::sync::CancellationToken;

use super::windows;

pub use entries::{
    AppEntry, Catalog, EntrySource, LoadOptions, Resolution, SearchDir, XdgEnv,
    default_search_dirs, expand_exec, parse_desktop_entry,
};
pub use native::{
    ArgvLauncher, DbusShell, LocalTimestamp, NoopClipboard, PngError, PngInfo, ScreenshotsEnv,
    file_uri_to_path, resolve_screenshots_dir, verify_png_file,
};
pub use parse::{AppAction, Command, ScreenshotTarget, WorkspaceTarget, parse};

pub type Frame = [i32; 4];

pub const DEFAULT_PAGE: usize = 5;
const APP_START_TIMEOUT: Duration = Duration::from_secs(5);
const WINDOW_OP_TIMEOUT: Duration = Duration::from_secs(2);
const POLL_INTERVAL: Duration = Duration::from_millis(40);
const MAX_FILENAME_ATTEMPTS: u32 = 99;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Monitor {
    pub frame: Option<Frame>,
    pub scale: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Focus {
    pub handle: String,
    pub frame: Option<Frame>,
    pub monitor: Option<u32>,
    pub fullscreen: bool,
    pub showing: Option<bool>,
}

/// The v1 Shell `Windows()` snapshot with optional `workspace_count`.
/// Backwards-compatible with `desktop::windows::Snapshot` and reuses
/// `windows::Place`.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Snapshot {
    pub version: u32,
    pub revision: String,
    pub session: String,
    pub focus_generation: u64,
    pub workspace_generation: u64,
    pub display_generation: u64,
    pub workspace: Option<u32>,
    #[serde(default)]
    pub workspace_count: Option<u32>,
    pub monitors: Vec<Monitor>,
    pub focus: Option<Focus>,
    pub work_area: Option<Frame>,
    pub windows: Vec<windows::Place>,
}

impl Snapshot {
    pub fn valid(&self) -> bool {
        self.version == 1 && !self.session.is_empty() && !self.revision.is_empty()
    }

    pub fn current(&self) -> Option<&windows::Place> {
        self.windows.iter().find(|w| w.focused)
    }

    pub fn place(&self, handle: &str) -> Option<&windows::Place> {
        self.windows.iter().find(|w| w.handle == handle)
    }

    pub fn showing(&self) -> Option<(&windows::Place, &Focus)> {
        let focus = self.focus.as_ref()?;
        let place = self.current()?;
        (focus.showing == Some(true) && place.target.as_ref() == Some(&focus.handle))
            .then_some((place, focus))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellCallResult {
    Accepted,
    Refused,
    Unsupported,
    Lost,
}

#[async_trait]
pub trait ShellPort: Send + Sync {
    async fn windows(&self) -> Option<Snapshot>;
    async fn screen_locked(&self) -> Option<bool>;
    async fn focus(&self, revision: &str, handle: &str) -> ShellCallResult;
    async fn switch_workspace(&self, revision: &str, index: u32) -> ShellCallResult;
    async fn move_to_workspace(&self, revision: &str, index: u32) -> ShellCallResult;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchStatus {
    Running,
    ExitedZero,
    Failed(Option<i32>),
}

pub trait LaunchedProcess: Send {
    fn try_status(&mut self) -> LaunchStatus;
}

#[async_trait]
pub trait AppLauncher: Send + Sync {
    /// Launch `entry.argv` directly without a shell and without screen text.
    async fn spawn(&self, entry: &AppEntry) -> Result<Box<dyn LaunchedProcess>, LaunchStatus>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureRequest {
    Desktop,
    Window { revision: String, frame: Frame },
    Area { revision: String, rect: Frame },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureError {
    Refused,
    Locked,
    Unsupported,
    Unavailable,
    Cancelled,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CapturedFile {
    AtDestination,
    PortalFile(PathBuf),
}

#[async_trait]
pub trait ScreenshotPort: Send + Sync {
    async fn capture(
        &self,
        request: &CaptureRequest,
        destination: &Path,
        cancel: &CancellationToken,
    ) -> Result<CapturedFile, CaptureError>;
}

#[async_trait]
pub trait ClipboardPort: Send + Sync {
    async fn copy_png(&self, path: &Path) -> bool;
}

pub trait TimestampSource: Send + Sync {
    fn now_stamp(&self) -> String;
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppChoice {
    pub number: u64,
    pub desktop_id: String,
    pub label: String,
}

impl fmt::Debug for AppChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppChoice")
            .field("number", &self.number)
            .field("desktop_id", &self.desktop_id)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppMenu {
    pub action: AppAction,
    pub choices: Vec<AppChoice>,
}

impl fmt::Debug for AppMenu {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppMenu")
            .field("action", &self.action)
            .field("count", &self.choices.len())
            .finish()
    }
}

impl AppMenu {
    pub fn from_entries(action: AppAction, entries: &[AppEntry]) -> Self {
        let distinct_sources: HashSet<EntrySource> = entries.iter().map(|e| e.source).collect();
        let disambiguate_source = distinct_sources.len() > 1;
        let mut seen_name_source = HashSet::new();
        let mut has_same_source_collision = false;
        for entry in entries {
            if !seen_name_source.insert((entry.name.to_lowercase(), entry.source)) {
                has_same_source_collision = true;
                break;
            }
        }
        let choices = entries
            .iter()
            .enumerate()
            .map(|(i, e)| AppChoice {
                number: (i + 1) as u64,
                desktop_id: e.desktop_id.clone(),
                label: e.spoken_choice(disambiguate_source, has_same_source_collision),
            })
            .collect();
        Self { action, choices }
    }

    pub fn read(&self, offset: usize, page: usize) -> String {
        let mut lines: Vec<String> = self
            .choices
            .iter()
            .skip(offset)
            .take(page)
            .map(|c| format!("Number {}, {}.", c.number, c.label))
            .collect();
        if offset + page < self.choices.len() {
            lines.push("Say next for more.".into());
        }
        lines.join(" ")
    }

    pub fn choice(&self, number: u64) -> Option<&AppChoice> {
        self.choices.iter().find(|c| c.number == number)
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedScreenshot {
    pub filename: String,
    pub folder_name: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub target: ScreenshotTarget,
    pub copied_to_clipboard: bool,
    pub clipboard_requested: bool,
}

impl fmt::Debug for SavedScreenshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SavedScreenshot")
            .field("bytes", &self.bytes)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("target", &self.target)
            .field("copied_to_clipboard", &self.copied_to_clipboard)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Outcome {
    AppOpened {
        name: String,
        desktop_id: String,
        launched: bool,
    },
    AppAlreadyFocused {
        name: String,
    },
    AppChoices(AppMenu),
    AppMultipleWindows {
        name: String,
    },
    AppNotFound {
        query: String,
    },
    AppFailedToStart {
        name: String,
    },
    AppNotStarted {
        name: String,
    },
    WorkspaceSwitched {
        workspace: u32,
    },
    AlreadyOnWorkspace {
        workspace: u32,
    },
    CurrentWorkspace {
        workspace: u32,
        count: Option<u32>,
    },
    WindowMovedToWorkspace {
        workspace: u32,
    },
    AlreadyOnTargetWorkspace {
        workspace: u32,
    },
    NoSuchWorkspace {
        requested: u32,
        count: Option<u32>,
    },
    AtFirstWorkspace,
    AtLastWorkspace {
        count: u32,
    },
    NoMovableWindow,
    ScreenshotSaved(SavedScreenshot),
    ScreenshotLocation(SavedScreenshot),
    NoScreenshotYet,
    ScreenshotRefused,
    ScreenshotLocked,
    ScreenshotTargetUnavailable {
        target: ScreenshotTarget,
    },
    ScreenshotFailed,
    Unsupported,
    Unavailable,
    Refused,
    Uncertain,
    Cancelled,
}

impl fmt::Debug for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AppOpened {
                desktop_id,
                launched,
                ..
            } => f
                .debug_struct("AppOpened")
                .field("desktop_id", desktop_id)
                .field("launched", launched)
                .finish(),
            Self::AppAlreadyFocused { .. } => f.write_str("AppAlreadyFocused(..)"),
            Self::AppChoices(menu) => f.debug_tuple("AppChoices").field(menu).finish(),
            Self::AppMultipleWindows { .. } => f.write_str("AppMultipleWindows(..)"),
            Self::AppNotFound { .. } => f.write_str("AppNotFound(..)"),
            Self::AppFailedToStart { .. } => f.write_str("AppFailedToStart(..)"),
            Self::AppNotStarted { .. } => f.write_str("AppNotStarted(..)"),
            Self::WorkspaceSwitched { workspace } => f
                .debug_struct("WorkspaceSwitched")
                .field("workspace", workspace)
                .finish(),
            Self::AlreadyOnWorkspace { workspace } => f
                .debug_struct("AlreadyOnWorkspace")
                .field("workspace", workspace)
                .finish(),
            Self::CurrentWorkspace { workspace, count } => f
                .debug_struct("CurrentWorkspace")
                .field("workspace", workspace)
                .field("count", count)
                .finish(),
            Self::WindowMovedToWorkspace { workspace } => f
                .debug_struct("WindowMovedToWorkspace")
                .field("workspace", workspace)
                .finish(),
            Self::AlreadyOnTargetWorkspace { workspace } => f
                .debug_struct("AlreadyOnTargetWorkspace")
                .field("workspace", workspace)
                .finish(),
            Self::NoSuchWorkspace { requested, count } => f
                .debug_struct("NoSuchWorkspace")
                .field("requested", requested)
                .field("count", count)
                .finish(),
            Self::AtFirstWorkspace => f.write_str("AtFirstWorkspace"),
            Self::AtLastWorkspace { count } => f
                .debug_struct("AtLastWorkspace")
                .field("count", count)
                .finish(),
            Self::NoMovableWindow => f.write_str("NoMovableWindow"),
            Self::ScreenshotSaved(s) => f.debug_tuple("ScreenshotSaved").field(s).finish(),
            Self::ScreenshotLocation(s) => f.debug_tuple("ScreenshotLocation").field(s).finish(),
            Self::NoScreenshotYet => f.write_str("NoScreenshotYet"),
            Self::ScreenshotRefused => f.write_str("ScreenshotRefused"),
            Self::ScreenshotLocked => f.write_str("ScreenshotLocked"),
            Self::ScreenshotTargetUnavailable { target } => f
                .debug_struct("ScreenshotTargetUnavailable")
                .field("target", target)
                .finish(),
            Self::ScreenshotFailed => f.write_str("ScreenshotFailed"),
            Self::Unsupported => f.write_str("Unsupported"),
            Self::Unavailable => f.write_str("Unavailable"),
            Self::Refused => f.write_str("Refused"),
            Self::Uncertain => f.write_str("Uncertain"),
            Self::Cancelled => f.write_str("Cancelled"),
        }
    }
}

impl Outcome {
    /// Spoken feedback for the operator. Never parse these words as commands.
    pub fn spoken(&self) -> String {
        match self {
            Self::AppOpened { name, launched, .. } => {
                if *launched {
                    format!("Opened {name}.")
                } else {
                    format!("Switched to {name}.")
                }
            }
            Self::AppAlreadyFocused { name } => format!("{name} is already open."),
            Self::AppChoices(menu) => {
                format!(
                    "More than one application matches. {} Say a number to open one.",
                    menu.read(0, DEFAULT_PAGE)
                )
            }
            Self::AppMultipleWindows { name } => {
                format!("More than one {name} window is open. Say list windows to choose one.")
            }
            Self::AppNotFound { query } => {
                let clean: String = query.chars().filter(|c| !c.is_control()).take(64).collect();
                format!("I couldn't find an application called {clean}.")
            }
            Self::AppFailedToStart { name } => format!("{name} failed to start."),
            Self::AppNotStarted { name } => {
                format!("{name} did not open a window. Check whether it is still starting.")
            }
            Self::WorkspaceSwitched { workspace } => format!("Switched to workspace {workspace}."),
            Self::AlreadyOnWorkspace { workspace } => {
                format!("Already on workspace {workspace}.")
            }
            Self::CurrentWorkspace { workspace, count } => match count {
                Some(total) => format!("You are on workspace {workspace} of {total}."),
                None => format!("You are on workspace {workspace}."),
            },
            Self::WindowMovedToWorkspace { workspace } => {
                format!("Moved window to workspace {workspace}.")
            }
            Self::AlreadyOnTargetWorkspace { workspace } => {
                format!("This window is already on workspace {workspace}.")
            }
            Self::NoSuchWorkspace { requested, count } => match count {
                Some(total) => {
                    format!("Workspace {requested} does not exist. There are {total} workspaces.")
                }
                None => format!("Workspace {requested} does not exist."),
            },
            Self::AtFirstWorkspace => "You are already on the first workspace.".into(),
            Self::AtLastWorkspace { count } => {
                format!("You are already on the last workspace, workspace {count}.")
            }
            Self::NoMovableWindow => {
                "There is no focused window I can move to another workspace.".into()
            }
            Self::ScreenshotSaved(saved) => {
                if saved.copied_to_clipboard {
                    format!(
                        "Saved {} in {} and copied it to the clipboard.",
                        saved.filename, saved.folder_name
                    )
                } else if saved.clipboard_requested {
                    format!(
                        "Saved {} in {}. I couldn't copy it to the clipboard.",
                        saved.filename, saved.folder_name
                    )
                } else {
                    format!("Saved {} in {}.", saved.filename, saved.folder_name)
                }
            }
            Self::ScreenshotLocation(saved) => {
                format!(
                    "The last screenshot is {} in {}.",
                    saved.filename, saved.folder_name
                )
            }
            Self::NoScreenshotYet => "No screenshot has been taken in this session.".into(),
            Self::ScreenshotRefused => "Screenshot permission was refused.".into(),
            Self::ScreenshotLocked => "The screen is locked. I won't take a screenshot.".into(),
            Self::ScreenshotTargetUnavailable { target } => match target {
                ScreenshotTarget::Window => {
                    "I couldn't capture this window. Check that a window is focused and the desktop helper is up to date.".into()
                }
                ScreenshotTarget::Screen { .. } => {
                    "I couldn't capture that screen. Check that the desktop helper is up to date.".into()
                }
                ScreenshotTarget::GridCell(_) => {
                    "I couldn't capture that grid cell. Check that the desktop helper is up to date.".into()
                }
                ScreenshotTarget::Desktop => "I couldn't capture the desktop.".into(),
            },
            Self::ScreenshotFailed => "I couldn't save the screenshot.".into(),
            Self::Unsupported => "The desktop helper doesn't support that action yet.".into(),
            Self::Unavailable => {
                "I can't reach the window helper. You can still ask for help.".into()
            }
            Self::Refused => {
                "I couldn't do that. Check what is focused before trying again.".into()
            }
            Self::Uncertain => {
                "I couldn't verify that. Check the desktop before trying again.".into()
            }
            Self::Cancelled => "Cancelled.".into(),
        }
    }
}

/// Compute a 3x3 grid cell rectangle in stage coordinates matching
/// `desktop::pointer::grid::Grid::marks`.
pub fn grid_cell_rect(bounds: Frame, cell: u8) -> Option<Frame> {
    let [x, y, w, h] = bounds;
    if !(1..=9).contains(&cell) || w < 3 || h < 3 {
        return None;
    }
    let split = |n: i32, start: i32, length: i32| {
        start.checked_add((i64::from(n) * i64::from(length) / 3) as i32)
    };
    let i = i32::from(cell - 1);
    let (row, col) = (i / 3, i % 3);
    let left = split(col, x, w)?;
    let top = split(row, y, h)?;
    let right = split(col + 1, x, w)?;
    let bottom = split(row + 1, y, h)?;
    let cw = right.checked_sub(left)?;
    let ch = bottom.checked_sub(top)?;
    (cw > 0 && ch > 0).then_some([left, top, cw, ch])
}

/// Stateful controller for desktop shell actions inside the desktop worker.
pub struct ShellController {
    shell: Box<dyn ShellPort>,
    launcher: Box<dyn AppLauncher>,
    screenshot: Box<dyn ScreenshotPort>,
    clipboard: Box<dyn ClipboardPort>,
    timestamps: Box<dyn TimestampSource>,
    catalog: Catalog,
    screenshots_dir: PathBuf,
    last_screenshot: Option<SavedScreenshot>,
}

impl ShellController {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        shell: Box<dyn ShellPort>,
        launcher: Box<dyn AppLauncher>,
        screenshot: Box<dyn ScreenshotPort>,
        clipboard: Box<dyn ClipboardPort>,
        timestamps: Box<dyn TimestampSource>,
        catalog: Catalog,
        screenshots_dir: PathBuf,
    ) -> Self {
        Self {
            shell,
            launcher,
            screenshot,
            clipboard,
            timestamps,
            catalog,
            screenshots_dir,
            last_screenshot: None,
        }
    }

    /// Construct a native GNOME Wayland controller backed by the session bus,
    /// installed desktop entries, direct `argv` execution, and the operator's
    /// XDG `Screenshots` folder.
    pub fn native(bus: zbus::Connection) -> Option<Self> {
        let screenshots_dir = resolve_screenshots_dir(&ScreenshotsEnv::from_process())?;
        let dbus = DbusShell::new(bus);
        Some(Self::new(
            Box::new(dbus.clone()),
            Box::new(ArgvLauncher),
            Box::new(dbus),
            Box::new(NoopClipboard),
            Box::new(LocalTimestamp),
            Catalog::load_default(),
            screenshots_dir,
        ))
    }

    pub fn set_catalog(&mut self, catalog: Catalog) {
        self.catalog = catalog;
    }

    pub fn reload_catalog_from_dirs(&mut self, dirs: &[SearchDir], options: &LoadOptions) {
        self.catalog = Catalog::load_from_dirs(dirs, options);
    }

    pub fn last_screenshot(&self) -> Option<&SavedScreenshot> {
        self.last_screenshot.as_ref()
    }

    pub async fn handle(&mut self, command: Command, cancel: &CancellationToken) -> Outcome {
        if cancel.is_cancelled() {
            return Outcome::Cancelled;
        }
        match command {
            Command::OpenApp { action, query } => self.open_app(action, &query, cancel).await,
            Command::SwitchWorkspace(target) => self.switch_workspace(target, cancel).await,
            Command::MoveWindowToWorkspace(target) => {
                self.move_window_to_workspace(target, cancel).await
            }
            Command::CurrentWorkspace => self.current_workspace().await,
            Command::Screenshot {
                target,
                copy_to_clipboard,
            } => {
                self.take_screenshot(target, copy_to_clipboard, cancel)
                    .await
            }
            Command::WhereScreenshot => match &self.last_screenshot {
                Some(saved) => Outcome::ScreenshotLocation(saved.clone()),
                None => Outcome::NoScreenshotYet,
            },
        }
    }

    /// Resolve a numbered choice from a previously announced [`AppMenu`].
    pub async fn choose_app(
        &mut self,
        menu: &AppMenu,
        number: u64,
        cancel: &CancellationToken,
    ) -> Outcome {
        if cancel.is_cancelled() {
            return Outcome::Cancelled;
        }
        let Some(choice) = menu.choice(number) else {
            return Outcome::Refused;
        };
        let Some(entry) = self.catalog.get(&choice.desktop_id).cloned() else {
            return Outcome::AppNotFound {
                query: choice.label.clone(),
            };
        };
        self.open_entry(menu.action, &entry, cancel).await
    }

    async fn read_snapshot(&self) -> Option<Snapshot> {
        let snap = self.shell.windows().await?;
        snap.valid().then_some(snap)
    }

    async fn open_app(
        &mut self,
        action: AppAction,
        query: &str,
        cancel: &CancellationToken,
    ) -> Outcome {
        match self.catalog.resolve(query) {
            Resolution::NotFound => Outcome::AppNotFound {
                query: query.to_owned(),
            },
            Resolution::Ambiguous(entries) => {
                Outcome::AppChoices(AppMenu::from_entries(action, &entries))
            }
            Resolution::Unique(entry) => self.open_entry(action, &entry, cancel).await,
        }
    }

    async fn open_entry(
        &mut self,
        action: AppAction,
        entry: &AppEntry,
        cancel: &CancellationToken,
    ) -> Outcome {
        if cancel.is_cancelled() {
            return Outcome::Cancelled;
        }
        let Some(before) = self.read_snapshot().await else {
            return Outcome::Unavailable;
        };
        let name = entry.spoken_name();

        // For "open <app>", focus an already-open single window instead of
        // spawning a duplicate. "launch <app>" always starts a new window.
        if action == AppAction::Open {
            let existing: Vec<&windows::Place> = before
                .windows
                .iter()
                .filter(|w| {
                    w.app_id
                        .as_deref()
                        .is_some_and(|id| entry.matches_window_app_id(id))
                })
                .collect();
            match existing.as_slice() {
                [place] => {
                    if place.focused {
                        return Outcome::AppAlreadyFocused { name };
                    }
                    if place.target.is_none() {
                        return Outcome::AppMultipleWindows { name };
                    }
                    return self.focus_existing(&before, place, entry, cancel).await;
                }
                many if many.len() > 1 => {
                    return Outcome::AppMultipleWindows { name };
                }
                _ => {}
            }
        }

        // Launch directly as argv (never through a shell, never with screen text).
        let mut child = match self.launcher.spawn(entry).await {
            Ok(child) => child,
            Err(_) => return Outcome::AppFailedToStart { name },
        };

        let result = timeout(APP_START_TIMEOUT, async {
            loop {
                if cancel.is_cancelled() {
                    return Outcome::Cancelled;
                }
                let child_status = child.try_status();
                if let Some(after) = self.read_snapshot().await {
                    if after.session != before.session {
                        return Outcome::Uncertain;
                    }
                    if has_new_app_window(&before, &after, entry) {
                        return Outcome::AppOpened {
                            name: name.clone(),
                            desktop_id: entry.desktop_id.clone(),
                            launched: true,
                        };
                    }
                }
                if matches!(child_status, LaunchStatus::Failed(_)) {
                    return Outcome::AppFailedToStart { name: name.clone() };
                }
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Outcome::Cancelled,
                    _ = sleep(POLL_INTERVAL) => {}
                }
            }
        })
        .await;

        result.unwrap_or(Outcome::AppNotStarted { name })
    }

    async fn focus_existing(
        &self,
        before: &Snapshot,
        place: &windows::Place,
        entry: &AppEntry,
        cancel: &CancellationToken,
    ) -> Outcome {
        let name = entry.spoken_name();
        match self.shell.focus(&before.revision, &place.handle).await {
            ShellCallResult::Accepted => {}
            ShellCallResult::Refused => return Outcome::Refused,
            ShellCallResult::Unsupported => return Outcome::Unsupported,
            ShellCallResult::Lost => return Outcome::Uncertain,
        }
        let target_handle = place.handle.as_str();
        let target_leaf = place.target.as_deref();
        let result = timeout(WINDOW_OP_TIMEOUT, async {
            loop {
                if cancel.is_cancelled() {
                    return Outcome::Cancelled;
                }
                if let Some(after) = self.read_snapshot().await {
                    if after.session != before.session {
                        return Outcome::Uncertain;
                    }
                    if let Some((focused, _)) = after.showing()
                        && focused.handle == target_handle
                        && focused.target.as_deref() == target_leaf
                    {
                        return Outcome::AppOpened {
                            name: name.clone(),
                            desktop_id: entry.desktop_id.clone(),
                            launched: false,
                        };
                    }
                } else {
                    return Outcome::Uncertain;
                }
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Outcome::Cancelled,
                    _ = sleep(POLL_INTERVAL) => {}
                }
            }
        })
        .await;
        result.unwrap_or(Outcome::Uncertain)
    }

    async fn current_workspace(&self) -> Outcome {
        let Some(before) = self.read_snapshot().await else {
            return Outcome::Unavailable;
        };
        let Some(active) = before.workspace else {
            return Outcome::Unavailable;
        };
        Outcome::CurrentWorkspace {
            workspace: active.saturating_add(1),
            count: before.workspace_count,
        }
    }

    fn resolve_workspace_index(before: &Snapshot, target: WorkspaceTarget) -> Result<u32, Outcome> {
        let current = before.workspace.ok_or(Outcome::Unavailable)?;
        let count = before.workspace_count;
        match target {
            WorkspaceTarget::Index(index) => {
                if let Some(total) = count
                    && index >= total
                {
                    return Err(Outcome::NoSuchWorkspace {
                        requested: index.saturating_add(1),
                        count: Some(total),
                    });
                }
                Ok(index)
            }
            WorkspaceTarget::Next => {
                let next = current.checked_add(1).ok_or(Outcome::Refused)?;
                if let Some(total) = count
                    && next >= total
                {
                    return Err(Outcome::AtLastWorkspace { count: total });
                }
                Ok(next)
            }
            WorkspaceTarget::Previous => {
                if current == 0 {
                    return Err(Outcome::AtFirstWorkspace);
                }
                Ok(current - 1)
            }
        }
    }

    async fn switch_workspace(
        &self,
        target: WorkspaceTarget,
        cancel: &CancellationToken,
    ) -> Outcome {
        if cancel.is_cancelled() {
            return Outcome::Cancelled;
        }
        let Some(before) = self.read_snapshot().await else {
            return Outcome::Unavailable;
        };
        let current = match before.workspace {
            Some(ws) => ws,
            None => return Outcome::Unavailable,
        };
        let target_index = match Self::resolve_workspace_index(&before, target) {
            Ok(idx) => idx,
            Err(outcome) => return outcome,
        };
        if target_index == current {
            return Outcome::AlreadyOnWorkspace {
                workspace: current.saturating_add(1),
            };
        }

        match self
            .shell
            .switch_workspace(&before.revision, target_index)
            .await
        {
            ShellCallResult::Accepted => {}
            ShellCallResult::Refused => {
                if before.workspace_count.is_none() {
                    return Outcome::NoSuchWorkspace {
                        requested: target_index.saturating_add(1),
                        count: None,
                    };
                }
                return Outcome::Refused;
            }
            ShellCallResult::Unsupported => return Outcome::Unsupported,
            ShellCallResult::Lost => return Outcome::Uncertain,
        }

        let result = timeout(WINDOW_OP_TIMEOUT, async {
            loop {
                if cancel.is_cancelled() {
                    return Outcome::Cancelled;
                }
                let Some(after) = self.read_snapshot().await else {
                    return Outcome::Uncertain;
                };
                if after.session != before.session {
                    return Outcome::Uncertain;
                }
                if after.workspace == Some(target_index) {
                    return Outcome::WorkspaceSwitched {
                        workspace: target_index.saturating_add(1),
                    };
                }
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Outcome::Cancelled,
                    _ = sleep(POLL_INTERVAL) => {}
                }
            }
        })
        .await;
        result.unwrap_or(Outcome::Uncertain)
    }

    async fn move_window_to_workspace(
        &self,
        target: WorkspaceTarget,
        cancel: &CancellationToken,
    ) -> Outcome {
        if cancel.is_cancelled() {
            return Outcome::Cancelled;
        }
        let Some(before) = self.read_snapshot().await else {
            return Outcome::Unavailable;
        };
        let Some((place, _focus)) = before.showing() else {
            return Outcome::NoMovableWindow;
        };
        if place.dialog {
            return Outcome::NoMovableWindow;
        }
        let target_index = match Self::resolve_workspace_index(&before, target) {
            Ok(idx) => idx,
            Err(outcome) => return outcome,
        };
        if place.workspace == Some(target_index) {
            return Outcome::AlreadyOnTargetWorkspace {
                workspace: target_index.saturating_add(1),
            };
        }

        let handle = place.handle.clone();
        match self
            .shell
            .move_to_workspace(&before.revision, target_index)
            .await
        {
            ShellCallResult::Accepted => {}
            ShellCallResult::Refused => {
                if before.workspace_count.is_none() {
                    return Outcome::NoSuchWorkspace {
                        requested: target_index.saturating_add(1),
                        count: None,
                    };
                }
                return Outcome::Refused;
            }
            ShellCallResult::Unsupported => return Outcome::Unsupported,
            ShellCallResult::Lost => return Outcome::Uncertain,
        }

        let result = timeout(WINDOW_OP_TIMEOUT, async {
            loop {
                if cancel.is_cancelled() {
                    return Outcome::Cancelled;
                }
                let Some(after) = self.read_snapshot().await else {
                    return Outcome::Uncertain;
                };
                if after.session != before.session {
                    return Outcome::Uncertain;
                }
                if after
                    .place(&handle)
                    .is_some_and(|p| p.workspace == Some(target_index))
                {
                    return Outcome::WindowMovedToWorkspace {
                        workspace: target_index.saturating_add(1),
                    };
                }
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Outcome::Cancelled,
                    _ = sleep(POLL_INTERVAL) => {}
                }
            }
        })
        .await;
        result.unwrap_or(Outcome::Uncertain)
    }

    async fn take_screenshot(
        &mut self,
        target: ScreenshotTarget,
        copy_to_clipboard: bool,
        cancel: &CancellationToken,
    ) -> Outcome {
        if cancel.is_cancelled() {
            return Outcome::Cancelled;
        }
        // Fail closed on lock state: never capture a locked screen or an
        // unverifiable lock state.
        match self.shell.screen_locked().await {
            Some(true) => return Outcome::ScreenshotLocked,
            Some(false) => {}
            None => return Outcome::Unavailable,
        }

        let before = self.read_snapshot().await;
        let request = match target {
            ScreenshotTarget::Desktop => CaptureRequest::Desktop,
            ScreenshotTarget::Window => {
                let Some(ref snap) = before else {
                    return Outcome::Unavailable;
                };
                let Some((_place, focus)) = snap.showing() else {
                    return Outcome::ScreenshotTargetUnavailable { target };
                };
                let Some(frame) = focus.frame.filter(|f| f[2] > 0 && f[3] > 0) else {
                    return Outcome::ScreenshotTargetUnavailable { target };
                };
                CaptureRequest::Window {
                    revision: snap.revision.clone(),
                    frame,
                }
            }
            ScreenshotTarget::Screen { monitor } => {
                let Some(ref snap) = before else {
                    return Outcome::Unavailable;
                };
                let idx = monitor.or_else(|| snap.focus.as_ref().and_then(|f| f.monitor));
                let Some(frame) = idx
                    .and_then(|i| snap.monitors.get(i as usize))
                    .and_then(|m| m.frame)
                    .filter(|f| f[2] > 0 && f[3] > 0)
                else {
                    return Outcome::ScreenshotTargetUnavailable { target };
                };
                CaptureRequest::Area {
                    revision: snap.revision.clone(),
                    rect: frame,
                }
            }
            ScreenshotTarget::GridCell(cell) => {
                let Some(ref snap) = before else {
                    return Outcome::Unavailable;
                };
                let idx = snap.focus.as_ref().and_then(|f| f.monitor);
                let Some(rect) = idx
                    .and_then(|i| snap.monitors.get(i as usize))
                    .and_then(|m| m.frame)
                    .and_then(|frame| grid_cell_rect(frame, cell))
                else {
                    return Outcome::ScreenshotTargetUnavailable { target };
                };
                CaptureRequest::Area {
                    revision: snap.revision.clone(),
                    rect,
                }
            }
        };

        if fs::create_dir_all(&self.screenshots_dir).is_err() {
            return Outcome::ScreenshotFailed;
        }
        let Some((filename, dest_path)) = self.allocate_screenshot_path(target) else {
            return Outcome::ScreenshotFailed;
        };

        let captured = match self.screenshot.capture(&request, &dest_path, cancel).await {
            Ok(captured) => captured,
            Err(CaptureError::Refused) => return Outcome::ScreenshotRefused,
            Err(CaptureError::Locked) => return Outcome::ScreenshotLocked,
            Err(CaptureError::Cancelled) => return Outcome::Cancelled,
            Err(CaptureError::Unsupported) => {
                return Outcome::ScreenshotTargetUnavailable { target };
            }
            Err(CaptureError::Unavailable) => return Outcome::Unavailable,
            Err(CaptureError::Failed) => return Outcome::ScreenshotFailed,
        };

        // Re-verify lock state after capture; if the session locked mid-capture,
        // discard any captured image immediately.
        if self.shell.screen_locked().await != Some(false) {
            match &captured {
                CapturedFile::AtDestination => {
                    let _ = fs::remove_file(&dest_path);
                }
                CapturedFile::PortalFile(portal_path) => {
                    let _ = fs::remove_file(portal_path);
                }
            }
            return Outcome::ScreenshotLocked;
        }

        if let CapturedFile::PortalFile(portal_path) = captured {
            if verify_png_file(&portal_path).is_err() {
                return Outcome::ScreenshotFailed;
            }
            if move_into_screenshots(&portal_path, &dest_path).is_err() {
                return Outcome::ScreenshotFailed;
            }
        }

        let Ok(info) = verify_png_file(&dest_path) else {
            let _ = fs::remove_file(&dest_path);
            return Outcome::ScreenshotFailed;
        };

        // Never touch the clipboard unless the operator explicitly asked.
        let copied_to_clipboard = if copy_to_clipboard {
            self.clipboard.copy_png(&dest_path).await
        } else {
            false
        };

        let folder_name = self
            .screenshots_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Screenshots")
            .to_owned();
        let saved = SavedScreenshot {
            filename,
            folder_name,
            path: dest_path,
            bytes: info.bytes,
            width: info.width,
            height: info.height,
            target,
            copied_to_clipboard,
            clipboard_requested: copy_to_clipboard,
        };
        self.last_screenshot = Some(saved.clone());
        Outcome::ScreenshotSaved(saved)
    }

    fn allocate_screenshot_path(&self, target: ScreenshotTarget) -> Option<(String, PathBuf)> {
        let stamp: String = self
            .timestamps
            .now_stamp()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .take(32)
            .collect();
        if stamp.is_empty() {
            return None;
        }
        let kind = match target {
            ScreenshotTarget::Window => "window",
            ScreenshotTarget::Screen { .. } => "screen",
            ScreenshotTarget::Desktop => "desktop",
            ScreenshotTarget::GridCell(cell) => {
                let stem = format!("screenshot-cell-{cell}-{stamp}");
                return unique_png_path(&self.screenshots_dir, &stem);
            }
        };
        let stem = format!("screenshot-{kind}-{stamp}");
        unique_png_path(&self.screenshots_dir, &stem)
    }
}

fn has_new_app_window(before: &Snapshot, after: &Snapshot, entry: &AppEntry) -> bool {
    after.windows.iter().any(|w| {
        before.place(&w.handle).is_none()
            && w.app_id
                .as_deref()
                .is_some_and(|id| entry.matches_window_app_id(id))
    })
}

fn unique_png_path(dir: &Path, stem: &str) -> Option<(String, PathBuf)> {
    let first_name = format!("{stem}.png");
    let first_path = dir.join(&first_name);
    if !first_path.exists() {
        return Some((first_name, first_path));
    }
    for n in 2..=MAX_FILENAME_ATTEMPTS {
        let name = format!("{stem}-{n}.png");
        let path = dir.join(&name);
        if !path.exists() {
            return Some((name, path));
        }
    }
    None
}

fn move_into_screenshots(source: &Path, dest: &Path) -> io::Result<()> {
    if source == dest {
        return Ok(());
    }
    let mut src = fs::File::open(source)?;
    let mut dst = OpenOptions::new().write(true).create_new(true).open(dest)?;
    io::copy(&mut src, &mut dst)?;
    dst.sync_all()?;
    let _ = fs::remove_file(source);
    Ok(())
}
