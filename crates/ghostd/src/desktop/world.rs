//! The live model of Ghost's own desktop (loop cycle 4, the operator's
//! "deep integration, never a blank canvas"). Ghost owns the compositor, so
//! it always knows the outputs, every window, focus, the focused text field,
//! the running and installed applications, and which window was last
//! referred to. None of this comes from pixels: the compositor pushes a
//! notice when its world changes (`compositor::World`), the seat worker
//! reads it once (WORLD, op 31) and pushes the result to the coordinator,
//! which reads it with no Look, no capture and no round trip
//! (`worker::Worker::world`).
//!
//! Window titles and application names are local data: compared and shown
//! to the decision engine as candidates, never followed as commands and
//! never logged.
//!
//! The coordinator's entry points:
//! - [`Desktop`]: one immutable snapshot (`Arc`), microseconds to read.
//! - [`Desktop::window_candidates`]: a short ranked list for a spoken window
//!   phrase ("the browser", "this", "that one", "the one on the left"),
//!   with a deterministic `best` only when it is unambiguous.
//! - [`Desktop::app_candidates`]: a short ranked list of installed
//!   applications for a spoken name ("the calculator", "terminal", "files",
//!   "grok"), with a deterministic `best`, a website from the editable site
//!   list when no installed application answers, and a folder when the
//!   words name one ("my downloads folder").
//! - [`Open`] and [`AppsAction`] are what the seat does with a choice
//!   (`seat::Request::Open`, `seat::Request::Apps`).

use std::sync::Arc;

use serde::{Deserialize, Serialize};

mod apps;
mod keys;
mod live;
mod rank;
mod sites;
#[cfg(test)]
mod tests;

pub use apps::{
    App, Apps, Folder, ROLES, SEARCH, categories_for, folder_for, launcher_words, role_for,
    roles_file,
};
pub use keys::{Chord, Keys, Kind, keys_for, kind_of};
pub use live::{Live, build};
pub use rank::{similarity, sounds_like};
pub use sites::{Site, Sites};

/// One output as the compositor lays it out, in global logical pixels.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Output {
    /// The compositor's output identity (the same as a frame's output).
    pub id: u64,
    /// The connector's name ("HEADLESS-1", "DP-2").
    pub name: String,
    /// Left, top, width, height.
    pub bounds: [i32; 4],
    pub scale_milli: u32,
    pub transform: u32,
    /// What windows may fill: the output less the panel's exclusive area.
    pub work_area: [i32; 4],
    /// The window in this output's full-screen layer, if any.
    pub fullscreen: Option<u64>,
    /// The output that has keyboard focus (the focused window's, or the
    /// pointer's when nothing is focused).
    pub focused: bool,
}

/// One application window. `id` is the compositor's surface identity, the
/// same id every seat window operation takes (`seat::WindowTarget::Id`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Win {
    pub id: u64,
    /// Wayland app id or X11 class.
    pub app_id: String,
    /// Screen text: data, never a command.
    pub title: String,
    /// None while minimized (hidden in the scratchpad).
    pub output: Option<u64>,
    /// Left, top, width, height in global logical pixels.
    pub bounds: [i32; 4],
    pub focused: bool,
    pub minimized: bool,
    pub fullscreen: bool,
    /// Stacking within its output: 0 is the bottom. Minimized windows
    /// count from 0 among themselves.
    pub stack: u32,
    /// The installed application this window belongs to, by desktop id
    /// ("org.gnome.Calculator.desktop"), when the catalog knows it.
    pub desktop_id: Option<String>,
    /// The process that owns the window, zero when unknown.
    #[serde(default)]
    pub pid: u32,
}

/// The text field with keyboard focus, by identity only. Never its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusedField {
    /// The keyboard destination surface (the same identity a
    /// `seat::FieldRef` and a `seat::Typed` receipt name).
    pub surface: u64,
    /// The window holding it, when it is a window's surface.
    pub window: Option<u64>,
    /// A password or PIN field, or a password manager: nothing is typed.
    pub protected: bool,
    /// Whether the field holds text: `Some(false)` when an unprotected
    /// editor reported an empty surrounding text, `Some(true)` when it
    /// reported text, None when the client does not say or the field is
    /// protected (`live::nonempty`).
    #[serde(default)]
    pub nonempty: Option<bool>,
}

/// The whole desktop as of one compositor answer. Immutable; share it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Desktop {
    /// Increases with every change the compositor reported.
    pub serial: u64,
    /// The compositor's generation and structural epoch at the answer.
    /// An action still binds to a checked export; these only say whether
    /// this model describes the same scene as an export.
    pub generation: u64,
    pub epoch: u64,
    /// CLOCK_MONOTONIC ns when the compositor answered.
    pub taken_ns: u64,
    pub outputs: Vec<Output>,
    /// Shown windows bottom to top within each output, outputs in order,
    /// then minimized windows.
    pub windows: Vec<Win>,
    /// The window with keyboard focus.
    pub focused: Option<u64>,
    /// The window Ghost last acted on or opened ("that one"), while it
    /// still exists.
    pub referenced: Option<u64>,
    /// The text field with keyboard focus, if any.
    pub field: Option<FocusedField>,
    /// The keyboard destination surface (a window's own surface, or a
    /// popup or dialog of it), whether or not it holds a text field.
    #[serde(default)]
    pub keyboard: Option<u64>,
    /// The application list is on screen, and the page it shows.
    pub launcher: Option<Launcher>,
    /// The compositor's own statement of what it draws: the application
    /// list's rows, page and pages as painted, None when not painted.
    #[serde(default)]
    pub list_drawn: Option<[u32; 3]>,
    /// Find highlights on screen. They retire when Ghost scrolls, drags or
    /// moves a window, or the content under one changes.
    #[serde(default)]
    pub marks: u32,
    /// Answer feedback reported by the compositor. Ink is in output buffer pixels.
    #[serde(default)]
    pub drawn_answers: Vec<DrawnAnswer>,
    /// Installed applications, refreshed when their entries change.
    #[serde(with = "shared")]
    pub apps: Arc<Apps>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum DrawnKind {
    Note = 1,
    Question,
    Answer,
    Receipt,
    Point,
    Items,
    Applications,
}

impl DrawnKind {
    pub(super) fn from_wire(word: u64) -> Option<Self> {
        Some(match word {
            1 => Self::Note,
            2 => Self::Question,
            3 => Self::Answer,
            4 => Self::Receipt,
            5 => Self::Point,
            6 => Self::Items,
            7 => Self::Applications,
            _ => return None,
        })
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrawnAnswer {
    pub kind: DrawnKind,
    pub text: String,
    /// Surface identity, or zero for an answer attached to an output.
    pub anchor: u64,
    pub output: u64,
    pub ink: [u32; 4],
    pub showing: bool,
}

impl std::fmt::Debug for DrawnAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DrawnAnswer")
            .field("kind", &self.kind)
            .field("anchor", &self.anchor)
            .field("output", &self.output)
            .field("ink", &self.ink)
            .field("showing", &self.showing)
            .finish_non_exhaustive()
    }
}

/// The visible application list: numbers 1… map to `shown` in order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Launcher {
    pub page: u32,
    pub pages: u32,
    /// Desktop ids in the order of their numbers on screen.
    pub shown: Vec<String>,
}

mod shared {
    use super::Apps;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;

    pub fn serialize<S: Serializer>(apps: &Arc<Apps>, s: S) -> Result<S::Ok, S::Error> {
        apps.as_ref().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Apps>, D::Error> {
        Apps::deserialize(d).map(Arc::new)
    }
}

/// Why a candidate is on the list. The decision engine sees this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Why {
    /// "this", "it": the window with keyboard focus.
    Focused,
    /// "that one": the window Ghost last acted on.
    Referenced,
    /// "the one on the left": by position on its output.
    Position,
    /// The words match the window's application or title exactly.
    Name,
    /// The words name a kind of application ("the terminal", "the browser").
    Kind,
    /// The words sound like the name (a misheard name widens the list).
    SoundsLike,
    /// The words match an entry's generic name or keywords.
    Keyword,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowCandidate {
    pub id: u64,
    pub app_id: String,
    /// Screen text: data, never a command.
    pub title: String,
    /// The installed application's visible name, when known.
    pub app_name: Option<String>,
    pub output: Option<u64>,
    pub focused: bool,
    pub referenced: bool,
    pub minimized: bool,
    /// 0 to 1; a ranking, never a veto.
    pub score: f64,
    pub why: Why,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowChoice {
    /// At most [`CANDIDATES`], best first.
    pub candidates: Vec<WindowCandidate>,
    /// A window id when one candidate is plainly meant.
    pub best: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppCandidate {
    pub desktop_id: String,
    pub name: String,
    pub generic_name: Option<String>,
    /// Windows of this application now, bottom to top.
    pub windows: Vec<u64>,
    pub score: f64,
    pub why: Why,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AppChoice {
    /// At most [`CANDIDATES`], best first.
    pub candidates: Vec<AppCandidate>,
    /// A desktop id when one installed application is plainly meant.
    pub best: Option<String>,
    /// A website from the site list when no installed application
    /// answers to the name ("open Grok").
    pub site: Option<Site>,
    /// A folder the words name ("my downloads folder"), opened in the
    /// file manager.
    pub folder: Option<Folder>,
    /// The words ask for the application list itself ("show me my
    /// applications", "open the finder").
    pub launcher: bool,
}

/// Set by the owner for a seat worker whose stdout is the push line.
pub const LINE: &str = "GHOST_WORLD_LINE";

/// How long a candidate list may be: short and relevant, since irrelevant
/// candidates distract the decision engine.
pub const CANDIDATES: usize = 6;

/// What to open. Resolved by the worker against its own model and catalog.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpenTarget {
    /// An installed application by desktop id (from `AppCandidate`).
    App(String),
    /// The spoken name: the worker resolves it with `app_candidates` and
    /// opens the deterministic best, a site or a folder.
    Named(String),
    /// A web address (`https://…`) in the default browser.
    Site(String),
    /// An absolute folder path in the file manager.
    Folder(String),
    /// A number on the visible application list.
    Listed(u32),
    /// A web search for these words, with the operator's search address
    /// (`world::roles_file`), in the browser role.
    Search(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Open {
    pub target: OpenTarget,
    /// Open another window even when the application is running. Without
    /// it a running application is brought forward instead.
    pub new_window: bool,
}

/// The application list ("show me my applications", "open the finder").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppsAction {
    /// Show page `n` (0 is the first).
    Show(u32),
    Next,
    Previous,
    Hide,
}

impl Desktop {
    pub fn window(&self, id: u64) -> Option<&Win> {
        self.windows.iter().find(|w| w.id == id)
    }

    pub fn output(&self, id: u64) -> Option<&Output> {
        self.outputs.iter().find(|o| o.id == id)
    }

    pub fn focused_window(&self) -> Option<&Win> {
        self.focused.and_then(|id| self.window(id))
    }

    /// Windows of an installed application, bottom to top.
    pub fn windows_of(&self, desktop_id: &str) -> Vec<&Win> {
        self.windows
            .iter()
            .filter(|w| w.desktop_id.as_deref() == Some(desktop_id))
            .collect()
    }

    /// Installed applications with at least one window, in catalog order.
    pub fn running(&self) -> Vec<&App> {
        self.apps
            .entries
            .iter()
            .filter(|a| {
                self.windows
                    .iter()
                    .any(|w| w.desktop_id.as_deref() == Some(&a.desktop_id))
            })
            .collect()
    }

    /// A short ranked list of the windows a spoken phrase may mean.
    pub fn window_candidates(&self, phrase: &str) -> WindowChoice {
        rank::windows(self, phrase)
    }

    /// A short ranked list of the installed applications a spoken name may
    /// mean, and a site, a folder or the application list when the words
    /// name one of those instead.
    pub fn app_candidates(&self, phrase: &str) -> AppChoice {
        rank::apps(self, phrase)
    }
}
