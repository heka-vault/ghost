//! Native GNOME Wayland adapters for desktop shell actions (ADR 0082, #255):
//! - D-Bus client for `dev.heka.Ghost.Desktop` (window list, focus, workspaces,
//!   and targeted Shell screenshots)
//! - Lock screen check via `org.gnome.Shell.ScreenShield` / `org.gnome.ScreenSaver`
//! - XDG Desktop Portal screenshot client (`org.freedesktop.portal.Screenshot`,
//!   always `interactive=false`)
//! - Direct `argv` launcher (`tokio::process::Command`, never via a shell)
//! - Pure-Rust PNG header verification and XDG `Screenshots` folder resolution

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use tokio::process::{Child, Command as ProcessCommand};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use zbus::message::Type;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream};

use super::entries::AppEntry;
use super::{
    AppLauncher, CaptureError, CaptureRequest, CapturedFile, ClipboardPort, LaunchStatus,
    LaunchedProcess, ScreenshotPort, ShellCallResult, ShellPort, Snapshot, TimestampSource,
};

pub const DESKTOP_NAME: &str = "dev.heka.Ghost.Desktop";
pub const DESKTOP_PATH: &str = "/dev/heka/Ghost/Desktop";
const SHIELD_NAME: &str = "org.gnome.Shell.ScreenShield";
const SAVER_NAME: &str = "org.gnome.ScreenSaver";
const SAVER_PATH: &str = "/org/gnome/ScreenSaver";
const PORTAL_NAME: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_SCREENSHOT: &str = "org.freedesktop.portal.Screenshot";
const PORTAL_REQUEST: &str = "org.freedesktop.portal.Request";
const DBUS_NAME: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";

const DBUS_TIMEOUT: Duration = Duration::from_millis(500);
const PORTAL_TIMEOUT: Duration = Duration::from_secs(10);
const SHELL_SCREENSHOT_TIMEOUT: Duration = Duration::from_secs(5);
const CLOSE_TIMEOUT: Duration = Duration::from_millis(200);

pub const MAX_SCREENSHOT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SCREENSHOT_DIM: u32 = 32_768;
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PngInfo {
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PngError {
    NotRegularFile,
    InvalidSize,
    InvalidHeader,
    Io,
}

/// Verify that `path` is a regular, non-symlink PNG file within size bounds
/// and extract its byte size and IHDR pixel dimensions.
pub fn verify_png_file(path: &Path) -> Result<PngInfo, PngError> {
    let meta = fs::symlink_metadata(path).map_err(|_| PngError::Io)?;
    if !meta.file_type().is_file() {
        return Err(PngError::NotRegularFile);
    }
    let bytes = meta.len();
    if !(33..=MAX_SCREENSHOT_BYTES).contains(&bytes) {
        return Err(PngError::InvalidSize);
    }
    let mut file = File::open(path).map_err(|_| PngError::Io)?;
    let mut header = [0u8; 24];
    file.read_exact(&mut header).map_err(|_| PngError::Io)?;
    if header[0..8] != PNG_SIGNATURE || header[8..12] != [0, 0, 0, 13] || &header[12..16] != b"IHDR"
    {
        return Err(PngError::InvalidHeader);
    }
    let width = u32::from_be_bytes([header[16], header[17], header[18], header[19]]);
    let height = u32::from_be_bytes([header[20], header[21], header[22], header[23]]);
    if width == 0 || height == 0 || width > MAX_SCREENSHOT_DIM || height > MAX_SCREENSHOT_DIM {
        return Err(PngError::InvalidHeader);
    }
    Ok(PngInfo {
        bytes,
        width,
        height,
    })
}

/// Decode a local `file://` URI returned by `org.freedesktop.portal.Screenshot`.
/// Rejects non-local hosts, relative paths, and embedded NUL bytes.
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path_part = if rest.starts_with('/') {
        rest
    } else if rest.starts_with("localhost/") {
        &rest["localhost".len()..]
    } else {
        return None;
    };
    let decoded: Vec<u8> = percent_encoding::percent_decode_str(path_part).collect();
    if decoded.is_empty() || decoded[0] != b'/' || decoded.contains(&0) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        Some(PathBuf::from(OsString::from_vec(decoded)))
    }
    #[cfg(not(unix))]
    {
        String::from_utf8(decoded).ok().map(PathBuf::from)
    }
}

#[derive(Clone, Debug, Default)]
pub struct ScreenshotsEnv {
    pub home: Option<PathBuf>,
    pub xdg_config_home: Option<PathBuf>,
    pub xdg_pictures_dir: Option<PathBuf>,
}

impl ScreenshotsEnv {
    pub fn from_process() -> Self {
        Self {
            home: std::env::var_os("HOME").map(PathBuf::from),
            xdg_config_home: std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
            xdg_pictures_dir: std::env::var_os("XDG_PICTURES_DIR").map(PathBuf::from),
        }
    }
}

/// Resolve the operator's `Screenshots` directory from `XDG_PICTURES_DIR`,
/// `~/.config/user-dirs.dirs`, or `$HOME/Pictures/Screenshots`.
pub fn resolve_screenshots_dir(env: &ScreenshotsEnv) -> Option<PathBuf> {
    if let Some(pictures) = env
        .xdg_pictures_dir
        .as_ref()
        .filter(|p| !p.as_os_str().is_empty())
    {
        return Some(pictures.join("Screenshots"));
    }
    let config_home = env
        .xdg_config_home
        .clone()
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| env.home.as_ref().map(|h| h.join(".config")));
    if let (Some(cfg), Some(home)) = (config_home, env.home.as_ref()) {
        let user_dirs = cfg.join("user-dirs.dirs");
        if let Ok(content) = fs::read_to_string(&user_dirs)
            && let Some(pictures) = parse_user_dirs_pictures(&content, home)
        {
            return Some(pictures.join("Screenshots"));
        }
    }
    env.home
        .as_ref()
        .map(|h| h.join("Pictures").join("Screenshots"))
}

pub fn parse_user_dirs_pictures(content: &str, home: &Path) -> Option<PathBuf> {
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(rest) = line.strip_prefix("XDG_PICTURES_DIR=") else {
            continue;
        };
        let value = rest.trim().trim_matches('"');
        if value.is_empty() || value.contains('\0') {
            return None;
        }
        if let Some(rel) = value.strip_prefix("$HOME/") {
            return Some(home.join(rel));
        }
        if value == "$HOME" {
            return Some(home.to_path_buf());
        }
        let path = PathBuf::from(value);
        if path.is_absolute() {
            return Some(path);
        }
    }
    None
}

/// System local-clock timestamp source for screenshot filenames.
#[derive(Clone, Copy, Default)]
pub struct LocalTimestamp;

impl TimestampSource for LocalTimestamp {
    fn now_stamp(&self) -> String {
        chrono::Local::now().format("%Y-%m-%d-%H-%M-%S").to_string()
    }
}

/// Default clipboard adapter that refuses clipboard writes when no native
/// clipboard owner is attached.
#[derive(Clone, Copy, Default)]
pub struct NoopClipboard;

#[async_trait]
impl ClipboardPort for NoopClipboard {
    async fn copy_png(&self, _path: &Path) -> bool {
        false
    }
}

/// Direct `argv` launcher built on `tokio::process::Command`. Never invokes
/// a shell and never takes arguments from on-screen text.
#[derive(Clone, Copy, Default)]
pub struct ArgvLauncher;

struct TokioLaunchedProcess {
    child: Child,
}

impl LaunchedProcess for TokioLaunchedProcess {
    fn try_status(&mut self) -> LaunchStatus {
        match self.child.try_wait() {
            Ok(None) => LaunchStatus::Running,
            Ok(Some(status)) if status.success() => LaunchStatus::ExitedZero,
            Ok(Some(status)) => LaunchStatus::Failed(status.code()),
            Err(_) => LaunchStatus::Failed(None),
        }
    }
}

#[async_trait]
impl AppLauncher for ArgvLauncher {
    async fn spawn(&self, entry: &AppEntry) -> Result<Box<dyn LaunchedProcess>, LaunchStatus> {
        let Some((program, args)) = entry.argv.split_first() else {
            return Err(LaunchStatus::Failed(None));
        };
        if program.is_empty() || program.contains('\0') {
            return Err(LaunchStatus::Failed(None));
        }
        let mut cmd = ProcessCommand::new(program);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(dir) = entry.working_dir.as_deref().filter(|d| d.is_dir()) {
            cmd.current_dir(dir);
        }
        let child = cmd.spawn().map_err(|_| LaunchStatus::Failed(None))?;
        Ok(Box::new(TokioLaunchedProcess { child }))
    }
}

/// Native GNOME D-Bus adapter for both `dev.heka.Ghost.Desktop` and
/// `org.freedesktop.portal.Screenshot`.
#[derive(Clone)]
pub struct DbusShell {
    bus: Connection,
}

impl DbusShell {
    pub fn new(bus: Connection) -> Self {
        Self { bus }
    }

    pub async fn connect() -> zbus::Result<Self> {
        let bus = Connection::session().await?;
        Ok(Self { bus })
    }

    fn classify_bool_reply(result: zbus::Result<zbus::Message>) -> ShellCallResult {
        match result {
            Ok(reply) => match reply.body().deserialize::<bool>() {
                Ok(true) => ShellCallResult::Accepted,
                Ok(false) => ShellCallResult::Refused,
                Err(_) => ShellCallResult::Lost,
            },
            Err(zbus::Error::MethodError(name, _, _))
                if name.ends_with(".UnknownMethod") || name.ends_with(".UnknownInterface") =>
            {
                ShellCallResult::Unsupported
            }
            Err(_) => ShellCallResult::Lost,
        }
    }

    async fn call_shell_screenshot(
        &self,
        revision: &str,
        kind: &str,
        rect: [i32; 4],
        destination: &Path,
        cancel: &CancellationToken,
    ) -> Result<CapturedFile, CaptureError> {
        let Some(dest_str) = destination.to_str() else {
            return Err(CaptureError::Failed);
        };
        let [x, y, w, h] = rect;
        let arguments = (revision, kind, (x, y, w, h), dest_str);
        let call = self.bus.call_method(
            Some(DESKTOP_NAME),
            DESKTOP_PATH,
            Some(DESKTOP_NAME),
            "Screenshot",
            &arguments,
        );
        let reply = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(CaptureError::Cancelled),
            res = timeout(SHELL_SCREENSHOT_TIMEOUT, call) => match res {
                Ok(inner) => inner,
                Err(_) => return Err(CaptureError::Unavailable),
            }
        };
        match reply {
            Ok(msg) => match msg.body().deserialize::<bool>() {
                Ok(true) => Ok(CapturedFile::AtDestination),
                Ok(false) => Err(CaptureError::Refused),
                Err(_) => Err(CaptureError::Failed),
            },
            Err(zbus::Error::MethodError(name, _, _))
                if name.ends_with(".UnknownMethod") || name.ends_with(".UnknownInterface") =>
            {
                Err(CaptureError::Unsupported)
            }
            Err(zbus::Error::MethodError(name, _, _))
                if name.ends_with(".AccessDenied") || name.ends_with(".NotAllowed") =>
            {
                Err(CaptureError::Refused)
            }
            Err(_) => Err(CaptureError::Unavailable),
        }
    }

    async fn call_portal_screenshot(
        &self,
        cancel: &CancellationToken,
    ) -> Result<CapturedFile, CaptureError> {
        let sender = self
            .bus
            .unique_name()
            .ok_or(CaptureError::Unavailable)?
            .as_str()
            .trim_start_matches(':')
            .replace('.', "_");
        let portal_owner: String = timeout(
            DBUS_TIMEOUT,
            self.bus.call_method(
                Some(DBUS_NAME),
                DBUS_PATH,
                Some(DBUS_NAME),
                "GetNameOwner",
                &(PORTAL_NAME,),
            ),
        )
        .await
        .map_err(|_| CaptureError::Unavailable)?
        .map_err(|_| CaptureError::Unavailable)?
        .body()
        .deserialize()
        .map_err(|_| CaptureError::Unavailable)?;

        let token = format!("ghost_shot_{}", uuid::Uuid::new_v4().simple());
        let expected_path = format!("{PORTAL_PATH}/request/{sender}/{token}");
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(portal_owner.as_str())
            .map_err(|_| CaptureError::Unavailable)?
            .path(expected_path.as_str())
            .map_err(|_| CaptureError::Unavailable)?
            .interface(PORTAL_REQUEST)
            .map_err(|_| CaptureError::Unavailable)?
            .member("Response")
            .map_err(|_| CaptureError::Unavailable)?
            .build();
        let mut responses = MessageStream::for_match_rule(rule, &self.bus, Some(4))
            .await
            .map_err(|_| CaptureError::Unavailable)?;

        let mut options: HashMap<&str, Value<'_>> = HashMap::new();
        options.insert("handle_token", Value::from(token.as_str()));
        options.insert("modal", Value::from(false));
        // Always non-interactive: interactive mode opens a pointer-driven UI
        // that strands a voice-only operator.
        options.insert("interactive", Value::from(false));

        let arguments = ("", options);
        let call = self.bus.call_method(
            Some(portal_owner.as_str()),
            PORTAL_PATH,
            Some(PORTAL_SCREENSHOT),
            "Screenshot",
            &arguments,
        );
        let reply = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(CaptureError::Cancelled),
            res = timeout(DBUS_TIMEOUT, call) => match res {
                Ok(Ok(msg)) => msg,
                Ok(Err(zbus::Error::MethodError(name, _, _)))
                    if name.ends_with(".UnknownInterface") || name.ends_with(".UnknownMethod") =>
                {
                    return Err(CaptureError::Unsupported);
                }
                Ok(Err(zbus::Error::MethodError(name, _, _)))
                    if name.ends_with(".AccessDenied") || name.ends_with(".NotAllowed") =>
                {
                    return Err(CaptureError::Refused);
                }
                _ => return Err(CaptureError::Unavailable),
            }
        };

        let request_path: OwnedObjectPath = reply
            .body()
            .deserialize()
            .map_err(|_| CaptureError::Failed)?;
        if request_path.as_str() != expected_path {
            return Err(CaptureError::Failed);
        }

        let response = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                let _ = timeout(
                    CLOSE_TIMEOUT,
                    self.bus.call_method(
                        Some(portal_owner.as_str()),
                        expected_path.as_str(),
                        Some(PORTAL_REQUEST),
                        "Close",
                        &(),
                    ),
                )
                .await;
                return Err(CaptureError::Cancelled);
            }
            res = timeout(PORTAL_TIMEOUT, responses.next()) => match res {
                Ok(Some(Ok(msg))) => msg,
                _ => return Err(CaptureError::Unavailable),
            }
        };

        let (code, results): (u32, HashMap<String, OwnedValue>) = response
            .body()
            .deserialize()
            .map_err(|_| CaptureError::Failed)?;
        match code {
            0 => {
                let uri_val = results.get("uri").ok_or(CaptureError::Failed)?;
                let uri = <&str>::try_from(uri_val).map_err(|_| CaptureError::Failed)?;
                let path = file_uri_to_path(uri).ok_or(CaptureError::Failed)?;
                Ok(CapturedFile::PortalFile(path))
            }
            // Portal response code 1: user cancelled or permission denied.
            1 => Err(CaptureError::Refused),
            _ => Err(CaptureError::Failed),
        }
    }
}

#[async_trait]
impl ShellPort for DbusShell {
    async fn windows(&self) -> Option<Snapshot> {
        let reply = timeout(
            DBUS_TIMEOUT,
            self.bus.call_method(
                Some(DESKTOP_NAME),
                DESKTOP_PATH,
                Some(DESKTOP_NAME),
                "Windows",
                &(),
            ),
        )
        .await
        .ok()?
        .ok()?;
        let body = reply.body();
        let json: &str = body.deserialize().ok()?;
        serde_json::from_str(json).ok()
    }

    async fn screen_locked(&self) -> Option<bool> {
        // GNOME 50 exports org.gnome.ScreenSaver directly on ScreenShield.
        for destination in [SHIELD_NAME, SAVER_NAME] {
            let result = timeout(
                DBUS_TIMEOUT,
                self.bus.call_method(
                    Some(destination),
                    SAVER_PATH,
                    Some(SAVER_NAME),
                    "GetActive",
                    &(),
                ),
            )
            .await;
            if let Ok(Ok(reply)) = result
                && let Ok(active) = reply.body().deserialize::<bool>()
            {
                return Some(active);
            }
        }
        None
    }

    async fn focus(&self, revision: &str, handle: &str) -> ShellCallResult {
        match timeout(
            DBUS_TIMEOUT,
            self.bus.call_method(
                Some(DESKTOP_NAME),
                DESKTOP_PATH,
                Some(DESKTOP_NAME),
                "Focus",
                &(revision, handle),
            ),
        )
        .await
        {
            Ok(res) => Self::classify_bool_reply(res),
            Err(_) => ShellCallResult::Lost,
        }
    }

    async fn switch_workspace(&self, revision: &str, index: u32) -> ShellCallResult {
        match timeout(
            DBUS_TIMEOUT,
            self.bus.call_method(
                Some(DESKTOP_NAME),
                DESKTOP_PATH,
                Some(DESKTOP_NAME),
                "SwitchWorkspace",
                &(revision, index),
            ),
        )
        .await
        {
            Ok(res) => Self::classify_bool_reply(res),
            Err(_) => ShellCallResult::Lost,
        }
    }

    async fn move_to_workspace(&self, revision: &str, index: u32) -> ShellCallResult {
        match timeout(
            DBUS_TIMEOUT,
            self.bus.call_method(
                Some(DESKTOP_NAME),
                DESKTOP_PATH,
                Some(DESKTOP_NAME),
                "MoveToWorkspace",
                &(revision, index),
            ),
        )
        .await
        {
            Ok(res) => Self::classify_bool_reply(res),
            Err(_) => ShellCallResult::Lost,
        }
    }
}

#[async_trait]
impl ScreenshotPort for DbusShell {
    async fn capture(
        &self,
        request: &CaptureRequest,
        destination: &Path,
        cancel: &CancellationToken,
    ) -> Result<CapturedFile, CaptureError> {
        match request {
            CaptureRequest::Desktop => match self.call_portal_screenshot(cancel).await {
                Ok(file) => Ok(file),
                // Never bypass a portal refusal.
                Err(CaptureError::Refused) => Err(CaptureError::Refused),
                Err(CaptureError::Cancelled) => Err(CaptureError::Cancelled),
                Err(CaptureError::Unsupported) => {
                    // Fallback to Shell screenshot only if the portal interface is absent.
                    let snap = self.windows().await.ok_or(CaptureError::Unavailable)?;
                    if !snap.valid() {
                        return Err(CaptureError::Unavailable);
                    }
                    self.call_shell_screenshot(
                        &snap.revision,
                        "desktop",
                        [0, 0, 0, 0],
                        destination,
                        cancel,
                    )
                    .await
                }
                Err(other) => Err(other),
            },
            CaptureRequest::Window { revision, frame } => {
                self.call_shell_screenshot(revision, "window", *frame, destination, cancel)
                    .await
            }
            CaptureRequest::Area { revision, rect } => {
                self.call_shell_screenshot(revision, "area", *rect, destination, cancel)
                    .await
            }
        }
    }
}
