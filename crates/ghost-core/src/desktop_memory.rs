//! Desktop memory (ADR 0082, issue #256): what Ghost did on the desktop, what worked,
//! what failed, the names the operator adopted and procedures worth keeping.
//!
//! This is Ghost's own memory (agent zero, ADR 0014), kept in the same store as its
//! transcript and next to its recall index (ADR 0041); it is not a second memory system.
//! The transcript keeps what was *said*; this keeps what was *done*, as typed records
//! that a turn can read without a model and the operator can list, correct and forget.
//!
//! Five tables, all bounded:
//!
//! - `desktop_journal`: one row per desktop action (family, verb, target role and name,
//!   application, outcome, how it was verified, duration). A rolling window of
//!   [`MAX_JOURNAL`] rows; it survives a restart, so "what did you just do" and "back to
//!   it" have answers after one.
//! - `desktop_apps`: each application seen and its version. A new version invalidates
//!   everything learned about its layout.
//! - `desktop_facts`: what was learned per application and version: which target an
//!   explicit pick chose for a spoken cue (`pick`), which route worked for a kind of action
//!   (`route`), where a control was found (`place`, a coarse region, never a coordinate)
//!   and what failed (`failure`). Facts rank and prepare; they never authorise an action.
//!   Repeated misses retire a fact ([`MAX_MISSES`]).
//! - `desktop_aliases`: names the operator adopted by an explicit spoken acceptance.
//! - `desktop_skills`: a named procedure, ordered steps each with the evidence expected
//!   after it, replayed one checked step at a time.
//!
//! Privacy: only typed kinds, roles, names of *controls* and applications, counts and
//! outcomes. A record has no field for dictated words, note text, a password, document
//! text, a screenshot or OCR text, and a target's name is kept only for control roles
//! (see [`Target::new`]); a text field, a document, a terminal or a password field keeps
//! its role alone. Every string is passed through the vault's [`redact_text`] before it is
//! written, like the rest of the store. Nothing here is offered to outside clients or the
//! phone: there is no tool of Ghost's own app over these tables.

use std::fmt;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::conversations::models::GHOST;
use crate::redact::{redact_json, redact_text};
use crate::store::{Result, Store, StoreError};
use crate::time::{iso, parse_iso};

/// Most journal rows kept; the oldest go first.
pub const MAX_JOURNAL: usize = 2_000;
/// Most learned facts kept across every application; the least recently used go first.
pub const MAX_FACTS: usize = 5_000;
/// Most adopted aliases.
pub const MAX_ALIASES: usize = 200;
/// Most skills.
pub const MAX_SKILLS: usize = 100;
/// Most steps in one skill.
pub const MAX_STEPS: usize = 20;
/// Most characters of a kept control or application name.
pub const MAX_NAME_CHARS: usize = 64;
/// Most words of a kept control name.
pub const MAX_NAME_WORDS: usize = 6;
/// Most words of a link's or list item's name; longer ones are page text.
pub const MAX_LINK_WORDS: usize = 4;
/// Most words of a spoken cue, an alias or a skill's name.
pub const MAX_CUE_WORDS: usize = 6;
/// Most characters of a role, a verb or a version.
pub const MAX_ROLE_CHARS: usize = 32;
/// Misses after which a fact or an alias is retired (when it has no more hits than
/// misses).
pub const MAX_MISSES: i64 = 3;

const SCHEMA: &str = r#"
-- ADR 0082 (#256): desktop memory. Typed records only; see ghost_core::desktop_memory.
CREATE TABLE IF NOT EXISTS desktop_journal (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    session      TEXT NOT NULL,
    conversation TEXT NOT NULL DEFAULT 'ghost',
    at           TEXT NOT NULL,
    family       TEXT NOT NULL,
    verb         TEXT NOT NULL DEFAULT '',
    role         TEXT NOT NULL DEFAULT '',
    name         TEXT NOT NULL DEFAULT '',
    cue          TEXT NOT NULL DEFAULT '',
    app          TEXT NOT NULL DEFAULT '',
    app_name     TEXT NOT NULL DEFAULT '',
    app_version  TEXT NOT NULL DEFAULT '',
    outcome      TEXT NOT NULL,
    verified     TEXT NOT NULL,
    route        TEXT NOT NULL DEFAULT '',
    place        TEXT NOT NULL DEFAULT '',
    duration_ms  INTEGER NOT NULL DEFAULT 0,
    skill        TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS desktop_journal_app ON desktop_journal(app, id);
CREATE INDEX IF NOT EXISTS desktop_journal_session ON desktop_journal(session, id);

CREATE TABLE IF NOT EXISTS desktop_apps (
    app        TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    version    TEXT NOT NULL DEFAULT '',
    first_at   TEXT NOT NULL,
    last_at    TEXT NOT NULL,
    updated_at TEXT
);

CREATE TABLE IF NOT EXISTS desktop_facts (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    app      TEXT NOT NULL,
    version  TEXT NOT NULL DEFAULT '',
    kind     TEXT NOT NULL,
    key      TEXT NOT NULL DEFAULT '',
    role     TEXT NOT NULL DEFAULT '',
    name     TEXT NOT NULL DEFAULT '',
    detail   TEXT NOT NULL DEFAULT '',
    hits     INTEGER NOT NULL DEFAULT 0,
    misses   INTEGER NOT NULL DEFAULT 0,
    entry    INTEGER,
    first_at TEXT NOT NULL,
    last_at  TEXT NOT NULL,
    UNIQUE (app, kind, key, role, name, detail)
);
CREATE INDEX IF NOT EXISTS desktop_facts_lookup ON desktop_facts(app, kind, key);

CREATE TABLE IF NOT EXISTS desktop_aliases (
    app        TEXT NOT NULL,
    alias      TEXT NOT NULL,
    role       TEXT NOT NULL,
    name       TEXT NOT NULL,
    uses       INTEGER NOT NULL DEFAULT 0,
    misses     INTEGER NOT NULL DEFAULT 0,
    entry      INTEGER,
    adopted_at TEXT NOT NULL,
    last_at    TEXT NOT NULL,
    PRIMARY KEY (app, alias)
);

CREATE TABLE IF NOT EXISTS desktop_skills (
    name        TEXT PRIMARY KEY,
    app         TEXT NOT NULL DEFAULT '',
    version     TEXT NOT NULL DEFAULT '',
    steps       TEXT NOT NULL,
    stale       INTEGER NOT NULL DEFAULT 0,
    runs        INTEGER NOT NULL DEFAULT 0,
    failures    INTEGER NOT NULL DEFAULT 0,
    entry       INTEGER,
    created_at  TEXT NOT NULL,
    last_run_at TEXT
);
-- Speech-effort state (desktop::effort::memory): adopted short cues per
-- application and the resume stack. Opaque numbers and booleans only.
CREATE TABLE IF NOT EXISTS desktop_effort (
    name  TEXT PRIMARY KEY CHECK (length(name) <= 96),
    value TEXT NOT NULL CHECK (length(value) <= 4096)
);
"#;

/// Create the desktop memory tables. Safe on an empty database, one from before this
/// migration and one already migrated; never touches another table.
pub fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(SCHEMA)?;
    Ok(())
}

// --- typed kinds --------------------------------------------------------------------

macro_rules! kinds {
    ($(#[$m:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }

            pub fn parse(raw: &str) -> Option<Self> {
                match raw { $($text => Some(Self::$variant),)+ _ => None }
            }
        }
    };
}

kinds!(
    /// What kind of command an action was. Text entry and notes are kinds without their
    /// words.
    Family {
        Activate => "activate",
        Window => "window",
        OpenApp => "open_app",
        EditInsert => "edit_insert",
        EditChange => "edit_change",
        EditUndo => "edit_undo",
        ReadBack => "read_back",
        Read => "read",
        Note => "note",
        Alias => "alias",
        Skill => "skill",
    }
);

impl Family {
    /// Whether "do that again" may repeat it and a skill may hold it: an action on a
    /// control or a window that can be found again by its role and name. Text entry is
    /// never repeated from memory, since memory never keeps the text.
    pub fn repeatable(self) -> bool {
        matches!(self, Self::Activate | Self::Window | Self::OpenApp)
    }
}

kinds!(
    /// What came of an action.
    Outcome {
        Done => "done",
        Unchanged => "unchanged",
        Moved => "moved",
        Blocked => "blocked",
        NotFound => "not_found",
        Ambiguous => "ambiguous",
        Uncertain => "uncertain",
        Cancelled => "cancelled",
    }
);

impl Outcome {
    pub fn ok(self) -> bool {
        matches!(self, Self::Done)
    }

    /// Whether the action went wrong (as against changing nothing on purpose).
    pub fn failed(self) -> bool {
        !matches!(self, Self::Done | Self::Unchanged | Self::Cancelled)
    }
}

kinds!(
    /// How the outcome was checked.
    Verified {
        Effect => "effect",
        Unchanged => "unchanged",
        ReadBack => "read_back",
        Focus => "focus",
        Receipt => "receipt",
        Unverified => "unverified",
    }
);

kinds!(
    /// The route an action took. Learned per application and kind of action.
    Route {
        Accessible => "accessible",
        Keys => "keys",
        EditableText => "editable_text",
        Pointer => "pointer",
        Shell => "shell",
        Portal => "portal",
    }
);

kinds!(
    /// Where in its window a control was found: a 3 × 3 grid, never a coordinate.
    Region {
        TopLeft => "top_left",
        Top => "top",
        TopRight => "top_right",
        Left => "left",
        Middle => "middle",
        Right => "right",
        BottomLeft => "bottom_left",
        Bottom => "bottom",
        BottomRight => "bottom_right",
    }
);

impl Region {
    /// The cell of a point inside a window, both in the same units. None when the
    /// window has no size or the point is outside it.
    pub fn of(x: f64, y: f64, width: f64, height: f64) -> Option<Self> {
        let inside = width > 0.0
            && height > 0.0
            && (0.0..=width).contains(&x)
            && (0.0..=height).contains(&y);
        if !inside {
            return None;
        }
        let col = ((x / width) * 3.0).min(2.0) as usize;
        let row = ((y / height) * 3.0).min(2.0) as usize;
        Some(Self::ALL[row * 3 + col])
    }
}

kinds!(
    /// What a fact is about.
    FactKind {
        Pick => "pick",
        Route => "route",
        Place => "place",
        Failure => "failure",
    }
);

// --- bounded strings ------------------------------------------------------------------

/// Plain words: lower case, letters and digits, single spaces.
pub fn plain_words(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn bounded(text: &str, chars: usize) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > chars || text.chars().any(char::is_control) {
        return None;
    }
    Some(text.to_owned())
}

/// Roles whose accessible name is a control's label and may be kept.
const NAMED_ROLES: &[&str] = &[
    "button",
    "push button",
    "toggle button",
    "check box",
    "radio button",
    "menu",
    "menu item",
    "check menu item",
    "radio menu item",
    "page tab",
    "tab",
    "combo box",
    "spin button",
    "slider",
    "switch",
    "tool bar",
    "icon",
    "application",
];
/// Roles whose name may be page text: kept only when short. A list item or a tree
/// item is not here: its name is often a message subject, a file or a person.
const SHORT_NAMED_ROLES: &[&str] = &["link"];

/// The roles whose name is kept, and how many words it may have.
fn name_words_for(role: &str) -> Option<usize> {
    if NAMED_ROLES.contains(&role) {
        Some(MAX_NAME_WORDS)
    } else if SHORT_NAMED_ROLES.contains(&role) {
        Some(MAX_LINK_WORDS)
    } else {
        None
    }
}

/// A control as memory keeps it: its role, and its name only when the role is a
/// control's. A text field, a document, a terminal, a password field, a label or a cell
/// keeps its role alone, so text the operator typed or read never becomes a name.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub role: String,
    pub name: Option<String>,
}

impl fmt::Debug for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Target")
            .field("role", &self.role)
            .field("named", &self.name.is_some())
            .finish()
    }
}

impl Target {
    /// None when the role is not a plain role.
    pub fn new(role: &str, name: &str) -> Option<Self> {
        let role = plain_words(role);
        if role.is_empty() || role.chars().count() > MAX_ROLE_CHARS {
            return None;
        }
        let name = name_words_for(&role).and_then(|words| {
            let name = bounded(name, MAX_NAME_CHARS)?;
            (name.split_whitespace().count() <= words).then_some(name)
        });
        Some(Self { role, name })
    }

    /// The name as spoken commands compare it.
    pub fn spoken_name(&self) -> Option<String> {
        self.name.as_deref().map(plain_words)
    }
}

/// The operator's spoken words for a target, an alias or a skill: plain words, at most
/// [`MAX_CUE_WORDS`].
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Cue(String);

impl fmt::Debug for Cue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Cue({} words)", self.0.split(' ').count())
    }
}

impl Cue {
    pub fn new(words: &str) -> Option<Self> {
        // Redact first: plain words would hide a password from the store's redaction.
        let words = plain_words(&redact_text(words));
        let count = words.split(' ').filter(|w| !w.is_empty()).count();
        (count > 0 && count <= MAX_CUE_WORDS && words.chars().count() <= MAX_NAME_CHARS)
            .then_some(Self(words))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An application as the desktop reports it. `version` is None when it cannot be told;
/// an unknown version never invalidates what was learned.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
}

impl fmt::Debug for App {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("App")
            .field("id", &self.id)
            .field("version", &self.version)
            .finish()
    }
}

impl App {
    /// None when the id is not a short identifier.
    pub fn new(id: &str, name: &str, version: Option<&str>) -> Option<Self> {
        let id = bounded(id, MAX_NAME_CHARS * 2)?;
        if id.chars().any(char::is_whitespace) {
            return None;
        }
        let id = id.strip_suffix(".desktop").unwrap_or(&id).to_owned();
        let name = bounded(name, MAX_NAME_CHARS)
            .unwrap_or_else(|| id.rsplit('.').next().unwrap_or(&id).to_owned());
        let version = version.and_then(|v| bounded(v, MAX_ROLE_CHARS));
        Some(Self { id, name, version })
    }

    fn version_text(&self) -> String {
        self.version.clone().unwrap_or_default()
    }
}

fn verb_text(verb: &str) -> String {
    let verb = plain_words(verb);
    if verb.chars().count() > MAX_ROLE_CHARS {
        String::new()
    } else {
        verb
    }
}

// --- the journal ----------------------------------------------------------------------

/// One action to record. `at` is passed in so a test can use a simulated clock.
#[derive(Clone)]
pub struct NewEntry {
    pub session: String,
    pub at: DateTime<Utc>,
    pub family: Family,
    pub verb: String,
    pub target: Option<Target>,
    /// The words the operator used for the target, when an explicit pick resolved them.
    pub cue: Option<Cue>,
    pub app: Option<App>,
    pub outcome: Outcome,
    pub verified: Verified,
    pub route: Option<Route>,
    pub place: Option<Region>,
    pub duration_ms: u64,
    /// The skill this step ran under.
    pub skill: Option<Cue>,
}

impl fmt::Debug for NewEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewEntry")
            .field("family", &self.family)
            .field("target", &self.target)
            .field("app", &self.app)
            .field("outcome", &self.outcome)
            .field("verified", &self.verified)
            .finish_non_exhaustive()
    }
}

impl NewEntry {
    pub fn new(session: &str, at: DateTime<Utc>, family: Family, outcome: Outcome) -> Self {
        Self {
            session: session.to_owned(),
            at,
            family,
            verb: String::new(),
            target: None,
            cue: None,
            app: None,
            outcome,
            verified: Verified::Unverified,
            route: None,
            place: None,
            duration_ms: 0,
            skill: None,
        }
    }
}

/// A journal row.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: i64,
    pub session: String,
    pub at: DateTime<Utc>,
    pub family: Family,
    pub verb: String,
    pub target: Option<Target>,
    pub cue: Option<String>,
    pub app: Option<String>,
    pub app_name: Option<String>,
    pub app_version: Option<String>,
    pub outcome: Outcome,
    pub verified: Verified,
    pub route: Option<Route>,
    pub place: Option<Region>,
    pub duration_ms: u64,
    pub skill: Option<String>,
}

impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Entry")
            .field("id", &self.id)
            .field("family", &self.family)
            .field("target", &self.target)
            .field("app", &self.app)
            .field("outcome", &self.outcome)
            .field("verified", &self.verified)
            .finish_non_exhaustive()
    }
}

const ENTRY_COLUMNS: &str = "id, session, at, family, verb, role, name, cue, app, app_name, \
     app_version, outcome, verified, route, place, duration_ms, skill";

fn some(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

fn entry_row(r: &Row<'_>) -> rusqlite::Result<Option<Entry>> {
    let role: String = r.get(5)?;
    let name: String = r.get(6)?;
    let at: String = r.get(2)?;
    let family: String = r.get(3)?;
    let outcome: String = r.get(11)?;
    let verified: String = r.get(12)?;
    let route: String = r.get(13)?;
    let place: String = r.get(14)?;
    let (Some(at), Some(family), Some(outcome), Some(verified)) = (
        parse_iso(&at),
        Family::parse(&family),
        Outcome::parse(&outcome),
        Verified::parse(&verified),
    ) else {
        return Ok(None);
    };
    Ok(Some(Entry {
        id: r.get(0)?,
        session: r.get(1)?,
        at,
        family,
        verb: r.get(4)?,
        target: (!role.is_empty()).then(|| Target {
            role,
            name: some(name),
        }),
        cue: some(r.get(7)?),
        app: some(r.get(8)?),
        app_name: some(r.get(9)?),
        app_version: some(r.get(10)?),
        outcome,
        verified,
        route: Route::parse(&route),
        place: Region::parse(&place),
        duration_ms: r.get::<_, i64>(15)?.max(0) as u64,
        skill: some(r.get(16)?),
    }))
}

fn entries(conn: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<Vec<Entry>> {
    let mut st = conn.prepare(sql)?;
    let rows = st.query_map(args, entry_row)?;
    let mut out = Vec::new();
    for row in rows {
        if let Some(entry) = row? {
            out.push(entry);
        }
    }
    Ok(out)
}

// --- what was learned ------------------------------------------------------------------

/// A learned fact, as ranking reads it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fact {
    pub kind: FactKind,
    pub key: String,
    pub target: Option<Target>,
    pub detail: String,
    pub hits: i64,
    pub misses: i64,
    pub last_at: DateTime<Utc>,
}

impl fmt::Debug for Fact {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fact")
            .field("kind", &self.kind)
            .field("target", &self.target)
            .field("hits", &self.hits)
            .field("misses", &self.misses)
            .finish_non_exhaustive()
    }
}

impl Fact {
    /// A rank for ordering choices: hits less misses, more recent first on a tie.
    pub fn score(&self) -> i64 {
        self.hits - self.misses
    }
}

/// An alias the operator adopted.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alias {
    pub app: String,
    pub alias: String,
    pub target: Target,
    pub uses: i64,
    pub misses: i64,
}

impl fmt::Debug for Alias {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Alias")
            .field("app", &self.app)
            .field("target", &self.target)
            .field("uses", &self.uses)
            .finish_non_exhaustive()
    }
}

/// One step of a skill: what to do, to what, and the evidence expected after it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub family: Family,
    pub verb: String,
    pub target: Option<Target>,
    pub app: Option<String>,
    pub app_name: Option<String>,
    pub expect: Verified,
}

impl fmt::Debug for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Step")
            .field("family", &self.family)
            .field("target", &self.target)
            .field("app", &self.app)
            .field("expect", &self.expect)
            .finish_non_exhaustive()
    }
}

impl Step {
    /// The step a successful journal entry makes. None when the entry cannot be repeated
    /// from memory: text entry, an uncertain or failed action, or a control with no name.
    pub fn from_entry(entry: &Entry) -> Option<Self> {
        if !entry.family.repeatable() || entry.outcome != Outcome::Done {
            return None;
        }
        if entry.family == Family::Activate
            && entry
                .target
                .as_ref()
                .and_then(|t| t.name.as_ref())
                .is_none()
        {
            return None;
        }
        if matches!(entry.family, Family::Window | Family::OpenApp) && entry.app.is_none() {
            return None;
        }
        Some(Self {
            family: entry.family,
            verb: entry.verb.clone(),
            target: entry.target.clone(),
            app: entry.app.clone(),
            app_name: entry.app_name.clone(),
            expect: entry.verified,
        })
    }
}

/// A skill as stored.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skill {
    pub name: String,
    pub app: Option<String>,
    pub version: Option<String>,
    pub steps: Vec<Step>,
    /// The application was updated since the skill was recorded.
    pub stale: bool,
    pub runs: i64,
    pub failures: i64,
}

impl fmt::Debug for Skill {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Skill")
            .field("app", &self.app)
            .field("steps", &self.steps.len())
            .field("stale", &self.stale)
            .finish_non_exhaustive()
    }
}

/// An application as memory knows it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownApp {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub updated_at: Option<DateTime<Utc>>,
}

impl fmt::Debug for KnownApp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KnownApp")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// Everything memory holds about one application, for "what do you know about …".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Knowledge {
    pub app: KnownApp,
    pub actions: i64,
    pub failures: i64,
    pub picks: Vec<Fact>,
    pub routes: Vec<Fact>,
    pub places: i64,
    pub aliases: Vec<Alias>,
    pub skills: Vec<String>,
}

/// What a forget removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Forgotten {
    pub entries: usize,
    pub facts: usize,
    pub aliases: usize,
    pub skills: usize,
}

impl Forgotten {
    pub fn total(&self) -> usize {
        self.entries + self.facts + self.aliases + self.skills
    }
}

fn fact_row(r: &Row<'_>) -> rusqlite::Result<Option<Fact>> {
    let kind: String = r.get(0)?;
    let role: String = r.get(2)?;
    let name: String = r.get(3)?;
    let last: String = r.get(7)?;
    let (Some(kind), Some(last_at)) = (FactKind::parse(&kind), parse_iso(&last)) else {
        return Ok(None);
    };
    Ok(Some(Fact {
        kind,
        key: r.get(1)?,
        target: (!role.is_empty()).then(|| Target {
            role,
            name: some(name),
        }),
        detail: r.get(4)?,
        hits: r.get(5)?,
        misses: r.get(6)?,
        last_at,
    }))
}

fn alias_row(r: &Row<'_>) -> rusqlite::Result<Alias> {
    Ok(Alias {
        app: r.get(0)?,
        alias: r.get(1)?,
        target: Target {
            role: r.get(2)?,
            name: some(r.get(3)?),
        },
        uses: r.get(4)?,
        misses: r.get(5)?,
    })
}

type SkillRow = (String, String, String, String, bool, i64, i64);

fn skill_row(r: &Row<'_>) -> rusqlite::Result<SkillRow> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get::<_, i64>(4)? != 0,
        r.get(5)?,
        r.get(6)?,
    ))
}

fn parse_skill(row: SkillRow) -> Result<Skill> {
    let (name, app, version, steps, stale, runs, failures) = row;
    Ok(Skill {
        name,
        app: some(app),
        version: some(version),
        steps: serde_json::from_str(&steps)?,
        stale,
        runs,
        failures,
    })
}

/// Note the application and its version. A version that differs from the stored one
/// (both known) is an update: everything learned about its layout goes, and its skills
/// are marked stale. Returns whether it was an update.
fn see_app(conn: &Connection, app: &App, at: &str) -> Result<bool> {
    let id = redact_text(&app.id);
    let name = redact_text(&app.name);
    let version = redact_text(&app.version_text());
    let stored: Option<String> = conn
        .query_row(
            "SELECT version FROM desktop_apps WHERE app = ?",
            [&id],
            |r| r.get(0),
        )
        .optional()?;
    let updated = stored
        .as_ref()
        .is_some_and(|old| !old.is_empty() && !version.is_empty() && *old != version);
    if updated {
        conn.execute("DELETE FROM desktop_facts WHERE app = ?", [&id])?;
        conn.execute("UPDATE desktop_skills SET stale = 1 WHERE app = ?", [&id])?;
    }
    match stored {
        None => {
            conn.execute(
                "INSERT INTO desktop_apps (app, name, version, first_at, last_at) VALUES (?, ?, ?, ?, ?)",
                params![id, name, version, at, at],
            )?;
        }
        Some(old) => {
            // An unknown version keeps the known one.
            let keep = if version.is_empty() { old } else { version };
            conn.execute(
                "UPDATE desktop_apps SET name = ?, version = ?, last_at = ?, \
                 updated_at = CASE WHEN ? THEN ? ELSE updated_at END WHERE app = ?",
                params![name, keep, at, updated, at, id],
            )?;
        }
    }
    Ok(updated)
}

/// Add one hit (or miss) to a fact, made if new. `entry` is the journal row that taught
/// it, so "forget that" can take it back.
#[allow(clippy::too_many_arguments)]
fn bump_fact(
    conn: &Connection,
    app: &str,
    version: &str,
    kind: FactKind,
    key: &str,
    target: Option<&Target>,
    detail: &str,
    hit: bool,
    entry: Option<i64>,
    at: &str,
) -> Result<()> {
    let role = target.map(|t| redact_text(&t.role)).unwrap_or_default();
    let name = target
        .and_then(|t| t.name.as_deref())
        .map(redact_text)
        .unwrap_or_default();
    let (hits, misses) = if hit { (1, 0) } else { (0, 1) };
    conn.execute(
        "INSERT INTO desktop_facts (app, version, kind, key, role, name, detail, hits, misses, entry, first_at, last_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT(app, kind, key, role, name, detail) DO UPDATE SET \
           hits = hits + excluded.hits, misses = misses + excluded.misses, \
           version = CASE WHEN excluded.version = '' THEN version ELSE excluded.version END, entry = COALESCE(excluded.entry, entry), last_at = excluded.last_at",
        params![
            redact_text(app),
            redact_text(version),
            kind.as_str(),
            redact_text(key),
            role,
            name,
            redact_text(detail),
            hits,
            misses,
            entry,
            at,
            at
        ],
    )?;
    conn.execute(
        "DELETE FROM desktop_facts WHERE misses >= ? AND misses >= hits",
        [MAX_MISSES],
    )?;
    Ok(())
}

fn prune(conn: &Connection) -> Result<()> {
    conn.execute(
        "DELETE FROM desktop_journal WHERE id NOT IN \
         (SELECT id FROM desktop_journal ORDER BY id DESC LIMIT ?)",
        [MAX_JOURNAL as i64],
    )?;
    conn.execute(
        "DELETE FROM desktop_facts WHERE id NOT IN \
         (SELECT id FROM desktop_facts ORDER BY last_at DESC, id DESC LIMIT ?)",
        [MAX_FACTS as i64],
    )?;
    Ok(())
}

/// A cue is kept beside a named control, or as an alias's or a skill's own name; never
/// beside a text field, a document or a password field, where it could only be what the
/// operator said about their content.
fn kept_cue(e: &NewEntry) -> &str {
    let named = e.target.as_ref().is_some_and(|t| t.name.is_some());
    match (&e.cue, e.family) {
        (Some(cue), Family::Alias | Family::Skill) => cue.as_str(),
        (Some(cue), _) if named => cue.as_str(),
        _ => "",
    }
}

fn insert_entry(conn: &Connection, e: &NewEntry) -> Result<i64> {
    let (role, name) = match &e.target {
        Some(t) => (t.role.clone(), t.name.clone().unwrap_or_default()),
        None => (String::new(), String::new()),
    };
    let (app, app_name, app_version) = match &e.app {
        Some(a) => (a.id.clone(), a.name.clone(), a.version_text()),
        None => Default::default(),
    };
    conn.execute(
        &format!(
            "INSERT INTO desktop_journal (session, conversation, at, family, verb, role, name, cue, app, \
             app_name, app_version, outcome, verified, route, place, duration_ms, skill) \
             VALUES ({})",
            ["?"; 17].join(", ")
        ),
        params![
            redact_text(&e.session),
            GHOST,
            iso(&e.at),
            e.family.as_str(),
            redact_text(&verb_text(&e.verb)),
            redact_text(&role),
            redact_text(&name),
            redact_text(kept_cue(e)),
            redact_text(&app),
            redact_text(&app_name),
            redact_text(&app_version),
            e.outcome.as_str(),
            e.verified.as_str(),
            e.route.map_or("", Route::as_str),
            e.place.map_or("", Region::as_str),
            e.duration_ms.min(i64::MAX as u64) as i64,
            redact_text(e.skill.as_ref().map_or("", Cue::as_str)),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

impl Store {
    /// Create the desktop memory tables on this store (for a test; the store's own
    /// migration does this on open once registered).
    pub fn migrate_desktop_memory(&self) -> Result<()> {
        migrate(&self.conn())
    }

    /// Record one desktop action and what it taught: a pick for its cue, its route, where
    /// it was found, or a failure. A new application version first invalidates what was
    /// learned about the application.
    pub fn record_desktop_action(&self, e: &NewEntry) -> Result<Entry> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let at = iso(&e.at);
        if let Some(app) = &e.app {
            see_app(&tx, app, &at)?;
        }
        let id = insert_entry(&tx, e)?;
        if let Some(app) = &e.app {
            let version = app.version_text();
            let kind = e.family.as_str();
            if let Some(route) = e.route
                && !matches!(e.outcome, Outcome::Cancelled)
            {
                bump_fact(
                    &tx,
                    &app.id,
                    &version,
                    FactKind::Route,
                    kind,
                    None,
                    route.as_str(),
                    e.outcome.ok(),
                    Some(id),
                    &at,
                )?;
            }
            let named = e.target.as_ref().filter(|t| t.name.is_some());
            if e.outcome.ok() {
                if let (Some(cue), Some(target)) = (&e.cue, named) {
                    bump_fact(
                        &tx,
                        &app.id,
                        &version,
                        FactKind::Pick,
                        cue.as_str(),
                        Some(target),
                        "",
                        true,
                        Some(id),
                        &at,
                    )?;
                }
                if let (Some(place), Some(target)) = (e.place, named) {
                    bump_fact(
                        &tx,
                        &app.id,
                        &version,
                        FactKind::Place,
                        "",
                        Some(target),
                        place.as_str(),
                        true,
                        Some(id),
                        &at,
                    )?;
                }
            } else if e.outcome.failed() {
                bump_fact(
                    &tx,
                    &app.id,
                    &version,
                    FactKind::Failure,
                    kind,
                    e.target.as_ref(),
                    e.outcome.as_str(),
                    true,
                    Some(id),
                    &at,
                )?;
            }
        }
        prune(&tx)?;
        let entry = entries(
            &tx,
            &format!("SELECT {ENTRY_COLUMNS} FROM desktop_journal WHERE id = ?"),
            [id],
        )?
        .pop()
        .ok_or_else(|| StoreError::Invalid("journal row vanished".into()))?;
        tx.commit()?;
        Ok(entry)
    }

    /// Note that an application is in front, so an update is seen before anything is
    /// learned from it. Returns whether the application was updated.
    pub fn see_desktop_app(&self, app: &App, at: DateTime<Utc>) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let updated = see_app(&tx, app, &iso(&at))?;
        tx.commit()?;
        Ok(updated)
    }

    /// The newest journal rows first, at most `limit`.
    pub fn desktop_journal(&self, limit: usize) -> Result<Vec<Entry>> {
        entries(
            &self.conn(),
            &format!("SELECT {ENTRY_COLUMNS} FROM desktop_journal ORDER BY id DESC LIMIT ?"),
            [limit.min(MAX_JOURNAL) as i64],
        )
    }

    /// The newest rows for one application first.
    pub fn desktop_journal_for_app(&self, app: &str, limit: usize) -> Result<Vec<Entry>> {
        entries(
            &self.conn(),
            &format!(
                "SELECT {ENTRY_COLUMNS} FROM desktop_journal WHERE app = ? ORDER BY id DESC LIMIT ?"
            ),
            params![redact_text(app), limit.min(MAX_JOURNAL) as i64],
        )
    }

    /// The newest rows that went wrong first.
    pub fn desktop_failures(&self, limit: usize) -> Result<Vec<Entry>> {
        entries(
            &self.conn(),
            &format!(
                "SELECT {ENTRY_COLUMNS} FROM desktop_journal \
                 WHERE outcome NOT IN ('done', 'unchanged', 'cancelled') ORDER BY id DESC LIMIT ?"
            ),
            [limit.min(MAX_JOURNAL) as i64],
        )
    }

    /// What explicit picks chose for `cue` in `app`'s current version, best first.
    pub fn desktop_picks(&self, app: &str, cue: &Cue) -> Result<Vec<Fact>> {
        self.facts(app, FactKind::Pick, Some(cue.as_str()))
    }

    /// Which routes worked (and failed) for a kind of action in `app`, best first.
    pub fn desktop_routes(&self, app: &str, family: Family) -> Result<Vec<Fact>> {
        self.facts(app, FactKind::Route, Some(family.as_str()))
    }

    /// Where controls of `app` were found, best first.
    pub fn desktop_places(&self, app: &str) -> Result<Vec<Fact>> {
        self.facts(app, FactKind::Place, None)
    }

    fn facts(&self, app: &str, kind: FactKind, key: Option<&str>) -> Result<Vec<Fact>> {
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT kind, key, role, name, detail, hits, misses, last_at FROM desktop_facts \
             WHERE app = ?1 AND kind = ?2 AND (?3 IS NULL OR key = ?3) \
             ORDER BY hits - misses DESC, last_at DESC, id DESC LIMIT 50",
        )?;
        let rows = st.query_map(
            params![redact_text(app), kind.as_str(), key.map(redact_text)],
            fact_row,
        )?;
        let mut out = Vec::new();
        for row in rows {
            if let Some(f) = row? {
                out.push(f);
            }
        }
        Ok(out)
    }

    /// A remembered target for `cue` was not where memory said, or was refused: one more
    /// miss, and the pick is retired after [`MAX_MISSES`] unless it has more hits.
    pub fn desktop_pick_missed(
        &self,
        app: &str,
        version: Option<&str>,
        cue: &Cue,
        target: &Target,
        at: DateTime<Utc>,
    ) -> Result<()> {
        let conn = self.conn();
        // Only a pick that exists can miss.
        let known: bool = conn
            .query_row(
                "SELECT 1 FROM desktop_facts WHERE app = ? AND kind = 'pick' AND key = ? AND role = ? AND name = ?",
                params![
                    redact_text(app),
                    redact_text(cue.as_str()),
                    redact_text(&target.role),
                    redact_text(target.name.as_deref().unwrap_or(""))
                ],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if known {
            bump_fact(
                &conn,
                app,
                version.unwrap_or(""),
                FactKind::Pick,
                cue.as_str(),
                Some(target),
                "",
                false,
                None,
                &iso(&at),
            )?;
        }
        Ok(())
    }

    /// Adopt an alias the operator accepted in their own words. The alias is a name for a
    /// control's role and name, found afresh each time it is used. Recorded in the journal
    /// so "forget that" takes it back.
    pub fn adopt_desktop_alias(
        &self,
        session: &str,
        app: &App,
        alias: &Cue,
        target: &Target,
        at: DateTime<Utc>,
    ) -> Result<Entry> {
        let Some(name) = target.name.as_deref() else {
            return Err(StoreError::Invalid("an alias needs a named control".into()));
        };
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let count: i64 = tx.query_row("SELECT COUNT(*) FROM desktop_aliases", [], |r| r.get(0))?;
        let exists = tx
            .query_row(
                "SELECT 1 FROM desktop_aliases WHERE app = ? AND alias = ?",
                params![redact_text(&app.id), redact_text(alias.as_str())],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !exists && count as usize >= MAX_ALIASES {
            return Err(StoreError::Invalid("too many aliases".into()));
        }
        let stamp = iso(&at);
        see_app(&tx, app, &stamp)?;
        let mut e = NewEntry::new(session, at, Family::Alias, Outcome::Done);
        e.target = Some(target.clone());
        e.cue = Some(alias.clone());
        e.app = Some(app.clone());
        let id = insert_entry(&tx, &e)?;
        tx.execute(
            "INSERT INTO desktop_aliases (app, alias, role, name, entry, adopted_at, last_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT(app, alias) DO UPDATE SET role = excluded.role, name = excluded.name, \
               uses = 0, misses = 0, entry = excluded.entry, adopted_at = excluded.adopted_at, last_at = excluded.last_at",
            params![
                redact_text(&app.id),
                redact_text(alias.as_str()),
                redact_text(&target.role),
                redact_text(name),
                id,
                stamp,
                stamp
            ],
        )?;
        prune(&tx)?;
        let entry = entries(
            &tx,
            &format!("SELECT {ENTRY_COLUMNS} FROM desktop_journal WHERE id = ?"),
            [id],
        )?
        .pop()
        .ok_or_else(|| StoreError::Invalid("journal row vanished".into()))?;
        tx.commit()?;
        Ok(entry)
    }

    /// The control `alias` names in `app`, if the operator adopted one.
    pub fn desktop_alias(&self, app: &str, alias: &Cue) -> Result<Option<Alias>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT app, alias, role, name, uses, misses FROM desktop_aliases WHERE app = ? AND alias = ?",
                params![redact_text(app), redact_text(alias.as_str())],
                alias_row,
            )
            .optional()?)
    }

    /// An alias was used: found (`hit`) or not found afresh. An alias that keeps missing
    /// is retired.
    pub fn desktop_alias_used(
        &self,
        app: &str,
        alias: &Cue,
        hit: bool,
        at: DateTime<Utc>,
    ) -> Result<()> {
        let conn = self.conn();
        let (uses, misses) = if hit { (1, 0) } else { (0, 1) };
        conn.execute(
            "UPDATE desktop_aliases SET uses = uses + ?, misses = misses + ?, last_at = ? WHERE app = ? AND alias = ?",
            params![uses, misses, iso(&at), redact_text(app), redact_text(alias.as_str())],
        )?;
        conn.execute(
            "DELETE FROM desktop_aliases WHERE misses >= ? AND misses >= uses",
            [MAX_MISSES],
        )?;
        Ok(())
    }

    /// Keep a skill. Every step must be one memory can find again; text entry is refused.
    pub fn save_desktop_skill(
        &self,
        session: &str,
        name: &Cue,
        app: Option<&App>,
        steps: &[Step],
        at: DateTime<Utc>,
    ) -> Result<Entry> {
        if steps.is_empty() || steps.len() > MAX_STEPS {
            return Err(StoreError::Invalid("a skill has 1 to 20 steps".into()));
        }
        if steps.iter().any(|s| !s.family.repeatable()) {
            return Err(StoreError::Invalid(
                "a skill holds only controls and windows".into(),
            ));
        }
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let count: i64 = tx.query_row("SELECT COUNT(*) FROM desktop_skills", [], |r| r.get(0))?;
        let exists = tx
            .query_row(
                "SELECT 1 FROM desktop_skills WHERE name = ?",
                [redact_text(name.as_str())],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !exists && count as usize >= MAX_SKILLS {
            return Err(StoreError::Invalid("too many skills".into()));
        }
        let stamp = iso(&at);
        if let Some(app) = app {
            see_app(&tx, app, &stamp)?;
        }
        let mut e = NewEntry::new(session, at, Family::Skill, Outcome::Done);
        e.cue = Some(name.clone());
        e.app = app.cloned();
        let id = insert_entry(&tx, &e)?;
        let steps = redact_json(&serde_json::to_value(steps)?).to_string();
        tx.execute(
            "INSERT INTO desktop_skills (name, app, version, steps, entry, created_at) VALUES (?, ?, ?, ?, ?, ?) \
             ON CONFLICT(name) DO UPDATE SET app = excluded.app, version = excluded.version, steps = excluded.steps, \
               stale = 0, runs = 0, failures = 0, entry = excluded.entry, created_at = excluded.created_at",
            params![
                redact_text(name.as_str()),
                redact_text(&app.map(|a| a.id.clone()).unwrap_or_default()),
                redact_text(&app.map(App::version_text).unwrap_or_default()),
                steps,
                id,
                stamp
            ],
        )?;
        prune(&tx)?;
        let entry = entries(
            &tx,
            &format!("SELECT {ENTRY_COLUMNS} FROM desktop_journal WHERE id = ?"),
            [id],
        )?
        .pop()
        .ok_or_else(|| StoreError::Invalid("journal row vanished".into()))?;
        tx.commit()?;
        Ok(entry)
    }

    pub fn desktop_skill(&self, name: &Cue) -> Result<Option<Skill>> {
        let row = self
            .conn()
            .query_row(
                "SELECT name, app, version, steps, stale, runs, failures FROM desktop_skills WHERE name = ?",
                [redact_text(name.as_str())],
                skill_row,
            )
            .optional()?;
        row.map(parse_skill).transpose()
    }

    /// The skills' names, for one application or all.
    pub fn desktop_skill_names(&self, app: Option<&str>) -> Result<Vec<String>> {
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT name FROM desktop_skills WHERE ?1 IS NULL OR app = ?1 ORDER BY name",
        )?;
        let rows = st.query_map([app.map(redact_text)], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
    }

    /// A replay finished (`ok`) or stopped on a mismatch.
    pub fn desktop_skill_ran(&self, name: &Cue, ok: bool, at: DateTime<Utc>) -> Result<()> {
        self.conn().execute(
            "UPDATE desktop_skills SET runs = runs + 1, failures = failures + ?, last_run_at = ? WHERE name = ?",
            params![i64::from(!ok), iso(&at), redact_text(name.as_str())],
        )?;
        Ok(())
    }

    /// The applications memory knows, most recently seen first.
    pub fn desktop_apps(&self) -> Result<Vec<KnownApp>> {
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT app, name, version, updated_at FROM desktop_apps ORDER BY last_at DESC LIMIT 200",
        )?;
        let rows = st.query_map([], |r| {
            Ok(KnownApp {
                id: r.get(0)?,
                name: r.get(1)?,
                version: some(r.get(2)?),
                updated_at: r
                    .get::<_, Option<String>>(3)?
                    .as_deref()
                    .and_then(parse_iso),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Everything memory holds about `app`.
    pub fn desktop_knowledge(&self, app: &str) -> Result<Option<Knowledge>> {
        let Some(known) = self.desktop_apps()?.into_iter().find(|a| a.id == app) else {
            return Ok(None);
        };
        let id = redact_text(app);
        let (actions, failures, places) = {
            let conn = self.conn();
            let actions: i64 = conn.query_row(
                "SELECT COUNT(*) FROM desktop_journal WHERE app = ?",
                [&id],
                |r| r.get(0),
            )?;
            let failures: i64 = conn.query_row(
                "SELECT COUNT(*) FROM desktop_journal WHERE app = ? \
                 AND outcome NOT IN ('done', 'unchanged', 'cancelled')",
                [&id],
                |r| r.get(0),
            )?;
            let places: i64 = conn.query_row(
                "SELECT COUNT(*) FROM desktop_facts WHERE app = ? AND kind = 'place'",
                [&id],
                |r| r.get(0),
            )?;
            (actions, failures, places)
        };
        let picks = self.facts(app, FactKind::Pick, None)?;
        let routes = self.facts(app, FactKind::Route, None)?;
        let aliases = {
            let conn = self.conn();
            let mut st = conn.prepare(
                "SELECT app, alias, role, name, uses, misses FROM desktop_aliases WHERE app = ? ORDER BY alias",
            )?;
            let rows = st.query_map([&id], alias_row)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        Ok(Some(Knowledge {
            app: known,
            actions,
            failures,
            picks,
            routes,
            places,
            aliases,
            skills: self.desktop_skill_names(Some(app))?,
        }))
    }

    /// "Forget that": the newest journal row and what it taught. A fact it added a hit to
    /// loses that hit (and goes at none); an alias or a skill it made goes.
    pub fn forget_last_desktop_entry(&self) -> Result<Option<Entry>> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(last) = entries(
            &tx,
            &format!("SELECT {ENTRY_COLUMNS} FROM desktop_journal ORDER BY id DESC LIMIT 1"),
            [],
        )?
        .pop() else {
            return Ok(None);
        };
        tx.execute(
            "UPDATE desktop_facts SET hits = hits - 1, entry = NULL WHERE entry = ? AND hits > 0",
            [last.id],
        )?;
        tx.execute(
            "DELETE FROM desktop_facts WHERE hits <= 0 AND misses <= 0",
            [],
        )?;
        tx.execute("DELETE FROM desktop_aliases WHERE entry = ?", [last.id])?;
        tx.execute("DELETE FROM desktop_skills WHERE entry = ?", [last.id])?;
        tx.execute("DELETE FROM desktop_journal WHERE id = ?", [last.id])?;
        tx.commit()?;
        Ok(Some(last))
    }

    /// "Forget everything about <app>": its journal, facts, aliases, skills and the
    /// record of the application itself.
    pub fn forget_desktop_app(&self, app: &str) -> Result<Forgotten> {
        let id = redact_text(app);
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let forgotten = Forgotten {
            entries: tx.execute("DELETE FROM desktop_journal WHERE app = ?", [&id])?,
            facts: tx.execute("DELETE FROM desktop_facts WHERE app = ?", [&id])?,
            aliases: tx.execute("DELETE FROM desktop_aliases WHERE app = ?", [&id])?,
            skills: tx.execute("DELETE FROM desktop_skills WHERE app = ?", [&id])?,
        };
        tx.execute("DELETE FROM desktop_apps WHERE app = ?", [&id])?;
        tx.commit()?;
        Ok(forgotten)
    }

    /// Everything in desktop memory, for the operator's own reset.
    pub fn forget_all_desktop_memory(&self) -> Result<Forgotten> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let forgotten = Forgotten {
            entries: tx.execute("DELETE FROM desktop_journal", [])?,
            facts: tx.execute("DELETE FROM desktop_facts", [])?,
            aliases: tx.execute("DELETE FROM desktop_aliases", [])?,
            skills: tx.execute("DELETE FROM desktop_skills", [])?,
        };
        tx.execute("DELETE FROM desktop_apps", [])?;
        tx.execute("DELETE FROM desktop_effort", [])?;
        tx.commit()?;
        Ok(forgotten)
    }

    /// One speech-effort value (desktop::effort::memory). The caller keeps
    /// only opaque numbers and booleans here, never words.
    pub fn desktop_effort(&self, name: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT value FROM desktop_effort WHERE name = ?1",
                [name],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_desktop_effort(&self, name: &str, value: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO desktop_effort (name, value) VALUES (?1, ?2)
             ON CONFLICT(name) DO UPDATE SET value = excluded.value",
            [name, value],
        )?;
        Ok(())
    }

    /// Row counts per table, for the bounds' tests and Developer's views.
    pub fn desktop_memory_counts(&self) -> Result<[(&'static str, i64); 5]> {
        let conn = self.conn();
        let count = |table: &str| -> Result<i64> {
            Ok(conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?)
        };
        Ok([
            ("desktop_journal", count("desktop_journal")?),
            ("desktop_apps", count("desktop_apps")?),
            ("desktop_facts", count("desktop_facts")?),
            ("desktop_aliases", count("desktop_aliases")?),
            ("desktop_skills", count("desktop_skills")?),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    const CANARY: &str = "violet harbor quinoa zeppelin";

    fn t0() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 15, 9, 0, 0).unwrap()
    }

    fn store() -> Store {
        let s = Store::in_memory().unwrap();
        s.migrate_desktop_memory().unwrap();
        s
    }

    fn editor(version: Option<&str>) -> App {
        App::new("org.gnome.TextEditor.desktop", "Text Editor", version).unwrap()
    }

    fn button(name: &str) -> Target {
        Target::new("push button", name).unwrap()
    }

    fn click(
        app: &App,
        name: &str,
        cue: Option<&str>,
        outcome: Outcome,
        at: DateTime<Utc>,
    ) -> NewEntry {
        let mut e = NewEntry::new("s1", at, Family::Activate, outcome);
        e.verb = "click".into();
        e.target = Some(button(name));
        e.cue = cue.and_then(Cue::new);
        e.app = Some(app.clone());
        e.verified = if outcome.ok() {
            Verified::Effect
        } else {
            Verified::Unverified
        };
        e.route = Some(Route::Accessible);
        e.place = Some(Region::TopRight);
        e.duration_ms = 120;
        e
    }

    fn tables(conn: &Connection) -> Vec<String> {
        let mut st = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'desktop_%' AND name NOT LIKE 'desktop_notes%' ORDER BY name")
            .unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// Every value of every desktop memory table, as text.
    fn dump(s: &Store) -> String {
        let conn = s.conn();
        let mut out = String::new();
        for table in tables(&conn) {
            let mut st = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
            let n = st.column_count();
            let mut rows = st.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                for i in 0..n {
                    let v: rusqlite::types::Value = row.get(i).unwrap();
                    out.push_str(&format!("{v:?}|"));
                }
                out.push('\n');
            }
        }
        out
    }

    #[test]
    fn migration_runs_on_an_empty_and_on_an_existing_database() {
        let empty = Connection::open_in_memory().unwrap();
        migrate(&empty).unwrap();
        migrate(&empty).unwrap();
        assert_eq!(
            tables(&empty),
            [
                "desktop_aliases",
                "desktop_apps",
                "desktop_effort",
                "desktop_facts",
                "desktop_journal",
                "desktop_skills"
            ]
        );

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("before.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE turns (id INTEGER PRIMARY KEY AUTOINCREMENT, conversation TEXT NOT NULL, \
                 session_id TEXT NOT NULL, role TEXT NOT NULL, text TEXT NOT NULL, at TEXT NOT NULL, \
                 compaction_id TEXT, hidden_by TEXT);
                 INSERT INTO turns (conversation, session_id, role, text, at) \
                 VALUES ('ghost', 's0', 'user', 'kept as it was', '2026-12-01T00:00:00+00:00');",
            )
            .unwrap();
        }
        let s = Store::open(&path).unwrap();
        s.migrate_desktop_memory().unwrap();
        let kept: String = s
            .conn()
            .query_row("SELECT text FROM turns WHERE session_id = 's0'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(kept, "kept as it was");
        s.record_desktop_action(&click(
            &editor(Some("46")),
            "Save",
            None,
            Outcome::Done,
            t0(),
        ))
        .unwrap();
        assert_eq!(s.desktop_journal(10).unwrap().len(), 1);
    }

    #[test]
    fn the_journal_aliases_and_skills_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ghost.db");
        let app = editor(Some("46"));
        let first = {
            let s = Store::open(&path).unwrap();
            s.migrate_desktop_memory().unwrap();
            let e = s
                .record_desktop_action(&click(&app, "Save", Some("save"), Outcome::Done, t0()))
                .unwrap();
            s.adopt_desktop_alias(
                "s1",
                &app,
                &Cue::new("keep it").unwrap(),
                &button("Save"),
                t0(),
            )
            .unwrap();
            let step = Step::from_entry(&e).unwrap();
            s.save_desktop_skill(
                "s1",
                &Cue::new("save the draft").unwrap(),
                Some(&app),
                &[step],
                t0(),
            )
            .unwrap();
            e
        };
        let s = Store::open(&path).unwrap();
        s.migrate_desktop_memory().unwrap();
        let journal = s.desktop_journal(10).unwrap();
        assert_eq!(journal.len(), 3, "action, alias and skill rows");
        assert_eq!(journal.last().unwrap(), &first);
        let alias = s
            .desktop_alias(&app.id, &Cue::new("Keep it!").unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(alias.target, button("Save"));
        let skill = s
            .desktop_skill(&Cue::new("save the draft").unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(skill.steps.len(), 1);
        assert_eq!(skill.steps[0].expect, Verified::Effect);
        let picks = s
            .desktop_picks(&app.id, &Cue::new("save").unwrap())
            .unwrap();
        assert_eq!(picks.len(), 1);
    }

    #[test]
    fn an_application_update_invalidates_its_layout_and_an_unknown_version_does_not() {
        let s = store();
        let save = Cue::new("save").unwrap();
        let v46 = editor(Some("46"));
        s.record_desktop_action(&click(&v46, "Save", Some("save"), Outcome::Done, t0()))
            .unwrap();
        s.adopt_desktop_alias(
            "s1",
            &v46,
            &Cue::new("keep it").unwrap(),
            &button("Save"),
            t0(),
        )
        .unwrap();
        let step = Step::from_entry(&s.desktop_journal(3).unwrap()[1]).unwrap();
        s.save_desktop_skill(
            "s1",
            &Cue::new("save it").unwrap(),
            Some(&v46),
            &[step],
            t0(),
        )
        .unwrap();

        // The desktop could not tell the version: nothing changes.
        assert!(!s.see_desktop_app(&editor(None), t0()).unwrap());
        assert_eq!(s.desktop_picks(&v46.id, &save).unwrap().len(), 1);
        assert!(!s.desktop_places(&v46.id).unwrap().is_empty());

        // An update.
        assert!(s.see_desktop_app(&editor(Some("47")), t0()).unwrap());
        assert!(
            s.desktop_picks(&v46.id, &save).unwrap().is_empty(),
            "picks go"
        );
        assert!(s.desktop_places(&v46.id).unwrap().is_empty(), "places go");
        assert!(
            s.desktop_routes(&v46.id, Family::Activate)
                .unwrap()
                .is_empty(),
            "routes go"
        );
        let skill = s
            .desktop_skill(&Cue::new("save it").unwrap())
            .unwrap()
            .unwrap();
        assert!(
            skill.stale,
            "a skill is replayed checked, and said to be stale"
        );
        assert!(
            s.desktop_alias(&v46.id, &Cue::new("keep it").unwrap())
                .unwrap()
                .is_some(),
            "an alias is the operator's word and is found afresh each time"
        );
        let known = s.desktop_apps().unwrap();
        assert_eq!(known[0].version.as_deref(), Some("47"));
        assert!(known[0].updated_at.is_some());
    }

    #[test]
    fn repeated_misses_retire_a_pick_and_an_alias() {
        let s = store();
        let app = editor(Some("46"));
        let cue = Cue::new("save").unwrap();
        s.record_desktop_action(&click(&app, "Save", Some("save"), Outcome::Done, t0()))
            .unwrap();
        for i in 0..MAX_MISSES {
            assert_eq!(
                s.desktop_picks(&app.id, &cue).unwrap().len(),
                1,
                "after {i} misses"
            );
            s.desktop_pick_missed(&app.id, Some("46"), &cue, &button("Save"), t0())
                .unwrap();
        }
        assert!(s.desktop_picks(&app.id, &cue).unwrap().is_empty());
        // A miss for a pick that never existed makes nothing.
        s.desktop_pick_missed(&app.id, Some("46"), &cue, &button("Other"), t0())
            .unwrap();
        assert!(s.desktop_picks(&app.id, &cue).unwrap().is_empty());

        let alias = Cue::new("keep it").unwrap();
        s.adopt_desktop_alias("s1", &app, &alias, &button("Save"), t0())
            .unwrap();
        for _ in 0..MAX_MISSES {
            s.desktop_alias_used(&app.id, &alias, false, t0()).unwrap();
        }
        assert!(s.desktop_alias(&app.id, &alias).unwrap().is_none());
    }

    #[test]
    fn picks_rank_by_hits_less_misses() {
        let s = store();
        let app = editor(Some("46"));
        let cue = Cue::new("save").unwrap();
        let at = t0();
        s.record_desktop_action(&click(&app, "Save as", Some("save"), Outcome::Done, at))
            .unwrap();
        for i in 1..=2 {
            s.record_desktop_action(&click(
                &app,
                "Save",
                Some("save"),
                Outcome::Done,
                at + Duration::seconds(i),
            ))
            .unwrap();
        }
        let picks = s.desktop_picks(&app.id, &cue).unwrap();
        let names: Vec<_> = picks
            .iter()
            .map(|p| p.target.as_ref().unwrap().name.clone().unwrap())
            .collect();
        assert_eq!(names, ["Save", "Save as"]);
        assert_eq!(picks[0].hits, 2);
    }

    #[test]
    fn growth_is_bounded() {
        let s = store();
        let app = editor(Some("46"));
        let at = t0();
        for i in 0..(MAX_JOURNAL + 25) {
            let mut e = NewEntry::new(
                "s1",
                at + Duration::seconds(i as i64),
                Family::Read,
                Outcome::Done,
            );
            e.app = Some(app.clone());
            s.record_desktop_action(&e).unwrap();
        }
        let counts = s.desktop_memory_counts().unwrap();
        assert_eq!(counts[0], ("desktop_journal", MAX_JOURNAL as i64));
        let newest = s.desktop_journal(1).unwrap();
        assert_eq!(
            newest[0].at,
            at + Duration::seconds((MAX_JOURNAL + 24) as i64)
        );

        for i in 0..MAX_ALIASES {
            s.adopt_desktop_alias(
                "s1",
                &app,
                &Cue::new(&format!("alias {i}")).unwrap(),
                &button("Save"),
                at,
            )
            .unwrap();
        }
        let refused = s.adopt_desktop_alias(
            "s1",
            &app,
            &Cue::new("one more").unwrap(),
            &button("Save"),
            at,
        );
        assert!(
            matches!(refused, Err(StoreError::Invalid(_))),
            "{refused:?}"
        );
        // Re-adopting an existing alias is not growth.
        s.adopt_desktop_alias(
            "s1",
            &app,
            &Cue::new("alias 3").unwrap(),
            &button("Open"),
            at,
        )
        .unwrap();

        // Facts: distinct places beyond the cap keep the most recent.
        {
            let conn = s.conn();
            for i in 0..(MAX_FACTS + 10) {
                bump_fact(
                    &conn,
                    &app.id,
                    "46",
                    FactKind::Place,
                    "",
                    Some(&button(&format!("b{i}"))),
                    "top",
                    true,
                    None,
                    &iso(&(at + Duration::seconds(i as i64))),
                )
                .unwrap();
            }
            prune(&conn).unwrap();
        }
        assert_eq!(s.desktop_memory_counts().unwrap()[2].1, MAX_FACTS as i64);

        let too_long: Vec<Step> = (0..=MAX_STEPS)
            .map(|i| Step {
                family: Family::Activate,
                verb: "click".into(),
                target: Some(button(&format!("b{i}"))),
                app: Some(app.id.clone()),
                app_name: None,
                expect: Verified::Effect,
            })
            .collect();
        assert!(
            s.save_desktop_skill("s1", &Cue::new("long").unwrap(), Some(&app), &too_long, at)
                .is_err()
        );
    }

    #[test]
    fn forget_that_takes_back_the_last_entry_and_what_it_taught() {
        let s = store();
        let app = editor(Some("46"));
        let cue = Cue::new("save").unwrap();
        let at = t0();
        s.record_desktop_action(&click(&app, "Save", Some("save"), Outcome::Done, at))
            .unwrap();
        s.record_desktop_action(&click(&app, "Save", Some("save"), Outcome::Done, at))
            .unwrap();
        assert_eq!(s.desktop_picks(&app.id, &cue).unwrap()[0].hits, 2);
        let gone = s.forget_last_desktop_entry().unwrap().unwrap();
        assert_eq!(gone.family, Family::Activate);
        assert_eq!(s.desktop_picks(&app.id, &cue).unwrap()[0].hits, 1);

        let alias = Cue::new("keep it").unwrap();
        s.adopt_desktop_alias("s1", &app, &alias, &button("Save"), at)
            .unwrap();
        assert_eq!(
            s.forget_last_desktop_entry().unwrap().unwrap().family,
            Family::Alias
        );
        assert!(s.desktop_alias(&app.id, &alias).unwrap().is_none());
        assert_eq!(s.desktop_journal(10).unwrap().len(), 1);
    }

    #[test]
    fn forgetting_an_application_leaves_the_others() {
        let s = store();
        let at = t0();
        let ed = editor(Some("46"));
        let slack = App::new("com.slack.Slack", "Slack", Some("4.41")).unwrap();
        for app in [&ed, &slack] {
            s.record_desktop_action(&click(app, "Send", Some("send"), Outcome::Done, at))
                .unwrap();
            s.record_desktop_action(&click(app, "Send", None, Outcome::Blocked, at))
                .unwrap();
            s.adopt_desktop_alias("s1", app, &Cue::new("go").unwrap(), &button("Send"), at)
                .unwrap();
        }
        let gone = s.forget_desktop_app(&slack.id).unwrap();
        assert_eq!(gone.entries, 3);
        assert!(gone.facts >= 3, "pick, route and failure: {gone:?}");
        assert_eq!(gone.aliases, 1);
        assert!(s.desktop_knowledge(&slack.id).unwrap().is_none());
        assert!(!dump(&s).contains("Slack"));
        let ed_knows = s.desktop_knowledge(&ed.id).unwrap().unwrap();
        assert_eq!(
            (ed_knows.actions, ed_knows.failures, ed_knows.aliases.len()),
            (3, 1, 1)
        );

        let all = s.forget_all_desktop_memory().unwrap();
        assert!(all.total() > 0);
        assert!(dump(&s).is_empty());
    }

    #[test]
    fn only_a_controls_name_is_kept() {
        // (role, name, kept name)
        let long = "x".repeat(MAX_NAME_CHARS + 1);
        let table = [
            ("push button", "Save", Some("Save")),
            ("menu item", "Open Recent", Some("Open Recent")),
            ("page tab", "Pull requests", Some("Pull requests")),
            ("link", "Issues", Some("Issues")),
            ("link", "the whole sentence of an article title here", None),
            ("list item", CANARY, None),
            ("text", CANARY, None),
            ("password text", CANARY, None),
            ("document text", CANARY, None),
            ("paragraph", CANARY, None),
            ("terminal", CANARY, None),
            ("label", CANARY, None),
            ("table cell", CANARY, None),
            ("entry", CANARY, None),
            ("push button", "a\nb", None),
            ("push button", long.as_str(), None),
            ("push button", "one two three four five six seven", None),
        ];
        for (role, name, kept) in table {
            let t = Target::new(role, name).unwrap();
            assert_eq!(t.name.as_deref(), kept, "role {role:?} name {name:?}");
        }
        assert!(Target::new("", "Save").is_none());
        assert!(
            !format!("{:?}", button("Save")).contains("Save"),
            "Debug hides names"
        );
    }

    #[test]
    fn a_canary_from_dictation_a_note_a_password_field_or_a_document_never_reaches_the_tables() {
        let s = store();
        let app = editor(Some("46"));
        let at = t0();
        // Dictation and text entry: the family is kept, the words have no field.
        let mut insert = NewEntry::new("s1", at, Family::EditInsert, Outcome::Done);
        insert.app = Some(app.clone());
        insert.target = Target::new("text", CANARY);
        insert.verified = Verified::ReadBack;
        insert.route = Some(Route::EditableText);
        s.record_desktop_action(&insert).unwrap();
        // A note.
        let mut note = NewEntry::new("s1", at, Family::Note, Outcome::Done);
        note.app = Some(app.clone());
        s.record_desktop_action(&note).unwrap();
        // A password field, focused and failed.
        let mut secret = NewEntry::new("s1", at, Family::EditInsert, Outcome::Blocked);
        secret.app = Some(app.clone());
        secret.target = Target::new("password text", CANARY);
        secret.cue = Cue::new(CANARY);
        s.record_desktop_action(&secret).unwrap();
        // Document text read and a paragraph activated.
        let mut read = NewEntry::new("s1", at, Family::Read, Outcome::Done);
        read.target = Target::new("document text", CANARY);
        read.app = Some(app.clone());
        s.record_desktop_action(&read).unwrap();
        s.record_desktop_action(&{
            let mut e = click(&app, "x", None, Outcome::Done, at);
            e.target = Target::new("paragraph", CANARY);
            e
        })
        .unwrap();
        // A cue longer than a name is never a cue.
        assert!(Cue::new(&format!("{CANARY} and then some more words")).is_none());

        let all = dump(&s);
        assert!(!all.is_empty());
        for word in CANARY.split(' ') {
            assert!(
                !all.to_lowercase().contains(word),
                "{word:?} found in {all}"
            );
        }
    }

    #[test]
    fn passwords_are_redacted_like_the_rest_of_the_store() {
        let secret = "Hunter2DesktopMemory0256";
        crate::redact::also_redact(
            "desktop_memory_test",
            [("DESKTOP_MEMORY_TEST".to_string(), secret.to_string())],
        );
        let s = store();
        let app = App::new("org.example.App", secret, Some("1")).unwrap();
        s.record_desktop_action(&click(&app, secret, Some(secret), Outcome::Done, t0()))
            .unwrap();
        s.adopt_desktop_alias("s1", &app, &Cue::new("go").unwrap(), &button(secret), t0())
            .unwrap();
        let all = dump(&s);
        crate::redact::also_redact("desktop_memory_test", []);
        assert!(
            !all.to_lowercase().contains(&secret.to_lowercase()),
            "{all}"
        );
        assert!(all.contains("DESKTOP_MEMORY_TEST"), "{all}");
    }

    #[test]
    fn only_a_verified_action_on_a_named_control_or_window_becomes_a_step() {
        let s = store();
        let app = editor(Some("46"));
        let at = t0();
        let mut window = NewEntry::new("s1", at, Family::Window, Outcome::Done);
        window.app = Some(app.clone());
        window.verified = Verified::Focus;
        let cases = [
            (click(&app, "Save", None, Outcome::Done, at), true),
            (click(&app, "Save", None, Outcome::Uncertain, at), false),
            (click(&app, "Save", None, Outcome::Moved, at), false),
            (
                {
                    let mut e = click(&app, "x", None, Outcome::Done, at);
                    e.target = Target::new("text", "x");
                    e
                },
                false,
            ),
            (
                {
                    let mut e = NewEntry::new("s1", at, Family::EditInsert, Outcome::Done);
                    e.app = Some(app.clone());
                    e
                },
                false,
            ),
            (window, true),
        ];
        for (e, step) in cases {
            let entry = s.record_desktop_action(&e).unwrap();
            assert_eq!(Step::from_entry(&entry).is_some(), step, "{e:?}");
        }
        let text_step = Step {
            family: Family::EditInsert,
            verb: String::new(),
            target: None,
            app: Some(app.id.clone()),
            app_name: None,
            expect: Verified::ReadBack,
        };
        assert!(
            s.save_desktop_skill(
                "s1",
                &Cue::new("type it").unwrap(),
                Some(&app),
                &[text_step],
                at
            )
            .is_err()
        );
    }

    #[test]
    fn regions_are_a_three_by_three_grid() {
        let table = [
            ((0.0, 0.0), Some(Region::TopLeft)),
            ((299.0, 10.0), Some(Region::TopRight)),
            ((150.0, 150.0), Some(Region::Middle)),
            ((300.0, 300.0), Some(Region::BottomRight)),
            ((10.0, 250.0), Some(Region::BottomLeft)),
            ((-1.0, 10.0), None),
            ((10.0, 301.0), None),
        ];
        for ((x, y), want) in table {
            assert_eq!(Region::of(x, y, 300.0, 300.0), want, "({x}, {y})");
        }
        assert_eq!(Region::of(1.0, 1.0, 0.0, 10.0), None);
        for kind in Region::ALL {
            assert_eq!(Region::parse(kind.as_str()), Some(*kind));
        }
    }
}
