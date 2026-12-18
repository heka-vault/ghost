//! Dependencies injected into the control API routes.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use ghost_core::environment::SharedInherited;
use ghost_core::passwords::{Passwords, SharedEnviron};

use crate::controller::Controller;
use crate::dictation::{DictationHistoryPort, DictationKeyPort, DictationPort};
use crate::models::DeviceInfo;
use crate::reports::ReportsPort;
use crate::speech_models::SpeechModelsPort;
use crate::state::DaemonState;
use crate::uninstall::UninstallPort;

/// Whether a systemd `--user` unit is currently active.
pub fn unit_active(unit: &str) -> bool {
    std::process::Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", unit])
        .status()
        .is_ok_and(|s| s.success())
}

/// Audio device enumeration port (`ghostd` backs this with PipeWire).
pub trait DevicesPort: Send + Sync {
    fn list(&self) -> (Vec<DeviceInfo>, Vec<DeviceInfo>);
}

/// Shared dependencies for all HTTP and WebSocket routes.
pub struct Deps {
    pub state: Arc<DaemonState>,
    pub controller: Arc<dyn Controller>,
    pub devices: Option<Arc<dyn DevicesPort>>,
    pub dictation: Option<Arc<dyn DictationPort>>,
    pub dictation_key: Option<Arc<dyn DictationKeyPort>>,
    pub dictation_history: Option<Arc<dyn DictationHistoryPort>>,
    pub speech_models: Option<Arc<dyn SpeechModelsPort>>,
    pub reports: Option<Arc<dyn ReportsPort>>,
    pub uninstall: Option<Arc<dyn UninstallPort>>,
    pub passwords: Option<Arc<Passwords>>,
    pub environ: Option<SharedEnviron>,
    pub started_env: Arc<HashMap<String, String>>,
    pub inherited: Option<SharedInherited>,
    pub settings_path: Option<PathBuf>,
}

pub type SharedDeps = Arc<Deps>;

impl Deps {
    /// Minimal deps with only state and controller (for schema export and tests).
    pub fn minimal(state: Arc<DaemonState>, controller: Arc<dyn Controller>) -> Self {
        Self {
            state,
            controller,
            devices: None,
            dictation: None,
            dictation_key: None,
            dictation_history: None,
            speech_models: None,
            reports: None,
            uninstall: None,
            passwords: None,
            environ: None,
            started_env: Arc::new(HashMap::new()),
            inherited: None,
            settings_path: None,
        }
    }

    /// Read the saved `settings.env` file, or empty map when unavailable.
    pub fn settings(&self) -> BTreeMap<String, String> {
        let Some(path) = &self.settings_path else {
            return BTreeMap::new();
        };
        ghost_core::envfile::read_env(path).unwrap_or_default()
    }

    /// Snapshot of the daemon's resolved runtime environment (vault + live settings).
    pub fn environ(&self) -> HashMap<String, String> {
        let live = self
            .environ
            .as_ref()
            .map(|e| e.lock().unwrap_or_else(|e| e.into_inner()).clone())
            .unwrap_or_default();
        let inherited = self
            .inherited
            .as_ref()
            .and_then(|i| i.read().ok())
            .map(|g| g.clone())
            .unwrap_or_default();
        ghost_core::environment::resolve(&self.started_env, &live, &inherited)
    }

    /// Whether `name` is currently set (non-empty) in the daemon's environment or vault.
    pub fn secret_is_set(&self, name: &str) -> bool {
        if let Some(vault) = &self.passwords
            && vault.contains(name)
        {
            return true;
        }
        self.environ()
            .get(name)
            .is_some_and(|v| !v.trim().is_empty())
    }
}
