//! Persistent anchored desktop notes (ADR 0082, issue #238).
//!
//! Anchored notes live in their own SQLite tables (`desktop_notes` and
//! `desktop_notes_meta`), completely separate from the tray's in-memory draft
//! (`apps/desktop/src-tauri/src/draft.rs`) and from dictation (which never
//! writes to this store).
//!
//! Notes are private local data: every type carrying note text, names, or
//! document/control context implements a redacted [`fmt::Debug`] exposing only
//! identifiers, sequence numbers, and anchor kinds. Sensitive strings are
//! zeroized on drop, and vault secrets are scrubbed with [`redact_text`] before
//! persistence.

use std::fmt;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroize;

use crate::redact::redact_text;
use crate::store::{Result, Store, StoreError};
use crate::time::{iso, parse_iso, utcnow};

/// Maximum number of stored anchored notes.
pub const MAX_NOTES: usize = 500;
/// Maximum byte length of a note's name.
pub const MAX_NAME_BYTES: usize = 128;
/// Maximum byte length of a note's body text.
pub const MAX_TEXT_BYTES: usize = 4096;
/// Maximum byte length of a note's accessible description.
pub const MAX_DESCRIPTION_BYTES: usize = 512;
/// Maximum byte length of serialized anchor JSON.
pub const MAX_ANCHOR_JSON_BYTES: usize = 16 * 1024;
/// Maximum accessible tree path depth kept for an anchor.
pub const MAX_PATH_DEPTH: usize = 64;
/// Maximum byte length of a document range's anchored text span.
pub const MAX_SPAN_BYTES: usize = 512;
/// Maximum number of Unicode scalar values kept on each side of a text span.
pub const CONTEXT_CHARS: usize = 64;
/// Maximum number of related accessible label names kept for a control anchor.
pub const MAX_RELATIONS: usize = 16;
/// Maximum byte length of a search query.
pub const MAX_QUERY_BYTES: usize = 256;

/// The schema for anchored desktop notes. `IF NOT EXISTS` throughout so
/// [`migrate`] is safe on empty, legacy, and already-migrated databases.
pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS desktop_notes (
    id              TEXT PRIMARY KEY,
    seq             INTEGER NOT NULL UNIQUE,
    name            TEXT NOT NULL,
    text            TEXT NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    anchor_kind     TEXT NOT NULL,
    anchor_json     TEXT NOT NULL,
    appearance_json TEXT NOT NULL DEFAULT '{}',
    lifetime        TEXT NOT NULL DEFAULT 'persistent',
    hidden          INTEGER NOT NULL DEFAULT 0,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS desktop_notes_seq
    ON desktop_notes(seq);

CREATE TABLE IF NOT EXISTS desktop_notes_meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
INSERT OR IGNORE INTO desktop_notes_meta (key, value) VALUES ('next_seq', '1');
INSERT OR IGNORE INTO desktop_notes_meta (key, value) VALUES ('schema_version', '1');
"#;

const NOTE_COLS: &str = "id, seq, name, text, description, anchor_kind, anchor_json, \
    appearance_json, lifetime, hidden, created_at, updated_at";

/// Anchor strength in strict preference order (ADR 0082).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorKind {
    /// 1. Strongest: document and text range with surrounding context.
    DocumentRange,
    /// 2. Application, window, and semantic accessible control.
    SemanticControl,
    /// 3. Named region relative to a window frame.
    WindowRegion,
    /// 4. Fallback: fixed workspace and monitor location.
    WorkspaceLocation,
}

impl AnchorKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DocumentRange => "document_range",
            Self::SemanticControl => "semantic_control",
            Self::WindowRegion => "window_region",
            Self::WorkspaceLocation => "workspace_location",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "document_range" => Some(Self::DocumentRange),
            "semantic_control" => Some(Self::SemanticControl),
            "window_region" => Some(Self::WindowRegion),
            "workspace_location" => Some(Self::WorkspaceLocation),
            _ => None,
        }
    }

    /// Lower rank is stronger and preferred when creating an anchor.
    pub const fn preference_rank(self) -> u8 {
        match self {
            Self::DocumentRange => 0,
            Self::SemanticControl => 1,
            Self::WindowRegion => 2,
            Self::WorkspaceLocation => 3,
        }
    }
}

/// One stable step down an application's accessible tree, avoiding ephemeral
/// D-Bus object paths that reset on restart.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreeStep {
    pub role: String,
    pub name: String,
    pub index_in_parent: usize,
}

impl fmt::Debug for TreeStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TreeStep")
            .field("role", &self.role)
            .field("name", &"..")
            .field("index_in_parent", &self.index_in_parent)
            .finish()
    }
}

impl Drop for TreeStep {
    fn drop(&mut self) {
        self.role.zeroize();
        self.name.zeroize();
    }
}

/// Where an anchored note attaches. Variants are ordered from strongest to
/// weakest anchor preference.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NoteAnchor {
    /// Text span inside a document with surrounding prefix and suffix context.
    DocumentRange {
        app_id: String,
        document_id: Option<String>,
        window_title: String,
        control_role: String,
        control_name: String,
        accessible_path: Vec<TreeStep>,
        selected_text: String,
        prefix_context: String,
        suffix_context: String,
        char_start: usize,
        char_end: usize,
        document_digest: Option<[u8; 32]>,
    },
    /// Semantic accessible control identified by role, name, path, and app.
    SemanticControl {
        app_id: String,
        window_role: String,
        window_title: String,
        role: String,
        name: String,
        accessible_path: Vec<TreeStep>,
        sibling_index: usize,
        relations: Vec<String>,
    },
    /// Named region stored as normalized coordinates relative to a window frame.
    WindowRegion {
        app_id: String,
        window_title: String,
        region_name: String,
        rel_x: f64,
        rel_y: f64,
        rel_w: f64,
        rel_h: f64,
        reference_aspect: f64,
        visual_fingerprint: Option<[u8; 32]>,
    },
    /// Sticky note pinned to a fixed workspace and monitor logical offset.
    WorkspaceLocation {
        workspace: u32,
        monitor_index: u32,
        monitor_frame: [i32; 4],
        offset_x: i32,
        offset_y: i32,
        width: i32,
        height: i32,
    },
}

impl fmt::Debug for NoteAnchor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DocumentRange { .. } => f.write_str("NoteAnchor::DocumentRange(..)"),
            Self::SemanticControl { .. } => f.write_str("NoteAnchor::SemanticControl(..)"),
            Self::WindowRegion { .. } => f.write_str("NoteAnchor::WindowRegion(..)"),
            Self::WorkspaceLocation {
                workspace,
                monitor_index,
                ..
            } => f
                .debug_struct("NoteAnchor::WorkspaceLocation")
                .field("workspace", workspace)
                .field("monitor_index", monitor_index)
                .finish(),
        }
    }
}

impl Drop for NoteAnchor {
    fn drop(&mut self) {
        match self {
            Self::DocumentRange {
                app_id,
                document_id,
                window_title,
                control_role,
                control_name,
                accessible_path,
                selected_text,
                prefix_context,
                suffix_context,
                document_digest,
                ..
            } => {
                app_id.zeroize();
                if let Some(id) = document_id {
                    id.zeroize();
                }
                window_title.zeroize();
                control_role.zeroize();
                control_name.zeroize();
                accessible_path.clear();
                selected_text.zeroize();
                prefix_context.zeroize();
                suffix_context.zeroize();
                if let Some(digest) = document_digest {
                    digest.zeroize();
                }
            }
            Self::SemanticControl {
                app_id,
                window_role,
                window_title,
                role,
                name,
                accessible_path,
                relations,
                ..
            } => {
                app_id.zeroize();
                window_role.zeroize();
                window_title.zeroize();
                role.zeroize();
                name.zeroize();
                accessible_path.clear();
                for rel in relations.iter_mut() {
                    rel.zeroize();
                }
                relations.clear();
            }
            Self::WindowRegion {
                app_id,
                window_title,
                region_name,
                visual_fingerprint,
                ..
            } => {
                app_id.zeroize();
                window_title.zeroize();
                region_name.zeroize();
                if let Some(fp) = visual_fingerprint {
                    fp.zeroize();
                }
            }
            Self::WorkspaceLocation { .. } => {}
        }
    }
}

impl NoteAnchor {
    pub const fn kind(&self) -> AnchorKind {
        match self {
            Self::DocumentRange { .. } => AnchorKind::DocumentRange,
            Self::SemanticControl { .. } => AnchorKind::SemanticControl,
            Self::WindowRegion { .. } => AnchorKind::WindowRegion,
            Self::WorkspaceLocation { .. } => AnchorKind::WorkspaceLocation,
        }
    }

    pub fn app_id(&self) -> Option<&str> {
        match self {
            Self::DocumentRange { app_id, .. }
            | Self::SemanticControl { app_id, .. }
            | Self::WindowRegion { app_id, .. } => Some(app_id.as_str()),
            Self::WorkspaceLocation { .. } => None,
        }
    }

    /// Validate structural invariants and bounds before persistence.
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::DocumentRange {
                app_id,
                window_title,
                control_role,
                accessible_path,
                selected_text,
                prefix_context,
                suffix_context,
                char_start,
                char_end,
                ..
            } => {
                if app_id.trim().is_empty() || app_id.len() > 256 {
                    return Err(StoreError::Invalid("invalid document anchor app_id".into()));
                }
                if window_title.len() > 512 {
                    return Err(StoreError::Invalid("window title too long".into()));
                }
                if control_role.trim().is_empty() || control_role.len() > 128 {
                    return Err(StoreError::Invalid(
                        "invalid document anchor control_role".into(),
                    ));
                }
                if accessible_path.len() > MAX_PATH_DEPTH {
                    return Err(StoreError::Invalid("accessible path too deep".into()));
                }
                if selected_text.trim().is_empty() || selected_text.len() > MAX_SPAN_BYTES {
                    return Err(StoreError::Invalid(
                        "invalid document anchor selected_text".into(),
                    ));
                }
                if prefix_context.chars().count() > CONTEXT_CHARS
                    || suffix_context.chars().count() > CONTEXT_CHARS
                {
                    return Err(StoreError::Invalid("document context exceeds bound".into()));
                }
                if *char_end <= *char_start
                    || *char_end - *char_start != selected_text.chars().count()
                {
                    return Err(StoreError::Invalid(
                        "document anchor char range disagrees with selected_text".into(),
                    ));
                }
                Ok(())
            }
            Self::SemanticControl {
                app_id,
                window_title,
                role,
                name,
                accessible_path,
                relations,
                ..
            } => {
                if app_id.trim().is_empty() || app_id.len() > 256 {
                    return Err(StoreError::Invalid("invalid control anchor app_id".into()));
                }
                if window_title.len() > 512 {
                    return Err(StoreError::Invalid("window title too long".into()));
                }
                if role.trim().is_empty() || role.len() > 128 {
                    return Err(StoreError::Invalid("invalid control anchor role".into()));
                }
                if name.len() > 512 {
                    return Err(StoreError::Invalid("control name too long".into()));
                }
                if accessible_path.len() > MAX_PATH_DEPTH {
                    return Err(StoreError::Invalid("accessible path too deep".into()));
                }
                if relations.len() > MAX_RELATIONS {
                    return Err(StoreError::Invalid("too many control relations".into()));
                }
                Ok(())
            }
            Self::WindowRegion {
                app_id,
                window_title,
                region_name,
                rel_x,
                rel_y,
                rel_w,
                rel_h,
                reference_aspect,
                ..
            } => {
                if app_id.trim().is_empty() || app_id.len() > 256 {
                    return Err(StoreError::Invalid("invalid region anchor app_id".into()));
                }
                if window_title.len() > 512 || region_name.len() > 256 {
                    return Err(StoreError::Invalid("region label too long".into()));
                }
                let finite = [*rel_x, *rel_y, *rel_w, *rel_h, *reference_aspect]
                    .iter()
                    .all(|v| v.is_finite());
                if !finite
                    || *rel_x < 0.0
                    || *rel_y < 0.0
                    || *rel_w <= 0.0
                    || *rel_h <= 0.0
                    || *rel_x + *rel_w > 1.000_001
                    || *rel_y + *rel_h > 1.000_001
                    || *reference_aspect <= 0.0
                {
                    return Err(StoreError::Invalid(
                        "window region geometry out of bounds".into(),
                    ));
                }
                Ok(())
            }
            Self::WorkspaceLocation {
                monitor_frame,
                offset_x,
                offset_y,
                width,
                height,
                ..
            } => {
                let [_, _, mw, mh] = *monitor_frame;
                if mw <= 0
                    || mh <= 0
                    || *width <= 0
                    || *height <= 0
                    || *offset_x < 0
                    || *offset_y < 0
                    || offset_x.checked_add(*width).is_none_or(|end| end > mw)
                    || offset_y.checked_add(*height).is_none_or(|end| end > mh)
                {
                    return Err(StoreError::Invalid(
                        "workspace location out of monitor bounds".into(),
                    ));
                }
                Ok(())
            }
        }
    }

    fn redacted(&self) -> Self {
        match self {
            Self::DocumentRange {
                app_id,
                document_id,
                window_title,
                control_role,
                control_name,
                accessible_path,
                selected_text,
                prefix_context,
                suffix_context,
                char_start,
                char_end,
                document_digest,
            } => Self::DocumentRange {
                app_id: redact_text(app_id),
                document_id: document_id.as_deref().map(redact_text),
                window_title: redact_text(window_title),
                control_role: control_role.clone(),
                control_name: redact_text(control_name),
                accessible_path: accessible_path
                    .iter()
                    .map(|step| TreeStep {
                        role: step.role.clone(),
                        name: redact_text(&step.name),
                        index_in_parent: step.index_in_parent,
                    })
                    .collect(),
                selected_text: redact_text(selected_text),
                prefix_context: redact_text(prefix_context),
                suffix_context: redact_text(suffix_context),
                char_start: *char_start,
                char_end: *char_end,
                document_digest: *document_digest,
            },
            Self::SemanticControl {
                app_id,
                window_role,
                window_title,
                role,
                name,
                accessible_path,
                sibling_index,
                relations,
            } => Self::SemanticControl {
                app_id: redact_text(app_id),
                window_role: window_role.clone(),
                window_title: redact_text(window_title),
                role: role.clone(),
                name: redact_text(name),
                accessible_path: accessible_path
                    .iter()
                    .map(|step| TreeStep {
                        role: step.role.clone(),
                        name: redact_text(&step.name),
                        index_in_parent: step.index_in_parent,
                    })
                    .collect(),
                sibling_index: *sibling_index,
                relations: relations.iter().map(|r| redact_text(r)).collect(),
            },
            Self::WindowRegion {
                app_id,
                window_title,
                region_name,
                rel_x,
                rel_y,
                rel_w,
                rel_h,
                reference_aspect,
                visual_fingerprint,
            } => Self::WindowRegion {
                app_id: redact_text(app_id),
                window_title: redact_text(window_title),
                region_name: redact_text(region_name),
                rel_x: *rel_x,
                rel_y: *rel_y,
                rel_w: *rel_w,
                rel_h: *rel_h,
                reference_aspect: *reference_aspect,
                visual_fingerprint: *visual_fingerprint,
            },
            Self::WorkspaceLocation { .. } => self.clone(),
        }
    }

    fn search_haystack(&self) -> String {
        match self {
            Self::DocumentRange {
                app_id,
                document_id,
                window_title,
                control_name,
                selected_text,
                ..
            } => format!(
                "{app_id} {} {window_title} {control_name} {selected_text}",
                document_id.as_deref().unwrap_or("")
            ),
            Self::SemanticControl {
                app_id,
                window_title,
                role,
                name,
                relations,
                ..
            } => format!(
                "{app_id} {window_title} {role} {name} {}",
                relations.join(" ")
            ),
            Self::WindowRegion {
                app_id,
                window_title,
                region_name,
                ..
            } => format!("{app_id} {window_title} {region_name}"),
            Self::WorkspaceLocation {
                workspace,
                monitor_index,
                ..
            } => format!(
                "workspace {} monitor {}",
                workspace.saturating_add(1),
                monitor_index.saturating_add(1)
            ),
        }
    }
}

/// Visual placement preference for an anchored note badge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotePlacement {
    #[default]
    Pinned,
    Margin,
}

/// Visual presentation metadata (never contains private note text).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteAppearance {
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default = "default_scale")]
    pub scale: u8,
    #[serde(default)]
    pub placement: NotePlacement,
}

fn default_color() -> String {
    "amber".into()
}

fn default_scale() -> u8 {
    18
}

impl Default for NoteAppearance {
    fn default() -> Self {
        Self {
            color: default_color(),
            scale: default_scale(),
            placement: NotePlacement::Pinned,
        }
    }
}

impl NoteAppearance {
    fn normalized(&self) -> Result<Self> {
        let color = self.color.trim().to_ascii_lowercase();
        if color.is_empty()
            || color.len() > 32
            || !color
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(StoreError::Invalid("invalid note color".into()));
        }
        Ok(Self {
            color,
            scale: self.scale.clamp(12, 48),
            placement: self.placement,
        })
    }
}

/// Distinguishes persistent pinned notes from temporary session-only marks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteLifetime {
    #[default]
    Persistent,
    Session,
}

impl NoteLifetime {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Persistent => "persistent",
            Self::Session => "session",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "persistent" => Some(Self::Persistent),
            "session" => Some(Self::Session),
            _ => None,
        }
    }
}

/// One persisted anchored desktop note.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct DesktopNote {
    pub id: String,
    pub seq: u64,
    pub name: String,
    pub text: String,
    pub description: String,
    pub anchor: NoteAnchor,
    pub appearance: NoteAppearance,
    pub lifetime: NoteLifetime,
    pub hidden: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl fmt::Debug for DesktopNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DesktopNote")
            .field("id", &self.id)
            .field("seq", &self.seq)
            .field("anchor_kind", &self.anchor.kind())
            .field("lifetime", &self.lifetime)
            .field("hidden", &self.hidden)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

impl Drop for DesktopNote {
    fn drop(&mut self) {
        self.name.zeroize();
        self.text.zeroize();
        self.description.zeroize();
    }
}

/// Input to create a new anchored note in the store.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct NewDesktopNote {
    pub name: Option<String>,
    pub text: String,
    pub description: String,
    pub anchor: NoteAnchor,
    pub appearance: NoteAppearance,
    pub lifetime: NoteLifetime,
}

impl fmt::Debug for NewDesktopNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewDesktopNote")
            .field("anchor_kind", &self.anchor.kind())
            .field("lifetime", &self.lifetime)
            .finish()
    }
}

impl Drop for NewDesktopNote {
    fn drop(&mut self) {
        if let Some(name) = &mut self.name {
            name.zeroize();
        }
        self.text.zeroize();
        self.description.zeroize();
    }
}

/// Partial update applied to an existing anchored note.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DesktopNotePatch {
    pub name: Option<String>,
    pub text: Option<String>,
    pub description: Option<String>,
    pub anchor: Option<NoteAnchor>,
    pub appearance: Option<NoteAppearance>,
    pub hidden: Option<bool>,
}

impl fmt::Debug for DesktopNotePatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DesktopNotePatch")
            .field("has_name", &self.name.is_some())
            .field("has_text", &self.text.is_some())
            .field("has_description", &self.description.is_some())
            .field("anchor_kind", &self.anchor.as_ref().map(NoteAnchor::kind))
            .field("hidden", &self.hidden)
            .finish()
    }
}

fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut st = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = st.query_map([], |r| r.get::<_, String>(1))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Create or migrate the `desktop_notes` and `desktop_notes_meta` tables.
///
/// Safe to run on an empty database, an existing database from before this
/// migration, or an already-migrated database. Never touches existing tables.
pub fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(SCHEMA)?;
    let cols = table_columns(conn, "desktop_notes")?;
    if !cols.iter().any(|c| c == "description") {
        conn.execute(
            "ALTER TABLE desktop_notes ADD COLUMN description TEXT NOT NULL DEFAULT ''",
            [],
        )?;
    }
    if !cols.iter().any(|c| c == "appearance_json") {
        conn.execute(
            "ALTER TABLE desktop_notes ADD COLUMN appearance_json TEXT NOT NULL DEFAULT '{}'",
            [],
        )?;
    }
    if !cols.iter().any(|c| c == "lifetime") {
        conn.execute(
            "ALTER TABLE desktop_notes ADD COLUMN lifetime TEXT NOT NULL DEFAULT 'persistent'",
            [],
        )?;
    }
    if !cols.iter().any(|c| c == "hidden") {
        conn.execute(
            "ALTER TABLE desktop_notes ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    conn.execute(
        "CREATE INDEX IF NOT EXISTS desktop_notes_hidden_kind \
         ON desktop_notes(hidden, anchor_kind, seq)",
        [],
    )?;
    // Keep next_seq strictly ahead of every stored sequence number.
    let max_seq: i64 =
        conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM desktop_notes", [], |r| {
            r.get(0)
        })?;
    let stored_next: i64 = conn
        .query_row(
            "SELECT CAST(value AS INTEGER) FROM desktop_notes_meta WHERE key = 'next_seq'",
            [],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(1);
    let floor = max_seq.saturating_add(1).max(1);
    if stored_next < floor {
        conn.execute(
            "INSERT INTO desktop_notes_meta (key, value) VALUES ('next_seq', ?) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [floor.to_string()],
        )?;
    }
    Ok(())
}

fn check_text(value: &str, max_bytes: usize, allow_empty: bool, label: &str) -> Result<String> {
    let trimmed = value.trim();
    if !allow_empty && trimmed.is_empty() {
        return Err(StoreError::Invalid(format!("{label} cannot be empty")));
    }
    if trimmed.len() > max_bytes {
        return Err(StoreError::Invalid(format!("{label} exceeds size limit")));
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(StoreError::Invalid(format!(
            "{label} contains unsupported control characters"
        )));
    }
    Ok(redact_text(trimmed))
}

fn normalize_words(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn serialize_anchor(anchor: &NoteAnchor) -> Result<(AnchorKind, String)> {
    anchor.validate()?;
    let safe = anchor.redacted();
    let json = serde_json::to_string(&safe)?;
    if json.len() > MAX_ANCHOR_JSON_BYTES {
        return Err(StoreError::Invalid(
            "serialized anchor exceeds limit".into(),
        ));
    }
    Ok((safe.kind(), json))
}

fn parse_note_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Result<DesktopNote>> {
    let id: String = r.get(0)?;
    let seq_i64: i64 = r.get(1)?;
    let name: String = r.get(2)?;
    let text: String = r.get(3)?;
    let description: String = r.get(4)?;
    let anchor_kind_raw: String = r.get(5)?;
    let anchor_json: String = r.get(6)?;
    let appearance_json: String = r.get(7)?;
    let lifetime_raw: String = r.get(8)?;
    let hidden: i64 = r.get(9)?;
    let created_raw: String = r.get(10)?;
    let updated_raw: String = r.get(11)?;
    Ok((|| -> Result<DesktopNote> {
        let seq = u64::try_from(seq_i64)
            .map_err(|_| StoreError::Invalid("negative note sequence".into()))?;
        let expected_kind = AnchorKind::parse(&anchor_kind_raw).ok_or_else(|| {
            StoreError::Invalid(format!("unknown anchor_kind: {anchor_kind_raw}"))
        })?;
        let anchor: NoteAnchor = serde_json::from_str(&anchor_json)?;
        if anchor.kind() != expected_kind {
            return Err(StoreError::Invalid("anchor_kind column mismatch".into()));
        }
        let appearance: NoteAppearance = if appearance_json.trim().is_empty() {
            NoteAppearance::default()
        } else {
            serde_json::from_str(&appearance_json)?
        };
        let lifetime = NoteLifetime::parse(&lifetime_raw)
            .ok_or_else(|| StoreError::Invalid(format!("unknown lifetime: {lifetime_raw}")))?;
        let created_at = parse_iso(&created_raw)
            .ok_or_else(|| StoreError::Invalid(format!("invalid created_at: {created_raw}")))?;
        let updated_at = parse_iso(&updated_raw)
            .ok_or_else(|| StoreError::Invalid(format!("invalid updated_at: {updated_raw}")))?;
        Ok(DesktopNote {
            id,
            seq,
            name,
            text,
            description,
            anchor,
            appearance,
            lifetime,
            hidden: hidden != 0,
            created_at,
            updated_at,
        })
    })())
}

impl Store {
    /// Ensure the `desktop_notes` tables exist and are up to date.
    pub fn migrate_desktop_notes(&self) -> Result<()> {
        migrate(&self.conn())
    }

    /// Insert a new anchored note and allocate its monotonic sequence number.
    pub fn insert_desktop_note(
        &self,
        input: &NewDesktopNote,
        now: Option<DateTime<Utc>>,
    ) -> Result<DesktopNote> {
        let text = check_text(&input.text, MAX_TEXT_BYTES, false, "note text")?;
        let description = check_text(
            &input.description,
            MAX_DESCRIPTION_BYTES,
            true,
            "note description",
        )?;
        let custom_name = match &input.name {
            Some(raw) if !raw.trim().is_empty() => {
                Some(check_text(raw, MAX_NAME_BYTES, false, "note name")?)
            }
            _ => None,
        };
        let appearance = input.appearance.normalized()?;
        let appearance_json = serde_json::to_string(&appearance)?;
        let (anchor_kind, anchor_json) = serialize_anchor(&input.anchor)?;
        let safe_anchor: NoteAnchor = serde_json::from_str(&anchor_json)?;

        let at = now.unwrap_or_else(utcnow);
        let at_iso = iso(&at);
        let id = Uuid::new_v4().to_string();

        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let count: i64 = tx.query_row("SELECT COUNT(*) FROM desktop_notes", [], |r| r.get(0))?;
        if count as usize >= MAX_NOTES {
            tx.rollback()?;
            return Err(StoreError::Invalid("note limit reached".into()));
        }
        let next_seq: i64 = tx
            .query_row(
                "SELECT CAST(value AS INTEGER) FROM desktop_notes_meta WHERE key = 'next_seq'",
                [],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(1)
            .max(1);
        let seq = u64::try_from(next_seq)
            .map_err(|_| StoreError::Invalid("invalid next_seq counter".into()))?;
        let following = next_seq
            .checked_add(1)
            .ok_or_else(|| StoreError::Invalid("note sequence overflow".into()))?;
        tx.execute(
            "INSERT INTO desktop_notes_meta (key, value) VALUES ('next_seq', ?) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [following.to_string()],
        )?;
        let name = custom_name.unwrap_or_else(|| format!("Note {seq}"));
        tx.execute(
            "INSERT INTO desktop_notes \
             (id, seq, name, text, description, anchor_kind, anchor_json, appearance_json, lifetime, hidden, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?, ?)",
            params![
                &id,
                next_seq,
                &name,
                &text,
                &description,
                anchor_kind.as_str(),
                &anchor_json,
                &appearance_json,
                input.lifetime.as_str(),
                &at_iso,
                &at_iso
            ],
        )?;
        tx.commit()?;
        Ok(DesktopNote {
            id,
            seq,
            name,
            text,
            description,
            anchor: safe_anchor,
            appearance,
            lifetime: input.lifetime,
            hidden: false,
            created_at: at,
            updated_at: at,
        })
    }

    /// Re-insert an exact previously removed note (used to undo removal while
    /// preserving `id` and `seq`).
    pub fn restore_desktop_note(&self, note: &DesktopNote) -> Result<()> {
        let text = check_text(&note.text, MAX_TEXT_BYTES, false, "note text")?;
        let name = check_text(&note.name, MAX_NAME_BYTES, false, "note name")?;
        let description = check_text(
            &note.description,
            MAX_DESCRIPTION_BYTES,
            true,
            "note description",
        )?;
        let appearance = note.appearance.normalized()?;
        let appearance_json = serde_json::to_string(&appearance)?;
        let (anchor_kind, anchor_json) = serialize_anchor(&note.anchor)?;
        let seq_i64 = i64::try_from(note.seq)
            .map_err(|_| StoreError::Invalid("note sequence out of range".into()))?;

        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let count: i64 = tx.query_row("SELECT COUNT(*) FROM desktop_notes", [], |r| r.get(0))?;
        if count as usize >= MAX_NOTES {
            tx.rollback()?;
            return Err(StoreError::Invalid("note limit reached".into()));
        }
        tx.execute(
            "INSERT INTO desktop_notes \
             (id, seq, name, text, description, anchor_kind, anchor_json, appearance_json, lifetime, hidden, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                &note.id,
                seq_i64,
                &name,
                &text,
                &description,
                anchor_kind.as_str(),
                &anchor_json,
                &appearance_json,
                note.lifetime.as_str(),
                if note.hidden { 1i64 } else { 0i64 },
                iso(&note.created_at),
                iso(&note.updated_at),
            ],
        )?;
        let current_next: i64 = tx
            .query_row(
                "SELECT CAST(value AS INTEGER) FROM desktop_notes_meta WHERE key = 'next_seq'",
                [],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(1);
        let needed = seq_i64.saturating_add(1);
        if current_next < needed {
            tx.execute(
                "INSERT INTO desktop_notes_meta (key, value) VALUES ('next_seq', ?) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [needed.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_desktop_note(&self, id: &str) -> Result<Option<DesktopNote>> {
        let conn = self.conn();
        let sql = format!("SELECT {NOTE_COLS} FROM desktop_notes WHERE id = ?");
        conn.query_row(&sql, [id], parse_note_row)
            .optional()?
            .transpose()
    }

    pub fn get_desktop_note_by_seq(&self, seq: u64) -> Result<Option<DesktopNote>> {
        let Ok(seq_i64) = i64::try_from(seq) else {
            return Ok(None);
        };
        let conn = self.conn();
        let sql = format!("SELECT {NOTE_COLS} FROM desktop_notes WHERE seq = ?");
        conn.query_row(&sql, [seq_i64], parse_note_row)
            .optional()?
            .transpose()
    }

    /// All notes whose normalized name equals `name`, ordered by sequence.
    pub fn find_desktop_notes_by_name(&self, name: &str) -> Result<Vec<DesktopNote>> {
        let wanted = normalize_words(name);
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        let all = self.list_desktop_notes(true)?;
        Ok(all
            .into_iter()
            .filter(|note| normalize_words(&note.name) == wanted)
            .collect())
    }

    pub fn list_desktop_notes(&self, include_hidden: bool) -> Result<Vec<DesktopNote>> {
        let conn = self.conn();
        let sql = if include_hidden {
            format!("SELECT {NOTE_COLS} FROM desktop_notes ORDER BY seq ASC")
        } else {
            format!("SELECT {NOTE_COLS} FROM desktop_notes WHERE hidden = 0 ORDER BY seq ASC")
        };
        let mut st = conn.prepare(&sql)?;
        let rows = st.query_map([], parse_note_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row??);
        }
        Ok(out)
    }

    /// Deterministic case-insensitive search over note names, bodies,
    /// descriptions, and anchor summaries. Every query word must match.
    pub fn search_desktop_notes(
        &self,
        query: &str,
        include_hidden: bool,
    ) -> Result<Vec<DesktopNote>> {
        if query.len() > MAX_QUERY_BYTES {
            return Err(StoreError::Invalid("search query too long".into()));
        }
        let normalized = normalize_words(query);
        let terms: Vec<&str> = normalized.split_whitespace().take(12).collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let candidates = self.list_desktop_notes(include_hidden)?;
        let mut scored: Vec<(u8, DesktopNote)> = Vec::new();
        for note in candidates {
            let name_norm = normalize_words(&note.name);
            let text_norm = normalize_words(&note.text);
            let desc_norm = normalize_words(&note.description);
            let anchor_norm = normalize_words(&note.anchor.search_haystack());
            let combined = format!("{name_norm} {text_norm} {desc_norm} {anchor_norm}");
            if !terms.iter().all(|t| combined.contains(t)) {
                continue;
            }
            let rank = if name_norm == normalized {
                0
            } else if terms.iter().all(|t| name_norm.contains(t)) {
                1
            } else if terms.iter().all(|t| text_norm.contains(t)) {
                2
            } else {
                3
            };
            scored.push((rank, note));
        }
        scored.sort_by(|(ra, a), (rb, b)| ra.cmp(rb).then(a.seq.cmp(&b.seq)));
        Ok(scored.into_iter().map(|(_, note)| note).collect())
    }

    pub fn update_desktop_note(
        &self,
        id: &str,
        patch: &DesktopNotePatch,
        now: Option<DateTime<Utc>>,
    ) -> Result<Option<DesktopNote>> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sql = format!("SELECT {NOTE_COLS} FROM desktop_notes WHERE id = ?");
        let Some(existing) = tx
            .query_row(&sql, [id], parse_note_row)
            .optional()?
            .transpose()?
        else {
            tx.rollback()?;
            return Ok(None);
        };

        let name = match &patch.name {
            Some(v) => check_text(v, MAX_NAME_BYTES, false, "note name")?,
            None => existing.name.clone(),
        };
        let text = match &patch.text {
            Some(v) => check_text(v, MAX_TEXT_BYTES, false, "note text")?,
            None => existing.text.clone(),
        };
        let description = match &patch.description {
            Some(v) => check_text(v, MAX_DESCRIPTION_BYTES, true, "note description")?,
            None => existing.description.clone(),
        };
        let anchor_src = patch.anchor.as_ref().unwrap_or(&existing.anchor);
        let (anchor_kind, anchor_json) = serialize_anchor(anchor_src)?;
        let safe_anchor: NoteAnchor = serde_json::from_str(&anchor_json)?;
        let appearance = match &patch.appearance {
            Some(a) => a.normalized()?,
            None => existing.appearance.clone(),
        };
        let appearance_json = serde_json::to_string(&appearance)?;
        let hidden = patch.hidden.unwrap_or(existing.hidden);
        let updated_at = now.unwrap_or_else(utcnow);

        tx.execute(
            "UPDATE desktop_notes SET name = ?, text = ?, description = ?, \
             anchor_kind = ?, anchor_json = ?, appearance_json = ?, hidden = ?, updated_at = ? \
             WHERE id = ?",
            params![
                &name,
                &text,
                &description,
                anchor_kind.as_str(),
                &anchor_json,
                &appearance_json,
                if hidden { 1i64 } else { 0i64 },
                iso(&updated_at),
                id,
            ],
        )?;
        tx.commit()?;
        Ok(Some(DesktopNote {
            id: existing.id.clone(),
            seq: existing.seq,
            name,
            text,
            description,
            anchor: safe_anchor,
            appearance,
            lifetime: existing.lifetime,
            hidden,
            created_at: existing.created_at,
            updated_at,
        }))
    }

    /// Hide or restore every note whose current visibility differs from `hidden`.
    /// Returns the IDs of the notes that actually changed so undo can reverse
    /// only those notes.
    pub fn set_all_desktop_notes_hidden(
        &self,
        hidden: bool,
        now: Option<DateTime<Utc>>,
    ) -> Result<Vec<String>> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let target = if hidden { 1i64 } else { 0i64 };
        let ids: Vec<String> = {
            let mut st =
                tx.prepare("SELECT id FROM desktop_notes WHERE hidden != ? ORDER BY seq ASC")?;
            let rows = st.query_map([target], |r| r.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        if !ids.is_empty() {
            let at = iso(&now.unwrap_or_else(utcnow));
            tx.execute(
                "UPDATE desktop_notes SET hidden = ?, updated_at = ? WHERE hidden != ?",
                params![target, at, target],
            )?;
        }
        tx.commit()?;
        Ok(ids)
    }

    /// Permanently delete a note row from SQLite, returning the removed note.
    pub fn delete_desktop_note(&self, id: &str) -> Result<Option<DesktopNote>> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sql = format!("SELECT {NOTE_COLS} FROM desktop_notes WHERE id = ?");
        let Some(existing) = tx
            .query_row(&sql, [id], parse_note_row)
            .optional()?
            .transpose()?
        else {
            tx.rollback()?;
            return Ok(None);
        };
        tx.execute("DELETE FROM desktop_notes WHERE id = ?", [id])?;
        tx.commit()?;
        Ok(Some(existing))
    }

    /// Remove ephemeral session-only notes (called on startup/restart).
    pub fn purge_session_desktop_notes(&self) -> Result<usize> {
        let n = self.conn().execute(
            "DELETE FROM desktop_notes WHERE lifetime = ?",
            [NoteLifetime::Session.as_str()],
        )?;
        Ok(n)
    }

    pub fn count_desktop_notes(&self) -> Result<usize> {
        let n: i64 = self
            .conn()
            .query_row("SELECT COUNT(*) FROM desktop_notes", [], |r| r.get(0))?;
        Ok(n.max(0) as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn sample_doc_anchor(selected: &str) -> NoteAnchor {
        NoteAnchor::DocumentRange {
            app_id: "org.gnome.TextEditor.desktop".into(),
            document_id: Some("file:///home/operator/report.md".into()),
            window_title: "report.md".into(),
            control_role: "text".into(),
            control_name: "Document".into(),
            accessible_path: vec![TreeStep {
                role: "panel".into(),
                name: "Editor".into(),
                index_in_parent: 0,
            }],
            selected_text: selected.into(),
            prefix_context: "Project ".into(),
            suffix_context: " is firm.".into(),
            char_start: 8,
            char_end: 8 + selected.chars().count(),
            document_digest: None,
        }
    }

    fn new_note(name: Option<&str>, text: &str, anchor: NoteAnchor) -> NewDesktopNote {
        NewDesktopNote {
            name: name.map(str::to_owned),
            text: text.into(),
            description: "Anchored note on deadline".into(),
            anchor,
            appearance: NoteAppearance::default(),
            lifetime: NoteLifetime::Persistent,
        }
    }

    #[test]
    fn migration_runs_from_empty_and_from_existing_legacy_database() {
        // 1. Empty SQLite connection -> migrate creates both tables cleanly.
        let empty = Connection::open_in_memory().unwrap();
        migrate(&empty).unwrap();
        let tables: Vec<String> = {
            let mut st = empty
                .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
                .unwrap();
            st.query_map([], |r| r.get(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        assert_eq!(tables, vec!["desktop_notes", "desktop_notes_meta"]);
        // Idempotent re-run.
        migrate(&empty).unwrap();

        // 2. Existing pre-notes database with legacy rows preserved untouched.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE proposals (id TEXT PRIMARY KEY, session_id TEXT NOT NULL, \
                 status TEXT NOT NULL, created_at TEXT NOT NULL, expires_at TEXT NOT NULL, body TEXT NOT NULL);
                 INSERT INTO proposals VALUES ('p1', 's1', 'pending', '2026-12-01T00:00:00+00:00', \
                 '2026-12-02T00:00:00+00:00', '{}');",
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        // Also ensure direct migrate works even if store.rs hasn't wired it yet.
        migrate(&store.conn()).unwrap();
        assert!(store.has_table("desktop_notes"));
        assert!(store.has_table("desktop_notes_meta"));
        let legacy_count: i64 = store
            .conn()
            .query_row("SELECT COUNT(*) FROM proposals WHERE id = 'p1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(legacy_count, 1, "existing rows must survive migration");

        let created = store
            .insert_desktop_note(
                &new_note(
                    Some("deadline"),
                    "Check the date",
                    sample_doc_anchor("Tuesday"),
                ),
                None,
            )
            .unwrap();
        assert_eq!(created.seq, 1);

        // 3. Reopening the migrated DB preserves notes and monotonic sequence.
        drop(store);
        let reopened = Store::open(&path).unwrap();
        migrate(&reopened.conn()).unwrap();
        let loaded = reopened.get_desktop_note(&created.id).unwrap().unwrap();
        assert_eq!(loaded.seq, 1);
        assert_eq!(loaded.name, "deadline");
        assert_eq!(loaded.text, "Check the date");
    }

    #[test]
    fn sequence_numbers_never_reuse_after_deletion_and_removal_erases_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.db");
        let store = Store::open(&path).unwrap();
        migrate(&store.conn()).unwrap();
        let t0 = Utc.with_ymd_and_hms(2026, 12, 15, 10, 0, 0).unwrap();

        let first = store
            .insert_desktop_note(
                &new_note(
                    Some("secret-canary"),
                    "quokka marigold private note",
                    sample_doc_anchor("deadline"),
                ),
                Some(t0),
            )
            .unwrap();
        assert_eq!(first.seq, 1);

        let removed = store.delete_desktop_note(&first.id).unwrap().unwrap();
        assert_eq!(removed.id, first.id);
        assert!(store.get_desktop_note(&first.id).unwrap().is_none());
        assert!(store.list_desktop_notes(true).unwrap().is_empty());

        let second = store
            .insert_desktop_note(
                &new_note(None, "Second note", sample_doc_anchor("deadline")),
                Some(t0),
            )
            .unwrap();
        assert_eq!(second.seq, 2, "retired sequence number must not be reused");
        assert_eq!(second.name, "Note 2");

        // Re-inserting removed note (undo) preserves its original id and seq.
        store.restore_desktop_note(&removed).unwrap();
        let restored = store.get_desktop_note_by_seq(1).unwrap().unwrap();
        assert_eq!(restored.id, first.id);
        assert_eq!(restored.text, "quokka marigold private note");

        // Next insert stays ahead of both.
        let third = store
            .insert_desktop_note(
                &new_note(None, "Third note", sample_doc_anchor("deadline")),
                Some(t0),
            )
            .unwrap();
        assert_eq!(third.seq, 3);
    }

    #[test]
    fn debug_output_is_strictly_redacted() {
        let canary = "quokka-marigold-top-secret-42";
        let anchor = sample_doc_anchor(canary);
        let note = DesktopNote {
            id: "note-uuid-1".into(),
            seq: 7,
            name: format!("name-{canary}"),
            text: format!("body-{canary}"),
            description: format!("desc-{canary}"),
            anchor: anchor.clone(),
            appearance: NoteAppearance::default(),
            lifetime: NoteLifetime::Persistent,
            hidden: false,
            created_at: utcnow(),
            updated_at: utcnow(),
        };
        let patch = DesktopNotePatch {
            name: Some(canary.into()),
            text: Some(canary.into()),
            description: Some(canary.into()),
            anchor: Some(anchor.clone()),
            ..Default::default()
        };
        for rendered in [
            format!("{note:?}"),
            format!("{anchor:?}"),
            format!("{patch:?}"),
        ] {
            assert!(
                !rendered.contains(canary),
                "canary leaked in Debug output: {rendered}"
            );
        }
        assert!(format!("{note:?}").contains("note-uuid-1"));
        assert!(format!("{note:?}").contains("DocumentRange"));
    }

    #[test]
    fn search_update_hide_and_session_purge_work_deterministically() {
        let store = Store::in_memory().unwrap();
        migrate(&store.conn()).unwrap();
        let n1 = store
            .insert_desktop_note(
                &new_note(
                    Some("tax deadline"),
                    "Verify Q4 numbers before Friday",
                    sample_doc_anchor("Friday"),
                ),
                None,
            )
            .unwrap();
        let mut session_input = new_note(
            Some("temp highlight"),
            "Check font size",
            NoteAnchor::WorkspaceLocation {
                workspace: 0,
                monitor_index: 0,
                monitor_frame: [0, 0, 1920, 1080],
                offset_x: 100,
                offset_y: 100,
                width: 240,
                height: 120,
            },
        );
        session_input.lifetime = NoteLifetime::Session;
        let _n2 = store.insert_desktop_note(&session_input, None).unwrap();

        let hits = store.search_desktop_notes("Q4 Friday", false).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, n1.id);

        let changed = store.set_all_desktop_notes_hidden(true, None).unwrap();
        assert_eq!(changed.len(), 2);
        assert!(store.list_desktop_notes(false).unwrap().is_empty());
        assert_eq!(store.list_desktop_notes(true).unwrap().len(), 2);

        let purged = store.purge_session_desktop_notes().unwrap();
        assert_eq!(purged, 1);
        assert_eq!(store.count_desktop_notes().unwrap(), 1);
    }

    #[test]
    fn anchor_validation_rejects_malformed_inputs() {
        let bad_cases = [
            NoteAnchor::DocumentRange {
                app_id: "".into(),
                document_id: None,
                window_title: "doc".into(),
                control_role: "text".into(),
                control_name: "".into(),
                accessible_path: vec![],
                selected_text: "hi".into(),
                prefix_context: "".into(),
                suffix_context: "".into(),
                char_start: 0,
                char_end: 2,
                document_digest: None,
            },
            NoteAnchor::DocumentRange {
                app_id: "app".into(),
                document_id: None,
                window_title: "doc".into(),
                control_role: "text".into(),
                control_name: "".into(),
                accessible_path: vec![],
                selected_text: "hi".into(),
                prefix_context: "".into(),
                suffix_context: "".into(),
                char_start: 0,
                char_end: 5, // disagrees with length 2
                document_digest: None,
            },
            NoteAnchor::WindowRegion {
                app_id: "app".into(),
                window_title: "win".into(),
                region_name: "chart".into(),
                rel_x: 0.9,
                rel_y: 0.1,
                rel_w: 0.5, // overflows 1.0
                rel_h: 0.2,
                reference_aspect: 1.5,
                visual_fingerprint: None,
            },
            NoteAnchor::WorkspaceLocation {
                workspace: 0,
                monitor_index: 0,
                monitor_frame: [0, 0, 1920, 1080],
                offset_x: 1800,
                offset_y: 100,
                width: 300, // overflows 1920
                height: 100,
            },
        ];
        for (idx, anchor) in bad_cases.iter().enumerate() {
            assert!(anchor.validate().is_err(), "case {idx} should fail");
        }
    }
}
