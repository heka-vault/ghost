//! Stateful manager for anchored desktop notes (ADR 0082, issue #238).
//!
//! Coordinates SQLite persistence (`ghost_core::desktop_notes`), live anchor
//! reacquisition, bounded in-memory undo (zeroized on drop), privacy-safe
//! events/logging (ids, sequence numbers, and kinds only), and text-free Shell
//! badge projections.

use std::fmt;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use ghost_core::Store;
use ghost_core::desktop_notes::{
    AnchorKind, DesktopNote, DesktopNotePatch, NewDesktopNote, NoteAppearance, NoteLifetime,
    NotePlacement,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use super::anchor::{
    AnchorContext, DesktopSnapshot, ProjectedNote, Resolution, UnresolvedEntry, Visibility,
    choose_anchor, choose_margin_anchor, reacquire, reacquire_all,
};
use super::spoken::{Command, HELP, ListFilter, MoveDestination, NoteRef, PinTarget};

const MAX_UNDO_ENTRIES: usize = 32;
const MAX_SPOKEN_LIST: usize = 10;

/// Kind of note operation recorded in privacy-safe events and logs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteAction {
    Pinned,
    Listed,
    Read,
    Renamed,
    Moved,
    Searched,
    Hidden,
    Restored,
    Edited,
    Undone,
    Removed,
    Help,
    Rejected,
}

impl NoteAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pinned => "pinned",
            Self::Listed => "listed",
            Self::Read => "read",
            Self::Renamed => "renamed",
            Self::Moved => "moved",
            Self::Searched => "searched",
            Self::Hidden => "hidden",
            Self::Restored => "restored",
            Self::Edited => "edited",
            Self::Undone => "undone",
            Self::Removed => "removed",
            Self::Help => "help",
            Self::Rejected => "rejected",
        }
    }
}

/// Privacy-safe event describing a note operation. Carries ONLY ids, sequence
/// numbers, anchor kinds, and counts — never note text, names, or document text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteEvent {
    pub action: NoteAction,
    pub note_id: Option<String>,
    pub seq: Option<u64>,
    pub anchor_kind: Option<AnchorKind>,
    pub count: usize,
    pub unresolved: usize,
}

/// Text-free click-through badge handed to the Shell overlay renderer.
/// Never carries private note text, names, or application text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisibleNoteMark {
    pub seq: u64,
    pub rect: [i32; 4],
    pub color: String,
    pub scale: u8,
    pub margin: bool,
}

/// Result of executing one [`Command`].
///
/// [`Outcome::spoken`] is intended ONLY for local speech and accessible status
/// output. [`fmt::Debug`] is redacted and never exposes spoken text.
#[derive(Clone, PartialEq, Eq)]
pub struct Outcome {
    pub ok: bool,
    pub event: NoteEvent,
    spoken: String,
}

impl fmt::Debug for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("notes::Outcome")
            .field("ok", &self.ok)
            .field("event", &self.event)
            .finish()
    }
}

impl Drop for Outcome {
    fn drop(&mut self) {
        self.spoken.zeroize();
    }
}

impl Outcome {
    /// Local speech / accessible status line. Never log or send on the event bus.
    pub fn spoken(&self) -> &str {
        &self.spoken
    }

    pub fn event(&self) -> &NoteEvent {
        &self.event
    }

    fn ok(event: NoteEvent, spoken: impl Into<String>) -> Self {
        Self {
            ok: true,
            event,
            spoken: spoken.into(),
        }
    }

    fn rejected(spoken: impl Into<String>, unresolved: usize) -> Self {
        Self {
            ok: false,
            event: NoteEvent {
                action: NoteAction::Rejected,
                note_id: None,
                seq: None,
                anchor_kind: None,
                count: 0,
                unresolved,
            },
            spoken: spoken.into(),
        }
    }
}

enum UndoEntry {
    Created {
        id: String,
        seq: u64,
    },
    Updated {
        previous: DesktopNote,
    },
    Removed {
        previous: DesktopNote,
    },
    BulkHidden {
        ids: Vec<String>,
        previous_hidden: bool,
    },
}

/// Owns anchored desktop note state, persistence, undo history, and live
/// projection against desktop snapshots.
pub struct NotesManager {
    store: Arc<Store>,
    undo: Vec<UndoEntry>,
    last_note_id: Option<String>,
}

impl fmt::Debug for NotesManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NotesManager")
            .field("undo_depth", &self.undo.len())
            .field("has_last_note", &self.last_note_id.is_some())
            .finish()
    }
}

impl NotesManager {
    /// Create a manager backed by `store` and clear any ephemeral session-only
    /// notes left behind by a previous run. Persistent notes survive intact.
    pub fn new(store: Arc<Store>) -> Self {
        let purged = store.purge_session_desktop_notes().unwrap_or(0);
        let active = store.count_desktop_notes().unwrap_or(0);
        tracing::debug!(
            purged_session_notes = purged,
            stored_notes = active,
            "desktop: notes manager initialized"
        );
        Self {
            store,
            undo: Vec::new(),
            last_note_id: None,
        }
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    /// Reacquire all stored notes against `snapshot`, returning text-free marks
    /// for Shell and the spoken unresolved list for detached/uncertain anchors.
    pub fn sync(&self, snapshot: &DesktopSnapshot) -> (Vec<VisibleNoteMark>, Vec<UnresolvedEntry>) {
        let Ok(notes) = self.store.list_desktop_notes(false) else {
            return (Vec::new(), Vec::new());
        };
        let mut marks = Vec::new();
        let mut unresolved = Vec::new();
        for note in notes {
            match reacquire(&note, snapshot) {
                Resolution::Attached {
                    visibility: Visibility::Visible { stage_rect },
                    ..
                } => {
                    marks.push(VisibleNoteMark {
                        seq: note.seq,
                        rect: stage_rect,
                        color: note.appearance.color.clone(),
                        scale: note.appearance.scale,
                        margin: note.appearance.placement == NotePlacement::Margin,
                    });
                }
                Resolution::Attached { .. } => {}
                Resolution::Unresolved(reason) => {
                    unresolved.push(UnresolvedEntry {
                        note_id: note.id.clone(),
                        seq: note.seq,
                        name: note.name.clone(),
                        anchor_kind: note.anchor.kind(),
                        reason,
                    });
                }
            }
        }
        (marks, unresolved)
    }

    /// Project every stored note (including hidden notes) for diagnostics or
    /// state inspection without exposing private text.
    pub fn project_all(&self, snapshot: &DesktopSnapshot) -> Vec<ProjectedNote> {
        let Ok(notes) = self.store.list_desktop_notes(true) else {
            return Vec::new();
        };
        reacquire_all(&notes, snapshot)
    }

    /// Execute one parsed voice command against the store and live desktop state.
    pub fn execute(
        &mut self,
        command: Command,
        context: Option<&AnchorContext>,
        snapshot: &DesktopSnapshot,
        now: Option<DateTime<Utc>>,
    ) -> Outcome {
        let outcome = match &command {
            Command::Help => Outcome::ok(
                NoteEvent {
                    action: NoteAction::Help,
                    note_id: None,
                    seq: None,
                    anchor_kind: None,
                    count: 0,
                    unresolved: 0,
                },
                HELP,
            ),
            Command::Pin { target, name, text } => {
                self.pin(*target, name.clone(), text.clone(), context, now)
            }
            Command::List { filter } => self.list(*filter, snapshot),
            Command::Read(target) => self.read(target, snapshot),
            Command::Rename { target, new_name } => self.rename(target, new_name.clone(), now),
            Command::Move {
                target,
                destination,
            } => self.move_note(target, *destination, context, now),
            Command::Search { query } => self.search(query, snapshot),
            Command::Hide { target } => self.hide(target.as_ref(), now),
            Command::Restore { target } => self.restore(target.as_ref(), snapshot, now),
            Command::Edit { target, new_text } => self.edit(target, new_text.clone(), now),
            Command::Undo => self.undo(now),
            Command::Remove { target } => self.remove(target),
        };
        tracing::debug!(
            action = outcome.event.action.as_str(),
            ok = outcome.ok,
            note_id = outcome.event.note_id.as_deref().unwrap_or(""),
            seq = outcome.event.seq.unwrap_or(0),
            anchor_kind = outcome.event.anchor_kind.map_or("", AnchorKind::as_str),
            count = outcome.event.count,
            unresolved = outcome.event.unresolved,
            "desktop: note command completed"
        );
        outcome
    }

    fn push_undo(&mut self, entry: UndoEntry) {
        if self.undo.len() >= MAX_UNDO_ENTRIES {
            self.undo.remove(0);
        }
        self.undo.push(entry);
    }

    fn resolve_ref(&self, target: &NoteRef) -> Result<DesktopNote, String> {
        match target {
            NoteRef::Number(seq) => self
                .store
                .get_desktop_note_by_seq(*seq)
                .map_err(|_| "I couldn't read the notes store.".to_owned())?
                .ok_or_else(|| format!("I couldn't find note {seq}. Say list notes.")),
            NoteRef::Last => {
                if let Some(id) = &self.last_note_id
                    && let Ok(Some(note)) = self.store.get_desktop_note(id)
                {
                    return Ok(note);
                }
                let all = self
                    .store
                    .list_desktop_notes(true)
                    .map_err(|_| "I couldn't read the notes store.".to_owned())?;
                all.into_iter()
                    .max_by_key(|n| (n.updated_at, n.seq))
                    .ok_or_else(|| "You have no notes yet.".to_owned())
            }
            NoteRef::Name(name) => {
                let matches = self
                    .store
                    .find_desktop_notes_by_name(name)
                    .map_err(|_| "I couldn't read the notes store.".to_owned())?;
                match matches.as_slice() {
                    [] => Err("I couldn't find a note with that name. Say list notes.".into()),
                    [_] => Ok(matches.into_iter().next().unwrap()),
                    many => {
                        let nums: Vec<String> = many
                            .iter()
                            .take(5)
                            .map(|n| format!("note {}", n.seq))
                            .collect();
                        Err(format!(
                            "More than one note has that name: {}. Say the note number.",
                            nums.join(", ")
                        ))
                    }
                }
            }
        }
    }

    fn pin(
        &mut self,
        target: PinTarget,
        name: Option<String>,
        text: String,
        context: Option<&AnchorContext>,
        now: Option<DateTime<Utc>>,
    ) -> Outcome {
        let Some(ctx) = context else {
            return Outcome::rejected(
                "I couldn't observe a document, control, window, or workspace to pin a note to.",
                0,
            );
        };
        let Some((anchor, description)) = choose_anchor(ctx, target) else {
            let reason = match target {
                PinTarget::ControlNumber(n) => {
                    format!("I couldn't find control number {n} to pin a note to.")
                }
                PinTarget::Workspace => {
                    "I couldn't determine a workspace location for that sticky note.".into()
                }
                PinTarget::Here => {
                    "I couldn't find a safe document, control, window, or workspace to pin a note to."
                        .into()
                }
            };
            return Outcome::rejected(reason, 0);
        };
        let input = NewDesktopNote {
            name,
            text,
            description,
            anchor,
            appearance: NoteAppearance::default(),
            lifetime: NoteLifetime::Persistent,
        };
        let note = match self.store.insert_desktop_note(&input, now) {
            Ok(note) => note,
            Err(_) => {
                return Outcome::rejected(
                    "I couldn't save that note. Check that the text and name are within limits.",
                    0,
                );
            }
        };
        self.last_note_id = Some(note.id.clone());
        self.push_undo(UndoEntry::Created {
            id: note.id.clone(),
            seq: note.seq,
        });
        let kind = note.anchor.kind();
        let label = spoken_label(&note);
        let spoken = if label.contains(',') {
            format!("Pinned {label}, {}.", anchor_phrase(kind))
        } else {
            format!("Pinned {label} {}.", anchor_phrase(kind))
        };
        Outcome::ok(
            NoteEvent {
                action: NoteAction::Pinned,
                note_id: Some(note.id.clone()),
                seq: Some(note.seq),
                anchor_kind: Some(kind),
                count: 1,
                unresolved: 0,
            },
            spoken,
        )
    }

    fn list(&self, filter: ListFilter, snapshot: &DesktopSnapshot) -> Outcome {
        let include_hidden = !matches!(filter, ListFilter::Active | ListFilter::Unresolved);
        let notes = match self.store.list_desktop_notes(include_hidden) {
            Ok(n) => n,
            Err(_) => return Outcome::rejected("I couldn't read your notes.", 0),
        };

        let mut entries: Vec<(DesktopNote, Resolution)> = notes
            .into_iter()
            .map(|note| {
                let res = reacquire(&note, snapshot);
                (note, res)
            })
            .collect();

        let total_unresolved = entries
            .iter()
            .filter(|(n, r)| !n.hidden && matches!(r, Resolution::Unresolved(_)))
            .count();

        match filter {
            ListFilter::Hidden => entries.retain(|(n, _)| n.hidden),
            ListFilter::Unresolved => {
                entries.retain(|(n, r)| !n.hidden && matches!(r, Resolution::Unresolved(_)));
            }
            ListFilter::Active | ListFilter::All => {}
        }

        if entries.is_empty() {
            let line = match filter {
                ListFilter::Unresolved => "All visible notes are attached.",
                ListFilter::Hidden => "You have no hidden notes.",
                ListFilter::Active | ListFilter::All => "You have no notes.",
            };
            return Outcome::ok(
                NoteEvent {
                    action: NoteAction::Listed,
                    note_id: None,
                    seq: None,
                    anchor_kind: None,
                    count: 0,
                    unresolved: total_unresolved,
                },
                line,
            );
        }

        let count = entries.len();
        let mut parts = Vec::new();
        for (note, res) in entries.iter().take(MAX_SPOKEN_LIST) {
            if filter == ListFilter::Unresolved
                && let Resolution::Unresolved(reason) = res
            {
                let entry = UnresolvedEntry {
                    note_id: note.id.clone(),
                    seq: note.seq,
                    name: note.name.clone(),
                    anchor_kind: note.anchor.kind(),
                    reason: reason.clone(),
                };
                parts.push(entry.spoken_summary());
            } else {
                let status = spoken_status(note.hidden, res);
                parts.push(format!("{}, {}.", spoken_label(note), status));
            }
        }
        if count > MAX_SPOKEN_LIST {
            parts.push(format!("{} more notes.", count - MAX_SPOKEN_LIST));
        }
        if filter == ListFilter::Active && total_unresolved > 0 {
            parts.push(format!(
                "{total_unresolved} unresolved. Say list unresolved notes to hear why."
            ));
        }

        Outcome::ok(
            NoteEvent {
                action: NoteAction::Listed,
                note_id: None,
                seq: None,
                anchor_kind: None,
                count,
                unresolved: total_unresolved,
            },
            parts.join(" "),
        )
    }

    fn read(&mut self, target: &NoteRef, snapshot: &DesktopSnapshot) -> Outcome {
        let note = match self.resolve_ref(target) {
            Ok(n) => n,
            Err(msg) => return Outcome::rejected(msg, 0),
        };
        self.last_note_id = Some(note.id.clone());
        let res = reacquire(&note, snapshot);
        let unresolved = usize::from(matches!(res, Resolution::Unresolved(_)));
        let mut line = format!("{}. {}", spoken_label(&note), note.text);
        if note.hidden {
            line.push_str(" This note is hidden.");
        } else if let Resolution::Unresolved(reason) = &res {
            line.push_str(&format!(" Unresolved: {}", reason.spoken()));
        }
        Outcome::ok(
            NoteEvent {
                action: NoteAction::Read,
                note_id: Some(note.id.clone()),
                seq: Some(note.seq),
                anchor_kind: Some(note.anchor.kind()),
                count: 1,
                unresolved,
            },
            line,
        )
    }

    fn rename(
        &mut self,
        target: &NoteRef,
        new_name: String,
        now: Option<DateTime<Utc>>,
    ) -> Outcome {
        let previous = match self.resolve_ref(target) {
            Ok(n) => n,
            Err(msg) => return Outcome::rejected(msg, 0),
        };
        let patch = DesktopNotePatch {
            name: Some(new_name),
            ..Default::default()
        };
        let updated = match self.store.update_desktop_note(&previous.id, &patch, now) {
            Ok(Some(u)) => u,
            _ => return Outcome::rejected("I couldn't rename that note.", 0),
        };
        self.last_note_id = Some(updated.id.clone());
        let seq = updated.seq;
        let kind = updated.anchor.kind();
        let name = updated.name.clone();
        self.push_undo(UndoEntry::Updated { previous });
        Outcome::ok(
            NoteEvent {
                action: NoteAction::Renamed,
                note_id: Some(updated.id.clone()),
                seq: Some(seq),
                anchor_kind: Some(kind),
                count: 1,
                unresolved: 0,
            },
            format!("Renamed note {seq} to {name}."),
        )
    }

    fn move_note(
        &mut self,
        target: &NoteRef,
        destination: MoveDestination,
        context: Option<&AnchorContext>,
        now: Option<DateTime<Utc>>,
    ) -> Outcome {
        let previous = match self.resolve_ref(target) {
            Ok(n) => n,
            Err(msg) => return Outcome::rejected(msg, 0),
        };
        let Some(ctx) = context else {
            return Outcome::rejected("I couldn't observe a destination to move that note to.", 0);
        };
        let chosen = match destination {
            MoveDestination::Here => choose_anchor(ctx, PinTarget::Here),
            MoveDestination::Margin => choose_margin_anchor(ctx),
            MoveDestination::Workspace => choose_anchor(ctx, PinTarget::Workspace),
            MoveDestination::ControlNumber(n) => choose_anchor(ctx, PinTarget::ControlNumber(n)),
        };
        let Some((anchor, description)) = chosen else {
            return Outcome::rejected(
                "I couldn't verify a safe destination anchor for that move.",
                0,
            );
        };
        let mut appearance = previous.appearance.clone();
        appearance.placement = if destination == MoveDestination::Margin {
            NotePlacement::Margin
        } else {
            NotePlacement::Pinned
        };
        let patch = DesktopNotePatch {
            description: Some(description),
            anchor: Some(anchor),
            appearance: Some(appearance),
            ..Default::default()
        };
        let updated = match self.store.update_desktop_note(&previous.id, &patch, now) {
            Ok(Some(u)) => u,
            _ => return Outcome::rejected("I couldn't move that note.", 0),
        };
        self.last_note_id = Some(updated.id.clone());
        let seq = updated.seq;
        let kind = updated.anchor.kind();
        self.push_undo(UndoEntry::Updated { previous });
        let where_phrase = if destination == MoveDestination::Margin {
            "to the margin"
        } else {
            anchor_phrase(kind)
        };
        Outcome::ok(
            NoteEvent {
                action: NoteAction::Moved,
                note_id: Some(updated.id.clone()),
                seq: Some(seq),
                anchor_kind: Some(kind),
                count: 1,
                unresolved: 0,
            },
            format!("Moved note {seq} {where_phrase}."),
        )
    }

    fn search(&self, query: &str, snapshot: &DesktopSnapshot) -> Outcome {
        let hits = match self.store.search_desktop_notes(query, true) {
            Ok(h) => h,
            Err(_) => return Outcome::rejected("I couldn't search notes with that query.", 0),
        };
        if hits.is_empty() {
            return Outcome::ok(
                NoteEvent {
                    action: NoteAction::Searched,
                    note_id: None,
                    seq: None,
                    anchor_kind: None,
                    count: 0,
                    unresolved: 0,
                },
                "No notes matched that search.",
            );
        }
        let count = hits.len();
        let mut unresolved = 0;
        let mut parts = Vec::new();
        for note in hits.iter().take(MAX_SPOKEN_LIST) {
            let res = reacquire(note, snapshot);
            if !note.hidden && matches!(res, Resolution::Unresolved(_)) {
                unresolved += 1;
            }
            parts.push(format!(
                "{}, {}.",
                spoken_label(note),
                spoken_status(note.hidden, &res)
            ));
        }
        if count > MAX_SPOKEN_LIST {
            parts.push(format!("{} more matches.", count - MAX_SPOKEN_LIST));
        }
        Outcome::ok(
            NoteEvent {
                action: NoteAction::Searched,
                note_id: None,
                seq: None,
                anchor_kind: None,
                count,
                unresolved,
            },
            parts.join(" "),
        )
    }

    fn hide(&mut self, target: Option<&NoteRef>, now: Option<DateTime<Utc>>) -> Outcome {
        match target {
            None => match self.store.set_all_desktop_notes_hidden(true, now) {
                Ok(ids) if ids.is_empty() => Outcome::ok(
                    NoteEvent {
                        action: NoteAction::Hidden,
                        note_id: None,
                        seq: None,
                        anchor_kind: None,
                        count: 0,
                        unresolved: 0,
                    },
                    "All notes are already hidden.",
                ),
                Ok(ids) => {
                    let count = ids.len();
                    self.push_undo(UndoEntry::BulkHidden {
                        ids,
                        previous_hidden: false,
                    });
                    Outcome::ok(
                        NoteEvent {
                            action: NoteAction::Hidden,
                            note_id: None,
                            seq: None,
                            anchor_kind: None,
                            count,
                            unresolved: 0,
                        },
                        format!("Hid {count} {}.", if count == 1 { "note" } else { "notes" }),
                    )
                }
                Err(_) => Outcome::rejected("I couldn't hide the notes.", 0),
            },
            Some(note_ref) => {
                let previous = match self.resolve_ref(note_ref) {
                    Ok(n) => n,
                    Err(msg) => return Outcome::rejected(msg, 0),
                };
                if previous.hidden {
                    return Outcome::ok(
                        NoteEvent {
                            action: NoteAction::Hidden,
                            note_id: Some(previous.id.clone()),
                            seq: Some(previous.seq),
                            anchor_kind: Some(previous.anchor.kind()),
                            count: 0,
                            unresolved: 0,
                        },
                        format!("Note {} is already hidden.", previous.seq),
                    );
                }
                let patch = DesktopNotePatch {
                    hidden: Some(true),
                    ..Default::default()
                };
                let updated = match self.store.update_desktop_note(&previous.id, &patch, now) {
                    Ok(Some(u)) => u,
                    _ => return Outcome::rejected("I couldn't hide that note.", 0),
                };
                self.last_note_id = Some(updated.id.clone());
                let seq = updated.seq;
                let kind = updated.anchor.kind();
                self.push_undo(UndoEntry::Updated { previous });
                Outcome::ok(
                    NoteEvent {
                        action: NoteAction::Hidden,
                        note_id: Some(updated.id.clone()),
                        seq: Some(seq),
                        anchor_kind: Some(kind),
                        count: 1,
                        unresolved: 0,
                    },
                    format!("Hid note {seq}."),
                )
            }
        }
    }

    fn restore(
        &mut self,
        target: Option<&NoteRef>,
        snapshot: &DesktopSnapshot,
        now: Option<DateTime<Utc>>,
    ) -> Outcome {
        match target {
            None => match self.store.set_all_desktop_notes_hidden(false, now) {
                Ok(ids) if ids.is_empty() => Outcome::ok(
                    NoteEvent {
                        action: NoteAction::Restored,
                        note_id: None,
                        seq: None,
                        anchor_kind: None,
                        count: 0,
                        unresolved: 0,
                    },
                    "All notes are already visible.",
                ),
                Ok(ids) => {
                    let count = ids.len();
                    self.push_undo(UndoEntry::BulkHidden {
                        ids,
                        previous_hidden: true,
                    });
                    let (_, unresolved_list) = self.sync(snapshot);
                    let unresolved = unresolved_list.len();
                    let mut line = format!(
                        "Restored {count} {}.",
                        if count == 1 { "note" } else { "notes" }
                    );
                    if unresolved > 0 {
                        line.push_str(&format!(
                            " {unresolved} unresolved. Say list unresolved notes to hear why."
                        ));
                    }
                    Outcome::ok(
                        NoteEvent {
                            action: NoteAction::Restored,
                            note_id: None,
                            seq: None,
                            anchor_kind: None,
                            count,
                            unresolved,
                        },
                        line,
                    )
                }
                Err(_) => Outcome::rejected("I couldn't restore the notes.", 0),
            },
            Some(note_ref) => {
                let previous = match self.resolve_ref(note_ref) {
                    Ok(n) => n,
                    Err(msg) => return Outcome::rejected(msg, 0),
                };
                if !previous.hidden {
                    return Outcome::ok(
                        NoteEvent {
                            action: NoteAction::Restored,
                            note_id: Some(previous.id.clone()),
                            seq: Some(previous.seq),
                            anchor_kind: Some(previous.anchor.kind()),
                            count: 0,
                            unresolved: 0,
                        },
                        format!("Note {} is already visible.", previous.seq),
                    );
                }
                let patch = DesktopNotePatch {
                    hidden: Some(false),
                    ..Default::default()
                };
                let updated = match self.store.update_desktop_note(&previous.id, &patch, now) {
                    Ok(Some(u)) => u,
                    _ => return Outcome::rejected("I couldn't restore that note.", 0),
                };
                self.last_note_id = Some(updated.id.clone());
                let seq = updated.seq;
                let kind = updated.anchor.kind();
                let res = reacquire(&updated, snapshot);
                let unresolved = usize::from(matches!(res, Resolution::Unresolved(_)));
                let line = match &res {
                    Resolution::Unresolved(reason) => {
                        format!(
                            "Restored note {seq}, currently unresolved. {}",
                            reason.spoken()
                        )
                    }
                    Resolution::Attached { .. } => format!("Restored note {seq}."),
                };
                self.push_undo(UndoEntry::Updated { previous });
                Outcome::ok(
                    NoteEvent {
                        action: NoteAction::Restored,
                        note_id: Some(updated.id.clone()),
                        seq: Some(seq),
                        anchor_kind: Some(kind),
                        count: 1,
                        unresolved,
                    },
                    line,
                )
            }
        }
    }

    fn edit(&mut self, target: &NoteRef, new_text: String, now: Option<DateTime<Utc>>) -> Outcome {
        let previous = match self.resolve_ref(target) {
            Ok(n) => n,
            Err(msg) => return Outcome::rejected(msg, 0),
        };
        let patch = DesktopNotePatch {
            text: Some(new_text),
            ..Default::default()
        };
        let updated = match self.store.update_desktop_note(&previous.id, &patch, now) {
            Ok(Some(u)) => u,
            _ => return Outcome::rejected("I couldn't update that note.", 0),
        };
        self.last_note_id = Some(updated.id.clone());
        let seq = updated.seq;
        let kind = updated.anchor.kind();
        self.push_undo(UndoEntry::Updated { previous });
        Outcome::ok(
            NoteEvent {
                action: NoteAction::Edited,
                note_id: Some(updated.id.clone()),
                seq: Some(seq),
                anchor_kind: Some(kind),
                count: 1,
                unresolved: 0,
            },
            format!("Updated note {seq}."),
        )
    }

    fn undo(&mut self, now: Option<DateTime<Utc>>) -> Outcome {
        let Some(entry) = self.undo.pop() else {
            return Outcome::rejected("There is no note change to undo.", 0);
        };
        match entry {
            UndoEntry::Created { id, seq } => {
                let kind = self
                    .store
                    .delete_desktop_note(&id)
                    .ok()
                    .flatten()
                    .map(|n| n.anchor.kind());
                if self.last_note_id.as_deref() == Some(id.as_str()) {
                    self.last_note_id = None;
                }
                Outcome::ok(
                    NoteEvent {
                        action: NoteAction::Undone,
                        note_id: Some(id),
                        seq: Some(seq),
                        anchor_kind: kind,
                        count: 1,
                        unresolved: 0,
                    },
                    format!("Undid pinning note {seq}."),
                )
            }
            UndoEntry::Updated { previous } => {
                let patch = DesktopNotePatch {
                    name: Some(previous.name.clone()),
                    text: Some(previous.text.clone()),
                    description: Some(previous.description.clone()),
                    anchor: Some(previous.anchor.clone()),
                    appearance: Some(previous.appearance.clone()),
                    hidden: Some(previous.hidden),
                };
                if self
                    .store
                    .update_desktop_note(&previous.id, &patch, now)
                    .ok()
                    .flatten()
                    .is_none()
                {
                    return Outcome::rejected("I couldn't undo that note change.", 0);
                }
                self.last_note_id = Some(previous.id.clone());
                Outcome::ok(
                    NoteEvent {
                        action: NoteAction::Undone,
                        note_id: Some(previous.id.clone()),
                        seq: Some(previous.seq),
                        anchor_kind: Some(previous.anchor.kind()),
                        count: 1,
                        unresolved: 0,
                    },
                    format!("Undid the last change to note {}.", previous.seq),
                )
            }
            UndoEntry::Removed { previous } => {
                if self.store.restore_desktop_note(&previous).is_err() {
                    return Outcome::rejected("I couldn't restore the removed note.", 0);
                }
                self.last_note_id = Some(previous.id.clone());
                Outcome::ok(
                    NoteEvent {
                        action: NoteAction::Undone,
                        note_id: Some(previous.id.clone()),
                        seq: Some(previous.seq),
                        anchor_kind: Some(previous.anchor.kind()),
                        count: 1,
                        unresolved: 0,
                    },
                    format!("Restored removed note {}.", previous.seq),
                )
            }
            UndoEntry::BulkHidden {
                ids,
                previous_hidden,
            } => {
                let patch = DesktopNotePatch {
                    hidden: Some(previous_hidden),
                    ..Default::default()
                };
                let mut restored = 0usize;
                for id in &ids {
                    if self
                        .store
                        .update_desktop_note(id, &patch, now)
                        .ok()
                        .flatten()
                        .is_some()
                    {
                        restored += 1;
                    }
                }
                Outcome::ok(
                    NoteEvent {
                        action: NoteAction::Undone,
                        note_id: None,
                        seq: None,
                        anchor_kind: None,
                        count: restored,
                        unresolved: 0,
                    },
                    format!(
                        "Undid visibility change for {restored} {}.",
                        if restored == 1 { "note" } else { "notes" }
                    ),
                )
            }
        }
    }

    fn remove(&mut self, target: &NoteRef) -> Outcome {
        let note = match self.resolve_ref(target) {
            Ok(n) => n,
            Err(msg) => return Outcome::rejected(msg, 0),
        };
        let removed = match self.store.delete_desktop_note(&note.id) {
            Ok(Some(r)) => r,
            _ => return Outcome::rejected("I couldn't remove that note.", 0),
        };
        if self.last_note_id.as_deref() == Some(removed.id.as_str()) {
            self.last_note_id = None;
        }
        let id = removed.id.clone();
        let seq = removed.seq;
        let kind = removed.anchor.kind();
        self.push_undo(UndoEntry::Removed { previous: removed });
        Outcome::ok(
            NoteEvent {
                action: NoteAction::Removed,
                note_id: Some(id),
                seq: Some(seq),
                anchor_kind: Some(kind),
                count: 1,
                unresolved: 0,
            },
            format!("Removed note {seq}. Say undo note to restore it."),
        )
    }
}

fn spoken_label(note: &DesktopNote) -> String {
    let default_name = format!("Note {}", note.seq);
    if note.name.eq_ignore_ascii_case(&default_name) {
        default_name
    } else {
        format!("Note {}, {}", note.seq, note.name)
    }
}

fn anchor_phrase(kind: AnchorKind) -> &'static str {
    match kind {
        AnchorKind::DocumentRange => "to the document text",
        AnchorKind::SemanticControl => "to the control",
        AnchorKind::WindowRegion => "to the window region",
        AnchorKind::WorkspaceLocation => "to the workspace",
    }
}

fn spoken_status(hidden: bool, res: &Resolution) -> String {
    if hidden {
        return "hidden".into();
    }
    match res {
        Resolution::Attached {
            visibility: Visibility::Visible { .. },
            ..
        } => "attached".into(),
        Resolution::Attached {
            visibility: Visibility::Offscreen,
            ..
        } => "attached, scrolled out of view".into(),
        Resolution::Attached {
            visibility: Visibility::Obscured,
            ..
        } => "attached, window hidden".into(),
        Resolution::Attached {
            visibility: Visibility::OtherWorkspace { workspace },
            ..
        } => format!("attached, workspace {}", workspace.saturating_add(1)),
        Resolution::Attached {
            visibility: Visibility::GeometryUnavailable,
            ..
        } => "attached".into(),
        Resolution::Unresolved(reason) => format!("unresolved: {}", reason.spoken()),
    }
}
