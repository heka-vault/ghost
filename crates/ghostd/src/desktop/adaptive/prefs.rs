//! Persistent user preferences for adaptive desktop access (ADR 0082, #241).
//!
//! Stored at `~/.config/ghost/adaptive.json` (`Daemon::settings().config_dir.join(FILE_NAME)`),
//! alongside `apps.json`, `watches.json`, `hooks.json` and `policy.toml` (ADR 0035).
//! Atomic write-and-rename preserves preferences across crashes and updates.
//! Validation rejects conflicting aliases, hijacked Stop/dictation openings,
//! non-finite timings, out-of-range paces, and feedback configurations with all
//! channels disabled.
//!
//! Unknown keys are still refused, except the retired hardware settings
//! ([`LEGACY_TOP_LEVEL_KEYS`], [`LEGACY_FEEDBACK_KEYS`]): a file written when
//! Ghost offered switch, dwell, eye-tracker and braille output still loads,
//! and those keys are dropped on the next save.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::input::{NonSpeechSound, SelectionCommand};
use super::normalize_phrase;

/// File name under Ghost's config directory (`~/.config/ghost/adaptive.json`).
pub const FILE_NAME: &str = "adaptive.json";
/// Current schema version for serialized preferences.
pub const SCHEMA_VERSION: u32 = 1;
/// Hard ceiling on the JSON preference file size (64 KiB).
pub const MAX_PREFS_BYTES: usize = 64 * 1024;
/// Maximum aliases accepted per command.
pub const MAX_ALIASES_PER_COMMAND: usize = 16;
/// Maximum characters in one normalized alias.
pub const MAX_ALIAS_CHARS: usize = 32;
/// Maximum words in one normalized alias.
pub const MAX_ALIAS_WORDS: usize = 3;

/// Top-level keys of retired hardware input (single switch, dwell pointer, eye
/// tracker) accepted and ignored when loading an older `adaptive.json`.
pub const LEGACY_TOP_LEVEL_KEYS: [&str; 3] = ["switch", "dwell", "eye_tracker"];
/// `feedback` keys of the retired braille display output, accepted and ignored.
pub const LEGACY_FEEDBACK_KEYS: [&str; 2] = ["braille", "braille_width"];

/// Phrases reserved for literal dictation openings so an alias cannot silently
/// hijack note-taking or literal text entry.
const RESERVED_OPENINGS: [&str; 4] = [
    "write this",
    "write this down",
    "dictate this",
    "take a note",
];

#[derive(Debug, Error)]
pub enum PrefsError {
    #[error("unsupported adaptive preferences version {0} (expected {SCHEMA_VERSION})")]
    UnsupportedVersion(u32),
    #[error("adaptive preferences file exceeds {MAX_PREFS_BYTES} bytes")]
    FileTooLarge,
    #[error("adaptive preferences io error for {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("adaptive preferences JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid adaptive preferences: {0}")]
    Invalid(String),
}

/// How scanning groups controls before stepping into items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupingStrategy {
    /// Partition choices in reading order into fixed-size groups (`group_size`).
    #[default]
    FixedSize,
    /// Group by semantic role (buttons, links, inputs, other) while still
    /// capping each chunk at `group_size`.
    ByRole,
}

/// User-chosen short spoken aliases for the shared selection commands.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CommandAliases {
    pub next: Vec<String>,
    pub pick: Vec<String>,
    pub back: Vec<String>,
    pub stop: Vec<String>,
    pub pause_scan: Vec<String>,
    pub resume_scan: Vec<String>,
}

impl Default for CommandAliases {
    fn default() -> Self {
        Self {
            next: vec!["next".into(), "more".into()],
            pick: vec!["pick".into(), "select".into(), "go".into()],
            back: vec!["back".into()],
            stop: vec!["stop".into(), "cancel".into()],
            pause_scan: vec!["pause scan".into(), "hold scan".into()],
            resume_scan: vec!["resume scan".into(), "start scan".into()],
        }
    }
}

impl fmt::Debug for CommandAliases {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CommandAliases")
            .field("next_count", &self.next.len())
            .field("pick_count", &self.pick.len())
            .field("back_count", &self.back.len())
            .field("stop_count", &self.stop.len())
            .field("pause_scan_count", &self.pause_scan.len())
            .field("resume_scan_count", &self.resume_scan.len())
            .finish()
    }
}

impl CommandAliases {
    pub fn entries(&self) -> [(SelectionCommand, &[String]); 6] {
        [
            (SelectionCommand::Next, &self.next),
            (SelectionCommand::Pick, &self.pick),
            (SelectionCommand::Back, &self.back),
            (SelectionCommand::Stop, &self.stop),
            (SelectionCommand::PauseScan, &self.pause_scan),
            (SelectionCommand::ResumeScan, &self.resume_scan),
        ]
    }

    pub fn primary(&self, command: SelectionCommand) -> &str {
        let list = match command {
            SelectionCommand::Next => &self.next,
            SelectionCommand::Pick => &self.pick,
            SelectionCommand::Back => &self.back,
            SelectionCommand::Stop => &self.stop,
            SelectionCommand::PauseScan => &self.pause_scan,
            SelectionCommand::ResumeScan => &self.resume_scan,
        };
        list.first().map(String::as_str).unwrap_or(match command {
            SelectionCommand::Next => "next",
            SelectionCommand::Pick => "pick",
            SelectionCommand::Back => "back",
            SelectionCommand::Stop => "stop",
            SelectionCommand::PauseScan => "pause scan",
            SelectionCommand::ResumeScan => "resume scan",
        })
    }

    pub fn validate(&self) -> Result<(), PrefsError> {
        if self.stop.is_empty() {
            return Err(PrefsError::Invalid(
                "aliases.stop must contain at least one alias".into(),
            ));
        }
        let mut seen: HashMap<String, SelectionCommand> = HashMap::new();
        for (cmd, list) in self.entries() {
            if list.len() > MAX_ALIASES_PER_COMMAND {
                return Err(PrefsError::Invalid(format!(
                    "aliases.{cmd:?} exceeds {MAX_ALIASES_PER_COMMAND} entries"
                )));
            }
            for raw in list {
                let norm = normalize_phrase(raw);
                if norm.is_empty() {
                    return Err(PrefsError::Invalid(format!(
                        "aliases.{cmd:?} contains an empty alias"
                    )));
                }
                if norm.chars().count() > MAX_ALIAS_CHARS {
                    return Err(PrefsError::Invalid(format!(
                        "aliases.{cmd:?} has an alias longer than {MAX_ALIAS_CHARS} characters"
                    )));
                }
                if norm.split_whitespace().count() > MAX_ALIAS_WORDS {
                    return Err(PrefsError::Invalid(format!(
                        "aliases.{cmd:?} has an alias longer than {MAX_ALIAS_WORDS} words"
                    )));
                }
                if RESERVED_OPENINGS.contains(&norm.as_str()) {
                    return Err(PrefsError::Invalid(format!(
                        "aliases.{cmd:?} cannot reuse dictation opening {norm:?}"
                    )));
                }
                if norm == "stop" && cmd != SelectionCommand::Stop {
                    return Err(PrefsError::Invalid(
                        "the word \"stop\" is reserved for Stop".into(),
                    ));
                }
                if let Some(prev) = seen.insert(norm.clone(), cmd)
                    && prev != cmd
                {
                    return Err(PrefsError::Invalid(format!(
                        "alias {norm:?} is assigned to both {prev:?} and {cmd:?}"
                    )));
                }
            }
        }
        Ok(())
    }
}

/// Adjustable VAD and speech-endpoint timing for people with long pauses,
/// fatigue or inconsistent speech cadence.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EndpointTiming {
    /// Minimum voice duration before speech starts (`VadParams::start_secs`).
    pub vad_start_secs: f32,
    /// Silence held before closing an utterance (`VadParams::stop_secs`).
    /// Default 1.2 s is deliberately longer than standard 0.2 s so a person
    /// who pauses mid-word or between syllables is not cut off.
    pub vad_stop_secs: f32,
    /// Extra turn grace before finalizing a multi-segment command.
    pub turn_grace_secs: f32,
    /// Echo guard after Ghost finishes speaking (milliseconds).
    pub post_speech_guard_ms: u64,
    /// Reject utterances much quieter than the tracked operator level.
    /// Can be disabled for operators with variable voice volume.
    pub background_speech_guard: bool,
    /// dB under the operator's level treated as background speech.
    pub background_speech_margin_db: f32,
}

impl Default for EndpointTiming {
    fn default() -> Self {
        Self {
            vad_start_secs: 0.20,
            vad_stop_secs: 1.20,
            turn_grace_secs: 1.50,
            post_speech_guard_ms: 1_000,
            background_speech_guard: true,
            background_speech_margin_db: 10.0,
        }
    }
}

impl EndpointTiming {
    pub fn validate(&self) -> Result<(), PrefsError> {
        check_range_f32("endpoint.vad_start_secs", self.vad_start_secs, 0.05, 2.0)?;
        check_range_f32("endpoint.vad_stop_secs", self.vad_stop_secs, 0.20, 10.0)?;
        check_range_f32("endpoint.turn_grace_secs", self.turn_grace_secs, 0.0, 15.0)?;
        check_range_u64(
            "endpoint.post_speech_guard_ms",
            self.post_speech_guard_ms,
            200,
            5_000,
        )?;
        check_range_f32(
            "endpoint.background_speech_margin_db",
            self.background_speech_margin_db,
            0.0,
            30.0,
        )?;
        Ok(())
    }
}

/// Group-then-item scanning preferences.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScanPreferences {
    /// When false (default), scanning advances only on explicit `Next` input
    /// (zero timing requirement). When true, highlight steps automatically at
    /// `pace_ms`, can be paused indefinitely, and never auto-picks or times out.
    pub auto_advance: bool,
    /// Step interval in milliseconds when `auto_advance` is true.
    pub pace_ms: u64,
    /// Maximum items per scan group (2..=10).
    pub group_size: usize,
    /// Fixed reading-order chunks or semantic role grouping.
    pub grouping: GroupingStrategy,
    /// After this many full idle auto-scan cycles with no input, pause gently
    /// instead of spinning forever or discarding choices (0 = never auto-pause).
    pub max_idle_cycles: u8,
    /// When true (default), picking an item enters a non-timed confirmation
    /// state so one `Back` cancels a mistaken tap before dispatch.
    pub confirm_item_pick: bool,
}

impl Default for ScanPreferences {
    fn default() -> Self {
        Self {
            auto_advance: false,
            pace_ms: 1_500,
            group_size: 4,
            grouping: GroupingStrategy::FixedSize,
            max_idle_cycles: 3,
            confirm_item_pick: true,
        }
    }
}

impl ScanPreferences {
    pub fn validate(&self) -> Result<(), PrefsError> {
        check_range_u64("scan.pace_ms", self.pace_ms, 400, 10_000)?;
        check_range_usize("scan.group_size", self.group_size, 2, 10)?;
        check_range_u64(
            "scan.max_idle_cycles",
            u64::from(self.max_idle_cycles),
            0,
            20,
        )?;
        Ok(())
    }
}

/// Mapping from detected non-speech sounds to shared selection commands.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NonSpeechPreferences {
    pub enabled: bool,
    /// Minimum detector confidence in `[0.30, 0.99]`.
    pub min_confidence: f32,
    /// Refractory period between repeated sound triggers in ms.
    pub cooldown_ms: u64,
    pub bindings: BTreeMap<NonSpeechSound, SelectionCommand>,
}

impl Default for NonSpeechPreferences {
    fn default() -> Self {
        let mut bindings = BTreeMap::new();
        bindings.insert(NonSpeechSound::TongueClick, SelectionCommand::Next);
        bindings.insert(NonSpeechSound::Pop, SelectionCommand::Pick);
        bindings.insert(NonSpeechSound::Hum, SelectionCommand::Back);
        bindings.insert(NonSpeechSound::Hiss, SelectionCommand::Stop);
        Self {
            enabled: false,
            min_confidence: 0.75,
            cooldown_ms: 220,
            bindings,
        }
    }
}

impl NonSpeechPreferences {
    pub fn validate(&self) -> Result<(), PrefsError> {
        check_range_f32("sounds.min_confidence", self.min_confidence, 0.30, 0.99)?;
        check_range_u64("sounds.cooldown_ms", self.cooldown_ms, 80, 2_000)?;
        if self.enabled && self.bindings.is_empty() {
            return Err(PrefsError::Invalid(
                "sounds.bindings cannot be empty when sounds.enabled is true".into(),
            ));
        }
        Ok(())
    }
}

/// Accessible multi-modal feedback preferences. At least one channel must stay
/// enabled so the person always has confirmation of the active choice set.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FeedbackPreferences {
    pub speech: bool,
    pub enlarged_text: bool,
    /// Point size for enlarged visual choice cards (`16..=64`).
    pub text_scale_pt: u8,
    pub high_contrast: bool,
    pub audible_cues: bool,
    /// Relative amplitude for synthesized audible cues (`0.05..=0.80`).
    pub cue_volume: f32,
}

impl Default for FeedbackPreferences {
    fn default() -> Self {
        Self {
            speech: true,
            enlarged_text: true,
            text_scale_pt: 28,
            high_contrast: true,
            audible_cues: true,
            cue_volume: 0.25,
        }
    }
}

impl FeedbackPreferences {
    pub fn validate(&self) -> Result<(), PrefsError> {
        if !(self.speech || self.enlarged_text || self.audible_cues) {
            return Err(PrefsError::Invalid(
                "at least one feedback channel (speech, enlarged_text, audible_cues) must be enabled"
                    .into(),
            ));
        }
        check_range_u64(
            "feedback.text_scale_pt",
            u64::from(self.text_scale_pt),
            16,
            64,
        )?;
        check_range_f32("feedback.cue_volume", self.cue_volume, 0.05, 0.80)?;
        Ok(())
    }
}

/// Complete typed adaptive-input preference document persisted to
/// `~/.config/ghost/adaptive.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdaptivePreferences {
    pub version: u32,
    pub enabled: bool,
    pub aliases: CommandAliases,
    pub endpoint: EndpointTiming,
    pub scan: ScanPreferences,
    pub sounds: NonSpeechPreferences,
    pub feedback: FeedbackPreferences,
}

impl Default for AdaptivePreferences {
    fn default() -> Self {
        Self {
            version: SCHEMA_VERSION,
            enabled: false,
            aliases: CommandAliases::default(),
            endpoint: EndpointTiming::default(),
            scan: ScanPreferences::default(),
            sounds: NonSpeechPreferences::default(),
            feedback: FeedbackPreferences::default(),
        }
    }
}

impl AdaptivePreferences {
    /// Canonical storage path under Ghost's config directory (`~/.config/ghost/adaptive.json`).
    pub fn path_in(config_dir: &Path) -> PathBuf {
        config_dir.join(FILE_NAME)
    }

    pub fn validate(&self) -> Result<(), PrefsError> {
        if self.version != SCHEMA_VERSION {
            return Err(PrefsError::UnsupportedVersion(self.version));
        }
        self.aliases.validate()?;
        self.endpoint.validate()?;
        self.scan.validate()?;
        self.sounds.validate()?;
        self.feedback.validate()?;
        Ok(())
    }

    pub fn from_json_str(raw: &str) -> Result<Self, PrefsError> {
        if raw.len() > MAX_PREFS_BYTES {
            return Err(PrefsError::FileTooLarge);
        }
        let mut value: serde_json::Value = serde_json::from_str(raw)?;
        drop_legacy_keys(&mut value);
        let prefs: Self = serde_json::from_value(value)?;
        prefs.validate()?;
        Ok(prefs)
    }

    pub fn to_json_pretty(&self) -> Result<String, PrefsError> {
        self.validate()?;
        Ok(serde_json::to_string_pretty(self)?)
    }

    /// Load and validate from `path`. Missing file returns `Ok(None)`.
    pub fn load_file(path: &Path) -> Result<Option<Self>, PrefsError> {
        let meta = match fs::metadata(path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(PrefsError::Io {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };
        if meta.len() > MAX_PREFS_BYTES as u64 {
            return Err(PrefsError::FileTooLarge);
        }
        let raw = fs::read_to_string(path).map_err(|source| PrefsError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_json_str(&raw).map(Some)
    }

    /// Validate and write atomically (`adaptive.json.tmp` -> rename) with
    /// owner-only 0600 permissions on Unix so crashes never leave a half-written file.
    pub fn save_file(&self, path: &Path) -> Result<(), PrefsError> {
        let json = self.to_json_pretty()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|source| PrefsError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let tmp = path.with_extension("json.tmp");
        let write_result = (|| -> std::io::Result<()> {
            #[cfg(unix)]
            let mut file = {
                use std::os::unix::fs::OpenOptionsExt;
                fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .mode(0o600)
                    .open(&tmp)?
            };
            #[cfg(not(unix))]
            let mut file = fs::File::create(&tmp)?;
            file.write_all(json.as_bytes())?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            Ok(())
        })();
        if let Err(source) = write_result {
            let _ = fs::remove_file(&tmp);
            return Err(PrefsError::Io { path: tmp, source });
        }
        fs::rename(&tmp, path).map_err(|source| {
            let _ = fs::remove_file(&tmp);
            PrefsError::Io {
                path: path.to_path_buf(),
                source,
            }
        })
    }
}

/// Remove the retired hardware settings from a parsed document so
/// `deny_unknown_fields` still refuses every other unknown key.
fn drop_legacy_keys(value: &mut serde_json::Value) {
    let Some(doc) = value.as_object_mut() else {
        return;
    };
    for key in LEGACY_TOP_LEVEL_KEYS {
        doc.remove(key);
    }
    if let Some(feedback) = doc.get_mut("feedback").and_then(|f| f.as_object_mut()) {
        for key in LEGACY_FEEDBACK_KEYS {
            feedback.remove(key);
        }
    }
}

fn check_range_f32(name: &str, value: f32, min: f32, max: f32) -> Result<(), PrefsError> {
    if !value.is_finite() || value < min || value > max {
        return Err(PrefsError::Invalid(format!(
            "{name} must be between {min} and {max}, got {value}"
        )));
    }
    Ok(())
}

fn check_range_u64(name: &str, value: u64, min: u64, max: u64) -> Result<(), PrefsError> {
    if value < min || value > max {
        return Err(PrefsError::Invalid(format!(
            "{name} must be between {min} and {max}, got {value}"
        )));
    }
    Ok(())
}

fn check_range_usize(name: &str, value: usize, min: usize, max: usize) -> Result<(), PrefsError> {
    if value < min || value > max {
        return Err(PrefsError::Invalid(format!(
            "{name} must be between {min} and {max}, got {value}"
        )));
    }
    Ok(())
}
