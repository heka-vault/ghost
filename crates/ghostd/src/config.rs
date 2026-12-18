//! Daemon configuration, loaded from `~/.config/ghost/settings.env` and the process environment.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Default socket filename inside `$XDG_RUNTIME_DIR/ghost`.
pub const SOCKET_NAME: &str = "api.sock";

/// Runtime configuration for `ghostd`.
#[derive(Debug, Clone)]
pub struct Config {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub api_socket: PathBuf,
    pub settings_path: PathBuf,
    pub parakeet_dir: PathBuf,
    pub input_device: Option<String>,
    pub output_device: Option<String>,
    pub chime: bool,
    pub pause_players: bool,
    pub debug_audio: bool,
    pub log_level: String,
    pub log_format: String,
}

impl Config {
    /// Load configuration from the process environment (with `settings.env` overlaid where unset).
    pub fn from_env() -> Self {
        let env: HashMap<String, String> = std::env::vars().collect();
        Self::from_map(&env)
    }

    /// Build configuration from an explicit environment map.
    pub fn from_map(env: &HashMap<String, String>) -> Self {
        let home = env
            .get("HOME")
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));

        let xdg = |var: &str, rel: &str| {
            env.get(var)
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(rel))
        };

        let config_dir = env
            .get("GHOST_CONFIG_DIR")
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| xdg("XDG_CONFIG_HOME", ".config").join("ghost"));

        let data_dir = env
            .get("GHOST_DATA_DIR")
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| xdg("XDG_DATA_HOME", ".local/share").join("ghost"));

        let cache_dir = env
            .get("GHOST_CACHE_DIR")
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| xdg("XDG_CACHE_HOME", ".cache").join("ghost"));

        let settings_path = env
            .get("GHOST_SETTINGS_PATH")
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| config_dir.join("settings.env"));

        let launcher_loaded = env
            .get("GHOST_SETTINGS_LOADED")
            .is_some_and(|v| matches!(v.trim(), "1" | "true" | "yes"));
        let file = if launcher_loaded {
            BTreeMap::new()
        } else {
            ghost_core::envfile::read_env(&settings_path).unwrap_or_default()
        };

        let get = |k: &str| -> Option<String> {
            env.get(k)
                .or_else(|| file.get(k))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };

        let data_dir = get("GHOST_DATA_DIR").map(PathBuf::from).unwrap_or(data_dir);
        let cache_dir = get("GHOST_CACHE_DIR")
            .map(PathBuf::from)
            .unwrap_or(cache_dir);

        let flag = |k: &str, default: bool| -> bool {
            match get(k).as_deref() {
                None => default,
                Some(v) => matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"),
            }
        };

        let api_socket = get("GHOST_API_SOCKET")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                env.get("XDG_RUNTIME_DIR")
                    .filter(|s| !s.trim().is_empty())
                    .map(|r| PathBuf::from(r).join("ghost").join(SOCKET_NAME))
                    .unwrap_or_else(ghost_api::default_socket_path)
            });

        let parakeet_dir = get("GHOST_PARAKEET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| cache_dir.join("models").join("parakeet-tdt-0.6b-v3"));

        Self {
            config_dir,
            data_dir,
            cache_dir,
            api_socket,
            settings_path,
            parakeet_dir,
            input_device: get("GHOST_INPUT_DEVICE"),
            output_device: get("GHOST_OUTPUT_DEVICE"),
            chime: flag("GHOST_CHIME", true),
            pause_players: flag("GHOST_PAUSE_PLAYERS", true),
            debug_audio: flag("GHOST_DEBUG_AUDIO", false),
            log_level: get("GHOST_LOG_LEVEL").unwrap_or_else(|| "info".into()),
            log_format: get("GHOST_LOG_FORMAT").unwrap_or_else(|| "pretty".into()),
        }
    }

    /// Minimal config rooted in `root` for unit and integration tests.
    pub fn for_dir(root: &Path) -> Self {
        let config_dir = root.join("config");
        let data_dir = root.join("data");
        let cache_dir = root.join("cache");
        let settings_path = config_dir.join("settings.env");
        Self {
            parakeet_dir: cache_dir.join("models").join("parakeet-tdt-0.6b-v3"),
            api_socket: root.join("rt").join(SOCKET_NAME),
            config_dir,
            data_dir,
            cache_dir,
            settings_path,
            input_device: None,
            output_device: None,
            chime: false,
            pause_players: false,
            debug_audio: false,
            log_level: "info".into(),
            log_format: "pretty".into(),
        }
    }

    pub fn vault_path(&self) -> PathBuf {
        self.data_dir.join(ghost_core::passwords::VAULT_FILE)
    }

    pub fn dictation_choice_path(&self) -> PathBuf {
        self.data_dir.join("dictation.json")
    }

    pub fn dictation_history_path(&self) -> PathBuf {
        self.data_dir.join(crate::dictation::history::HISTORY_FILE)
    }

    pub fn listening_path(&self) -> PathBuf {
        self.data_dir.join(ghost_core::listening::FILE)
    }

    pub fn debug_audio_log(&self) -> PathBuf {
        self.data_dir.join("debug-audio.log")
    }

    pub fn reports_dir(&self) -> PathBuf {
        self.data_dir.join("reports")
    }

    pub fn parakeet_paths(&self) -> ghost_infer::ParakeetPaths {
        ghost_infer::ParakeetPaths::in_dir(&self.parakeet_dir, None)
    }
}

/// Read `settings.env` under `config_dir` and return `(path, SettingsFile)`.
pub fn load_settings_file_under(
    process: &HashMap<String, String>,
    config_dir: &Path,
) -> (PathBuf, ghost_core::environment::SettingsFile) {
    let path = config_dir.join("settings.env");
    let file = ghost_core::envfile::read_env(&path).unwrap_or_default();
    let loaded = ghost_core::environment::settings_file_under(process, &file);
    (path, loaded)
}

/// Load `~/.config/ghost/settings.env` into the process environment for the CLI.
pub fn load_settings_file() -> (PathBuf, ghost_core::environment::SettingsFile) {
    let env: HashMap<String, String> = std::env::vars().collect();
    let cfg = Config::from_map(&env);
    load_settings_file_under(&env, &cfg.config_dir)
}

/// Apply `settings.env` values into a `BTreeMap` snapshot.
pub fn read_settings(path: &Path) -> BTreeMap<String, String> {
    ghost_core::envfile::read_env(path).unwrap_or_default()
}

pub fn parse_bool(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}
