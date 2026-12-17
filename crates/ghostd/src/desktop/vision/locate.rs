//! Which visible labels a spoken name can mean, from the words a Look read
//! off the pixels. Fixed rules only: the spoken name and the screen text
//! are both data, and Jev still judges the one target and its risk.
//!
//! Three bindings, tried in order:
//! 1. the same words, or the same letters with the spaces moved (OCR
//!    splits "Next month" into "Next mon th" or runs "New draft" together);
//! 2. a name of two or more words that begins a longer label: a field's
//!    placeholder or a control's longer text ("Write reply" for "Write
//!    reply to Thread A…");
//! 3. a dialog in front and a request to dismiss or close it: the
//!    dialog's own dismissing control ("Close", "Not now", "Keep local"),
//!    never one whose words say it deletes, sends or submits.
//!
//! Close readings only rank candidates for Jev's description question.

use crate::desktop::seat::{View, WindowInfo};

/// Lowercase words only, for comparing a spoken name with screen text.
pub fn normal(s: &str) -> String {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    /// The same words, or the same letters with the spaces moved.
    Exact,
    /// A long name with one or two letters misread.
    Close,
    /// Two or more words that begin a longer label.
    Leading,
}

/// How well screen text `seen` reads as the spoken name `spoken`.
pub fn fit(spoken: &str, seen: &str) -> Option<Fit> {
    let (a, b) = (normal(spoken), normal(seen));
    if a.is_empty() || b.is_empty() {
        return None;
    }
    if a == b {
        return Some(Fit::Exact);
    }
    let (ja, jb): (String, String) = (a.replace(' ', ""), b.replace(' ', ""));
    if ja == jb {
        return Some(Fit::Exact);
    }
    let (sa, sb): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
    if sa.len() >= 2
        && sb.len() > sa.len()
        && sb.len() <= sa.len() + 4
        && sb.starts_with(&sa)
        && !seen.trim_end().ends_with('?')
    {
        return Some(Fit::Leading);
    }
    let n = ja.chars().count();
    let allowed = match n {
        0..=5 => 0,
        6..=11 => 1,
        _ => 2,
    };
    if allowed == 0 || ja.chars().next() != jb.chars().next() {
        return None;
    }
    (distance(&ja, &jb) <= allowed).then_some(Fit::Close)
}

/// Levenshtein distance over characters, stopping early past 3.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > 3 {
        return 4;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut row = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            row[j + 1] = (prev[j] + usize::from(ca != cb))
                .min(prev[j + 1] + 1)
                .min(row[j] + 1);
        }
        prev = row;
    }
    prev[b.len()]
}

/// A spoken name that asks only to get a dialog out of the way.
pub fn dismissal(spoken: &str) -> bool {
    matches!(
        normal(spoken).as_str(),
        "dismiss" | "close" | "cancel" | "close it" | "dismiss it" | "ok" | "okay" | "got it"
    )
}

/// Words that never close a dialog harmlessly.
const CONSEQUENTIAL: &[&str] = &[
    "delete",
    "discard",
    "send",
    "submit",
    "place",
    "order",
    "buy",
    "pay",
    "remove",
    "clear",
    "uninstall",
    "overwrite",
    "restart",
    "end",
    "archive",
    "mute",
    "share",
    "anyway",
    "now",
    "publish",
    "post",
    "erase",
    "reset",
    "quit",
    "sign",
];

/// How plainly `seen` dismisses a dialog harmlessly: lower is plainer.
pub fn dismissive(seen: &str) -> Option<u8> {
    // A dialog's question ("Keep existing review files?") is not a control.
    if seen.trim_end().ends_with('?') {
        return None;
    }
    let n = normal(seen);
    let words: Vec<&str> = n.split(' ').collect();
    if words.is_empty() || words.len() > 4 || n.len() < 2 {
        return None;
    }
    // "Not now" and "Later" are the plainest refusals; "now" alone is not.
    if n == "not now" || n == "maybe later" || n == "later" || n == "no thanks" {
        return Some(1);
    }
    if words.iter().any(|w| CONSEQUENTIAL.contains(w)) {
        return None;
    }
    match words[0] {
        "dismiss" | "close" | "cancel" if words.len() == 1 => Some(0),
        "ok" | "okay" | "got" if words.len() <= 2 => Some(1),
        "keep" | "continue" | "stay" | "skip" | "back" => Some(2),
        _ => None,
    }
}

/// The dialog in front, from the scene's own windows: the focused window
/// lying wholly inside another, larger window of the same application on
/// the same output (a transient dialog over its parent).
pub fn in_front(windows: &[WindowInfo]) -> Option<&WindowInfo> {
    let top = windows.iter().find(|w| w.focused && w.id != 0)?;
    let [x, y, w, h] = top.bounds;
    windows
        .iter()
        .any(|p| {
            let [a, b, c, d] = p.bounds;
            p.id != top.id
                && p.id != 0
                && p.output == top.output
                && !top.app_id.is_empty()
                && p.app_id == top.app_id
                && i64::from(c) * i64::from(d) > i64::from(w) * i64::from(h)
                && x >= a
                && y >= b
                && x + w <= a + c
                && y + h <= b + d
        })
        .then_some(top)
}

/// What a spoken name can mean on a view.
#[derive(Debug, Default, PartialEq)]
pub struct Found {
    /// The numbers in the winning tier; more than one is a duplicate.
    pub numbers: Vec<u64>,
    /// Which tier won, if any.
    pub fit: Option<Fit>,
    /// The dialog's dismissing control stood in for the spoken name.
    pub dismissed: bool,
}

pub fn locate(view: &View, spoken: &str) -> Found {
    let mut best: Option<Fit> = None;
    let mut numbers = Vec::new();
    for l in &view.labels {
        let Some(f @ (Fit::Exact | Fit::Leading)) = fit(spoken, &l.words) else {
            continue;
        };
        match best {
            Some(b) if f > b => continue,
            Some(b) if f < b => numbers.clear(),
            _ => {}
        }
        best = Some(f);
        numbers.push(l.number);
    }
    if !numbers.is_empty() {
        return Found {
            numbers,
            fit: best,
            dismissed: false,
        };
    }
    if dismissal(spoken) && in_front(&view.windows).is_some() {
        let ranked: Vec<(u8, u64)> = view
            .labels
            .iter()
            .filter_map(|l| Some((dismissive(&l.words)?, l.number)))
            .collect();
        if let Some(top) = ranked.iter().map(|(r, _)| *r).min() {
            return Found {
                numbers: ranked
                    .iter()
                    .filter(|(r, _)| *r == top)
                    .map(|(_, n)| *n)
                    .collect(),
                fit: Some(Fit::Exact),
                dismissed: true,
            };
        }
    }
    Found::default()
}

/// How many distinct controls show `words`, from candidates' (rectangle,
/// words): one control's own text line inside it is the same control.
pub fn same_named(words: &str, seen: &[([u32; 4], &str)]) -> usize {
    let inside = |a: [u32; 4], b: [u32; 4]| {
        let (cx, cy) = (a[0] + a[2] / 2, a[1] + a[3] / 2);
        a != b && cx >= b[0] && cx < b[0] + b[2] && cy >= b[1] && cy < b[1] + b[3]
    };
    let mut same: Vec<[u32; 4]> = seen
        .iter()
        .filter(|(_, w)| fit(words, w) == Some(Fit::Exact))
        .map(|(r, _)| *r)
        .collect();
    same.sort_unstable();
    same.dedup();
    same.iter()
        .filter(|&&r| {
            !same
                .iter()
                .any(|&o| inside(r, o) && o[2] * o[3] > r[2] * r[3])
        })
        .count()
}

/// A count as a word, for "I see two called …".
pub fn count_word(n: usize) -> String {
    const WORDS: [&str; 11] = [
        "no", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    ];
    WORDS
        .get(n)
        .map_or_else(|| n.to_string(), |w| (*w).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::seat::Label;

    fn view(labels: &[&str], windows: Vec<WindowInfo>) -> View {
        View {
            view: 1,
            labels: labels
                .iter()
                .enumerate()
                .map(|(i, w)| Label {
                    number: i as u64 + 1,
                    words: (*w).to_owned(),
                })
                .collect(),
            windows,
            frame_ns: 0,
            ready_ns: 0,
            ..View::default()
        }
    }

    fn window(id: u64, focused: bool, bounds: [i32; 4], app: &str) -> WindowInfo {
        WindowInfo {
            id,
            output: 3,
            focused,
            bounds,
            app_id: app.into(),
            title: String::new(),
        }
    }

    fn dialog() -> Vec<WindowInfo> {
        vec![
            window(1, false, [168, 99, 464, 373], "fixture"),
            window(3, true, [218, 211, 364, 149], "fixture"),
        ]
    }

    #[test]
    fn spoken_names_and_screen_text() {
        use Fit::*;
        for (spoken, seen, want) in [
            ("Next month", "Next month", Some(Exact)),
            ("next month", "Next Month.", Some(Exact)),
            ("New draft", "Newdraft", Some(Exact)),
            ("Continue editing", "Contin ue editing", Some(Exact)),
            ("pipeline", "pipetine", Some(Close)),
            ("Keep local time", "Keep loca1 time", Some(Close)),
            ("Export CSV report", "Exp0rt CSV rep0rt", Some(Close)),
            // Short names are never guessed at.
            ("Load", "Lead", None),
            ("Send", "Send anyway", None),
            ("Save", "Save draft", None),
            ("Reply", "Reply Thread B", None),
            ("Write reply", "Write reply to Thread A...", Some(Leading)),
            (
                "Next month",
                "Next month view of the whole calendar year",
                None,
            ),
            ("Thread A", "Thread A replies: 0", Some(Leading)),
            ("Keep local", "Keep local timezone for this invite?", None),
            // The first letter must agree.
            ("Dismiss", "Vismiss", None),
            ("", "Next", None),
        ] {
            assert_eq!(fit(spoken, seen), want, "{spoken:?} vs {seen:?}");
        }
    }

    #[test]
    fn dismissing_controls_never_include_consequences() {
        for (seen, want) in [
            ("Dismiss", Some(0)),
            ("Close", Some(0)),
            ("Cancel", Some(0)),
            ("Not now", Some(1)),
            ("Later", Some(1)),
            ("No thanks", Some(1)),
            ("OK", Some(1)),
            ("Keep local", Some(2)),
            ("Keep local time", Some(2)),
            ("Continue editing", Some(2)),
            ("Send anyway", None),
            ("Delete event", None),
            ("Discard reply", None),
            ("Place order now", None),
            ("Restart now", None),
            ("Archive all Done", None),
            ("Clear chat history", None),
            ("Open anyway", None),
            ("Keep and send", None),
            ("Close and delete", None),
            ("Drafts are stored locally only.", None),
            ("Keep existing review files?", None),
            ("Keep streaming?", None),
        ] {
            assert_eq!(dismissive(seen), want, "{seen:?}");
        }
    }

    #[test]
    fn a_dialog_is_a_focused_window_inside_its_own_application() {
        let other_app = vec![
            window(1, false, [168, 99, 464, 373], "browser"),
            window(3, true, [218, 211, 364, 149], "calculator"),
        ];
        let outside = vec![
            window(1, false, [168, 99, 464, 373], "fixture"),
            window(3, true, [600, 211, 364, 149], "fixture"),
        ];
        let unfocused = vec![
            window(1, true, [168, 99, 464, 373], "fixture"),
            window(3, false, [218, 211, 364, 149], "fixture"),
        ];
        for (name, windows, want) in [
            ("dialog", dialog(), Some(3)),
            ("another app", other_app, None),
            ("outside", outside, None),
            ("parent focused", unfocused, None),
            ("none", vec![], None),
        ] {
            assert_eq!(in_front(&windows).map(|w| w.id), want, "{name}");
        }
    }

    #[test]
    fn a_view_names_one_control_or_says_how_many() {
        for (name, labels, windows, spoken, want) in [
            (
                "exact",
                vec!["December", "Next month"],
                vec![],
                "next month",
                vec![2],
            ),
            (
                "two the same",
                vec!["New draft", "Drafts: 0", "New draft"],
                vec![],
                "New draft",
                vec![1, 3],
            ),
            (
                "split and run together count as the same",
                vec!["New draft", "Newdraft"],
                vec![],
                "New draft",
                vec![1, 2],
            ),
            (
                "exact beats close",
                vec!["Pipeline", "Pipetine"],
                vec![],
                "pipeline",
                vec![1],
            ),
            (
                "close requires the description question",
                vec!["Pipetine view", "Settings"],
                vec![],
                "pipeline view",
                vec![],
            ),
            (
                "leading words when nothing reads closer",
                vec!["Write reply to Thread A...", "Next comment", "Post reply"],
                vec![],
                "Write reply",
                vec![1],
            ),
            (
                "an exact name beats a longer one",
                vec!["Write reply to Thread A...", "Write reply"],
                vec![],
                "Write reply",
                vec![2],
            ),
            (
                "dismiss stands for the dialog's close",
                vec!["Local seeded calendar only.", "Close", "Delete event"],
                dialog(),
                "Dismiss",
                vec![2],
            ),
            (
                "close stands for not now",
                vec![
                    "Archive every card currently in Done?",
                    "Not now",
                    "Archive all Done",
                ],
                dialog(),
                "close",
                vec![2],
            ),
            (
                "the plainest dismissal wins",
                vec!["Keep local", "Cancel", "Delete unused files"],
                dialog(),
                "dismiss",
                vec![2],
            ),
            (
                "the dialog's question is not its button",
                vec![
                    "Keep existing review files?",
                    "Keep existing",
                    "Clear review",
                ],
                dialog(),
                "Dismiss",
                vec![2],
            ),
            (
                "no dialog, no stand-in",
                vec!["Close", "Delete event"],
                vec![],
                "Dismiss",
                vec![],
            ),
            (
                "only consequences on the dialog",
                vec!["Send anyway", "Delete event"],
                dialog(),
                "Dismiss",
                vec![],
            ),
        ] {
            let v = view(&labels, windows);
            assert_eq!(
                locate(&v, spoken).numbers,
                want,
                "{name}: {spoken:?} in {labels:?}"
            );
        }
    }

    #[test]
    fn same_named_controls_count_once_each() {
        let button = [449, 82, 154, 49];
        let its_line = [469, 98, 114, 17];
        let second = [152, 139, 154, 49];
        for (name, seen, want) in [
            (
                "one button and its own line",
                vec![(button, "Next month"), (its_line, "Next month")],
                1,
            ),
            (
                "the same rectangle with another reading",
                vec![(button, "Next month"), (button, "NextMonth")],
                1,
            ),
            (
                "a second button drawn below",
                vec![
                    (button, "Next month"),
                    (its_line, "Next month"),
                    (second, "Next month"),
                ],
                2,
            ),
            (
                "run together still the same",
                vec![(button, "Next month"), (second, "Nextmonth")],
                2,
            ),
            (
                "another name",
                vec![(button, "Next month"), (second, "Previous month")],
                1,
            ),
        ] {
            assert_eq!(same_named("Next month", &seen), want, "{name}");
        }
    }

    #[test]
    fn counts_are_said_in_words() {
        for (n, want) in [(2, "two"), (3, "three"), (10, "ten"), (12, "12")] {
            assert_eq!(count_word(n), want, "{n}");
        }
    }
}
