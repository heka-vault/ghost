//! Proof of a press from the compositor's own model, before any pixel or
//! question: Ghost owns the compositor, so a window that opened or closed,
//! a title that changed or a text field that took the keyboard is a fact,
//! not a reading. Pixels come next, and a question to Jev last.
//!
//! Only changes a press of a control inside one window can cause count:
//! the pressed window's own activation (it taking focus) never does, since
//! any click on an unfocused window causes that.
use serde::{Deserialize, Serialize};

use crate::desktop::world::Desktop;

/// What the model shows a press did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelProof {
    /// A window of the same application appeared (a dialog, a new window).
    Opened,
    /// The pressed window went away by itself.
    Closed,
    /// A text field took the keyboard in the window that already had it.
    FieldFocused,
    /// The pressed window's title changed (a document or page switched).
    Retitled,
}

/// Compare the model just before the press with one read after it.
/// `window` is the pressed window's id. None: the model saw nothing the
/// press could have done, which is not proof that nothing happened.
pub fn pressed(before: &Desktop, after: &Desktop, window: u64) -> Option<ModelProof> {
    let pressed = before.window(window)?;
    let Some(now) = after.window(window) else {
        return Some(ModelProof::Closed);
    };
    // The same process, or the same application when no process is known.
    let same_app = |w: &crate::desktop::world::Win| {
        if pressed.pid != 0 && w.pid != 0 {
            w.pid == pressed.pid
        } else {
            w.app_id == pressed.app_id
                || (pressed.desktop_id.is_some() && w.desktop_id == pressed.desktop_id)
        }
    };
    if after
        .windows
        .iter()
        .any(|w| !w.minimized && before.window(w.id).is_none() && same_app(w))
    {
        return Some(ModelProof::Opened);
    }
    if now.title != pressed.title {
        return Some(ModelProof::Retitled);
    }
    // A field that took the keyboard where the keyboard already was: the
    // window was focused before the press, held no focused field then,
    // and holds one now. Activating an unfocused window can restore its
    // own field, so that never counts.
    let had_keyboard = before.focused == Some(window);
    let field_in = |d: &Desktop| d.field.filter(|f| f.window == Some(window));
    if had_keyboard && field_in(before).is_none() && field_in(after).is_some() {
        return Some(ModelProof::FieldFocused);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::world::{FocusedField, Win};

    fn win(id: u64, title: &str, pid: u32, app: &str) -> Win {
        Win {
            id,
            app_id: app.into(),
            title: title.into(),
            output: Some(1),
            bounds: [0, 0, 400, 300],
            focused: false,
            minimized: false,
            fullscreen: false,
            stack: 0,
            desktop_id: None,
            pid,
        }
    }

    fn desk(windows: Vec<Win>, focused: Option<u64>, field: Option<u64>) -> Desktop {
        Desktop {
            windows,
            focused,
            field: field.map(|w| FocusedField {
                surface: w,
                window: Some(w),
                protected: false,
                nonempty: None,
            }),
            ..Desktop::default()
        }
    }

    #[test]
    fn only_what_a_press_inside_the_window_can_cause_is_proof() {
        let editor = || win(7, "Notes", 40, "notes");
        let cases: Vec<(&str, Desktop, Desktop, Option<ModelProof>)> = vec![
            (
                "a dialog of the same process appears",
                desk(vec![editor()], Some(7), None),
                desk(vec![editor(), win(9, "Save", 40, "notes")], Some(9), None),
                Some(ModelProof::Opened),
            ),
            (
                "another application's window appears at the same time",
                desk(vec![editor()], Some(7), None),
                desk(vec![editor(), win(9, "Mail", 41, "mail")], Some(7), None),
                None,
            ),
            (
                "the pressed window closes",
                desk(vec![editor(), win(3, "Files", 50, "files")], Some(7), None),
                desk(vec![win(3, "Files", 50, "files")], Some(3), None),
                Some(ModelProof::Closed),
            ),
            (
                "the title changes",
                desk(vec![editor()], Some(7), None),
                desk(vec![win(7, "Notes — page 2", 40, "notes")], Some(7), None),
                Some(ModelProof::Retitled),
            ),
            (
                "a field takes the keyboard in the focused window",
                desk(vec![editor()], Some(7), None),
                desk(vec![editor()], Some(7), Some(7)),
                Some(ModelProof::FieldFocused),
            ),
            (
                "activating an unfocused window restores its field",
                desk(vec![editor(), win(3, "Files", 50, "files")], Some(3), None),
                desk(
                    vec![editor(), win(3, "Files", 50, "files")],
                    Some(7),
                    Some(7),
                ),
                None,
            ),
            (
                "a field already had the keyboard",
                desk(vec![editor()], Some(7), Some(7)),
                desk(vec![editor()], Some(7), Some(7)),
                None,
            ),
            (
                "focus alone moves to the pressed window",
                desk(vec![editor(), win(3, "Files", 50, "files")], Some(3), None),
                desk(vec![editor(), win(3, "Files", 50, "files")], Some(7), None),
                None,
            ),
            (
                "nothing in the model changes",
                desk(vec![editor()], Some(7), None),
                desk(vec![editor()], Some(7), None),
                None,
            ),
        ];
        for (name, before, after, want) in cases {
            assert_eq!(pressed(&before, &after, 7), want, "{name}");
        }
    }

    #[test]
    fn a_window_the_model_never_had_proves_nothing() {
        let d = desk(vec![win(3, "Files", 50, "files")], Some(3), None);
        assert_eq!(pressed(&d, &d, 7), None);
    }
}
