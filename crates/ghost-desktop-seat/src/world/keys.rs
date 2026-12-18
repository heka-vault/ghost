//! What a named shortcut is on this desktop: a small reviewed table keyed
//! by the kind of application (its catalog categories, or its window class
//! when the catalog does not know it), with a default for GTK, libadwaita,
//! Qt and Chromium/Electron applications, which agree on almost all of
//! them. Ghost knows how this desktop saves a document without hunting for
//! a button. The chord set is closed: nothing here is free-form.

use serde::{Deserialize, Serialize};

use super::App;

/// The shortcuts Ghost may press, by what they mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Chord {
    /// Enter: submit, run the command, confirm.
    Submit,
    Save,
    SaveAs,
    /// A new document or window of the same application.
    New,
    Open,
    /// Close the tab or document (the window when it is the last).
    Close,
    Quit,
    Undo,
    Redo,
    SelectAll,
    Copy,
    Cut,
    Paste,
    Find,
    Escape,
    /// Tab: the next field.
    NextField,
}

/// Linux key codes and modifiers, as the compositor's CHORD takes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keys {
    pub key: u16,
    /// 1 Ctrl, 2 Shift, 4 Alt, 8 Super.
    pub mods: u8,
}

const CTRL: u8 = 1;
const SHIFT: u8 = 2;

mod code {
    pub const ESC: u16 = 1;
    pub const TAB: u16 = 15;
    pub const Q: u16 = 16;
    pub const W: u16 = 17;
    pub const O: u16 = 24;
    pub const ENTER: u16 = 28;
    pub const A: u16 = 30;
    pub const S: u16 = 31;
    pub const F: u16 = 33;
    pub const Z: u16 = 44;
    pub const X: u16 = 45;
    pub const C: u16 = 46;
    pub const V: u16 = 47;
    pub const N: u16 = 49;
}

/// The kind of application, for the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// GTK, libadwaita, Qt, Chromium, Electron: the common shortcuts.
    Standard,
    /// A terminal: Ctrl+C is an interrupt, so copy and paste take Shift.
    Terminal,
    /// Foot: the terminal Ghost's own session ships, with fewer shortcuts.
    Foot,
    /// Chromium and Chrome: quit is Ctrl+Shift+Q.
    Chromium,
}

pub fn kind_of(app: Option<&App>, app_id: &str) -> Kind {
    let id = app_id.to_lowercase();
    let exec = app.map(|a| a.exec.to_lowercase()).unwrap_or_default();
    if id == "foot" || id == "footclient" || exec == "foot" || exec == "footclient" {
        return Kind::Foot;
    }
    let terminal = app.is_some_and(|a| a.is("TerminalEmulator"))
        || [
            "terminal",
            "xterm",
            "kitty",
            "alacritty",
            "konsole",
            "wezterm",
            "ptyxis",
            "tilix",
            "kgx",
            "ghostty",
        ]
        .iter()
        .any(|t| id.contains(t));
    if terminal {
        return Kind::Terminal;
    }
    if ["chrome", "chromium", "brave"]
        .iter()
        .any(|b| id.contains(b) || exec.contains(b))
    {
        return Kind::Chromium;
    }
    Kind::Standard
}

/// The keys for a shortcut in this kind of application, or None when it
/// has none (a terminal has no Save; Foot has no close-tab).
pub fn keys_for(kind: Kind, chord: Chord) -> Option<Keys> {
    use Chord::*;
    let k = |key, mods| Some(Keys { key, mods });
    // What every kind shares.
    match chord {
        Submit => return k(code::ENTER, 0),
        Escape => return k(code::ESC, 0),
        NextField => return k(code::TAB, 0),
        _ => {}
    }
    match kind {
        Kind::Terminal | Kind::Foot => match chord {
            Copy => k(code::C, CTRL | SHIFT),
            Paste => k(code::V, CTRL | SHIFT),
            New => k(code::N, CTRL | SHIFT),
            Close if kind == Kind::Terminal => k(code::W, CTRL | SHIFT),
            Quit if kind == Kind::Terminal => k(code::Q, CTRL | SHIFT),
            Find if kind == Kind::Terminal => k(code::F, CTRL | SHIFT),
            // Ctrl+C, Ctrl+Z, Ctrl+A, Ctrl+S are the shell's own there.
            _ => None,
        },
        Kind::Standard | Kind::Chromium => match chord {
            Save => k(code::S, CTRL),
            SaveAs => k(code::S, CTRL | SHIFT),
            New => k(code::N, CTRL),
            Open => k(code::O, CTRL),
            Close => k(code::W, CTRL),
            Quit if kind == Kind::Chromium => k(code::Q, CTRL | SHIFT),
            Quit => k(code::Q, CTRL),
            Undo => k(code::Z, CTRL),
            Redo => k(code::Z, CTRL | SHIFT),
            SelectAll => k(code::A, CTRL),
            Copy => k(code::C, CTRL),
            Cut => k(code::X, CTRL),
            Paste => k(code::V, CTRL),
            Find => k(code::F, CTRL),
            Submit | Escape | NextField => unreachable!(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(exec: &str, categories: &[&str]) -> App {
        App {
            exec: exec.into(),
            categories: categories.iter().map(|c| (*c).to_owned()).collect(),
            ..App::default()
        }
    }

    #[test]
    fn each_kind_of_application_has_its_own_shortcuts() {
        let editor = app("gnome-text-editor", &["Utility", "TextEditor"]);
        let ptyxis = app("ptyxis", &["System", "TerminalEmulator"]);
        let chrome = app("google-chrome-stable", &["Network", "WebBrowser"]);
        for (case, app, app_id, chord, expected) in [
            (
                "editor save",
                Some(&editor),
                "org.gnome.TextEditor",
                Chord::Save,
                Some((code::S, CTRL)),
            ),
            (
                "editor save as",
                Some(&editor),
                "org.gnome.TextEditor",
                Chord::SaveAs,
                Some((code::S, CTRL | SHIFT)),
            ),
            (
                "editor close",
                Some(&editor),
                "org.gnome.TextEditor",
                Chord::Close,
                Some((code::W, CTRL)),
            ),
            (
                "editor redo",
                Some(&editor),
                "org.gnome.TextEditor",
                Chord::Redo,
                Some((code::Z, CTRL | SHIFT)),
            ),
            (
                "terminal copy",
                Some(&ptyxis),
                "org.gnome.Ptyxis",
                Chord::Copy,
                Some((code::C, CTRL | SHIFT)),
            ),
            (
                "terminal paste",
                Some(&ptyxis),
                "org.gnome.Ptyxis",
                Chord::Paste,
                Some((code::V, CTRL | SHIFT)),
            ),
            (
                "terminal close",
                Some(&ptyxis),
                "org.gnome.Ptyxis",
                Chord::Close,
                Some((code::W, CTRL | SHIFT)),
            ),
            (
                "terminal has no save",
                Some(&ptyxis),
                "org.gnome.Ptyxis",
                Chord::Save,
                None,
            ),
            (
                "terminal undo is the shell's",
                Some(&ptyxis),
                "org.gnome.Ptyxis",
                Chord::Undo,
                None,
            ),
            (
                "terminal enter",
                Some(&ptyxis),
                "org.gnome.Ptyxis",
                Chord::Submit,
                Some((code::ENTER, 0)),
            ),
            (
                "foot by class",
                None,
                "foot",
                Chord::Copy,
                Some((code::C, CTRL | SHIFT)),
            ),
            ("foot has no close tab", None, "foot", Chord::Close, None),
            (
                "unknown xterm by class",
                None,
                "XTerm",
                Chord::Paste,
                Some((code::V, CTRL | SHIFT)),
            ),
            (
                "chrome quit",
                Some(&chrome),
                "google-chrome",
                Chord::Quit,
                Some((code::Q, CTRL | SHIFT)),
            ),
            (
                "chrome close tab",
                Some(&chrome),
                "google-chrome",
                Chord::Close,
                Some((code::W, CTRL)),
            ),
            (
                "unknown app falls back to the standard",
                None,
                "org.example.Thing",
                Chord::Save,
                Some((code::S, CTRL)),
            ),
            (
                "escape anywhere",
                None,
                "org.example.Thing",
                Chord::Escape,
                Some((code::ESC, 0)),
            ),
            (
                "tab anywhere",
                None,
                "foot",
                Chord::NextField,
                Some((code::TAB, 0)),
            ),
        ] {
            let got = keys_for(kind_of(app, app_id), chord).map(|k| (k.key, k.mods));
            assert_eq!(got, expected, "{case}");
        }
    }
}
