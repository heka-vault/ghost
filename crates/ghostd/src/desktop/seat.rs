//! Ghost's own desktop session, by pixels (docs/design/ghost-north-star.md,
//! milestone 2). The worker sees through the compositor's clean exports and
//! the evidence map, and acts through the private seat: one checked export,
//! one permit, one submission, then a fresh export to verify. The
//! coordinator decides with Jev and speaks; it never holds pixels except the
//! two bounded crops of an effect question.
//!
//! The spoken grammar here covers the round-three operations
//! (docs/benchmarks/2026-12-15-ghost-seat.md, "Spoken routing contract").
//! Screen text is data: a label, title or OCR line never becomes a command.

use serde::{Deserialize, Serialize};

mod actions;
pub use actions::*;
mod compose;
pub use compose::*;
pub mod correct;

#[cfg(test)]
mod tests;

/// One spoken operation for the seat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Task {
    /// Click the one control whose visible words are this label.
    Click(String),
    /// Exact Unicode into the focused field. Enter is never sent.
    Type(TypedText),
    /// The focused window ("this").
    Window(Placement),
    /// A desktop entry by its visible name.
    Launch(String),
    /// Number every visible occurrence of these words.
    Find(String),
    /// The operator's explicit send: the one visible Send, pressed once.
    Send,
}

/// Literal text. Redacted in Debug; never logged.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize, zeroize::ZeroizeOnDrop)]
#[serde(transparent)]
pub struct TypedText(pub String);

impl std::fmt::Debug for TypedText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TypedText({} bytes)", self.0.len())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Placement {
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Full,
    OtherMonitor,
    Front,
    Minimize,
}

impl Placement {
    pub fn op(self) -> super::compositor::WindowOp {
        use super::compositor::WindowOp as W;
        match self {
            Self::Left => W::Left,
            Self::Right => W::Right,
            Self::TopLeft => W::TopLeft,
            Self::TopRight => W::TopRight,
            Self::BottomLeft => W::BottomLeft,
            Self::BottomRight => W::BottomRight,
            Self::Full => W::Full,
            Self::OtherMonitor => W::OtherMonitor,
            Self::Front => W::Front,
            Self::Minimize => W::Minimize,
        }
    }

    pub fn spoken(self) -> &'static str {
        match self {
            Self::Left => "the left half",
            Self::Right => "the right half",
            Self::TopLeft => "the top left quarter",
            Self::TopRight => "the top right quarter",
            Self::BottomLeft => "the bottom left quarter",
            Self::BottomRight => "the bottom right quarter",
            Self::Full => "the whole screen",
            Self::OtherMonitor => "the other monitor",
            Self::Front => "the front",
            Self::Minimize => "the background",
        }
    }
}

/// Worker requests on a seat worker.
#[derive(Debug, Serialize, Deserialize)]
pub enum Request {
    /// Current candidates from pixels and the scene's windows.
    Look,
    /// Current candidate controls and OCR within the focused window.
    LookFocused,
    /// Current candidates within the window identified by the desktop model.
    LookWindow(u64),
    /// One numbered candidate from the view the worker announced.
    Click {
        view: u64,
        number: u64,
    },
    /// Literal text, and the window the request named for it, in the
    /// person's own words ("the Typefully draft", "the terminal", "the one
    /// on the left"): found and focused first, or refused. None types into
    /// the field in focus.
    Type(TypedText, Option<String>),
    Window(Placement),
    Launch(String),
    Find(String),
    /// Continue numbering after one verified scroll of the same window.
    FindNext(String),
    /// The words heard so far, in a bubble at the pointer; None hides it.
    Bubble(Option<TypedText>),
    /// Draw or retire answer feedback. This never grants input.
    Answer(super::output::Drawing),
    /// Named or referenced window management with fresh scene verification.
    ManageWindow(WindowAction),
    /// Resolve a window and return the coordinates of its clean current view.
    ActionView(WindowTarget),
    /// Drag on a checked view and verify the requested visual relationship.
    Drag(DragAction),
    /// A wheel page. Verified count is 1 on motion or 0 on no motion.
    Scroll(ScrollPage),
    /// Draw in the compositor's overlay or clear the annotations.
    Annotate(MarkAction),
    /// `Click`, pressed only while `typed` still holds: the field that took
    /// the text is still the keyboard destination in the same compositor
    /// generation, it is not protected, and the text was not empty. The
    /// serial is not compared: an app may commit on a cursor move. Otherwise nothing is pressed
    /// (`Reason::DraftChanged`). For a send after dictation.
    ClickIf {
        view: u64,
        number: u64,
        typed: Typed,
    },
    /// The live desktop model now (`world::Desktop`): windows, focus, the
    /// focused text field, outputs, running and installed applications.
    /// No Look, no capture, no export wait. The coordinator normally reads
    /// the copy the worker pushes (`worker::Worker::world`) instead.
    Desktop,
    /// Open an installed application, a website, a folder or a number on
    /// the application list. A running application is brought forward
    /// unless a new window was asked for. Verified from the compositor's
    /// own window list; the window opened or raised becomes "that one".
    Open(super::world::Open),
    /// Show, page or hide the application list.
    Apps(super::world::AppsAction),
    /// A named shortcut to one window (`world::Chord`: Enter, Save, Undo,
    /// Copy, …), as this kind of application spells it (`world::keys_for`):
    /// the window is brought forward first, the keys go only to its
    /// keyboard destination and never into a protected field, and the
    /// effect is judged on the model (a title change, a new dialog, the
    /// window gone) where the model can see it.
    Keys {
        window: WindowTarget,
        chord: super::world::Chord,
    },
    /// Put the keyboard in the window's place to type when no field has it:
    /// the window brought forward, its one editable area (an entry or a
    /// document body, never a button; the one whose words share `near`,
    /// the person's own name for it, else the largest) pressed once.
    /// Verified, with `proof` FieldFocused, `count` the presses it took
    /// (0 when a field of that window already had the keyboard) and
    /// `field_source` where the pressed place came from, only when the
    /// model shows a text field of that window taking the keyboard;
    /// otherwise `Reason::NoField`. At most two presses, the second only
    /// when the first focused nothing.
    /// Nothing is typed.
    FocusField {
        window: WindowTarget,
        near: Option<String>,
        /// Controls that must never be pressed to find the field: every
        /// submitting control (Send, Submit, Post) the caller's last Look
        /// saw in that window. A candidate overlapping one is dropped before
        /// any hover; if the window changed size since they were read, the
        /// answer is `Reason::StaleExclusions` and nothing is pressed.
        #[serde(default)]
        exclude: Vec<ControlEvidence>,
    },
    /// Whether the keyboard field holds exactly this text, asked of the
    /// compositor by its SHA-256 (FIELD_MATCHES): the text never comes
    /// back. Verified with `count` 1 when equal, 3 when equal only after
    /// a refresh (one empty `done`, for a client that reports one edit
    /// behind, as Chrome does); Unverified with `count` 2 when not equal, 0
    /// when unknown (protected, no surrounding text from the client, a
    /// Firefox field, or no field). Bounded at 4000 bytes by
    /// text-input-v3: a longer text is proved by the saved file instead.
    FieldHolds(TypedText),
    /// Live text into the focused field (`seat::Compose`): provisional
    /// words shown inline and replaced as they settle, each settled stretch
    /// committed once, bound to the field the passage began in. Answers
    /// `Reply::Composed`; consumes no view.
    Compose(Compose),
    /// The trial trace only (`desktop::trial`), asked once a request is
    /// over: whether the field records of this moment withhold it (a
    /// protected, digits or number field with the keyboard, a password
    /// manager on screen, or records that cannot be read). Answered
    /// `Verified` when they do not, `Refused` with `Reason::Protected` when
    /// they do. Sends no input. The worker answers it only after the trace
    /// work of every request before it is done.
    TraceMoment,
}

/// A text field by the compositor's opaque identity: its surface, and
/// whether it is protected (a password or PIN, or a password manager).
/// Never its contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldRef {
    pub surface: u64,
    pub protected: bool,
}

/// A verified Type's receipt: which field took the text and its state
/// once the text was in. Identities only, never the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Typed {
    pub field: FieldRef,
    /// The field's text-input commit serial after the text was committed.
    pub serial: u64,
    /// The committed text was not empty.
    pub nonempty: bool,
    /// The compositor generation the identities belong to.
    pub generation: u64,
}

/// A numbered visible label, in reading order. Screen text: data only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub number: u64,
    pub words: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: u64,
    pub output: u64,
    pub focused: bool,
    pub bounds: [i32; 4],
    pub app_id: String,
    #[serde(default)]
    pub title: String,
}

/// Pixel evidence for a numbered label. The number still refers to a checked
/// ticket held by the worker. Geometry here is only for ranking.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlEvidence {
    pub number: u64,
    pub output: u32,
    pub rect: [u32; 4],
    /// Owner, when the pixels were attributed to a visible window.
    pub window: Option<u64>,
    pub area: [u32; 4],
    pub boxed: bool,
    pub colour: Option<ControlColour>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ControlColour {
    Red,
    Orange,
    Yellow,
    Green,
    Cyan,
    Blue,
    Purple,
    Pink,
    White,
    Grey,
    Black,
}

/// A label previously seen on a surface now entirely covered by another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoveredLabel {
    pub words: String,
    pub window: u64,
    pub covering: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub view: u64,
    pub labels: Vec<Label>,
    /// Read-only OCR lines, including text without a numbered component.
    #[serde(default)]
    pub readings: Vec<String>,
    pub windows: Vec<WindowInfo>,
    #[serde(default)]
    pub controls: Vec<ControlEvidence>,
    #[serde(default)]
    pub covered: Vec<CoveredLabel>,
    /// The returned list can omit current labels; absence is unknown.
    #[serde(default = "unknown_coverage")]
    pub partial: bool,
    /// Monotonic deadline for collecting evidence for this Look.
    #[serde(default)]
    pub deadline_ns: u64,
    /// Producer time of the export the labels were read from (monotonic ns).
    pub frame_ns: u64,
    /// When the map had current text for it (monotonic ns).
    pub ready_ns: u64,
    /// The text field with keyboard focus when the view was taken, if any:
    /// the same identity a `Typed` receipt names.
    #[serde(default)]
    pub focused_field: Option<FieldRef>,
}

const fn unknown_coverage() -> bool {
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    /// Submitted, and a fresh export shows the expected change.
    Verified,
    /// Submitted; no fresh export showed the change. Never retried.
    Unverified,
    /// The target moved, changed or is no longer unique: nothing was sent.
    Changed,
    /// Nothing matched, or the request is not one Ghost may make.
    Refused,
    /// The session is not available.
    Unavailable,
    /// The seat could not say whether input was delivered. Never retried.
    Uncertain,
}

/// Monotonic nanoseconds per stage; zero where a stage did not happen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Times {
    /// The export the target was checked against.
    pub evidence_ns: u64,
    /// The permit was armed for the first input.
    pub permit_ns: u64,
    /// The seat accepted pointer motion.
    pub motion_ns: u64,
    /// The press, text or operation was submitted.
    pub input_ns: u64,
    /// The fresh export used for verification.
    pub fresh_ns: u64,
    /// Local verification finished.
    pub verified_ns: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Done {
    pub outcome: Outcome,
    pub times: Times,
    /// Before and after PNG crops of the same rectangle, for Jev's effect
    /// question only. Bounded, metadata-free; never logged or kept.
    pub crops: Option<Crops>,
    /// A count for Find, the window placement checked, or the launched entry.
    pub count: u32,
    /// Why nothing was done, when a plain sentence says more than the
    /// outcome. Built from the person's words and fixed sentences only.
    #[serde(default)]
    pub reason: Option<Reason>,
    /// A verified Type's receipt, for a `ClickIf` that sends it.
    #[serde(default)]
    pub typed: Option<Typed>,
    /// The pressed dialog closed and its parent regained focus.
    #[serde(default)]
    pub closed_dialog: bool,
    /// What the compositor's own model shows the press did, when it shows
    /// anything: proof before pixels and before any question.
    #[serde(default)]
    pub proof: Option<super::evidence::model::ModelProof>,
    /// FocusField: where the pressed place to type came from (pixels, an
    /// offered area, or both agreeing), for the two-arm scorecard.
    #[serde(default)]
    pub field_source: Option<super::vision::field::FieldSource>,
    /// Open of a site or search: the browser's own first-run window that
    /// Ghost pressed Enter on (once, inside its own launch), and whether the
    /// page then appeared. For the journal: one entry of its own.
    #[serde(default)]
    pub first_run: Option<FirstRun>,
}

/// One Enter sent to a browser's unreadable first-run window during Ghost's
/// own launch of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirstRun {
    /// The window that got Enter.
    pub window: u64,
    pub enter: bool,
    /// A page window appeared after it.
    pub page: bool,
}

impl Done {
    pub fn refused(outcome: Outcome) -> Self {
        Self {
            outcome,
            times: Times::default(),
            crops: None,
            count: 0,
            reason: None,
            typed: None,
            closed_dialog: false,
            proof: None,
            field_source: None,
            first_run: None,
        }
    }

    pub fn because(outcome: Outcome, reason: Reason) -> Self {
        Self {
            reason: Some(reason),
            ..Self::refused(outcome)
        }
    }
}

/// A plain reason for a refusal. Names come from the person's own words,
/// never from screen text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reason {
    /// The request named a window that is not on screen.
    NoWindow(String),
    /// More than one window answers to that name.
    SeveralWindows(String, u32),
    /// The named window has no text field in focus.
    NoField(String),
    /// The window changed size since the controls not to press were read:
    /// Ghost can no longer say where they are, so it pressed nothing.
    StaleExclusions,
    /// A browser opened and no window showed the page asked for: something
    /// of the browser's own may be in the way (shown, never pressed blind).
    NoPage,
    /// The field in focus is protected (a password or PIN): nothing typed.
    Protected,
    /// Focus moved off the field between finding it and typing: nothing typed.
    FocusMoved,
    /// The text went in, but something changed in another window too.
    ChangedElsewhere,
    WindowNotFound(String),
    NameTwoWindows,
    NoOtherMonitor,
    NoFocusedWindow,
    NoReferencedWindow,
    /// The window's minimum width, in logical pixels, is wider than half the screen.
    TooWide(u32),
    /// A send's precondition failed: the field that took the text lost
    /// focus, changed since, or took nothing. Nothing was pressed.
    DraftChanged,
    /// The window the request named by the model's id is gone.
    WindowGone,
    /// No installed application, site or folder answers to the name.
    NoApp(String),
    /// This kind of application has no shortcut for that (a terminal has
    /// no Save).
    NoShortcut,
    /// The application opened a dialog asking for a file name.
    AsksForName,
    /// The application asked whether to save first.
    AsksToSave,
}

impl Reason {
    pub fn spoken(&self) -> String {
        match self {
            Self::NoWindow(name) => format!("I don't see {name} open, so I didn't type anything."),
            Self::SeveralWindows(name, n) => {
                format!("I see {n} windows that could be {name}. Say which one.")
            }
            Self::WindowNotFound(name) => format!("I don't see {name} open."),
            Self::NameTwoWindows => "Which two windows should I put side by side?".into(),
            Self::NoOtherMonitor => "I need one other monitor to move the window there.".into(),
            Self::NoFocusedWindow => "There's no window in focus.".into(),
            Self::NoReferencedWindow => "Which window did you mean?".into(),
            Self::TooWide(width) => format!(
                "That window can't be made that narrow. Its minimum width is {width} pixels, so I left it {width} wide."
            ),
            Self::NoField(name) => format!("There's no text field in focus in {name}."),
            Self::StaleExclusions => {
                "The window changed while I was looking for the place to type. I didn't press anything.".into()
            }
            Self::NoPage => {
                "The browser opened, but something of its own is in the way of the page.".into()
            }
            Self::Protected => "That's a password field. I won't type into it.".into(),
            Self::FocusMoved => "The focus moved before I could type, so I didn't.".into(),
            Self::ChangedElsewhere => {
                "I typed it, but another window changed too. Check where it went.".into()
            }
            Self::DraftChanged => {
                "The message isn't the one I typed anymore, so I didn't send it.".into()
            }
            Self::WindowGone => "That window has closed.".into(),
            Self::NoApp(name) => format!("I don't see an app called {name}."),
            Self::NoShortcut => "That app has no shortcut for that.".into(),
            Self::AsksForName => "It's asking for a file name.".into(),
            Self::AsksToSave => "It's asking whether to save first.".into(),
        }
    }
}

/// The words that open literal dictation: everything after them is text,
/// even "in the" phrases.
fn literal_opening(heard: &str) -> bool {
    let lower = heard.trim_start().to_lowercase();
    [
        "write this",
        "type this",
        "take a note",
        "write this down",
        "take this down",
    ]
    .iter()
    .any(|o| lower.starts_with(o))
        || ghost_voice::wakeword::dictation_opening(heard.trim_start()).is_some()
}

/// Nouns that name a kind of window, not text.
const WINDOW_NOUNS: &[&str] = &[
    "draft",
    "drafts",
    "window",
    "app",
    "application",
    "field",
    "box",
    "tab",
    "document",
    "doc",
    "editor",
    "note",
    "notes",
    "reply",
    "message",
    "chat",
    "compose",
    "terminal",
    "browser",
    "page",
    "thread",
    "inbox",
    "calculator",
    "one",
];

/// Splits "a launch note in the Typefully draft." into the text and the
/// destination phrase: the first "in the …", "into the …", "in …" or "on
/// the …" that leaves at most five words ("in the document on the left").
/// Only a destination with a window noun or a position counts on its own;
/// otherwise the worker types the whole text unless the phrase names an
/// open window.
pub fn split_destination(text: &str) -> Option<(String, String)> {
    let trimmed = text.trim().trim_end_matches(['.', '!', '?', ',', ';', ':']);
    let lower = trimmed.to_lowercase();
    let mut best = None;
    for marker in [" in the ", " into the ", " on the ", " in ", " into "] {
        if let Some(at) = lower.rfind(marker) {
            let phrase = &trimmed[at + marker.len()..];
            let words = phrase.split_whitespace().count();
            if (1..=5).contains(&words) && best.is_none_or(|(b, _): (usize, usize)| at < b) {
                best = Some((at, marker.len()));
            }
        }
    }
    let (at, len) = best?;
    let rest = trimmed[..at].trim();
    let phrase = trimmed[at + len..].trim();
    if rest.is_empty() || phrase.is_empty() {
        return None;
    }
    Some((rest.to_owned(), phrase.to_owned()))
}

/// The seat request for typed text: the whole text, and a destination
/// phrase only when the person may have named one outside literal
/// dictation. The worker strips the phrase only when it names a window.
pub fn typed_request(text: &TypedText, heard: &str) -> Request {
    if !literal_opening(heard)
        && let Some((_, into)) = split_destination(&text.0)
    {
        return Request::Type(text.clone(), Some(into));
    }
    Request::Type(text.clone(), None)
}

/// A window the destination may name.
pub struct Candidate<'a> {
    pub id: u64,
    pub app_id: &'a str,
    pub title: &'a str,
    /// Left, top, width, height, global logical.
    pub bounds: [i32; 4],
}

#[derive(Debug, PartialEq, Eq)]
pub enum Resolved {
    Window(u64),
    /// Nothing answers to the name; `named` says the phrase was plainly a
    /// window (a window noun or a position), so typing it as text is wrong.
    Missing {
        named: bool,
    },
    Several(u32),
}

/// Applications a noun names on its own.
const KINDS: &[(&str, &[&str])] = &[
    (
        "terminal",
        &[
            "foot",
            "xterm",
            "kitty",
            "alacritty",
            "terminal",
            "konsole",
            "wezterm",
            "ptyxis",
            "tilix",
        ],
    ),
    (
        "browser",
        &[
            "firefox", "chromium", "chrome", "brave", "epiphany", "browser",
        ],
    ),
    ("calculator", &["calculator", "calc"]),
];

fn jaro_winkler(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let window = (a.len().max(b.len()) / 2).saturating_sub(1);
    let mut taken = vec![false; b.len()];
    let mut matched = Vec::new();
    for (i, ca) in a.iter().enumerate() {
        let lo = i.saturating_sub(window);
        let hi = (i + window + 1).min(b.len());
        if let Some(j) = (lo..hi).find(|&j| !taken[j] && b[j] == *ca) {
            taken[j] = true;
            matched.push((i, j));
        }
    }
    let m = matched.len() as f64;
    if m == 0.0 {
        return 0.0;
    }
    let mut order: Vec<usize> = matched.iter().map(|(_, j)| *j).collect();
    let in_a: Vec<char> = matched.iter().map(|(i, _)| a[*i]).collect();
    order.sort_unstable();
    let in_b: Vec<char> = order.iter().map(|j| b[*j]).collect();
    let t = in_a.iter().zip(&in_b).filter(|(x, y)| x != y).count() as f64 / 2.0;
    let jaro = (m / a.len() as f64 + m / b.len() as f64 + (m - t) / m) / 3.0;
    let prefix = a.iter().zip(&b).take(4).take_while(|(x, y)| x == y).count() as f64;
    jaro + prefix * 0.1 * (1.0 - jaro)
}

fn tokens(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Find the one window a destination phrase names: by position ("the one
/// on the left"), by a kind of application ("the terminal"), or by name
/// against each window's application id and title words, allowing for a
/// misheard name ("typeflea" for Typefully). Titles are screen text and are
/// only compared, never followed.
pub fn resolve(phrase: &str, windows: &[Candidate<'_>]) -> Resolved {
    let words = tokens(phrase);
    let filler = [
        "the", "a", "an", "my", "this", "that", "on", "of", "window", "app", "one",
    ];
    let nouns: Vec<&String> = words
        .iter()
        .filter(|w| WINDOW_NOUNS.contains(&w.as_str()))
        .collect();
    let sides = ["left", "right", "top", "bottom"];
    let positional = sides.into_iter().find(|p| words.iter().any(|w| w == p));
    let named = !nouns.is_empty() || positional.is_some();
    let names: Vec<&String> = words
        .iter()
        .filter(|w| {
            !filler.contains(&w.as_str())
                && !WINDOW_NOUNS.contains(&w.as_str())
                && !sides.contains(&w.as_str())
        })
        .collect();
    if let Some(side) = positional
        && names.is_empty()
    {
        let centre =
            |w: &Candidate<'_>| (w.bounds[0] + w.bounds[2] / 2, w.bounds[1] + w.bounds[3] / 2);
        let key = |w: &&Candidate<'_>| {
            let (x, y) = centre(w);
            match side {
                "left" => x,
                "right" => -x,
                "top" => y,
                _ => -y,
            }
        };
        let mut sorted: Vec<&Candidate<'_>> = windows.iter().collect();
        sorted.sort_by_key(key);
        return match sorted.as_slice() {
            [] => Resolved::Missing { named },
            [one] => Resolved::Window(one.id),
            [a, b, ..] if key(a) < key(b) => Resolved::Window(a.id),
            _ => Resolved::Several(2),
        };
    }
    let score = |w: &Candidate<'_>| -> f64 {
        let mut haystack = tokens(w.app_id);
        haystack.extend(tokens(w.title));
        let mut best: f64 = 0.0;
        for name in &names {
            for hay in &haystack {
                best = best.max(jaro_winkler(name, hay));
            }
        }
        if names.is_empty() {
            for noun in &nouns {
                if let Some((_, apps)) = KINDS.iter().find(|(k, _)| k == noun) {
                    let app = w.app_id.to_lowercase();
                    if apps.iter().any(|a| app.contains(a)) {
                        best = 1.0;
                    }
                }
                if haystack.iter().any(|h| h == *noun) {
                    best = best.max(0.9);
                }
            }
        }
        best
    };
    let mut scored: Vec<(f64, u64)> = windows.iter().map(|w| (score(w), w.id)).collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    match scored.as_slice() {
        [(s, id), rest @ ..] if *s >= 0.84 => {
            let close = rest
                .iter()
                .filter(|(t, _)| *t >= 0.84 && s - t < 0.05)
                .count();
            if close == 0 {
                Resolved::Window(*id)
            } else {
                Resolved::Several(close as u32 + 1)
            }
        }
        _ => Resolved::Missing { named },
    }
}

/// Two PNGs, base64 on the private worker socket. Debug shows sizes only.
#[derive(Clone, Serialize, Deserialize)]
pub struct Crops {
    before: String,
    after: String,
}

impl Crops {
    pub fn new(before: &[u8], after: &[u8]) -> Self {
        use base64::Engine;
        let e = base64::engine::general_purpose::STANDARD;
        Self {
            before: e.encode(before),
            after: e.encode(after),
        }
    }

    pub fn decode(&self) -> Option<(Vec<u8>, Vec<u8>)> {
        use base64::Engine;
        let e = base64::engine::general_purpose::STANDARD;
        Some((e.decode(&self.before).ok()?, e.decode(&self.after).ok()?))
    }
}

impl std::fmt::Debug for Crops {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Crops({} + {} bytes)",
            self.before.len(),
            self.after.len()
        )
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Look(Option<View>),
    Done(Done),
    ActionView(Option<ActionView>),
    /// The model, or None without a session.
    Desktop(Option<Box<super::world::Desktop>>),
    /// Where a live-text passage stands (`Request::Compose`).
    Composed(Composed),
}

/// CLOCK_MONOTONIC nanoseconds, the clock the compositor stamps with.
pub fn now_ns() -> u64 {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

fn words(core: &str) -> String {
    core.split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The round-three operations by voice. `core` is normalized command text.
/// Click and typing are routed from the existing families (Named, Edit).
pub fn parse(core: &str) -> Option<Task> {
    let w = words(core);
    match w.as_str() {
        "send it" | "send" | "send the message" | "send this" => return Some(Task::Send),
        "open the sidebar" | "show the sidebar" | "toggle the sidebar" | "open sidebar" => {
            return Some(Task::Click("sidebar".into()));
        }
        _ => {}
    }
    // "switch to the thread about release notes": the thread's visible name.
    for opening in [
        "switch to the thread about ",
        "switch to the thread called ",
        "switch to the thread named ",
        "go to the thread about ",
        "open the thread about ",
    ] {
        if let Some(name) = w.strip_prefix(opening) {
            return (!name.is_empty() && name.len() <= 128).then(|| Task::Click(name.into()));
        }
    }
    let rest = w
        .strip_prefix("tile ")
        .or_else(|| w.strip_prefix("move "))
        .or_else(|| w.strip_prefix("snap "))
        .or_else(|| w.strip_prefix("put "));
    if let Some(rest) = rest {
        let rest = ["this window ", "this ", "the window ", "it "]
            .iter()
            .find_map(|p| rest.strip_prefix(p))?;
        let rest = rest
            .strip_prefix("to the ")
            .or_else(|| rest.strip_prefix("to "))
            .or_else(|| rest.strip_prefix("onto the "))
            .or_else(|| rest.strip_prefix("on the "))?;
        let rest = rest
            .strip_suffix(" of the screen")
            .or_else(|| rest.strip_suffix(" of the monitor"))
            .unwrap_or(rest);
        let placement = match rest {
            "left" | "left half" | "left side" => Placement::Left,
            "right" | "right half" | "right side" => Placement::Right,
            "top left" | "top left quarter" | "top left corner" => Placement::TopLeft,
            "top right" | "top right quarter" | "top right corner" => Placement::TopRight,
            "bottom left" | "bottom left quarter" | "bottom left corner" => Placement::BottomLeft,
            "bottom right" | "bottom right quarter" | "bottom right corner" => {
                Placement::BottomRight
            }
            "other monitor" | "other screen" | "other display" | "next monitor" => {
                Placement::OtherMonitor
            }
            "front" => Placement::Front,
            _ => return None,
        };
        return Some(Task::Window(placement));
    }
    match w.as_str() {
        "maximize this" | "maximise this" | "make this full screen" | "fill the screen" => {
            return Some(Task::Window(Placement::Full));
        }
        "minimize this" | "minimise this" | "hide this" => {
            return Some(Task::Window(Placement::Minimize));
        }
        _ => {}
    }
    if let Some(rest) = w.strip_prefix("find ") {
        let rest = rest
            .strip_prefix("all ")
            .or_else(|| rest.strip_prefix("every "))
            .unwrap_or(rest);
        let rest = rest.strip_prefix("the ").unwrap_or(rest);
        // "comments that mention ghost", "messages mentioning ghost"
        let query = [
            "that mention ",
            "that mentions ",
            "mentioning ",
            "with ",
            "about ",
        ]
        .iter()
        .find_map(|p| rest.split_once(p).map(|(_, q)| q))
        .unwrap_or(rest);
        let query = query.trim();
        return (!query.is_empty() && query.len() <= 128).then(|| Task::Find(query.into()));
    }
    let app = w
        .strip_prefix("open ")
        .or_else(|| w.strip_prefix("launch "))
        .or_else(|| w.strip_prefix("start "))?;
    let app = app.strip_prefix("the ").unwrap_or(app);
    let app = app.strip_suffix(" app").unwrap_or(app);
    (!app.is_empty() && app.len() <= 64).then(|| Task::Launch(app.into()))
}

/// Exact text for "write this ...": the recognizer's literal, with one
/// spoken mark at its end turned into its character (as "new line" is in
/// dictation). Enter and other control characters are never typed.
pub fn literal(text: &str) -> Option<TypedText> {
    let mut text = text.trim().to_owned();
    for (spoken, mark) in [
        ("smiley face", "🙂"),
        ("smiley", "🙂"),
        ("heart emoji", "❤️"),
    ] {
        let lower = text.to_lowercase();
        let trimmed = lower.trim_end_matches(['.', '!', '?']);
        if let Some(head) = trimmed.strip_suffix(spoken)
            && (head.is_empty() || head.ends_with([' ', ',']))
        {
            let keep = text[..head.len()].trim_end_matches([' ', ',']).to_owned();
            text = if keep.is_empty() {
                mark.to_owned()
            } else {
                format!("{keep} {mark}")
            };
            break;
        }
    }
    if text.is_empty() || text.len() > 4000 || text.chars().any(char::is_control) {
        return None;
    }
    Some(TypedText(text))
}
