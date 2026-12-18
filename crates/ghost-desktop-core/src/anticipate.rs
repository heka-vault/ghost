//! Volatile hints only. No action, ticket, mode setter or transport. Times are
//! monotonic milliseconds. Drop the outstanding job and its hints on Stop.
use std::collections::HashSet;

#[cfg(test)]
#[path = "anticipate/tests.rs"]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Desktop,
    Literal,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Context {
    pub session: u64,
    pub turn: u64,
    pub mode: Mode,
    /// Advance even on return to identical focus, document, workspace or view.
    pub epoch: u64,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Question {
    Endpoint,
    Targets,
    Repair,
    Resolver,
}

#[derive(Clone, Copy)]
pub struct Job {
    context: Context,
    start: u64,
    limit: u64,
}

impl Job {
    /// Caller retains only the latest job per question. Outer deadline
    /// includes any queue time. Cancellation is supplied by the owner.
    pub fn new(context: Context, start: u64, deadline: u64, question: Question) -> Self {
        let budget = match question {
            Question::Endpoint => 35,
            Question::Targets => 25,
            Question::Repair => 40,
            Question::Resolver => 5,
        };
        Self {
            context,
            start,
            limit: deadline.min(start.saturating_add(budget)),
        }
    }

    pub fn accepts(self, current: Context, now: u64, cancelled: bool) -> bool {
        !cancelled
            && current.mode == Mode::Desktop
            && self.context == current
            && (self.start..self.limit).contains(&now)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Done,
    Continuing,
    Unknown,
}

impl End {
    /// Experiment against the normal 200 ms segment timer. Never finalizes text.
    pub fn timer_ms(self) -> u64 {
        if self == Self::Done { 100 } else { 200 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repair {
    KeepFirst,
    ReplaceTarget,
    Cancel,
    Ambiguous,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Exact,
    LocalChooser,
    Menu,
    Abstain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    Reliable,
    Weak,
    Missing,
}

/// Caller computes exact count across the full current view. The chooser
/// may only suggest an offer, never supply the final selection.
pub fn route(
    mode: Mode,
    repair: Repair,
    exact: usize,
    quality: Quality,
    margin: u8,
    remaining_ms: u64,
) -> Route {
    if mode != Mode::Desktop || matches!(repair, Repair::Cancel | Repair::Ambiguous) {
        return Route::Abstain;
    }
    match (exact, quality) {
        _ if remaining_ms == 0 => Route::Abstain,
        (_, Quality::Missing) => Route::Abstain,
        _ if repair == Repair::ReplaceTarget => Route::Menu,
        (1, Quality::Reliable) => Route::Exact,
        (0, Quality::Reliable) if margin >= 15 && remaining_ms >= 20 => Route::LocalChooser,
        _ => Route::Menu,
    }
}

/// A plan for a passive observer, never evidence of an effect by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observer {
    Checked(bool),
    Focus(u64),
    Receipt(u64),
}

/// All visible semantic names and relations, including disabled duplicates.
/// Supply checked window-relative extents and stable identities from one scan.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Control<'a> {
    pub id: u64,
    pub role: &'a str,
    pub labels: &'a [&'a str],
    pub bounds: [i32; 4],
    pub activatable: bool,
    pub observer: Observer,
}

pub struct Scan<'a> {
    pub at: u64,
    pub controls: &'a [Control<'a>],
}

fn valid(s: &str) -> bool {
    s.len() <= 192 && !s.chars().any(char::is_control)
}

impl Scan<'_> {
    fn valid(&self, now: u64) -> bool {
        let mut ids = HashSet::new();
        self.controls.len() <= 512
            && now.checked_sub(self.at).is_some_and(|age| age < 750)
            && self.controls.iter().all(|c| {
                let [x, y, w, h] = c.bounds;
                ids.insert(c.id)
                    && !c.role.is_empty()
                    && valid(c.role)
                    && x >= 0
                    && y >= 0
                    && w > 0
                    && h > 0
                    && x.checked_add(w).is_some()
                    && y.checked_add(h).is_some()
                    && c.labels.len() <= 17
                    && c.labels.iter().all(|s| valid(s))
            })
    }
}

fn normalize(s: &str) -> String {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn slot(words: &str) -> Option<&str> {
    let words = words.strip_prefix("please ").unwrap_or(words);
    let words = words.strip_suffix(" please").unwrap_or(words);
    words
        .strip_prefix("click ")
        .or_else(|| words.strip_prefix("activate "))
}

fn parse(raw: &str) -> (Repair, String) {
    if !valid(raw) || raw.contains(['"', '“', '”', '…']) || raw.contains("...") {
        return (Repair::Ambiguous, String::new());
    }
    let text = normalize(raw);
    let Some(target) = slot(&text) else {
        return (Repair::Ambiguous, String::new());
    };
    let words: Vec<_> = target.split_whitespace().collect();
    if words.iter().any(|w| {
        matches!(
            *w,
            "cancel" | "stop" | "never" | "not" | "dont" | "don" | "scratch" | "forget"
        )
    }) {
        return (Repair::Cancel, String::new());
    }
    let markers: Vec<_> = words
        .iter()
        .enumerate()
        .filter(|(_, w)| matches!(**w, "no" | "sorry" | "instead" | "actually"))
        .map(|(i, _)| i)
        .collect();
    match markers.as_slice() {
        [] => (Repair::KeepFirst, target.to_owned()),
        [i] if *i > 0 && *i + 1 < words.len() => {
            let replacement = words[i + 1..].join(" ");
            (Repair::ReplaceTarget, replacement)
        }
        _ => (Repair::Ambiguous, String::new()),
    }
}

/// Use a replacement only to prepare a spoken contrast. Never rewrite the
/// final command or route this string through the command parser.
pub fn replacement_for_offer(words: &str) -> Option<String> {
    let (kind, target) = parse(words);
    (kind == Repair::ReplaceTarget).then_some(target)
}

pub fn repair(words: &str) -> Repair {
    parse(words).0
}

/// Only shorten for a stable, closed grammar production. Unknown grammar
/// (including dictation, numbered offers and free text) keeps the long timer.
pub fn endpoint(
    mode: Mode,
    pause_ms: u64,
    previous: &str,
    words: &str,
    scan: &Scan<'_>,
    now: u64,
) -> End {
    if mode != Mode::Desktop
        || !valid(words)
        || !valid(previous)
        || !scan.valid(now)
        || !(20..35).contains(&pause_ms)
    {
        return End::Unknown;
    }
    let text = normalize(words);
    if matches!(text.as_str(), "click" | "activate")
        || words.trim_end().ends_with([',', '-', '…', ':'])
    {
        return End::Continuing;
    }
    let closed = matches!(
        text.as_str(),
        "show choices" | "only buttons" | "next choices" | "previous choices" | "help"
    );
    if !closed {
        if slot(&text).is_none() {
            return End::Unknown;
        }
        let (kind, target) = parse(words);
        if kind != Repair::KeepFirst
            || matches!(
                target.split_whitespace().last(),
                Some("as" | "and" | "or" | "the" | "to" | "on" | "with" | "but")
            )
        {
            return End::Continuing;
        }
        // A single word can acquire a qualifier even without a visible alias.
        if !target.contains(' ') {
            return End::Unknown;
        }
        let mut count = 0;
        for c in scan.controls {
            let mut exact = false;
            for label in c.labels {
                let label = normalize(label);
                if label != target && label.starts_with(&target) {
                    return End::Continuing;
                }
                exact |= label == target;
            }
            count += usize::from(exact);
        }
        if count != 1 {
            return End::Unknown;
        }
    }
    if normalize(previous) == text && !previous.trim_end().ends_with([',', '-', '…', ':']) {
        End::Done
    } else {
        End::Unknown
    }
}

// English consonant classes, with word boundaries. Only used to rank
// disposable preparations. A phonetic match can never validate one.
fn sounds(s: &str) -> Vec<u8> {
    s.bytes()
        .filter_map(|b| match b {
            b'b' | b'p' => Some(1),
            b'f' | b'v' => Some(2),
            b'c' | b'k' | b'g' | b'q' => Some(3),
            b'd' | b't' => Some(4),
            b's' | b'z' => Some(5),
            b'a' | b'e' | b'i' | b'o' | b'u' | b'h' | b'w' => None,
            _ => Some(b),
        })
        .collect()
}

fn score(target: &str, key: &[u8], label: &str) -> u8 {
    // Hand-set linear weights on exact, prefix and sound similarity.
    let prefix = label.starts_with(target);
    if prefix {
        return 90 + 10 * u8::from(label == target);
    }
    if !target.is_ascii() || !label.is_ascii() || key.len() < 3 {
        return 0;
    }
    let other = sounds(label);
    let distance = key.iter().zip(&other).filter(|(a, b)| a != b).count()
        + key.len().saturating_sub(other.len());
    if distance <= 1 {
        80 - 20 * distance as u8
    } else {
        0
    }
}

pub struct Prepared<'a> {
    context: Context,
    at: u64,
    prepared_at: u64,
    repair: Repair,
    items: Vec<Control<'a>>,
}

impl<'a> Prepared<'a> {
    pub fn hints(&self) -> &[Control<'a>] {
        &self.items
    }

    /// Consume once, after the final transcript has independently reached
    /// Action::Named. Repairs require a separate delivered offer and choice.
    pub fn confirm(
        self,
        current: Context,
        now: u64,
        final_words: &str,
        fresh: &Scan<'_>,
    ) -> Option<Control<'a>> {
        let (kind, target) = parse(final_words);
        if kind != Repair::KeepFirst
            || self.repair != Repair::KeepFirst
            || self.context != current
            || current.mode != Mode::Desktop
            || !fresh.valid(now)
            || fresh.at < self.prepared_at
            || now.checked_sub(self.at)? >= 750
        {
            return None;
        }
        let mut matches = fresh
            .controls
            .iter()
            .filter(|c| c.labels.iter().any(|label| normalize(label) == target));
        let hit = matches.next()?;
        if matches.next().is_some() || !hit.activatable {
            return None;
        }
        self.items.into_iter().find(|c| c == hit)
    }
}

/// One replaceable slot per turn. Pass the latest accepted partial revision
/// into confirm, even if final recognition changes its words.
pub fn prepare<'a>(
    context: Context,
    now: u64,
    words: &str,
    scan: &Scan<'a>,
    threshold: u8,
) -> Prepared<'a> {
    let mut result = Prepared {
        context,
        at: scan.at,
        prepared_at: now,
        repair: Repair::Ambiguous,
        items: vec![],
    };
    if context.mode != Mode::Desktop || !scan.valid(now) {
        return result;
    }
    let (kind, target) = parse(words);
    result.repair = kind;
    if target.chars().count() < 3 {
        return result;
    }
    let key = sounds(&target);
    let mut ranked = Vec::new();
    for c in scan.controls.iter().filter(|c| c.activatable) {
        let best = c
            .labels
            .iter()
            .map(|s| score(&target, &key, &normalize(s)))
            .max()
            .unwrap_or_default();
        if best > 0 && best >= threshold {
            ranked.push((best, c))
        }
    }
    ranked.sort_unstable_by_key(|(s, c)| (std::cmp::Reverse(*s), c.id));
    result
        .items
        .extend(ranked.into_iter().take(2).map(|(_, c)| *c));
    result
}
