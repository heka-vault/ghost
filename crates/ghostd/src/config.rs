//! Every `GHOST_*` setting the daemon reads (`ghostd.config.GhostdSettings`): the same
//! names, defaults and derived values, read from the environment once at start. A setting
//! that doesn't parse is said by name; the two Jev keys are read as they are and never
//! appear in an error.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use thiserror::Error;

/// Every setting but the two Jev keys is read under this prefix.
pub const ENV_PREFIX: &str = "GHOST_";

/// `$XDG_RUNTIME_DIR/ghost` (`/tmp/ghost` without one), made 0700 if it isn't there.
pub fn runtime_dir() -> PathBuf {
    use std::os::unix::fs::DirBuilderExt;

    let base =
        std::env::var_os("XDG_RUNTIME_DIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    let dir = base.join("ghost");
    let _ = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir);
    dir
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

/// Where the PipeWire installer and unit templates live (`<infra>/pipewire/install.sh`):
/// the repo's `infra/` for a binary built in a checkout (found above the executable); the
/// bundle's resources beside it otherwise (ADR 0066: `/usr/bin/ghostd` reads
/// `/usr/lib/heka-ghost-desktop/pipewire/`, the AppImage the same under its mount);
/// `/usr/share/heka-ghost` when neither has it.
fn default_infra_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| infra_dir_for(&exe))
        .unwrap_or_else(|| PathBuf::from("/usr/share/heka-ghost"))
}

/// [`default_infra_dir`] for the executable at `exe`, pure but for the file checks.
pub fn infra_dir_for(exe: &Path) -> Option<PathBuf> {
    for dir in exe.ancestors().skip(1) {
        let infra = dir.join("infra");
        if infra.is_dir() && dir.join("Cargo.toml").is_file() {
            return Some(infra);
        }
    }
    let bundle = ghost_infer::runtime::resources_beside(exe.parent()?)?;
    bundle
        .join("pipewire")
        .join("install.sh")
        .is_file()
        .then_some(bundle)
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum ConfigError {
    #[error("{name} must be {kind}, got {value:?}")]
    Invalid {
        name: String,
        kind: &'static str,
        value: String,
    },
}

/// The daemon's settings. Field docs are the Python module's.
#[derive(Debug, Clone, PartialEq)]
pub struct GhostdSettings {
    pub data_dir: PathBuf,
    /// Read Ghost Desktop's answers aloud as well as drawing them.
    pub desktop_read_answers_aloud: bool,

    /// Autonomy (ADR 0011): the operator's per-operation levels. Missing file = every
    /// operation falls back to its declared risk (labels/comments announce, close
    /// confirms). Template: infra/policy.example.toml, seeded by `make env`.
    pub policy_path: PathBuf,

    /// Confirmation classifier. auto: Jev when TYPESAFE_API_KEY or OPENROUTER_API_KEY is
    /// set, else the regex allowlist; on: Jev or fail at startup; off: regex only.
    pub jev: String,
    pub jev_threshold: f64,
    pub jev_deadline_secs: f64,
    /// `TYPESAFE_API_KEY`, no prefix.
    pub typesafe_api_key: String,
    /// `OPENROUTER_API_KEY`, no prefix.
    pub openrouter_api_key: String,

    // State
    pub db_path: PathBuf,
    /// Per-turn latency records (ghost_voice.latency), timings only; rotated at
    /// GHOST_LATENCY_MAX_MB. Default: data_dir/latency.jsonl. `ghostd latency` summarizes.
    pub latency_log: Option<PathBuf>,

    /// Ghost's folder (ADR 0035): everything the operator edits lives under config_dir:
    /// AGENTS.md, apps.json, watches.json, hooks.json, skills/, out/, and every agent's
    /// agent.json, persona.md, memory.md and notes.md under agents/<slug>/. The transcript
    /// and the registry mirror are in the database.
    pub config_dir: PathBuf,
    /// Apps (ADR 0034): a sign-in's browser comes back to 127.0.0.1 on this port, only while
    /// a sign-in is open. Fixed, because an app's registration names it exactly.
    pub signin_port: u16,
    /// The catalog's copy of the app registry, refreshed at most hourly.
    pub catalog_path: PathBuf,
    /// Skills (ADR 0023, ADR 0035): the operator's SKILL.md folders, then Ghost's own; the
    /// first folder with a name wins.
    pub skills_dir: PathBuf,
    pub home_skills_dir: PathBuf,

    /// Summarized turns older than this many days are pruned daily; 0 (the default) keeps
    /// them for recall (ADR 0041). Hidden turns go after a fixed week either way.
    pub turn_retention_days: i64,

    /// Control API (ADR 0013): a user-owned Unix socket; no TCP. The desktop app, the
    /// CLI and tests talk to it. Empty disables it. Default: $XDG_RUNTIME_DIR/ghost/api.sock.
    pub api_socket: Option<PathBuf>,
    pub settings_path: PathBuf,
    pub env_path: PathBuf,
    pub vault_env_path: PathBuf,
    /// Where the PipeWire installer and unit templates live: the repo's infra/ in a
    /// checkout, /usr/share/heka-ghost in the Debian package.
    pub infra_dir: PathBuf,

    /// Phone listener (ADR 0016): plain HTTP with signed requests on one LAN address,
    /// host:port (e.g. 192.168.1.20:8765). Empty = off. Not the control API. The paired
    /// device and its secret are in data_dir/phone.json (0600). With ufw on, allow this
    /// TCP port and UDP from the LAN (aiortc picks random UDP ports).
    pub phone_listen: String,

    /// Webhook listener (ADR 0027): POST /hooks/<name> only, for the hooks hooks.json
    /// declares (ADR 0035); host:port, comma separated. Empty = off. Every delivery is
    /// signed, parsed by declaration and checked at the source before it is an item.
    pub hooks_listen: String,

    /// The listener for outside tools (ADR 0048): Ghost's own app over HTTP at /mcp,
    /// for the clients the operator connected, each with its token; host:port, comma
    /// separated. This computer only unless set otherwise. Empty = off.
    pub mcp_listen: String,

    /// Wake. transcript: local VAD + Parakeet while passive, looking for a phrase
    /// (ADR 0010); onnx: the trained "hey ghost" detector, that phrase only, with no
    /// transcript fallback (ADR 0025, ghost_voice.wakeword); file: `ghostd wake` /
    /// SIGUSR1 only. `ghostd wake` works in every mode.
    pub wake_mode: String,
    /// Comma-separated; empty = ghost_voice.wake.DEFAULT_WAKE_PHRASES.
    pub wake_phrases: String,
    /// Phonetic near-miss threshold for the wake phrase; 0 = exact only. 0.8 also took "he
    /// set off", "her guests" and "hey guys" (2.1 false wakes an hour of read speech); 0.9
    /// had none and kept the "he ghost" spellings (docs/benchmarks/2026-10-21-wake.md).
    pub wake_fuzzy: f64,
    /// onnx mode. The model; None: hey_ghost.onnx under the voice cache's wake/ folder.
    pub wake_model_path: Option<PathBuf>,
    /// The detector's score (0-1) that counts as hearing "hey ghost". Unset: 0.3 with the
    /// check on, where it only decides how often Parakeet runs (0.1 to 0.3 woke on the
    /// same takes); 0.7 with it off, where it is the whole decision: every "hey ghost" at
    /// the desk and no false wakes in 6 h of read speech, where 0.5 had two
    /// (docs/benchmarks/2026-10-22-wake-detector.md).
    pub wake_threshold: Option<f64>,
    /// Parakeet confirms each hit (match_wake at wake_fuzzy) before Ghost wakes; false:
    /// the detector alone decides, and the chime plays the moment it fires.
    pub wake_verify: bool,
    pub wake_cooldown_secs: f64,
    /// A "hey ghost" score from here, under the threshold, is a weak hit that wakes when
    /// Parakeet reads the phrase (a call the music drowned); None: the threshold only.
    pub wake_check_threshold: Option<f64>,

    /// Models for addressing Ghost by name with a request ("Ghost, let's work on …"): this
    /// file, or None for every ghost_*.onnx beside hey_ghost.onnx (one per opener).
    pub wake_address_model_path: Option<PathBuf>,
    /// Parakeet checks their hits; unset: as wake_verify. The check lets them fire at a
    /// low score: on the replay the per-opener models heard far more at 0.3 with it than
    /// at 0.7 without it, and it turned down every false hit, so "hey ghost" can wake at
    /// once while "Ghost, …" is checked (docs/benchmarks/2026-10-23-ghost-openers.md).
    pub wake_address_verify: Option<bool>,
    /// Their score that counts as a hit. Unset: 0.3 when they are checked, 0.7 when not.
    pub wake_address_threshold: Option<f64>,
    /// A retrained "hey ghost" detector by name (ADR 0065, `wake_detectors`): its file and
    /// its card's threshold and floor replace the shipped model's. Empty or `shipped`: the
    /// shipped one. `ghostd detector use <name>` sets it.
    pub wake_detector: String,

    // Audio
    /// Matched against sink-input application names.
    pub duck_apps: Vec<String>,
    pub duck_level: f64,
    /// Pause the players (MPRIS) for a session, not only duck them: the echo canceller
    /// suppresses the operator against music it is cancelling.
    pub pause_players: bool,
    pub chime: bool,
    /// `GHOST_INPUT_REPAIR=auto` (ADR 0064): a microphone gone deaf is repaired by itself
    /// while no session is open, at most once an hour; `ask` (the default) leaves a note
    /// with Repair.
    pub input_repair_auto: bool,
}

impl Default for GhostdSettings {
    fn default() -> Self {
        let home = home();
        Self {
            data_dir: home.join(".local/share/ghost"),
            desktop_read_answers_aloud: false,
            policy_path: home.join(".config/ghost/policy.toml"),
            jev: "auto".into(),
            jev_threshold: 0.95,
            jev_deadline_secs: 0.5,
            typesafe_api_key: String::new(),
            openrouter_api_key: String::new(),
            db_path: home.join(".local/share/ghost/ghost.db"),
            latency_log: None,
            config_dir: home.join(".config/ghost"),
            signin_port: 47823,
            catalog_path: home.join(".cache/ghost/catalog.json"),
            skills_dir: home.join(".config/ghost/skills"),
            home_skills_dir: home.join(".agents/skills"),
            turn_retention_days: 0,
            api_socket: None,
            settings_path: home.join(".config/ghost/settings.env"),
            env_path: home.join(".config/ghost/env"),
            vault_env_path: home.join(".config/heka-vault/ghost.env"),
            infra_dir: default_infra_dir(),
            phone_listen: String::new(),
            hooks_listen: String::new(),
            mcp_listen: ghost_core::ghost_app::clients::DEFAULT_LISTEN.into(),
            // The shipped detector (#190, ADR 0025); transcript wake when it can't load.
            wake_mode: "onnx".into(),
            wake_phrases: String::new(),
            wake_fuzzy: 0.9,
            wake_model_path: None,
            wake_threshold: None,
            // The detector alone at 0.7: every desk "hey ghost" and no false wake in 6.1 h of
            // read speech (2026-10-22); Parakeet's check is what lost wakes ("He goes.").
            wake_verify: false,
            wake_cooldown_secs: 2.0,
            wake_check_threshold: Some(0.3),
            wake_address_model_path: None,
            wake_address_verify: None,
            wake_address_threshold: None,
            wake_detector: String::new(),
            duck_apps: vec!["spotify".into()],
            duck_level: 0.25,
            pause_players: true,
            input_repair_auto: false,
            chime: true,
        }
    }
}

/// The environment, keys uppercased: pydantic-settings matched them without regard to case.
struct Env(HashMap<String, String>);

impl Env {
    fn new(env: &HashMap<String, String>) -> Self {
        Self(
            env.iter()
                .map(|(k, v)| (k.to_uppercase(), v.clone()))
                .collect(),
        )
    }

    fn raw(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    fn string(&self, name: &str, into: &mut String) {
        if let Some(v) = self.raw(name) {
            *into = v.to_string();
        }
    }

    fn path(&self, name: &str, into: &mut PathBuf) {
        if let Some(v) = self.raw(name) {
            *into = PathBuf::from(v);
        }
    }

    /// An empty value is "unset" for an optional path: "Empty disables it".
    fn opt_path(&self, name: &str, into: &mut Option<PathBuf>) {
        if let Some(v) = self.raw(name) {
            *into = (!v.trim().is_empty()).then(|| PathBuf::from(v));
        }
    }

    fn float(&self, name: &str, into: &mut f64) -> Result<(), ConfigError> {
        if let Some(v) = self.raw(name) {
            *into = parse_float(name, v)?;
        }
        Ok(())
    }

    fn opt_float(&self, name: &str, into: &mut Option<f64>) -> Result<(), ConfigError> {
        if let Some(v) = self.raw(name) {
            *into = if v.trim().is_empty() {
                None
            } else {
                Some(parse_float(name, v)?)
            };
        }
        Ok(())
    }

    fn bool(&self, name: &str, into: &mut bool) -> Result<(), ConfigError> {
        if let Some(v) = self.raw(name) {
            *into = parse_bool(name, v)?;
        }
        Ok(())
    }

    fn opt_bool(&self, name: &str, into: &mut Option<bool>) -> Result<(), ConfigError> {
        if let Some(v) = self.raw(name) {
            *into = if v.trim().is_empty() {
                None
            } else {
                Some(parse_bool(name, v)?)
            };
        }
        Ok(())
    }

    fn int<T: std::str::FromStr>(&self, name: &str, into: &mut T) -> Result<(), ConfigError> {
        if let Some(v) = self.raw(name) {
            *into = v.trim().parse().map_err(|_| ConfigError::Invalid {
                name: name.into(),
                kind: "a whole number",
                value: v.into(),
            })?;
        }
        Ok(())
    }

    /// A list, as pydantic-settings read it (a JSON array); a comma-separated list is
    /// taken too, so `GHOST_DUCK_APPS=spotify,firefox` works as the name suggests.
    fn list(&self, name: &str, into: &mut Vec<String>) -> Result<(), ConfigError> {
        let Some(v) = self.raw(name) else {
            return Ok(());
        };
        let text = v.trim();
        if text.starts_with('[') {
            let parsed: Vec<String> =
                serde_json::from_str(text).map_err(|_| ConfigError::Invalid {
                    name: name.into(),
                    kind: "a JSON list of names",
                    value: v.into(),
                })?;
            *into = parsed;
        } else {
            *into = text
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect();
        }
        Ok(())
    }
}

fn parse_float(name: &str, v: &str) -> Result<f64, ConfigError> {
    v.trim().parse().map_err(|_| ConfigError::Invalid {
        name: name.into(),
        kind: "a number",
        value: v.into(),
    })
}

/// pydantic's reading of a boolean from text.
fn parse_bool(name: &str, v: &str) -> Result<bool, ConfigError> {
    match v.trim().to_lowercase().as_str() {
        "1" | "true" | "t" | "yes" | "y" | "on" => Ok(true),
        "0" | "false" | "f" | "no" | "n" | "off" => Ok(false),
        _ => Err(ConfigError::Invalid {
            name: name.into(),
            kind: "true or false",
            value: v.into(),
        }),
    }
}

/// `settings.env` for a `ghostd` command, read from where the process environment says it is
/// (`GHOST_SETTINGS_PATH`, `~/.config/ghost/settings.env` without it), under that environment
/// (`ghost_core::environment::settings_file_under` has the precedence and why). A missing or
/// unreadable file is no settings; the path comes back for the log line.
pub fn settings_file_for(
    process: &HashMap<String, String>,
) -> (PathBuf, ghost_core::environment::SettingsFile) {
    let path = GhostdSettings::from_env(process)
        .map(|s| s.settings_path)
        .unwrap_or_else(|_| GhostdSettings::default().settings_path);
    let file = ghost_core::envfile::read_env(&path).unwrap_or_default();
    let loaded = ghost_core::environment::settings_file_under(process, &file);
    (path, loaded)
}

/// Every `ghostd` command's first step, before any thread exists: `settings.env`'s settings
/// into this process's environment, under what was exported (`settings_file_for`). The
/// launchers that load it themselves set `GHOST_SETTINGS_LOADED`, so it is read once. What
/// comes back is for the log, once logging is up: names, never a value.
pub fn load_settings_file() -> (PathBuf, ghost_core::environment::SettingsFile) {
    let (path, loaded) = settings_file_for(&std::env::vars().collect());
    for (k, v) in &loaded.added {
        // SAFETY: called first in `main`, before the runtime, the logger or any other thread
        // exists; nothing reads the environment concurrently.
        unsafe { std::env::set_var(k, v) };
    }
    (path, loaded)
}

impl GhostdSettings {
    /// The settings the process environment gives.
    pub fn load() -> Result<Self, ConfigError> {
        Self::from_env(&std::env::vars().collect())
    }

    /// The settings `env` gives over the defaults: `GHOST_<FIELD>` for each field, and the
    /// two Jev keys under their own names.
    pub fn from_env(env: &HashMap<String, String>) -> Result<Self, ConfigError> {
        let env = Env::new(env);
        let mut s = Self::default();
        env.path("GHOST_DATA_DIR", &mut s.data_dir);
        env.bool(
            crate::desktop::output::READ_ANSWERS_ALOUD,
            &mut s.desktop_read_answers_aloud,
        )?;
        env.path("GHOST_POLICY_PATH", &mut s.policy_path);
        env.string("GHOST_JEV", &mut s.jev);
        env.float("GHOST_JEV_THRESHOLD", &mut s.jev_threshold)?;
        env.float("GHOST_JEV_DEADLINE_SECS", &mut s.jev_deadline_secs)?;
        env.string("TYPESAFE_API_KEY", &mut s.typesafe_api_key);
        env.string("OPENROUTER_API_KEY", &mut s.openrouter_api_key);
        env.path("GHOST_DB_PATH", &mut s.db_path);
        env.opt_path("GHOST_LATENCY_LOG", &mut s.latency_log);
        env.path("GHOST_CONFIG_DIR", &mut s.config_dir);
        env.int("GHOST_SIGNIN_PORT", &mut s.signin_port)?;
        env.path("GHOST_CATALOG_PATH", &mut s.catalog_path);
        env.path("GHOST_SKILLS_DIR", &mut s.skills_dir);
        env.path("GHOST_HOME_SKILLS_DIR", &mut s.home_skills_dir);
        env.int("GHOST_TURN_RETENTION_DAYS", &mut s.turn_retention_days)?;
        env.opt_path("GHOST_API_SOCKET", &mut s.api_socket);
        env.path("GHOST_SETTINGS_PATH", &mut s.settings_path);
        env.path("GHOST_ENV_PATH", &mut s.env_path);
        env.path("GHOST_VAULT_ENV_PATH", &mut s.vault_env_path);
        env.path("GHOST_INFRA_DIR", &mut s.infra_dir);
        env.string("GHOST_PHONE_LISTEN", &mut s.phone_listen);
        env.string("GHOST_HOOKS_LISTEN", &mut s.hooks_listen);
        env.string("GHOST_MCP_LISTEN", &mut s.mcp_listen);
        env.string("GHOST_WAKE_MODE", &mut s.wake_mode);
        env.string("GHOST_WAKE_PHRASES", &mut s.wake_phrases);
        env.float("GHOST_WAKE_FUZZY", &mut s.wake_fuzzy)?;
        env.opt_path("GHOST_WAKE_MODEL_PATH", &mut s.wake_model_path);
        env.opt_float("GHOST_WAKE_THRESHOLD", &mut s.wake_threshold)?;
        env.bool("GHOST_WAKE_VERIFY", &mut s.wake_verify)?;
        env.float("GHOST_WAKE_COOLDOWN_SECS", &mut s.wake_cooldown_secs)?;
        env.opt_float("GHOST_WAKE_CHECK_THRESHOLD", &mut s.wake_check_threshold)?;
        env.opt_path(
            "GHOST_WAKE_ADDRESS_MODEL_PATH",
            &mut s.wake_address_model_path,
        );
        env.opt_bool("GHOST_WAKE_ADDRESS_VERIFY", &mut s.wake_address_verify)?;
        env.opt_float(
            "GHOST_WAKE_ADDRESS_THRESHOLD",
            &mut s.wake_address_threshold,
        )?;
        env.string("GHOST_WAKE_DETECTOR", &mut s.wake_detector);
        env.list("GHOST_DUCK_APPS", &mut s.duck_apps)?;
        env.float("GHOST_DUCK_LEVEL", &mut s.duck_level)?;
        env.bool("GHOST_PAUSE_PLAYERS", &mut s.pause_players)?;
        env.bool("GHOST_CHIME", &mut s.chime)?;
        let mut repair = String::new();
        env.string("GHOST_INPUT_REPAIR", &mut repair);
        s.input_repair_auto = repair.trim().eq_ignore_ascii_case("auto");
        Ok(s)
    }

    pub fn latency_path(&self) -> PathBuf {
        self.latency_log
            .clone()
            .unwrap_or_else(|| self.data_dir.join("latency.jsonl"))
    }

    pub fn detector_threshold(&self) -> f64 {
        if let Some(t) = self.wake_threshold {
            return t;
        }
        if self.wake_verify { 0.3 } else { 0.7 }
    }

    /// The retrained detector set by name, if any (ADR 0065).
    pub fn retrained_detector(&self) -> Option<&str> {
        let n = self.wake_detector.trim();
        (!n.is_empty() && n != crate::wake_detectors::SHIPPED).then_some(n)
    }

    /// Parakeet checks an opener model's hit unless the operator said otherwise: alone the
    /// openers heard 63% of trained openers, checked from 0.3 88% with no false wake
    /// (2026-10-23), whatever "hey ghost" does on its own (#190).
    pub fn address_verify(&self) -> bool {
        self.wake_address_verify.unwrap_or(true)
    }

    pub fn address_threshold(&self) -> f64 {
        if let Some(t) = self.wake_address_threshold {
            return t;
        }
        if self.address_verify() { 0.3 } else { 0.7 }
    }

    /// The vault's file (ADR 0036).
    pub fn vault_path(&self) -> PathBuf {
        self.data_dir.join(ghost_core::passwords::VAULT_FILE)
    }

    /// Where the paired phone is kept (ADR 0016).
    pub fn phone_path(&self) -> PathBuf {
        self.data_dir.join("phone.json")
    }

    /// Where the token of a client that is run as a command is kept (ADR 0048).
    pub fn clients_dir(&self) -> PathBuf {
        self.data_dir.join("clients")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn the_detector_threshold_follows_the_check() {
        // With Parakeet's check the threshold only decides how often it runs; without it the
        // threshold is the whole decision, so it sits higher unless the operator set one.
        // The shipped default is the detector alone (#190).
        let s = GhostdSettings::default();
        assert_eq!(s.detector_threshold(), 0.7);
        let checked = GhostdSettings {
            wake_verify: true,
            ..Default::default()
        };
        assert_eq!(checked.detector_threshold(), 0.3);
        let unchecked = GhostdSettings {
            wake_verify: false,
            ..Default::default()
        };
        assert_eq!(unchecked.detector_threshold(), 0.7);
        let set = GhostdSettings {
            wake_verify: false,
            wake_threshold: Some(0.5),
            ..Default::default()
        };
        assert_eq!(set.detector_threshold(), 0.5);
        // The openers stay checked by Parakeet whatever "hey ghost" does (#190).
        assert_eq!(unchecked.address_threshold(), 0.3);
        let unchecked_openers = GhostdSettings {
            wake_address_verify: Some(false),
            ..Default::default()
        };
        assert_eq!(unchecked_openers.address_threshold(), 0.7);
        let address = GhostdSettings {
            wake_address_threshold: Some(0.6),
            ..Default::default()
        };
        assert_eq!(address.address_threshold(), 0.6);
        let checked = GhostdSettings {
            wake_verify: false,
            wake_address_verify: Some(true),
            ..Default::default()
        };
        assert_eq!(
            (checked.detector_threshold(), checked.address_threshold()),
            (0.7, 0.3)
        );
    }

    #[test]
    fn the_defaults_are_the_python_daemons() {
        let s = GhostdSettings::default();
        let home = home();
        assert_eq!(s.data_dir, home.join(".local/share/ghost"));
        assert_eq!(s.policy_path, home.join(".config/ghost/policy.toml"));
        assert_eq!(s.jev, "auto");
        assert_eq!(s.jev_threshold, 0.95);
        assert_eq!(s.jev_deadline_secs, 0.5);
        assert_eq!(s.signin_port, 47823);
        assert_eq!(s.turn_retention_days, 0);
        assert_eq!(s.wake_mode, "onnx");
        assert_eq!(s.wake_fuzzy, 0.9);
        assert!(!s.wake_verify, "the detector alone (#190)");
        assert_eq!(s.wake_cooldown_secs, 2.0);
        assert_eq!(s.duck_apps, vec!["spotify"]);
        assert_eq!(s.duck_level, 0.25);
        assert!(s.chime);
        assert_eq!(s.phone_listen, "");
        assert_eq!(s.hooks_listen, "");
        assert_eq!(s.api_socket, None);
        assert_eq!(
            s.latency_path(),
            home.join(".local/share/ghost/latency.jsonl")
        );
        assert_eq!(
            s.vault_path(),
            home.join(".local/share/ghost/passwords.vault")
        );
        assert_eq!(s.phone_path(), home.join(".local/share/ghost/phone.json"));
        // ADR 0048: this computer only, unless the operator says otherwise; empty is off.
        assert_eq!(s.mcp_listen, "127.0.0.1:47824");
        assert_eq!(s.clients_dir(), home.join(".local/share/ghost/clients"));
        let off = GhostdSettings::from_env(&env(&[("GHOST_MCP_LISTEN", "")])).unwrap();
        assert_eq!(off.mcp_listen, "");
    }

    #[test]
    fn every_setting_reads_from_its_ghost_variable() {
        let s = GhostdSettings::from_env(&env(&[
            ("GHOST_DATA_DIR", "/tmp/d"),
            ("GHOST_JEV", "off"),
            ("GHOST_JEV_THRESHOLD", "0.8"),
            ("TYPESAFE_API_KEY", "ts-key"),
            ("OPENROUTER_API_KEY", "or-key"),
            ("GHOST_LATENCY_LOG", "/tmp/l.jsonl"),
            ("GHOST_SIGNIN_PORT", "4000"),
            ("GHOST_TURN_RETENTION_DAYS", "7"),
            ("GHOST_API_SOCKET", "/tmp/api.sock"),
            ("GHOST_PHONE_LISTEN", "192.168.1.20:8765,10.8.0.4:8765"),
            ("GHOST_WAKE_MODE", "onnx"),
            ("GHOST_WAKE_THRESHOLD", "0.5"),
            ("GHOST_WAKE_VERIFY", "false"),
            ("GHOST_WAKE_ADDRESS_VERIFY", "yes"),
            ("GHOST_DUCK_APPS", "[\"spotify\", \"firefox\"]"),
            ("GHOST_DUCK_LEVEL", "0.5"),
            ("GHOST_CHIME", "0"),
        ]))
        .unwrap();
        assert_eq!(s.data_dir, PathBuf::from("/tmp/d"));
        assert_eq!(s.jev, "off");
        assert_eq!(s.jev_threshold, 0.8);
        assert_eq!(s.typesafe_api_key, "ts-key");
        assert_eq!(s.openrouter_api_key, "or-key");
        assert_eq!(s.latency_path(), PathBuf::from("/tmp/l.jsonl"));
        assert_eq!(s.signin_port, 4000);
        assert_eq!(s.turn_retention_days, 7);
        assert_eq!(s.api_socket, Some(PathBuf::from("/tmp/api.sock")));
        assert_eq!(s.phone_listen, "192.168.1.20:8765,10.8.0.4:8765");
        assert_eq!(s.wake_mode, "onnx");
        assert_eq!(s.wake_threshold, Some(0.5));
        assert!(!s.wake_verify);
        assert_eq!(s.wake_address_verify, Some(true));
        assert_eq!(s.duck_apps, vec!["spotify", "firefox"]);
        assert_eq!(s.duck_level, 0.5);
        assert!(!s.chime);
        // Case doesn't matter, and a plain list reads too.
        let s = GhostdSettings::from_env(&env(&[
            ("ghost_wake_fuzzy", "0.8"),
            ("GHOST_DUCK_APPS", "spotify, vlc"),
        ]))
        .unwrap();
        assert_eq!(s.wake_fuzzy, 0.8);
        assert_eq!(s.duck_apps, vec!["spotify", "vlc"]);
    }

    #[test]
    fn an_empty_optional_is_off_and_a_bad_value_is_said_by_name() {
        let s = GhostdSettings::from_env(&env(&[
            ("GHOST_API_SOCKET", ""),
            ("GHOST_WAKE_THRESHOLD", ""),
            ("GHOST_WAKE_ADDRESS_VERIFY", ""),
            ("GHOST_WAKE_MODEL_PATH", ""),
        ]))
        .unwrap();
        assert_eq!(s.api_socket, None);
        assert_eq!(s.wake_threshold, None);
        assert_eq!(s.wake_address_verify, None);
        assert_eq!(s.wake_model_path, None);
        // A setting that does not parse is said by name.
        let err = GhostdSettings::from_env(&env(&[("GHOST_WAKE_FUZZY", "high")])).unwrap_err();
        assert_eq!(
            err.to_string(),
            "GHOST_WAKE_FUZZY must be a number, got \"high\""
        );
        let err = GhostdSettings::from_env(&env(&[("GHOST_CHIME", "maybe")])).unwrap_err();
        assert_eq!(
            err.to_string(),
            "GHOST_CHIME must be true or false, got \"maybe\""
        );
        let err = GhostdSettings::from_env(&env(&[("GHOST_SIGNIN_PORT", "80000")])).unwrap_err();
        assert!(
            err.to_string()
                .starts_with("GHOST_SIGNIN_PORT must be a whole number")
        );

        // The runtime folder is under XDG_RUNTIME_DIR.
        // Only the shape: the environment is the process's.
        assert!(runtime_dir().ends_with("ghost"));
    }

    /// ADR 0066: the installed bundle carries the echo canceller's installer beside its
    /// binaries; a binary with neither a checkout nor the bundle above it finds none.
    #[test]
    fn the_bundle_carries_the_echo_cancellers_installer_and_its_unit_points_at_nothing_in_it() {
        let tmp = tempfile::tempdir().unwrap();
        let usr = tmp.path().join("app.AppDir/usr");
        std::fs::create_dir_all(usr.join("bin")).unwrap();
        let exe = usr.join("bin/ghostd");
        assert_eq!(infra_dir_for(&exe), None);
        let pw = usr.join("lib/heka-ghost-desktop/pipewire");
        std::fs::create_dir_all(&pw).unwrap();
        std::fs::write(pw.join("install.sh"), "#!/bin/sh\n").unwrap();
        assert_eq!(
            infra_dir_for(&exe),
            Some(usr.join("lib/heka-ghost-desktop"))
        );
        // The unit the installer copies runs the system's PipeWire on a config under the
        // operator's home, so nothing it starts points into the bundle (an AppImage's mount
        // changes on every run).
        let unit = include_str!("../../../infra/pipewire/ghost-echo-cancel.service");
        let exec = unit.lines().find(|l| l.starts_with("ExecStart=")).unwrap();
        assert_eq!(
            exec,
            "ExecStart=/usr/bin/pipewire -c %h/.config/ghost/echo-cancel.conf"
        );
        let script = include_str!("../../../infra/pipewire/install.sh");
        assert!(script.contains(r#"CONF_DIR="$HOME/.config/ghost""#));
        assert!(script.contains(r#"UNIT_DIR="$HOME/.config/systemd/user""#));
        assert!(!script.contains("sudo"), "no root");
    }
}
