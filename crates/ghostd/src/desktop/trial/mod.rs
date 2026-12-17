//! Ghost Desktop's trial trace: one record per spoken request in Ghost's own
//! session, kept on this computer only, so a failure in real use can be read
//! back afterwards and the stage that failed named (heard, where, understood,
//! seen, done, shown, timings, and the person's own flag).
//!
//! The operator's switch only: `ghostd desktop-trace on|off|status|clear|show`
//! ([`cli`]). Off by default. It stays on until the operator turns it off or the
//! Ghost Desktop session ends: a new session finds a switch older than itself
//! and removes it ([`Trial::new`]). It is a file, not a setting: no tool of
//! Ghost's own app, model, run, outside client, phone route or app's text turns
//! it on, reads it or learns it exists, and nothing here is offered on the
//! control API (`the_trace_is_reached_by_no_tool_route_or_client`).
//!
//! The trace is its own store. It is not the log, the journal, the audit, the
//! event bus, an error report, a diagnostic report, the database or a
//! transcript, and nothing in it goes to any of those, to the phone, an outside
//! client, a tool, a model or the network. Files: `$XDG_STATE_HOME/ghost-desktop/
//! trace/` (default `~/.local/state/ghost-desktop/trace/`), folders 0700, files
//! 0600, one folder per session with `requests.jsonl` and `frames/*.png`,
//! bounded by [`DEFAULT_MAX_MB`] (the oldest requests go first). No audio, and
//! nothing heard before Ghost's session took the words (the passive listener
//! never reaches the coordinator). Every string passes through the vault's
//! redaction before it is written. While a protected field has the keyboard (a
//! password or PIN, hidden or sensitive text, or a field that looks like a
//! one-time code, see [`withholds`]) no frame is kept, the record's words are
//! replaced, and a marker says why.

pub mod cli;
pub mod show;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Under `$XDG_STATE_HOME`.
pub const DIR: &str = "ghost-desktop/trace";
/// The operator's switch: present means on.
pub const SWITCH: &str = "switch";
/// The session folder the running session writes to.
pub const CURRENT: &str = "current";
pub const RECORDS: &str = "requests.jsonl";
pub const FRAMES: &str = "frames";
/// The whole trace folder's default bound: a working day of requests with
/// their pictures fits (a 4K frame is 1 to 3 MB as PNG).
pub const DEFAULT_MAX_MB: u64 = 2048;
/// A frame withheld for a protected field leaves a marker with this suffix.
pub const WITHHELD: &str = "withheld";
/// A picture the worker has encoded and the writer has not yet published:
/// it becomes a `.png` only once the request it belongs to is written whole.
pub const PENDING: &str = "pending";
/// A picture not kept because it was not of the moment it was for (no
/// current frame): no privacy reason, so the request's words stay.
pub const NOPICTURE: &str = "nopicture";

/// `$XDG_STATE_HOME/ghost-desktop/trace`, or `~/.local/state/ghost-desktop/trace`.
pub fn root_from(var: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let state = var("XDG_STATE_HOME")
        .filter(|s| Path::new(s).is_absolute())
        .map(PathBuf::from)
        .or_else(|| var("HOME").map(|h| Path::new(&h).join(".local/state")))?;
    Some(state.join(DIR))
}

pub fn root() -> Option<PathBuf> {
    root_from(|k| std::env::var(k).ok())
}

/// The switch file's contents.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Switch {
    pub on_at: DateTime<Utc>,
    pub max_mb: u64,
}

/// A folder of the trace: 0700, made if missing.
pub(crate) fn private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

/// Write `bytes` to `path`, 0600, atomically.
pub(crate) fn private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(bytes)?;
    }
    std::fs::rename(&tmp, path)
}

fn append(path: &Path, line: &str) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(line.as_bytes())?;
    f.write_all(b"\n")
}

pub fn read_switch(root: &Path) -> Option<Switch> {
    serde_json::from_slice(&std::fs::read(root.join(SWITCH)).ok()?).ok()
}

pub fn write_switch(root: &Path, switch: &Switch) -> std::io::Result<()> {
    private_dir(root)?;
    private_file(
        &root.join(SWITCH),
        serde_json::to_string(switch).unwrap_or_default().as_bytes(),
    )
}

pub fn remove_switch(root: &Path) {
    let _ = std::fs::remove_file(root.join(SWITCH));
}

/// The running session's folder, as the daemon names it once the trace is on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Current {
    pub dir: String,
    pub pid: u32,
    pub start_ticks: u64,
}

pub fn read_current(root: &Path) -> Option<Current> {
    serde_json::from_slice(&std::fs::read(root.join(CURRENT)).ok()?).ok()
}

/// Where the seat worker keeps frames now: the session's `frames/` while the
/// switch is on, else None. Off costs one failed `stat`.
pub fn frames_dir(root: &Path) -> Option<PathBuf> {
    if !root.join(SWITCH).exists() {
        return None;
    }
    let current = read_current(root)?;
    let dir = root.join(current.dir).join(FRAMES);
    dir.is_dir().then_some(dir)
}

/// text-input-v3 content purposes and hints the trace treats as protected.
/// The compositor marks passwords and PINs itself (PROTECTED_INPUT, and
/// PROTECTED_APP for a password manager). text-input-v3 has no purpose for a
/// one-time code, and Chrome and Electron mark none, so a field that only
/// takes digits or a number is withheld as well: that is the closest signal
/// there is, and it over-withholds (a postcode field) rather than keeps a code.
pub mod purpose {
    pub const DIGITS: u32 = 2;
    pub const NUMBER: u32 = 3;
    pub const PASSWORD: u32 = 8;
    pub const PIN: u32 = 9;
    pub const HIDDEN_TEXT: u32 = 64;
    pub const SENSITIVE_DATA: u32 = 128;
}

/// Why a frame or a record is withheld for the focused field, if it is.
pub fn withholds(protected: bool, purpose: u32, hint: u32) -> Option<&'static str> {
    if protected || matches!(purpose, purpose::PASSWORD | purpose::PIN) {
        Some("a password or PIN field had the keyboard")
    } else if hint & (purpose::HIDDEN_TEXT | purpose::SENSITIVE_DATA) != 0 {
        Some("a field marked hidden or sensitive had the keyboard")
    } else if matches!(purpose, purpose::DIGITS | purpose::NUMBER) {
        Some("a field that may take a one-time code had the keyboard")
    } else {
        None
    }
}

/// Why the trace keeps no picture and withholds the request's words, from
/// the compositor's field records of the moment: unknown records (an
/// unpaired frame, a refused query) fail closed; a password manager on
/// screen; or a focused field that [`withholds`].
pub fn fields_withhold(
    fields: Option<&[crate::desktop::compositor::Field]>,
) -> Option<&'static str> {
    let Some(fields) = fields else {
        return Some("the field records of that moment were unknown");
    };
    if fields.iter().any(|f| f.protected_app()) {
        return Some("a password manager was on screen");
    }
    fields
        .iter()
        .filter(|f| f.editing())
        .find_map(|f| withholds(f.protected_input(), f.purpose, f.hint))
}

/// A marker the worker could not write: the trace turns itself off, so the
/// writer keeps no record (it writes only while the switch is there).
pub fn fail_closed(frames: &Path) {
    if let Some(root) = frames.parent().and_then(Path::parent) {
        remove_switch(root);
    }
    sweep_pending(frames);
}

/// The switch of the trace a frames folder belongs to is still there.
pub fn still_on(frames: &Path) -> bool {
    frames
        .parent()
        .and_then(Path::parent)
        .is_some_and(|root| root.join(SWITCH).exists())
}

/// A Ghost Desktop session's identity: the session supervisor (`ghost-session`,
/// `GHOST_PARENT_PID` with `GHOST_LAUNCHER=session`), else this daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionId {
    pub pid: u32,
    pub start_ticks: u64,
    pub started: DateTime<Utc>,
}

impl SessionId {
    pub fn detect() -> Option<Self> {
        let supervised = std::env::var("GHOST_LAUNCHER").is_ok_and(|v| v == "session");
        let pid = supervised
            .then(|| std::env::var("GHOST_PARENT_PID").ok()?.parse().ok())
            .flatten()
            .unwrap_or_else(std::process::id);
        Self::of(pid)
    }

    pub fn of(pid: u32) -> Option<Self> {
        let start_ticks = proc_start_ticks(pid)?;
        // USER_HZ is 100 on every architecture Ghost ships for.
        let started = DateTime::from_timestamp(boot_time()? + (start_ticks / 100) as i64, 0)?;
        Some(Self {
            pid,
            start_ticks,
            started,
        })
    }

    pub fn dir_name(&self) -> String {
        format!(
            "{}-{}",
            self.started
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%dT%H%M%S"),
            self.pid
        )
    }

    pub fn alive(pid: u32, start_ticks: u64) -> bool {
        proc_start_ticks(pid) == Some(start_ticks)
    }
}

fn proc_start_ticks(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command may contain spaces and parentheses: fields after the last ')'.
    let rest = &stat[stat.rfind(')')? + 2..];
    // Field 22 (starttime) is the 20th after the command.
    rest.split_whitespace().nth(19)?.parse().ok()
}

fn boot_time() -> Option<i64> {
    std::fs::read_to_string("/proc/stat")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("btime ")?.trim().parse().ok())
}

/// One request's record, as the coordinator fills it in.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Draft {
    pub id: u64,
    pub at: String,
    pub start_ns: u64,
    pub end_ns: u64,
    pub heard: Heard,
    /// "Where": focus, outputs, windows, the keyboard's field.
    #[serde(rename = "where")]
    pub place: Value,
    /// How the words were taken (natural request, literal text, a local
    /// control, a navigation command).
    pub route: String,
    /// Each question put to the decision engine and what came of it.
    pub understood: Vec<Value>,
    /// Every look (seen) and the view each decision was made on.
    pub seen: Vec<Value>,
    /// Every request to the seat and its answer.
    pub done: Vec<Value>,
    /// What Ghost said or drew.
    pub shown: Value,
    /// The stage times and outcomes, as the rig records them.
    pub traces: Vec<Value>,
    /// Set when a protected field had the keyboard during the request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withheld: Option<String>,
    /// A request to the seat was cut off (Stop, an opener) before it was
    /// answered: the record was held until the worker answered a later one,
    /// and the worker's markers up to then count for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interrupted: bool,
    /// The person said it was wrong before the record was written.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flagged: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Heard {
    pub words: String,
    /// Ghost's name began the words ("Ghost, ...", "Hey Ghost ...").
    pub addressed: bool,
    /// A name-like word anywhere in the words: evidence the record keeps,
    /// never a condition for keeping it (in Ghost Desktop every spoken word
    /// is for Ghost; the name is evidence, never a gate).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<NameHeard>,
    pub segments: Vec<Segment>,
}

/// The first word that is, or is one letter from, "ghost".
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameHeard {
    pub word: String,
    /// Its place among the words, from 1.
    pub position: usize,
    /// Spelled "ghost" exactly (else one letter added, dropped or changed).
    pub exact: bool,
}

/// The name-like word in `words`, if any. Recorded, never decided on.
pub fn name_heard(words: &str) -> Option<NameHeard> {
    fn one_edit(a: &str, b: &str) -> bool {
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
        let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
        match long.len() - short.len() {
            0 => short.iter().zip(&long).filter(|(x, y)| x != y).count() == 1,
            1 => (0..long.len()).any(|i| {
                long.iter()
                    .enumerate()
                    .filter(|(j, _)| *j != i)
                    .map(|(_, c)| c)
                    .eq(short.iter())
            }),
            _ => false,
        }
    }
    words
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .enumerate()
        .find_map(|(i, w)| {
            let lower = w.to_lowercase();
            let core = lower.trim_end_matches("'s").trim_end_matches('s');
            let exact = core == "ghost";
            (exact || core.len() >= 4 && one_edit(core, "ghost")).then(|| NameHeard {
                word: w.to_owned(),
                position: i + 1,
                exact,
            })
        })
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Segment {
    pub words: String,
    pub began_ns: u64,
    pub endpoint_ns: u64,
    pub recognized_ns: u64,
}

enum Job {
    Record(Box<Draft>),
    Flag(u64, String),
    /// Test only: reply when everything before has been written.
    #[cfg_attr(not(test), allow(dead_code))]
    Sync(mpsc::Sender<()>),
}

/// The daemon's side: the session, the switch as last seen, and the writer
/// thread that keeps everything off the request's path.
pub struct Trial {
    root: PathBuf,
    session: SessionId,
    on: Option<Switch>,
    writer: Option<mpsc::Sender<Job>>,
    next_id: u64,
    last: Option<u64>,
}

/// What [`Trial::poll`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Same,
    TurnedOn,
    TurnedOff,
}

impl Trial {
    /// At the session's start. A switch from before this session began is
    /// an ended session's: removed, so every session starts with it off.
    pub fn new(root: PathBuf, session: SessionId) -> Self {
        if let Some(s) = read_switch(&root)
            && s.on_at < session.started
        {
            remove_switch(&root);
        }
        if read_current(&root).is_some_and(|c| !SessionId::alive(c.pid, c.start_ticks)) {
            let _ = std::fs::remove_file(root.join(CURRENT));
        }
        Self {
            root,
            session,
            on: None,
            writer: None,
            next_id: 1,
            last: None,
        }
    }

    pub fn active(&self) -> bool {
        self.on.is_some()
    }

    pub fn session_dir(&self) -> PathBuf {
        self.root.join(self.session.dir_name())
    }

    /// Read the switch (one `stat` while it is off) and follow it.
    pub fn poll(&mut self) -> Change {
        let switch = if self.on.is_some() || self.root.join(SWITCH).exists() {
            read_switch(&self.root)
        } else {
            None
        };
        match (self.on.is_some(), switch) {
            (false, Some(s)) => {
                if self.start().is_err() {
                    return Change::Same;
                }
                self.on = Some(s);
                Change::TurnedOn
            }
            (true, None) => {
                self.on = None;
                sweep_pending(&self.session_dir().join(FRAMES));
                Change::TurnedOff
            }
            (true, Some(s)) => {
                self.on = Some(s);
                Change::Same
            }
            (false, None) => Change::Same,
        }
    }

    fn start(&mut self) -> std::io::Result<()> {
        let dir = self.session_dir();
        private_dir(&dir.join(FRAMES))?;
        // Pictures left pending by an earlier run never get their record.
        sweep_pending(&dir.join(FRAMES));
        private_file(
            &self.root.join(CURRENT),
            serde_json::to_string(&Current {
                dir: self.session.dir_name(),
                pid: self.session.pid,
                start_ticks: self.session.start_ticks,
            })
            .unwrap_or_default()
            .as_bytes(),
        )?;
        // Continue the numbering of a restarted daemon in the same session.
        self.next_id = show::records(&dir)
            .iter()
            .filter_map(|r| r.get("id")?.as_u64())
            .max()
            .map_or(1, |m| m + 1);
        if self.writer.is_none() {
            let (tx, rx) = mpsc::channel();
            let root = self.root.clone();
            std::thread::Builder::new()
                .name("desktop-trace".into())
                .spawn(move || writer(root, rx))?;
            self.writer = Some(tx);
        }
        Ok(())
    }

    /// Hand a finished record to the writer: nothing is written on the
    /// request's path. Returns its id.
    pub fn write(&mut self, mut draft: Draft) -> Option<u64> {
        self.on.as_ref()?;
        let writer = self.writer.as_ref()?;
        draft.id = self.next_id;
        self.next_id += 1;
        let id = draft.id;
        writer.send(Job::Record(Box::new(draft))).ok()?;
        self.last = Some(id);
        Some(id)
    }

    /// Mark the previous request wrong. None with nothing recorded yet.
    pub fn flag_last(&mut self) -> Option<u64> {
        self.on.as_ref()?;
        let id = self.last?;
        self.writer
            .as_ref()?
            .send(Job::Flag(id, self.session.dir_name()))
            .ok()?;
        Some(id)
    }

    #[cfg(test)]
    pub fn sync(&self) {
        if let Some(w) = &self.writer {
            let (tx, rx) = mpsc::channel();
            if w.send(Job::Sync(tx)).is_ok() {
                let _ = rx.recv_timeout(std::time::Duration::from_secs(10));
            }
        }
    }
}

/// A written record the writer still matches the worker's late pictures to.
struct Placed {
    start: u64,
    end: u64,
    views: Vec<u64>,
    /// Its pictures may be published: written whole, not withheld, not cut
    /// off. Otherwise every picture of it is deleted, late ones too.
    pictures: bool,
}

fn writer(root: PathBuf, rx: mpsc::Receiver<Job>) {
    let mut placed: VecDeque<Placed> = VecDeque::new();
    loop {
        // While the trace is off the writer only waits: no polling.
        let on = root.join(SWITCH).exists();
        let job = if on {
            match rx.recv_timeout(std::time::Duration::from_secs(2)) {
                Ok(job) => Some(job),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(job) => Some(job),
                Err(_) => break,
            }
        };
        match job {
            Some(Job::Record(mut draft)) => {
                let Some(current) = read_current(&root) else {
                    continue;
                };
                let dir = root.join(&current.dir);
                let frames = dir.join(FRAMES);
                let (start, end, views) = (draft.start_ns, draft.end_ns, look_views(&draft.seen));
                // Turned off since (or a marker could not be written, which
                // turns it off): the request is not kept, nor its pictures.
                if read_switch(&root).is_none() {
                    discard_pictures(&frames, start, end, &views);
                    continue;
                }
                // A cut-off request counts the worker's markers up to now
                // (it was held until the worker answered a later request);
                // its pictures are not kept.
                let cut = draft.interrupted;
                if cut {
                    draft.end_ns = draft.end_ns.max(crate::desktop::seat::now_ns());
                }
                let (record, withheld) = finish(&dir, *draft);
                let line = serde_json::to_string(&record).unwrap_or_default();
                let appended =
                    private_dir(&dir).is_ok() && append(&dir.join(RECORDS), &line).is_ok();
                placed.push_back(Placed {
                    start,
                    end,
                    views,
                    pictures: appended && !withheld && !cut,
                });
                while placed.len() > 32 {
                    placed.pop_front();
                }
                settle(&frames, &placed);
                if let Some(switch) = read_switch(&root) {
                    prune(
                        &root,
                        &current.dir,
                        switch.max_mb.saturating_mul(1024 * 1024),
                    );
                }
            }
            Some(Job::Flag(id, session)) => {
                let dir = root.join(session);
                let line = json!({"flag": id, "at": Utc::now().to_rfc3339()}).to_string();
                if read_switch(&root).is_some() && dir.is_dir() {
                    let _ = append(&dir.join(RECORDS), &line);
                }
            }
            Some(Job::Sync(done)) => {
                if read_switch(&root).is_some()
                    && let Some(current) = read_current(&root)
                {
                    settle(&root.join(&current.dir).join(FRAMES), &placed);
                }
                let _ = done.send(());
            }
            None => {
                if read_switch(&root).is_some()
                    && let Some(current) = read_current(&root)
                {
                    settle(&root.join(&current.dir).join(FRAMES), &placed);
                }
            }
        }
    }
}

/// Delete every picture, pending or published, of a request not kept.
fn discard_pictures(frames: &Path, start: u64, end: u64, views: &[u64]) {
    for e in std::fs::read_dir(frames).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if (name.ends_with(".png") || name.ends_with(&format!(".{PENDING}")))
            && belongs(&name, start, end, views)
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Delete every pending picture in a frames folder: at a start, when the
/// trace turns off, when the worker fails closed. Nothing pending outlives
/// the request it was for.
pub fn sweep_pending(frames: &Path) {
    let pending = format!(".{PENDING}");
    for e in std::fs::read_dir(frames).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.ends_with(&pending) || name.ends_with(".tmp") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Publish or delete the worker's pictures. A picture of a withheld request
/// is deleted, whenever it was taken in that request and whenever it lands
/// (one still being encoded comes back pending and goes then). A pending
/// picture of a request written whole becomes a `.png`. A pending picture
/// that belongs to no written request and is older than the newest one's end
/// is an orphan (a discarded piece, a look no request used) and is deleted.
/// A picture of a request still open stays pending.
fn settle(frames: &Path, placed: &VecDeque<Placed>) {
    let newest = placed.back().map(|p| p.end);
    let pending_ext = format!(".{PENDING}");
    for e in std::fs::read_dir(frames).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let pending = name.ends_with(&pending_ext);
        if !pending && !name.ends_with(".png") {
            continue;
        }
        let owners: Vec<&Placed> = placed
            .iter()
            .filter(|p| belongs(&name, p.start, p.end, &p.views))
            .collect();
        if owners.iter().any(|p| !p.pictures) {
            let _ = std::fs::remove_file(e.path());
        } else if pending && !owners.is_empty() {
            let png = e.path().with_extension("png");
            let _ = std::fs::rename(e.path(), png);
        } else if pending && newest.is_some_and(|end| frame_ns(&name).is_some_and(|ns| ns <= end)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The record as written, and whether it is withheld: when a protected field
/// had the keyboard (the coordinator saw it, or the worker's markers say so),
/// every word is replaced; then everything is redacted against the vault.
fn finish(dir: &Path, mut draft: Draft) -> (Value, bool) {
    if draft.withheld.is_none() {
        let views = look_views(&draft.seen);
        draft.withheld = withheld_marker(&dir.join(FRAMES), draft.start_ns, draft.end_ns, &views);
    }
    let withheld = draft.withheld.is_some();
    let mut value = serde_json::to_value(&draft).unwrap_or(Value::Null);
    if withheld {
        scrub(&mut value, None);
    }
    (ghost_core::redact::redact_json(&value), withheld)
}

/// The worker's frame names end `-<node>-<ns>.<ext>`; looks begin `look-<view>-`.
pub fn frame_ns(name: &str) -> Option<u64> {
    let stem = name.rsplit_once('.')?.0;
    stem.rsplit('-').next()?.parse().ok()
}

/// The seat views a record's looks read (not the desktop model's).
pub fn look_views(seen: &[Value]) -> Vec<u64> {
    seen.iter()
        .filter(|s| s.get("source").and_then(Value::as_str) == Some("look"))
        .filter_map(|s| s.get("view")?.as_u64())
        .collect()
}

/// The view a look's frame was read for (`look-<view>-<node>-<ns>`).
pub fn frame_view(name: &str) -> Option<u64> {
    name.strip_prefix("look-")?.split('-').next()?.parse().ok()
}

/// How long before the final words a look the request used may have been
/// taken (while the person was still speaking).
pub const EARLY_LOOK_NS: u64 = 20_000_000_000;

/// Whether a frame file belongs to a request: an action's frame taken during
/// it, or a look it used, taken during it or while the person was speaking.
/// View numbers start again with a new seat worker, so a look is matched by
/// its number and its time together.
pub fn belongs(name: &str, start: u64, end: u64, views: &[u64]) -> bool {
    let Some(ns) = frame_ns(name) else {
        return false;
    };
    match frame_view(name) {
        Some(v) => views.contains(&v) && ns <= end && ns + EARLY_LOOK_NS >= start,
        None => (start..=end).contains(&ns),
    }
}

/// A worker's marker for a frame withheld during the request, or for a look
/// the request used.
fn withheld_marker(frames: &Path, start: u64, end: u64, views: &[u64]) -> Option<String> {
    std::fs::read_dir(frames)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            // By the view a look returned, or by its time whatever its name
            // says (a cut-off look's view never reached the record).
            (name.ends_with(WITHHELD)
                && (belongs(&name, start, end, views)
                    || frame_ns(&name).is_some_and(|ns| (start..=end).contains(&ns))))
            .then(|| std::fs::read_to_string(e.path()).ok())
            .flatten()
        })
        .next()
}

/// Kinds, outcomes and numbers survive; every word is replaced.
const SAFE_KEYS: &[&str] = &[
    "kind",
    "outcome",
    "request",
    "route",
    "proof",
    "field_source",
    "reason_kind",
    "withheld",
    "at",
    "source",
    "app_id",
    "stage",
    "why",
    "turn",
];

fn scrub(value: &mut Value, key: Option<&str>) {
    match value {
        Value::String(s) if !key.is_some_and(|k| SAFE_KEYS.contains(&k)) && !s.is_empty() => {
            *s = "[withheld]".into();
        }
        Value::Array(a) => a.iter_mut().for_each(|v| scrub(v, key)),
        Value::Object(m) => m.iter_mut().for_each(|(k, v)| scrub(v, Some(k))),
        _ => {}
    }
}

fn size_of(path: &Path) -> u64 {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => std::fs::read_dir(path)
            .map(|rd| rd.flatten().map(|e| size_of(&e.path())).sum())
            .unwrap_or(0),
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

/// Keep the trace under `max` bytes: earlier sessions go first, then the
/// running session's oldest requests with every frame up to their end.
fn prune(root: &Path, current: &str, max: u64) {
    let mut total = size_of(root);
    if total <= max {
        return;
    }
    let mut sessions: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.file_name().is_some_and(|n| n != current))
        .collect();
    sessions.sort();
    for s in sessions {
        if total <= max {
            return;
        }
        total = total.saturating_sub(size_of(&s));
        let _ = std::fs::remove_dir_all(&s);
    }
    let dir = root.join(current);
    let lines: Vec<String> = std::fs::read_to_string(dir.join(RECORDS))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    let mut kept: VecDeque<(Option<u64>, String)> = lines
        .into_iter()
        .map(|l| {
            let end = serde_json::from_str::<Value>(&l)
                .ok()
                .and_then(|v| v.get("end_ns")?.as_u64());
            (end, l)
        })
        .collect();
    let mut cut = 0;
    while total > max && !kept.is_empty() {
        let (end, line) = kept.pop_front().unwrap_or_default();
        total = total.saturating_sub(line.len() as u64 + 1);
        if let Some(end) = end {
            cut = cut.max(end);
            for e in std::fs::read_dir(dir.join(FRAMES))
                .into_iter()
                .flatten()
                .flatten()
            {
                let name = e.file_name().to_string_lossy().into_owned();
                if frame_ns(&name).is_some_and(|ns| ns <= cut) {
                    total = total.saturating_sub(e.metadata().map_or(0, |m| m.len()));
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
    let body: String = kept.into_iter().map(|(_, l)| l + "\n").collect();
    let _ = private_file(&dir.join(RECORDS), body.as_bytes());
}

/// Remove the whole trace: every session, the switch and the pointer.
pub fn clear(root: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(root) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}
