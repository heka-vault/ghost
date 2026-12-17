//! A named shortcut to one window (`seat::Request::Keys`): the window
//! resolved and brought forward on the model, the keys as this kind of
//! application spells them (`world::keys_for`), sent as one compositor
//! operation to its keyboard destination only, and the effect judged on the
//! model where the model can see it.
use super::*;

use crate::desktop::world::{self, Chord, Desktop};
use seat::WindowTarget;

/// How long a shortcut's visible effect (a title, a dialog, a window
/// gone) may take.
const SHORTCUT: Duration = Duration::from_millis(1500);

/// What the model shows after a shortcut.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
    /// Done, as far as the model can tell.
    Done,
    /// A new window of the same application took focus: a dialog.
    Dialog(u64),
    /// Close shut the document but the application kept its window open,
    /// empty: the title is now only the application's own name.
    Emptied,
    /// Nothing the model can see yet.
    Nothing,
}

/// A title that says its document has unsaved changes: GTK and libadwaita
/// editors put a mark before or after the name.
pub(super) fn modified(title: &str) -> bool {
    let t = title.trim();
    t.starts_with(['*', '•', '●']) || t.ends_with(['*', '•', '●']) || t.contains(" • ")
}

/// A title of a document that was never saved ("Untitled Document 1",
/// "New Document", "Unsaved Document 2"), mark or not.
pub(super) fn untitled(title: &str) -> bool {
    let t = title
        .trim()
        .trim_matches(['*', '•', '●', ' '])
        .to_lowercase();
    ["untitled", "new document", "unsaved"]
        .iter()
        .any(|p| t.starts_with(p))
        || t.contains("(draft)")
}

/// A window whose title went from naming a document to naming only its
/// application ("note.txt (~/Documents) - Text Editor" to "Text Editor"):
/// the document closed and the application kept an empty window.
pub(super) fn emptied(old: &str, new: &str, app_name: Option<&str>) -> bool {
    let new = new.trim();
    if new.is_empty() || new == old.trim() {
        return false;
    }
    let suffix = [" - ", " — ", " – "]
        .iter()
        .filter_map(|sep| old.rsplit_once(sep).map(|(_, app)| app.trim()))
        .next();
    app_name.is_some_and(|n| n.trim().eq_ignore_ascii_case(new))
        || suffix.is_some_and(|a| a.eq_ignore_ascii_case(new))
}

/// The file a document window shows in its title, where the application
/// says its folder: "note.txt (~/Documents) - Text Editor" (GNOME Text
/// Editor, gedit). `~` is the person's home.
pub(super) fn file_of(title: &str, home: &std::path::Path) -> Option<std::path::PathBuf> {
    let open = title.find(" (")?;
    let close = open + title[open..].find(')')?;
    let name = title[..open]
        .trim()
        .trim_start_matches(['*', '•', '●', ' ']);
    let dir = title[open + 2..close].trim();
    if name.is_empty() || name.contains('/') || dir.is_empty() || dir.eq_ignore_ascii_case("draft")
    {
        return None;
    }
    let dir = match dir.strip_prefix('~') {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None if dir.starts_with('/') => std::path::PathBuf::from(dir),
        None => return None,
    };
    Some(dir.join(name))
}

/// The home folder of the process that owns a window: its own `HOME`, or
/// its account's home folder, or the worker's own when neither reads.
pub(super) fn home_of(pid: u32) -> Option<std::path::PathBuf> {
    let own = || std::env::var_os("HOME").map(std::path::PathBuf::from);
    if pid == 0 {
        return own();
    }
    let environ = std::fs::read(format!("/proc/{pid}/environ")).ok();
    if let Some(home) = environ.as_deref().and_then(|e| {
        e.split(|b| *b == 0)
            .find_map(|kv| kv.strip_prefix(b"HOME="))
            .filter(|h| h.starts_with(b"/"))
            .map(|h| std::path::PathBuf::from(String::from_utf8_lossy(h).into_owned()))
    }) {
        return Some(home);
    }
    let uid = std::fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("Uid:"))
                .and_then(|l| l.split_whitespace().next().map(str::to_owned))
        });
    let account = uid.and_then(|uid| {
        std::fs::read_to_string("/etc/passwd")
            .ok()?
            .lines()
            .find_map(|l| {
                let f: Vec<&str> = l.split(':').collect();
                (f.len() >= 6 && f[2] == uid && f[5].starts_with('/')).then(|| f[5].into())
            })
    });
    account.or_else(own)
}

fn written_at(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Judge a shortcut on the model. `id` is the window it was sent to.
/// `written`: the document's own file (from its title) changed on disk
/// since the shortcut was sent.
pub(super) fn effect(
    chord: Chord,
    id: u64,
    before: &Desktop,
    after: &Desktop,
    written: bool,
) -> Effect {
    let app = before
        .window(id)
        .map(|w| (w.app_id.clone(), w.desktop_id.clone()));
    let same_app = |w: &world::Win| {
        app.as_ref()
            .is_some_and(|(a, d)| w.app_id == *a || (d.is_some() && w.desktop_id == *d))
    };
    // A dialog: a new window of the same application, focused.
    let dialog = after
        .focused_window()
        .filter(|w| before.window(w.id).is_none() && same_app(w))
        .map(|w| w.id);
    let title = |d: &Desktop| d.window(id).map(|w| w.title.clone());
    match chord {
        // Save is done only when the model shows it was written: the same
        // window's unsaved mark gone, or an untitled document now named.
        // A title still marked, an unrelated update, or a document whose
        // title never shows a mark is not proof (Ghost cannot see the disk).
        Chord::Save => match (dialog, title(before), title(after)) {
            (Some(d), _, _) => Effect::Dialog(d),
            (None, Some(old), Some(new)) if modified(&old) && !modified(&new) => Effect::Done,
            (None, Some(old), Some(new))
                if untitled(&old) && !untitled(&new) && !modified(&new) =>
            {
                Effect::Done
            }
            // An editor that shows no mark in its title (GNOME Text
            // Editor): its file on disk was written.
            (None, _, Some(new)) if written && !modified(&new) => Effect::Done,
            _ => Effect::Nothing,
        },
        Chord::SaveAs | Chord::Open => match dialog {
            Some(d) => Effect::Dialog(d),
            None => Effect::Nothing,
        },
        Chord::Close => {
            let name = before
                .window(id)
                .and_then(|w| w.desktop_id.as_deref())
                .and_then(|d| before.apps.get(d))
                .map(|a| a.name.clone());
            match (dialog, title(before), title(after)) {
                (Some(d), _, _) => Effect::Dialog(d),
                (None, _, None) => Effect::Done,
                (None, Some(old), Some(new)) if emptied(&old, &new, name.as_deref()) => {
                    Effect::Emptied
                }
                (None, old, new) if new != old => Effect::Done,
                _ => Effect::Nothing,
            }
        }
        Chord::Quit => match dialog {
            Some(d) => Effect::Dialog(d),
            None if after.windows.iter().all(|w| !same_app(w)) => Effect::Done,
            None => Effect::Nothing,
        },
        Chord::New => {
            let fresh = after
                .windows
                .iter()
                .any(|w| before.window(w.id).is_none() && same_app(w));
            if fresh || title(after) != title(before) {
                Effect::Done
            } else {
                Effect::Nothing
            }
        }
        // Inside the application: delivered to its keyboard destination is
        // what the compositor can attest.
        _ => Effect::Done,
    }
}

impl Desk {
    pub(super) async fn keys(&mut self, target: WindowTarget, chord: Chord) -> Done {
        let began = now_ns();
        let Some(mut before) = self.model_now() else {
            return Done::refused(Outcome::Unavailable);
        };
        let id = match model_window(&target, &before) {
            Ok(id) => id,
            Err(reason) => return Done::because(Outcome::Refused, reason),
        };
        let Some(win) = before.window(id).cloned() else {
            return Done::because(Outcome::Refused, Reason::WindowGone);
        };
        let app = win.desktop_id.as_deref().and_then(|d| before.apps.get(d));
        let Some(keys) = world::keys_for(world::kind_of(app, &win.app_id), chord) else {
            return Done::because(Outcome::Refused, Reason::NoShortcut);
        };
        // The window first: its keyboard destination is where keys go.
        if before.focused != Some(id) {
            let op = if win.minimized {
                WindowOp::Restore
            } else {
                WindowOp::Front
            };
            let raised = self.window_op(&before, id, op, began).await;
            if raised.outcome != Outcome::Verified {
                return raised;
            }
            match self.model_now() {
                Some(now) if now.focused == Some(id) => before = now,
                _ => return Done::refused(Outcome::Changed),
            }
        }
        // Never into a protected field (a password or PIN, or a password
        // manager), except to leave it.
        let protected = before
            .field
            .is_some_and(|f| f.protected && f.window.is_none_or(|w| w == id));
        if protected && !matches!(chord, Chord::Escape | Chord::NextField) {
            return Done::because(Outcome::Refused, Reason::Protected);
        }
        let (Some(surface), Some(output)) =
            (before.keyboard, before.window(id).and_then(|w| w.output))
        else {
            return Done::because(Outcome::Refused, Reason::NoFocusedWindow);
        };
        let mut times = Times {
            permit_ns: began,
            evidence_ns: before.taken_ns,
            ..Times::default()
        };
        // The document's file, from its title, under its own process's
        // home, and when it was last written: sampled before the keys go,
        // so a fast save is not missed.
        let file = (chord == Chord::Save)
            .then(|| before.window(id))
            .flatten()
            .and_then(|w| file_of(&w.title, &home_of(w.pid)?));
        let was = file.as_deref().and_then(written_at);
        let mut sent = lock(&self.client).chord_on(
            before.epoch,
            before.generation,
            output,
            surface,
            keys.key,
            keys.mods,
        );
        if sent == Err(Failure::Changed)
            && let Some(now) = self.model_now()
            && now.generation == before.generation
            && now.focused == Some(id)
            && now.keyboard == Some(surface)
        {
            before = now;
            sent = lock(&self.client).chord_on(
                before.epoch,
                before.generation,
                output,
                surface,
                keys.key,
                keys.mods,
            );
        }
        match sent {
            Ok(()) => times.input_ns = now_ns(),
            Err(Failure::Uncertain) => return uncertain(times),
            Err(e) => {
                // Numbers only: why the compositor refused.
                let node = u32::try_from(output).unwrap_or(0);
                let inspected = self.capture.stamp(node).map(|stamp| {
                    lock(&self.client)
                        .inspect_stamp(stamp)
                        .map(|r| (r.keyboard, r.stack.len()))
                });
                debug(format_args!(
                    "keys: {chord:?} refused ({e:?}): window {id} surface {surface} output {output}, inspect {:?}",
                    inspected.map(|r| r.map_err(|e| format!("{e:?}")))
                ));
                return Done::refused(Outcome::Changed);
            }
        }
        debug(format_args!(
            "keys: {chord:?} {} us from request to input",
            (times.input_ns - began) / 1000
        ));
        let end = Instant::now() + self.patient(SHORTCUT);
        loop {
            let after = self.live.current();
            let written = file
                .as_deref()
                .and_then(written_at)
                .is_some_and(|now| Some(now) != was);
            let judged = after
                .as_ref()
                .filter(|a| {
                    (a.serial > before.serial && a.taken_ns > times.input_ns)
                        || !needs_change(chord)
                        || written
                })
                .map(|a| (effect(chord, id, &before, a, written), a.taken_ns));
            match judged {
                Some((Effect::Done, at)) => {
                    stamp(&mut times, at, now_ns());
                    if chord != Chord::Close && chord != Chord::Quit {
                        self.live.refer(Some(id));
                    }
                    return Done {
                        times,
                        ..Done::refused(Outcome::Verified)
                    };
                }
                // The document closed and an empty window stayed: the
                // person asked to close it, so the window closes too, by
                // the compositor, proved by the window gone.
                Some((Effect::Emptied, _)) => {
                    let Some(now) = self.model_now() else {
                        return Done::refused(Outcome::Unavailable);
                    };
                    debug(format_args!("keys: close left an empty window; closing it"));
                    return self.window_op(&now, id, WindowOp::Close, began).await;
                }
                Some((Effect::Dialog(dialog), at)) => {
                    stamp(&mut times, at, now_ns());
                    // "That one" is now the dialog, for the name or the yes.
                    self.live.refer(Some(dialog));
                    let reason = if matches!(chord, Chord::Close | Chord::Quit) {
                        Reason::AsksToSave
                    } else {
                        Reason::AsksForName
                    };
                    return Done {
                        times,
                        reason: Some(reason),
                        ..Done::refused(Outcome::Verified)
                    };
                }
                _ => {}
            }
            if Instant::now() >= end {
                return Done {
                    times,
                    ..Done::refused(Outcome::Unverified)
                };
            }
            sleep(Duration::from_millis(5)).await;
        }
    }
}

/// The proof's times, in order: evidence, input, fresh, verified. `seen`
/// is when the model that proved it was read; a proof from disk or from
/// delivery may rest on a model read before the input, so the evidence is
/// then the moment it was observed (`now`), after the input.
fn stamp(times: &mut Times, seen: u64, now: u64) {
    times.fresh_ns = if seen > times.input_ns {
        seen
    } else {
        now.max(times.input_ns + 1)
    };
    times.verified_ns = now.max(times.fresh_ns);
}

/// Shortcuts whose effect the model can see must wait for a change; the
/// rest are judged on delivery.
fn needs_change(chord: Chord) -> bool {
    matches!(
        chord,
        Chord::Save | Chord::SaveAs | Chord::Open | Chord::Close | Chord::Quit | Chord::New
    )
}

/// The window a shortcut names, on the model: as a window request, but
/// "this" is the focused window and never an error when one is focused.
pub(super) fn model_window(target: &WindowTarget, d: &Desktop) -> Result<u64, Reason> {
    match target {
        WindowTarget::Focused => d.focused.ok_or(Reason::NoFocusedWindow),
        WindowTarget::Referenced => d.referenced.or(d.focused).ok_or(Reason::NoReferencedWindow),
        WindowTarget::Id(id) => d.window(*id).map(|w| w.id).ok_or(Reason::WindowGone),
        WindowTarget::Named(name) => {
            let choice = d.window_candidates(name);
            choice
                .best
                .or_else(|| {
                    choice
                        .candidates
                        .first()
                        .filter(|c| c.score >= 0.7)
                        .map(|c| c.id)
                })
                .ok_or_else(|| Reason::WindowNotFound(name.clone()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::world::{Apps, Win};

    fn model(windows: Vec<Win>) -> Desktop {
        Desktop {
            serial: 1,
            focused: windows.iter().find(|w| w.focused).map(|w| w.id),
            windows,
            apps: Arc::new(Apps::default()),
            ..Desktop::default()
        }
    }

    fn win(id: u64, app_id: &str, title: &str, focused: bool) -> Win {
        Win {
            id,
            app_id: app_id.into(),
            title: title.into(),
            output: Some(1),
            focused,
            ..Win::default()
        }
    }

    #[test]
    fn a_shortcut_is_judged_on_what_the_model_shows() {
        let editor = "org.gnome.TextEditor";
        let before = model(vec![
            win(1, editor, "• note.txt", true),
            win(2, "foot", "foot", false),
        ]);
        let clean = model(vec![
            win(1, editor, "note.txt", true),
            win(2, "foot", "foot", false),
        ]);
        let dialog = model(vec![
            win(1, editor, "• note.txt", false),
            win(2, "foot", "foot", false),
            win(3, editor, "Save As", true),
        ]);
        let foreign = model(vec![
            win(1, editor, "• note.txt", false),
            win(2, "foot", "foot", false),
            win(4, "foot", "foot", true),
        ]);
        let gone = model(vec![win(2, "foot", "foot", true)]);
        let still = model(vec![
            win(1, editor, "• note.txt — Text Editor", true),
            win(2, "foot", "foot", false),
        ]);
        let untitled_doc = model(vec![win(1, editor, "Untitled Document 1", true)]);
        let doc = model(vec![win(
            1,
            editor,
            "note.txt (~/Documents) - Text Editor",
            true,
        )]);
        let empty = model(vec![win(1, editor, "Text Editor", true)]);
        let next_doc = model(vec![win(
            1,
            editor,
            "todo.txt (~/Documents) - Text Editor",
            true,
        )]);
        let named = model(vec![win(1, editor, "note.txt", true)]);
        for (case, chord, before, after, expected) in [
            (
                "saved: the mark went",
                Chord::Save,
                &before,
                &clean,
                Effect::Done,
            ),
            (
                "save asks for a name",
                Chord::Save,
                &before,
                &dialog,
                Effect::Dialog(3),
            ),
            (
                "save, unchanged and still marked",
                Chord::Save,
                &before,
                &before,
                Effect::Nothing,
            ),
            (
                "save, retitled but still marked",
                Chord::Save,
                &before,
                &still,
                Effect::Nothing,
            ),
            (
                "save with no mark to lose: not proof",
                Chord::Save,
                &clean,
                &clean,
                Effect::Nothing,
            ),
            (
                "save names an untitled document",
                Chord::Save,
                &untitled_doc,
                &named,
                Effect::Done,
            ),
            (
                "save, untitled and unchanged",
                Chord::Save,
                &untitled_doc,
                &untitled_doc,
                Effect::Nothing,
            ),
            (
                "another app's window is no dialog",
                Chord::Save,
                &before,
                &foreign,
                Effect::Nothing,
            ),
            (
                "save as opens its dialog",
                Chord::SaveAs,
                &clean,
                &dialog,
                Effect::Dialog(3),
            ),
            (
                "close: the window went",
                Chord::Close,
                &clean,
                &gone,
                Effect::Done,
            ),
            (
                "close leaves the editor's empty window",
                Chord::Close,
                &doc,
                &empty,
                Effect::Emptied,
            ),
            (
                "close switches to the next open document",
                Chord::Close,
                &doc,
                &next_doc,
                Effect::Done,
            ),
            (
                "close asks to save first",
                Chord::Close,
                &before,
                &dialog,
                Effect::Dialog(3),
            ),
            (
                "close, nothing yet",
                Chord::Close,
                &before,
                &before,
                Effect::Nothing,
            ),
            (
                "quit: no window of it left",
                Chord::Quit,
                &clean,
                &gone,
                Effect::Done,
            ),
            (
                "new: a window of it",
                Chord::New,
                &clean,
                &dialog,
                Effect::Done,
            ),
            (
                "enter is delivered",
                Chord::Submit,
                &clean,
                &clean,
                Effect::Done,
            ),
        ] {
            assert_eq!(effect(chord, 1, before, after, false), expected, "{case}");
        }
    }

    #[test]
    fn a_save_is_proved_by_the_file_its_title_names() {
        let editor = "org.gnome.TextEditor";
        let named = model(vec![win(1, editor, "note.txt (~/) - Text Editor", true)]);
        let marked = model(vec![win(1, editor, "• note.txt (~/) - Text Editor", true)]);
        assert_eq!(effect(Chord::Save, 1, &named, &named, true), Effect::Done);
        assert_eq!(
            effect(Chord::Save, 1, &named, &named, false),
            Effect::Nothing
        );
        assert_eq!(
            effect(Chord::Save, 1, &named, &marked, true),
            Effect::Nothing,
            "still marked"
        );
        let home = std::path::Path::new("/home/person");
        for (title, path) in [
            ("note.txt (~/) - Text Editor", Some("/home/person/note.txt")),
            (
                "plan.md (~/Documents) - Text Editor",
                Some("/home/person/Documents/plan.md"),
            ),
            ("• a.txt (/tmp/x) - gedit", Some("/tmp/x/a.txt")),
            ("New Document (Draft) - Text Editor", None),
            ("Calculator", None),
            ("x (relative/dir) - Editor", None),
        ] {
            assert_eq!(
                file_of(title, home).as_deref(),
                path.map(std::path::Path::new),
                "{title}"
            );
        }
    }

    #[test]
    fn every_proof_keeps_its_times_in_order() {
        for (case, seen, now) in [
            ("a model read after the input", 150, 160),
            ("disk proof on a model read before the input", 90, 160),
            ("delivery, judged at once", 100, 100),
        ] {
            let mut t = Times {
                evidence_ns: 50,
                permit_ns: 40,
                input_ns: 100,
                ..Times::default()
            };
            stamp(&mut t, seen, now);
            assert!(
                t.evidence_ns < t.input_ns
                    && t.input_ns < t.fresh_ns
                    && t.fresh_ns <= t.verified_ns,
                "{case}: {t:?}"
            );
        }
    }

    #[test]
    fn a_windows_home_is_its_own_processs() {
        // This test's own process: its HOME as the environment says.
        let me = std::process::id();
        let expected = std::env::var_os("HOME").map(std::path::PathBuf::from);
        assert_eq!(home_of(me), expected);
        assert_eq!(home_of(0), expected, "unknown: the worker's own");
        // A process that is gone: the worker's own.
        assert_eq!(home_of(u32::MAX - 1), expected);
    }

    #[test]
    fn unsaved_marks_are_read_from_titles() {
        for (title, expected) in [
            ("• note.txt", true),
            ("*note.txt - gedit", true),
            ("note.txt ●", true),
            ("Untitled Document 1", false),
            ("note.txt", false),
        ] {
            assert_eq!(modified(title), expected, "{title}");
        }
        for (title, expected) in [
            ("Untitled Document 1", true),
            ("• Untitled Document 1", true),
            ("New Document", true),
            ("Ghost real editor check (Draft) - Text Editor", true),
            ("note.txt", false),
        ] {
            assert_eq!(untitled(title), expected, "{title}");
        }
    }
}
