//! Wire models for Ghost's dictation control API.
//!
//! Kept lean and dictation-focused: status, listening switch, audio devices, settings,
//! password vault metadata (write-only), and the `/events` stream (`status`, `log`,
//! `dictation`).

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

/// Version of the control API contract.
pub const API_VERSION: &str = "0.2.0";

/// Daemon lifecycle phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Starting,
    /// Idle and ready to dictate.
    Passive,
    /// Recording or finishing a dictation.
    Recording,
    /// Shutting down.
    Stopped,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Starting => "starting",
            Phase::Passive => "passive",
            Phase::Recording => "recording",
            Phase::Stopped => "stopped",
        }
    }
}

/// Build kind (`dev`, `deploy`, `release`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum BuildKind {
    #[default]
    Dev,
    Deploy,
    Release,
}

/// Launcher that started a dev build (`make-dev`, `make-start`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Launcher {
    MakeDev,
    MakeStart,
}

/// Build provenance reported in `GET /status`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
pub struct Build {
    #[serde(default)]
    #[schema(inline)]
    #[schema(required)]
    pub kind: BuildKind,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    #[schema(required)]
    pub dirty: bool,
    #[serde(default)]
    #[schema(inline)]
    pub launcher: Option<Launcher>,
}

/// Listening disabled state (ADR 0057).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NotListening {
    #[serde(default)]
    #[schema(required)]
    pub until: Option<DateTime<Utc>>,
}

/// Active debug audio logging status (`GHOST_DEBUG_AUDIO`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DebugAudioMark {
    pub log_path: String,
}

/// Current daemon status (`GET /status`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Status {
    pub version: String,
    #[serde(default)]
    pub build: Build,
    pub phase: Phase,
    pub models_ready: bool,
    pub uptime_secs: f64,
    #[serde(default)]
    #[schema(required)]
    pub not_listening: Option<NotListening>,
    #[serde(default)]
    #[schema(required)]
    pub debug_audio: Option<DebugAudioMark>,
}

/// Request to toggle command-triggered listening (`PUT /listening`).
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub struct ListeningRequest {
    pub listening: bool,
    #[serde(default)]
    pub minutes: Option<u32>,
}

/// Current listening state (`GET /listening`, `PUT /listening`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ListeningView {
    pub listening: bool,
    #[schema(required)]
    pub until: Option<DateTime<Utc>>,
}

/// Simple acknowledgment payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Ack {
    pub ok: bool,
}

/// One PipeWire audio device (`GET /devices`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DeviceInfo {
    pub id: u32,
    pub name: String,
    pub description: String,
    pub direction: String,
    pub is_default: bool,
}

/// Audio inputs and outputs (`GET /devices`, `GET /audio/devices`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
pub struct DevicesView {
    pub inputs: Vec<DeviceInfo>,
    pub outputs: Vec<DeviceInfo>,
    #[serde(default)]
    #[schema(required)]
    pub current_input: Option<String>,
    #[serde(default)]
    #[schema(required)]
    pub current_output: Option<String>,
}

/// Request to select the active microphone (`PUT /audio/input`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
pub struct AudioInputBody {
    /// PipeWire source name, or `null`/empty to use the system default input.
    #[serde(default)]
    pub device: Option<String>,
}

/// Secret environment keys Ghost recognizes for Tidy / OpenRouter.
pub const SECRET_KEYS: [&str; 3] = ["OPENROUTER_API_KEY", "OPENAI_API_KEY", "ANTHROPIC_API_KEY"];

/// Editable dictation/daemon settings keys (`settings.env`).
pub const SETTINGS_KEYS: [&str; 7] = [
    "GHOST_INPUT_DEVICE",
    "GHOST_OUTPUT_DEVICE",
    "GHOST_CHIME",
    "GHOST_PAUSE_PLAYERS",
    "GHOST_DEBUG_AUDIO",
    "GHOST_LLM_PROVIDER",
    "GHOST_LLM_MODEL",
];

/// Whether a secret is set (never its value).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SecretState {
    pub set: bool,
}

/// Settings view (`GET /settings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SettingsView {
    pub path: String,
    pub values: BTreeMap<String, String>,
    pub secrets: BTreeMap<String, SecretState>,
}

/// Settings update request (`PUT /settings`).
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub struct SettingsUpdate {
    #[serde(default)]
    pub values: BTreeMap<String, Option<String>>,
}

/// Settings update response (`PUT /settings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SettingsResult {
    pub saved: Vec<String>,
    pub applied: Vec<String>,
    pub restart_required: Vec<String>,
}

/// Vault status (`GET /passwords`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum VaultState {
    Open,
    Locked,
    Unavailable,
    Broken,
}

/// Vault status detail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct VaultView {
    pub state: VaultState,
    pub path: String,
    #[schema(required)]
    pub reason: Option<String>,
}

/// Metadata for one password (never its value).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PasswordInfo {
    pub name: String,
    pub set: bool,
    pub in_vault: bool,
    pub in_env: bool,
    pub used_by: Vec<String>,
    #[schema(required)]
    pub updated_at: Option<DateTime<Utc>>,
    #[schema(required)]
    pub last_used: Option<DateTime<Utc>>,
    #[serde(default)]
    pub inherited: bool,
}

/// `GET /passwords` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PasswordsView {
    pub vault: VaultView,
    pub passwords: Vec<PasswordInfo>,
}

/// `PUT /passwords/{name}` body.
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub struct PasswordSet {
    pub value: String,
}

/// `PUT` / `DELETE /passwords/{name}` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PasswordResult {
    pub name: String,
    pub set: bool,
    pub restart_required: bool,
}

/// `POST /passwords/unlock` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct VaultUnlockView {
    pub vault: VaultView,
    pub unlocked: bool,
}

/// Events streamed over `/events` (WebSocket).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Status {
        status: Status,
    },
    Log {
        level: String,
        message: String,
        at: DateTime<Utc>,
    },
    Dictation {
        dictation: crate::dictation::DictationLiveView,
    },
}

/// Helper to build a generic JSON map for lightweight responses.
pub fn ok_json() -> Value {
    serde_json::json!({ "ok": true })
}

/// Helper for converting `HashMap` settings into sorted `BTreeMap`.
pub fn sorted_map(m: &HashMap<String, String>) -> BTreeMap<String, String> {
    m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}
