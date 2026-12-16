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
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, zeroize::ZeroizeOnDrop)]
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
    /// One numbered candidate from the view the worker announced.
    Click {
        view: u64,
        number: u64,
    },
    Type(TypedText),
    Window(Placement),
    Launch(String),
    Find(String),
    /// The words heard so far, in a bubble at the pointer; None hides it.
    Bubble(Option<TypedText>),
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
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub view: u64,
    pub labels: Vec<Label>,
    pub windows: Vec<WindowInfo>,
    /// Producer time of the export the labels were read from (monotonic ns).
    pub frame_ns: u64,
    /// When the map had current text for it (monotonic ns).
    pub ready_ns: u64,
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
}

impl Done {
    pub fn refused(outcome: Outcome) -> Self {
        Self {
            outcome,
            times: Times::default(),
            crops: None,
            count: 0,
        }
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
