//! The one unsent draft (docs/design/ghost-voice-refactor.md, Draft): held here, in the tray's
//! process, in memory only, so it outlives the window that edits it. A finished note (the
//! `draft` scene of a dictation, ADR 0077) is added to it exactly once, as its event arrives on
//! the shell's own `/events` connection (`receive`), whether or not any window is open; a
//! preview never is. The windows that edit it (the main window's message box and the compact
//! editor, `EDITORS`) read it and write it through `draft_get` and `draft_set`; every other
//! window, the floating process, the daemon, a notification, a label and a log line never see
//! its words. Quit loses it.
//!
//! Every write names the revision it was made from. A note that arrived after that revision is
//! added again to the text being written, so an edit in flight never drops one; a write made
//! from before another editor's write loses to it and is told the current draft. Copy and
//! Discard are the operator's only, never while a dictation records, and an editor's Copy or
//! Discard names the revision it showed: anything that came after it refuses the Discard, so a
//! note that lands as the operator clicks is never thrown away unseen. The tray's Discard draft…
//! opens the editor to ask; nothing discards words the operator can't see.

use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

/// The windows that may hold the draft's words.
pub const EDITORS: [&str; 2] = ["main", EDITOR];
/// The compact editor's window.
pub const EDITOR: &str = "draft";
/// The most a draft holds, in bytes.
pub const MAX_BYTES: usize = 256 * 1024;
/// The notes kept for writes in flight; a write from before the oldest loses to the draft.
const NOTES_KEPT: usize = 32;
/// The longest page id an editor may name itself by.
const PAGE_MAX: usize = 64;

/// The draft as an editor sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub text: String,
    pub revision: u64,
    /// A dictation is recording: its note may land any moment, so Copy and Discard wait.
    pub recording: bool,
}

/// What is said of a change to every window: never the words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Changed {
    pub revision: u64,
    pub has_text: bool,
    pub recording: bool,
}

impl Changed {
    /// Copy and Discard may be offered: there are words, and no note is on its way.
    pub fn usable(&self) -> bool {
        self.has_text && !self.recording
    }
}

/// Why a Copy or a Discard did nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Refused {
    /// The draft is not the one the operator looked at: a note or another write came first.
    Changed,
    /// A dictation is recording.
    Recording,
    /// Nothing to copy or discard.
    Empty,
}

/// The answer to an editor's Copy or Discard: the draft afterwards, and why nothing was done
/// if nothing was.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Act {
    pub draft: Snapshot,
    pub refused: Option<Refused>,
}

#[derive(Default, Debug)]
struct Draft {
    text: String,
    revision: u64,
    /// The revision of the last write.
    written: u64,
    /// The page that made the last write, and the revision it made it from. That page's next
    /// write from no earlier is the same editor going on (sent before the answer to the last
    /// one arrived, or as the page went away), not a stale one: no other window wrote since.
    writer: Option<(String, u64)>,
    /// Notes not yet behind every write that may still be taken, by the revision each made.
    notes: Vec<(u64, String)>,
    /// Revisions before this one have notes no longer kept.
    forgot_before: u64,
    recording: bool,
}

/// A finished note added to what was there, as the message box adds one: after a space unless
/// the draft is empty or already ends in whitespace.
pub fn box_text(base: &str, words: &str) -> String {
    if base.trim().is_empty() {
        return words.to_owned();
    }
    if base.ends_with(char::is_whitespace) {
        format!("{base}{words}")
    } else {
        format!("{base} {words}")
    }
}

fn fit(mut s: String) -> String {
    if s.len() > MAX_BYTES {
        let mut end = MAX_BYTES;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
    s
}

/// The scenes in which a dictation is still recording or writing its words down.
pub fn dictating(scene: &str) -> bool {
    matches!(scene, "starting" | "listening" | "writing")
}

fn page_id(page: Option<&str>) -> Option<&str> {
    page.filter(|p| {
        !p.is_empty()
            && p.len() <= PAGE_MAX
            && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

impl Draft {
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            revision: self.revision,
            recording: self.recording,
        }
    }

    fn changed(&self) -> Changed {
        Changed {
            revision: self.revision,
            has_text: !self.text.trim().is_empty(),
            recording: self.recording,
        }
    }

    fn note(&mut self, words: &str) -> Changed {
        self.text = fit(box_text(&self.text, words));
        self.revision += 1;
        self.notes.push((self.revision, words.to_owned()));
        if self.notes.len() > NOTES_KEPT {
            let (r, _) = self.notes.remove(0);
            self.forgot_before = r + 1;
        }
        self.changed()
    }

    /// Whether a write made from `base` by `page` may stand.
    fn current(&self, base: u64, page: Option<&str>) -> bool {
        if base > self.revision || base < self.forgot_before {
            return false;
        }
        if base >= self.written {
            return true;
        }
        // From before the last write: only the page that made it, going on from no earlier.
        matches!((&self.writer, page), (Some((w, from)), Some(p)) if w == p && base >= *from)
    }

    /// An editor's text, made from `base`. `None` when it changed nothing.
    fn set(&mut self, text: String, base: u64, page: Option<&str>) -> Option<Changed> {
        // From before another write, from the future, or from before a note no longer kept:
        // the draft stands and the editor is told it.
        if !self.current(base, page) {
            return None;
        }
        let mut next = text;
        for (_, words) in self.notes.iter().filter(|(r, _)| *r > base) {
            next = box_text(&next, words);
        }
        let next = fit(next);
        // A write that changes nothing keeps every note: a later write from the same base
        // (another window's, or this one's next) must still get them.
        if next == self.text {
            return None;
        }
        self.text = next;
        self.revision += 1;
        self.written = self.revision;
        self.writer = page.map(|p| (p.to_owned(), base));
        // Every write still taken is from `base` or later, and has these.
        self.notes.retain(|(r, _)| *r > base);
        Some(self.changed())
    }

    /// The operator's Discard of the draft they looked at, at `base`. Refused when anything
    /// came after it, so a note that arrived as they clicked is never lost with the rest.
    fn discard(&mut self, base: u64) -> Result<Changed, Refused> {
        if self.recording {
            return Err(Refused::Recording);
        }
        if base != self.revision {
            return Err(Refused::Changed);
        }
        if self.text.trim().is_empty() {
            return Err(Refused::Empty);
        }
        self.text.clear();
        self.revision += 1;
        self.written = self.revision;
        // Nothing written from before a Discard comes back, not even by the page that made it.
        self.writer = None;
        self.notes.clear();
        Ok(self.changed())
    }

    /// The words to copy: all of them, from the tray (`None`), or the ones the editor shows,
    /// at `base`.
    fn to_copy(&self, base: Option<u64>) -> Result<String, Refused> {
        if self.recording {
            return Err(Refused::Recording);
        }
        if base.is_some_and(|b| b != self.revision) {
            return Err(Refused::Changed);
        }
        if self.text.trim().is_empty() {
            return Err(Refused::Empty);
        }
        Ok(self.text.clone())
    }

    fn set_recording(&mut self, on: bool) -> Option<Changed> {
        (self.recording != on).then(|| {
            self.recording = on;
            self.changed()
        })
    }
}

/// The shell's draft. Managed only in the main process: its presence is what makes the
/// shell's `/events` connection the composer's (`X-Ghost-Composer`).
#[derive(Default)]
pub struct Drafts(Mutex<Draft>);

impl Drafts {
    fn lock(&self) -> std::sync::MutexGuard<'_, Draft> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn snapshot(&self) -> Snapshot {
        self.lock().snapshot()
    }

    #[cfg(test)]
    fn changed(&self) -> Changed {
        self.lock().changed()
    }

    /// A finished note, once.
    pub fn note(&self, words: &str) -> Changed {
        self.lock().note(words)
    }

    /// An editor's write: the draft afterwards, and what changed if anything did.
    pub fn set(&self, text: String, base: u64, page: Option<&str>) -> (Snapshot, Option<Changed>) {
        let mut d = self.lock();
        let changed = d.set(text, base, page_id(page));
        (d.snapshot(), changed)
    }

    /// The operator's Discard, of the draft at `base`.
    pub fn discard(&self, base: u64) -> (Act, Option<Changed>) {
        let mut d = self.lock();
        let r = d.discard(base);
        let act = Act {
            draft: d.snapshot(),
            refused: r.err(),
        };
        (act, r.ok())
    }

    /// The words a Copy takes, if it may.
    pub fn to_copy(&self, base: Option<u64>) -> Result<String, Refused> {
        self.lock().to_copy(base)
    }

    /// A dictation began or ended: the change, when it is one.
    pub fn recording(&self, on: bool) -> Option<Changed> {
        self.lock().set_recording(on)
    }
}

/// A message from `/events`: when it is a dictation's finished note (`draft`), or a finished
/// dictation flagged `copy_to_clipboard: true` (`typed`/`clipboard`), its words are taken out
/// (`text: null`) and returned beside it. Anything else passes as it is. Previews (`starting`,
/// `listening`, `writing`) and an end that was let go (`stopped`, `nothing_heard`) are never a
/// note or clipboard payload, whatever words they carry.
#[cfg(test)]
pub fn take_note(payload: &str) -> (String, Option<String>) {
    let (sanitized, note, _) = take_finished(payload);
    (sanitized, note)
}

fn take_finished(payload: &str) -> (String, Option<String>, Option<String>) {
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(payload) else {
        return (payload.to_owned(), None, None);
    };
    if v.get("type").and_then(|t| t.as_str()) != Some("dictation") {
        return (payload.to_owned(), None, None);
    }
    let scene = v["dictation"]["scene"].as_str().unwrap_or_default();
    let copy = v["dictation"]["copy_to_clipboard"]
        .as_bool()
        .unwrap_or(false);
    let is_draft = scene == "draft";
    let is_finished_copy = copy && matches!(scene, "draft" | "typed" | "clipboard");
    if !is_draft && !is_finished_copy {
        return (payload.to_owned(), None, None);
    }
    let words = v["dictation"]["text"].take();
    let words = words
        .as_str()
        .filter(|w| !w.trim().is_empty())
        .map(str::to_owned);
    if is_finished_copy {
        v["dictation"]["copy_to_clipboard"] = serde_json::Value::Bool(false);
    }
    let note = if is_draft { words.clone() } else { None };
    let clipboard = if is_finished_copy { words } else { None };
    (v.to_string(), note, clipboard)
}

/// One message from `/events`, as the shell takes it in.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Received {
    /// What every window is sent: never a finished note's words.
    pub payload: String,
    /// The draft's changes, in order.
    pub changes: Vec<Changed>,
    /// Finished dictation text to copy to the desktop clipboard on the main thread.
    pub clipboard: Option<String>,
}

/// What the shell does with a message from `/events` before any window sees it: in the
/// composer's process (`drafts` held) a finished note goes into the draft, once, and a
/// dictation's scene says whether one is recording. When `copy_to_clipboard` is set on a
/// finished dictation, the text is returned in `Received::clipboard` so the shell copies it
/// on the main thread. No window, loaded or not, takes part.
pub fn receive(drafts: Option<&Drafts>, message: &str) -> Received {
    let Some(drafts) = drafts else {
        return Received {
            payload: message.to_owned(),
            changes: Vec::new(),
            clipboard: None,
        };
    };
    let (payload, note, clipboard) = take_finished(message);
    let mut changes = Vec::new();
    if let Some(words) = note {
        changes.push(drafts.note(&words));
    }
    if let Some(scene) = dictation_scene(&payload) {
        changes.extend(drafts.recording(dictating(&scene)));
    }
    Received {
        payload,
        changes,
        clipboard,
    }
}

fn dictation_scene(payload: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(payload).ok()?;
    if v.get("type").and_then(|t| t.as_str()) != Some("dictation") {
        return None;
    }
    Some(
        v["dictation"]["scene"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    )
}

/// A change: every window is told the revision (no words), and the tray's items follow.
pub fn tell(app: &AppHandle, c: Changed) {
    let _ = app.emit("ghost://draft", c);
    crate::tray::show_draft(app, c);
}

/// The connection to the daemon closed: no dictation is recording any more.
pub fn connection_closed(app: &AppHandle) {
    if let Some(c) = app.try_state::<Drafts>().and_then(|d| d.recording(false)) {
        tell(app, c);
    }
}

fn may_edit(window: &WebviewWindow) -> Result<(), String> {
    if EDITORS.contains(&window.label()) {
        Ok(())
    } else {
        Err("This window doesn't hold the draft.".into())
    }
}

/// The draft, for an editor.
#[tauri::command]
pub fn draft_get(window: WebviewWindow, drafts: State<'_, Drafts>) -> Result<Snapshot, String> {
    may_edit(&window)?;
    Ok(drafts.snapshot())
}

/// An editor's text, made from `base` by the page `page`; answers the draft afterwards.
#[tauri::command]
pub fn draft_set(
    app: AppHandle,
    window: WebviewWindow,
    drafts: State<'_, Drafts>,
    text: String,
    base: u64,
    page: Option<String>,
) -> Result<Snapshot, String> {
    may_edit(&window)?;
    if text.len() > MAX_BYTES {
        return Err("The draft is too long.".into());
    }
    let (snap, changed) = drafts.set(text, base, page.as_deref());
    if let Some(c) = changed {
        tell(&app, c);
    }
    Ok(snap)
}

/// The operator's Discard in an editor, of the draft it shows at `base`.
#[tauri::command]
pub fn draft_discard(
    app: AppHandle,
    window: WebviewWindow,
    drafts: State<'_, Drafts>,
    base: u64,
) -> Result<Act, String> {
    may_edit(&window)?;
    let (act, changed) = drafts.discard(base);
    if let Some(c) = changed {
        tell(&app, c);
    }
    Ok(act)
}

/// The operator's Copy in an editor, of the draft it shows at `base`. A command without
/// `async` runs on the main thread, where the clipboard's display is kept.
#[tauri::command]
pub fn draft_copy(
    window: WebviewWindow,
    drafts: State<'_, Drafts>,
    base: u64,
) -> Result<Act, String> {
    may_edit(&window)?;
    let refused = match drafts.to_copy(Some(base)) {
        Ok(text) => {
            if !set_clipboard(&text) {
                return Err("There's no display to copy to.".into());
            }
            None
        }
        Err(r) => Some(r),
    };
    Ok(Act {
        draft: drafts.snapshot(),
        refused,
    })
}

/// Copy arbitrary non-empty text (e.g., a History entry) from an editor window to the
/// Wayland/XWayland clipboard on the main thread.
#[tauri::command]
pub fn clipboard_copy(window: WebviewWindow, text: String) -> Result<(), String> {
    may_edit(&window)?;
    if text.trim().is_empty() {
        return Err("Nothing to copy.".into());
    }
    if text.len() > MAX_BYTES {
        return Err("The text is too long to copy.".into());
    }
    if !set_clipboard(&text) {
        return Err("There's no display to copy to.".into());
    }
    Ok(())
}

/// Write finished dictation text to the clipboard on the main thread (guarded against empty
/// strings and oversized payloads).
pub fn write_clipboard(text: &str) {
    if text.trim().is_empty() || text.len() > MAX_BYTES {
        return;
    }
    if !set_clipboard(text) {
        eprintln!("ghost: dictation: no display to copy to");
    }
}

/// The compact editor's window may use the bridge's events and the commands above.
pub fn capability(app: &AppHandle) -> tauri::Result<()> {
    app.add_capability(
        tauri::ipc::CapabilityBuilder::new(EDITOR)
            .window(EDITOR)
            .permission("core:default")
            .permission("core:event:default"),
    )
}

/// What the editor is opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    Edit,
    /// The tray's Discard draft…: the editor shows the words and asks before discarding them.
    AskDiscard,
}

/// The editor's address: the draft surface, and the question it opens with.
pub fn editor_url(open: Open) -> &'static str {
    match open {
        Open::Edit => "index.html?surface=draft",
        Open::AskDiscard => "index.html?surface=draft&ask=discard",
    }
}

/// The tray's Edit draft and Discard draft: the compact editor, opened or brought forward.
/// Closing it hides it (`lib.rs`), so an edit on its way is still written.
pub fn open_editor(app: &AppHandle, open: Open) {
    if let Some(w) = app.get_webview_window(EDITOR) {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        let _ = app.emit_to(
            EDITOR,
            "ghost://draft-open",
            if open == Open::AskDiscard {
                "discard"
            } else {
                "edit"
            },
        );
        return;
    }
    let built = tauri::WebviewWindowBuilder::new(
        app,
        EDITOR,
        tauri::WebviewUrl::App(editor_url(open).into()),
    )
    .title("Ghost draft")
    .inner_size(440.0, 300.0)
    .min_inner_size(320.0, 200.0)
    .resizable(true)
    .build();
    if let Err(e) = built {
        eprintln!("ghost: draft editor: couldn't open: {e}");
    }
}

/// The tray's Copy draft: onto the clipboard, on request only, never while a dictation records.
/// Runs on the main thread (the tray's events arrive there).
pub fn copy(app: &AppHandle) {
    let Some(d) = app.try_state::<Drafts>() else {
        return;
    };
    let Ok(text) = d.to_copy(None) else {
        return;
    };
    if !set_clipboard(&text) {
        eprintln!("ghost: draft: no display to copy to");
    }
}

/// Under Wayland a selection needs an input event the tray's menu never gives this process, so
/// the copy goes through XWayland's display, as the daemon's clipboard does; GTK answers pastes
/// from its own loop for as long as Ghost runs.
#[cfg(target_os = "linux")]
fn set_clipboard(text: &str) -> bool {
    clipboard::set(text)
}

#[cfg(not(target_os = "linux"))]
fn set_clipboard(_text: &str) -> bool {
    false
}

#[cfg(target_os = "linux")]
mod clipboard {
    use gtk::prelude::*;
    use std::cell::RefCell;

    thread_local! {
        /// XWayland's display, opened once and kept so the selection stays Ghost's.
        static X11: RefCell<Option<gtk::gdk::Display>> = const { RefCell::new(None) };
    }

    fn display() -> Option<gtk::gdk::Display> {
        let default = gtk::gdk::Display::default()?;
        if !default.type_().name().contains("Wayland") {
            return Some(default);
        }
        let name = std::env::var("DISPLAY").ok().filter(|d| !d.is_empty());
        let Some(name) = name else {
            return Some(default);
        };
        X11.with(|x| {
            let mut x = x.borrow_mut();
            if x.is_none() {
                *x = gtk::gdk::Display::open(&name);
            }
            Some(x.clone().unwrap_or(default))
        })
    }

    pub fn set(text: &str) -> bool {
        let Some(d) = display() else {
            return false;
        };
        gtk::Clipboard::for_display(&d, &gtk::gdk::SELECTION_CLIPBOARD).set_text(text);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: Option<&str> = Some("page-a");

    fn dictation(scene: &str, text: Option<&str>) -> String {
        serde_json::json!({ "type": "dictation", "dictation": {
            "scene": scene, "key": true, "level": null, "text": text, "into": "ghost",
            "seconds": 1.0, "limit_secs": 600.0, "sentence": null,
        }})
        .to_string()
    }

    #[test]
    fn only_a_finished_note_is_taken_and_its_words_leave_the_event() {
        for scene in [
            "starting",
            "listening",
            "writing",
            "stopped",
            "nothing_heard",
            "typed",
            "clipboard",
        ] {
            let p = dictation(scene, Some("Preview words"));
            assert_eq!(take_note(&p), (p.clone(), None), "{scene}");
        }
        let (rest, words) = take_note(&dictation("draft", Some("Ship it Friday.")));
        assert_eq!(words.as_deref(), Some("Ship it Friday."));
        assert!(!rest.contains("Ship it"), "{rest}");
        let v: serde_json::Value = serde_json::from_str(&rest).unwrap();
        assert!(v["dictation"]["text"].is_null());
        assert_eq!(v["dictation"]["scene"], "draft");
        // An empty end, or one with no words, is no note.
        assert_eq!(take_note(&dictation("draft", None)).1, None);
        assert_eq!(take_note(&dictation("draft", Some("  "))).1, None);
        // Anything else is passed as it came.
        let status = r#"{"type":"status","status":{"phase":"passive"}}"#;
        assert_eq!(take_note(status), (status.to_owned(), None));
        assert_eq!(take_note("not json"), ("not json".to_owned(), None));
    }

    #[test]
    fn each_note_is_added_once_after_what_was_there() {
        let d = Drafts::default();
        assert!(!d.changed().has_text);
        assert_eq!(
            d.note("Hello there."),
            Changed {
                revision: 1,
                has_text: true,
                recording: false,
            }
        );
        d.note("See you Thursday.");
        assert_eq!(d.snapshot().text, "Hello there. See you Thursday.");
        assert_eq!(box_text("Dear Dana,\n", "hi"), "Dear Dana,\nhi");
        assert_eq!(box_text("  ", "hi"), "hi");
    }

    #[test]
    fn an_edit_or_an_emptying_send_made_before_a_note_keeps_the_note() {
        let d = Drafts::default();
        d.note("One.");
        let base = d.snapshot().revision;
        // The note arrives while the editor's write is on its way.
        d.note("Two.");
        let (snap, changed) = d.set("One, edited.".into(), base, PAGE);
        assert_eq!(snap.text, "One, edited. Two.");
        assert!(changed.is_some());
        // Sent from the draft just answered: nothing is added twice.
        let (snap, _) = d.set("One, edited. Two!".into(), snap.revision, PAGE);
        assert_eq!(snap.text, "One, edited. Two!");

        // A send that empties the draft keeps a note that raced it.
        let d = Drafts::default();
        d.note("Send this.");
        let base = d.snapshot().revision;
        d.note("Keep this.");
        let (snap, _) = d.set(String::new(), base, PAGE);
        assert_eq!(snap.text, "Keep this.");
    }

    #[test]
    fn a_write_that_changes_nothing_keeps_the_notes_for_the_next_write_from_its_base() {
        // The old rule cleared the notes before seeing that nothing changed: a second editor's
        // write from the same base then lost the note.
        let d = Drafts::default();
        d.note("One.");
        let base = d.snapshot().revision;
        d.note("Two.");
        // The main window's box writes back what it had: with the note, that is the draft.
        let (snap, changed) = d.set("One.".into(), base, Some("box"));
        assert_eq!((snap.text.as_str(), changed), ("One. Two.", None));
        // The editor, from the same base, writes its edit: the note is still added.
        let (snap, changed) = d.set("One, edited.".into(), base, Some("editor"));
        assert_eq!(snap.text, "One, edited. Two.");
        assert!(changed.is_some());
    }

    #[test]
    fn a_write_from_before_another_write_loses_and_is_told_the_draft() {
        let d = Drafts::default();
        let (a, _) = d.set("From the box.".into(), 0, Some("box"));
        let (b, changed) = d.set("From the editor, stale.".into(), 0, Some("editor"));
        assert_eq!(changed, None);
        assert_eq!(b, a);
        // Without a page, too.
        assert_eq!(d.set("anon".into(), 0, None).1, None);
        // From the future, too.
        assert_eq!(d.set("x".into(), 99, Some("box")).1, None);
        assert_eq!(d.snapshot().text, "From the box.");
    }

    #[test]
    fn the_same_page_going_on_from_its_last_base_is_not_stale() {
        // The editor sent "Dear" from 1, then, before the answer came (or as the page went
        // away), "Dear Dana" from 1 as well; a note came between.
        let d = Drafts::default();
        d.note("Hi.");
        d.set("Hi. Dear".into(), 1, PAGE);
        d.note("Later.");
        let (snap, changed) = d.set("Hi. Dear Dana".into(), 1, PAGE);
        assert!(changed.is_some());
        assert_eq!(snap.text, "Hi. Dear Dana Later.");
        // Another page from that base is stale; so is the same page from before its base.
        assert_eq!(d.set("x".into(), 1, Some("page-b")).1, None);
        assert_eq!(d.set("x".into(), 0, PAGE).1, None);
        // An id that isn't one is no page.
        assert_eq!(d.set("x".into(), 1, Some("page a!")).1, None);
        assert_eq!(d.snapshot().text, "Hi. Dear Dana Later.");
    }

    #[test]
    fn discard_takes_only_the_draft_the_operator_saw() {
        let d = Drafts::default();
        assert_eq!(d.discard(0).0.refused, Some(Refused::Empty));
        d.note("Seen.");
        let seen = d.snapshot().revision;
        // A note lands as the operator clicks Discard: nothing is discarded.
        d.note("Arrived as they clicked.");
        let (act, changed) = d.discard(seen);
        assert_eq!((act.refused, changed), (Some(Refused::Changed), None));
        assert_eq!(act.draft.text, "Seen. Arrived as they clicked.");
        // Looked at again, it goes.
        let (act, changed) = d.discard(act.draft.revision);
        assert_eq!(act.refused, None);
        assert_eq!(act.draft.text, "");
        assert_eq!(
            changed.map(|c| (c.has_text, c.revision)),
            Some((false, act.draft.revision))
        );
        // A write from before the Discard never brings the words back, the discarding page's
        // own included.
        assert_eq!(d.set("Seen.".into(), seen, PAGE).1, None);
        assert_eq!(d.set("Seen.".into(), seen + 1, PAGE).1, None);
        assert_eq!(d.snapshot().text, "");
        // The next note starts a new draft.
        d.note("Fresh.");
        assert_eq!(d.snapshot().text, "Fresh.");
    }

    #[test]
    fn copy_and_discard_wait_while_a_dictation_records() {
        let d = Drafts::default();
        d.note("Words.");
        let c = d.recording(true).expect("a change");
        assert!(c.has_text && c.recording && !c.usable());
        // Said again: no change.
        assert_eq!(d.recording(true), None);
        let rev = d.snapshot().revision;
        assert_eq!(d.discard(rev).0.refused, Some(Refused::Recording));
        assert_eq!(d.to_copy(None), Err(Refused::Recording));
        assert_eq!(d.to_copy(Some(rev)), Err(Refused::Recording));
        // An edit still goes in while one records.
        assert!(d.set("Words, edited.".into(), rev, PAGE).1.is_some());
        let c = d.recording(false).expect("a change");
        assert!(c.usable());
        let rev = d.snapshot().revision;
        assert_eq!(d.to_copy(Some(rev)).as_deref(), Ok("Words, edited."));
        assert_eq!(d.to_copy(Some(rev - 1)), Err(Refused::Changed));
        assert_eq!(d.to_copy(None).as_deref(), Ok("Words, edited."));
        // Nothing to copy.
        let empty = Drafts::default();
        assert_eq!(empty.to_copy(None), Err(Refused::Empty));
    }

    #[test]
    fn the_draft_is_bounded_and_a_write_older_than_the_notes_kept_loses() {
        let d = Drafts::default();
        d.note(&"é".repeat(MAX_BYTES));
        let t = d.snapshot().text;
        assert!(t.len() <= MAX_BYTES && t.is_char_boundary(t.len()));

        let d = Drafts::default();
        for i in 0..=NOTES_KEPT {
            d.note(&format!("n{i}"));
        }
        let before = d.snapshot();
        assert_eq!(d.set("stale".into(), 0, PAGE).1, None);
        assert_eq!(d.snapshot(), before);
        // A write from now is fine.
        assert!(d.set("fresh".into(), before.revision, PAGE).1.is_some());
    }

    #[test]
    fn the_shell_takes_a_note_in_with_no_window_and_says_when_one_records() {
        let d = Drafts::default();
        let r = receive(Some(&d), &dictation("starting", None));
        assert_eq!(r.changes.len(), 1);
        assert!(r.changes[0].recording);
        let r = receive(Some(&d), &dictation("listening", Some("Ship it")));
        assert!(r.changes.is_empty(), "no change while it goes on");
        assert!(r.payload.contains("Ship it"), "a preview passes as it came");
        let r = receive(Some(&d), &dictation("draft", Some("Ship it Friday.")));
        assert!(!r.payload.contains("Ship it"), "{}", r.payload);
        assert_eq!(r.changes.len(), 2);
        assert!(r.changes[0].has_text && r.changes[0].recording);
        assert!(r.changes[1].usable());
        assert_eq!(d.snapshot().text, "Ship it Friday.");
        // The floating process holds no draft and passes everything on.
        let p = dictation("draft", Some("Theirs."));
        assert_eq!(receive(None, &p).payload, p);
    }

    #[test]
    fn the_tray_opens_the_editor_to_ask_before_a_discard() {
        assert_eq!(editor_url(Open::Edit), "index.html?surface=draft");
        assert!(editor_url(Open::AskDiscard).contains("ask=discard"));
    }

    #[test]
    fn copy_to_clipboard_flag_extracts_words_for_finished_scenes_only() {
        let with_copy = |scene: &str, text: Option<&str>, copy: bool| {
            serde_json::json!({ "type": "dictation", "dictation": {
                "scene": scene, "key": true, "level": null, "text": text, "into": "cursor",
                "seconds": 1.0, "limit_secs": 600.0, "sentence": null,
                "copy_to_clipboard": copy,
            }})
            .to_string()
        };

        // Draft with copy_to_clipboard=true: populates Drafts AND returns clipboard text,
        // stripping text + copy_to_clipboard from the forwarded payload.
        let d = Drafts::default();
        let r = receive(Some(&d), &with_copy("draft", Some("Paste me."), true));
        assert_eq!(d.snapshot().text, "Paste me.");
        assert_eq!(r.clipboard.as_deref(), Some("Paste me."));
        assert!(!r.payload.contains("Paste me."));
        let v: serde_json::Value = serde_json::from_str(&r.payload).unwrap();
        assert_eq!(v["dictation"]["copy_to_clipboard"], false);

        // Typed with copy_to_clipboard=true (ClipboardMode::Always): does NOT modify Drafts,
        // returns clipboard text, and strips text from payload.
        let d2 = Drafts::default();
        let r = receive(Some(&d2), &with_copy("typed", Some("Typed text."), true));
        assert_eq!(d2.snapshot().text, "");
        assert_eq!(r.clipboard.as_deref(), Some("Typed text."));
        assert!(!r.payload.contains("Typed text."));

        // Stopped/listening/empty never copy to clipboard.
        let d3 = Drafts::default();
        for payload in [
            with_copy("stopped", Some("Refused secret"), true),
            with_copy("listening", Some("Partial words"), true),
            with_copy("draft", Some("   "), true),
            with_copy("draft", Some("No copy"), false),
        ] {
            let r = receive(Some(&d3), &payload);
            assert!(r.clipboard.is_none(), "{payload}");
        }
    }

    #[test]
    fn the_words_reach_no_log_line_or_label() {
        // Ghost's rules: the draft is never logged, put in a label or a notification.
        let src = include_str!("draft.rs");
        let code = src.split("#[cfg(test)]\nmod tests").next().unwrap();
        for line in code
            .lines()
            .filter(|l| l.contains("eprintln!") || l.contains("println!"))
        {
            assert!(!line.contains("text") && !line.contains("words"), "{line}");
        }
        assert!(!code.contains("notify"));
        // What every window is told carries no words.
        let told = serde_json::to_value(Changed {
            revision: 3,
            has_text: true,
            recording: false,
        })
        .unwrap();
        assert_eq!(told.as_object().unwrap().len(), 3);
        assert!(told.as_object().unwrap().values().all(|v| !v.is_string()));
    }
}
