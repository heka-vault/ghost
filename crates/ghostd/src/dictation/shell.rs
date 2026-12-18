//! GNOME Shell dictation helper D-Bus client (`dev.heka.Ghost.Desktop`).
//!
//! Keeps one session-bus connection so `BeginDictation`, `CommitText`, and `CancelDictation`
//! share the exact unique bus sender validated by the GNOME Shell extension.
//! All calls are short-bounded so a missing or unresponsive extension never blocks dictation.

use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

pub const SHELL_NAME: &str = "dev.heka.Ghost.Desktop";
pub const SHELL_PATH: &str = "/dev/heka/Ghost/Desktop";
const CALL_TIMEOUT: Duration = Duration::from_millis(250);

/// Focus and text-input snapshot returned by `BeginDictation()`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellBegin {
    pub generation: u64,
    #[serde(default)]
    pub app_id: Option<String>,
    #[serde(default)]
    pub wm_class: Option<String>,
    #[serde(default)]
    pub has_text_input: bool,
    #[serde(default)]
    pub sensitive: bool,
    #[serde(default)]
    pub caret: Option<[i32; 3]>,
}

impl ShellBegin {
    /// Best available application identifier (`app_id`, falling back to `wm_class`).
    pub fn effective_app(&self) -> Option<String> {
        self.app_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.wm_class
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .map(str::to_owned)
    }
}

/// Text-input metadata reported by `Where()`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellTextInput {
    #[serde(default)]
    pub purpose: Option<u32>,
    #[serde(default)]
    pub hints: Option<u32>,
    #[serde(default)]
    pub sensitive: bool,
}

impl ShellTextInput {
    /// Whether this text-input snapshot indicates a password, PIN, hidden, or private field.
    pub fn is_sensitive(&self) -> bool {
        if self.sensitive {
            return true;
        }
        // IBus / Clutter PASSWORD (8) or PIN (9).
        if matches!(self.purpose, Some(8 | 9)) {
            return true;
        }
        // IBus PRIVATE (2048) or HIDDEN_TEXT (4096).
        if self.hints.is_some_and(|h| h & (2048 | 4096) != 0) {
            return true;
        }
        false
    }
}

/// Focused app and overview/text-input state returned by `Where()`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellWhere {
    #[serde(default)]
    pub app_id: Option<String>,
    #[serde(default)]
    pub wm_class: Option<String>,
    #[serde(default)]
    pub overview: bool,
    #[serde(default)]
    pub text_input: Option<ShellTextInput>,
}

impl ShellWhere {
    pub fn effective_app(&self) -> Option<String> {
        self.app_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.wm_class
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .map(str::to_owned)
    }

    pub fn is_sensitive(&self) -> bool {
        self.overview || self.text_input.as_ref().is_some_and(|ti| ti.is_sensitive())
    }
}

/// Dictation interface to the GNOME Shell helper (mockable in tests).
#[async_trait]
pub trait ShellInput: Send + Sync {
    /// Whether the Shell helper is reachable for headless cursor delivery.
    async fn available(&self) -> bool {
        false
    }
    /// Begin a generation-bound dictation session; returns `None` when helper is absent.
    async fn begin(&self) -> Option<ShellBegin>;
    /// Commit UTF-8 text natively via `Main.inputMethod.commit(text)`.
    async fn commit(&self, generation: u64, text: &str) -> bool;
    /// Invalidate an active generation on cancel/abort.
    async fn cancel(&self, generation: u64);
    /// Read current focused app and sensitivity via `Where()`.
    async fn current_app(&self) -> Option<ShellWhere>;
}

/// No GNOME Shell helper (tests or non-GNOME desktops).
pub struct NoShellInput;

#[async_trait]
impl ShellInput for NoShellInput {
    async fn begin(&self) -> Option<ShellBegin> {
        None
    }
    async fn commit(&self, _generation: u64, _text: &str) -> bool {
        false
    }
    async fn cancel(&self, _generation: u64) {}
    async fn current_app(&self) -> Option<ShellWhere> {
        None
    }
}

/// Live GNOME Shell helper over the user's session D-Bus.
#[derive(Default)]
pub struct GnomeShellInput {
    conn: Mutex<Option<zbus::Connection>>,
}

impl GnomeShellInput {
    async fn connection(&self) -> Option<zbus::Connection> {
        let mut guard = self.conn.lock().await;
        if let Some(c) = guard.as_ref() {
            return Some(c.clone());
        }
        let c = tokio::time::timeout(CALL_TIMEOUT, zbus::Connection::session())
            .await
            .ok()?
            .ok()?;
        *guard = Some(c.clone());
        Some(c)
    }

    async fn reset_connection(&self) {
        *self.conn.lock().await = None;
    }
}

#[async_trait]
impl ShellInput for GnomeShellInput {
    async fn available(&self) -> bool {
        let Some(conn) = self.connection().await else {
            return false;
        };
        let Ok(Ok(dbus)) =
            tokio::time::timeout(CALL_TIMEOUT, zbus::fdo::DBusProxy::new(&conn)).await
        else {
            return false;
        };
        let Ok(name) = zbus::names::BusName::try_from(SHELL_NAME) else {
            return false;
        };
        tokio::time::timeout(CALL_TIMEOUT, dbus.name_has_owner(name))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(false)
    }

    async fn begin(&self) -> Option<ShellBegin> {
        let conn = self.connection().await?;
        let reply = tokio::time::timeout(
            CALL_TIMEOUT,
            conn.call_method(
                Some(SHELL_NAME),
                SHELL_PATH,
                Some(SHELL_NAME),
                "BeginDictation",
                &(),
            ),
        )
        .await;
        match reply {
            Ok(Ok(msg)) => {
                let json: String = msg.body().deserialize().ok()?;
                serde_json::from_str(&json).ok()
            }
            Ok(Err(zbus::Error::InputOutput(_))) => {
                self.reset_connection().await;
                None
            }
            _ => None,
        }
    }

    async fn commit(&self, generation: u64, text: &str) -> bool {
        let Some(conn) = self.connection().await else {
            return false;
        };
        let reply = tokio::time::timeout(
            CALL_TIMEOUT,
            conn.call_method(
                Some(SHELL_NAME),
                SHELL_PATH,
                Some(SHELL_NAME),
                "CommitText",
                &(generation, text),
            ),
        )
        .await;
        match reply {
            Ok(Ok(msg)) => msg.body().deserialize::<bool>().unwrap_or(false),
            Ok(Err(zbus::Error::InputOutput(_))) => {
                self.reset_connection().await;
                false
            }
            _ => false,
        }
    }

    async fn cancel(&self, generation: u64) {
        let Some(conn) = self.connection().await else {
            return;
        };
        let _ = tokio::time::timeout(
            CALL_TIMEOUT,
            conn.call_method(
                Some(SHELL_NAME),
                SHELL_PATH,
                Some(SHELL_NAME),
                "CancelDictation",
                &(generation,),
            ),
        )
        .await;
    }

    async fn current_app(&self) -> Option<ShellWhere> {
        let conn = self.connection().await?;
        let reply = tokio::time::timeout(
            CALL_TIMEOUT,
            conn.call_method(Some(SHELL_NAME), SHELL_PATH, Some(SHELL_NAME), "Where", &()),
        )
        .await
        .ok()?
        .ok()?;
        let json: String = reply.body().deserialize().ok()?;
        serde_json::from_str(&json).ok()
    }
}
