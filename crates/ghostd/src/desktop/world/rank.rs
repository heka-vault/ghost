//! Ranking for spoken names against the model: windows and installed
//! applications. A score orders candidates and never vetoes one; sound-alike
//! similarity only widens the list (the operator's direction of 16 December:
//! intent, not words). `best` is set only when one candidate is plainly
//! meant; otherwise the decision engine chooses among the candidates.

use super::{
    AppCandidate, AppChoice, CANDIDATES, Desktop, Why, Win, WindowCandidate, WindowChoice,
    apps::{categories_for, folder_for, launcher_words},
    sites,
};

/// Lower case, letters and digits, single spaces.
pub fn normal(s: &str) -> String {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn tokens(s: &str) -> Vec<String> {
    normal(s)
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Jaro-Winkler similarity, 0 to 1.
pub fn similarity(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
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
    let in_a: Vec<char> = matched.iter().map(|(i, _)| a[*i]).collect();
    let mut order: Vec<usize> = matched.iter().map(|(_, j)| *j).collect();
    order.sort_unstable();
    let in_b: Vec<char> = order.iter().map(|j| b[*j]).collect();
    let t = in_a.iter().zip(&in_b).filter(|(x, y)| x != y).count() as f64 / 2.0;
    let jaro = (m / a.len() as f64 + m / b.len() as f64 + (m - t) / m) / 3.0;
    let prefix = a.iter().zip(&b).take(4).take_while(|(x, y)| x == y).count() as f64;
    jaro + prefix * 0.1 * (1.0 - jaro)
}

/// A rough sound key: consonants that sound alike merged, vowels after the
/// first letter and repeated sounds dropped ("grock" and "grok", "nautilus"
/// and "notilus", "fire fox" and "firefox" share a key).
pub fn sounds_like(word: &str) -> String {
    let w: Vec<char> = normal(word)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let mut out = String::new();
    let mut last = '\0';
    let mut i = 0;
    while i < w.len() {
        let c = w[i];
        let next = w.get(i + 1).copied().unwrap_or('\0');
        let (sound, skip) = match c {
            'p' if next == 'h' => ('f', 2),
            'c' if next == 'k' => ('k', 2),
            'c' if matches!(next, 'e' | 'i' | 'y') => ('s', 1),
            's' if next == 'h' => ('x', 2),
            'c' if next == 'h' => ('x', 2),
            't' if next == 'h' => ('t', 2),
            'c' | 'q' | 'g' => ('k', 1),
            'z' => ('s', 1),
            'v' => ('f', 1),
            'd' => ('t', 1),
            'b' => ('p', 1),
            'j' => ('x', 1),
            'x' => {
                if last != 'k' {
                    out.push('k');
                }
                ('s', 1)
            }
            'm' => ('n', 1),
            'a' | 'e' | 'i' | 'o' | 'u' | 'y' | 'h' | 'w' => {
                if out.is_empty() {
                    ('a', 1)
                } else {
                    i += 1;
                    last = '\0';
                    continue;
                }
            }
            other => (other, 1),
        };
        if sound != last {
            out.push(sound);
            last = sound;
        }
        i += skip;
    }
    out
}

/// Words that say nothing about which window or application.
const FILLER: &[&str] = &[
    "the",
    "a",
    "an",
    "my",
    "our",
    "your",
    "window",
    "windows",
    "app",
    "application",
    "program",
    "one",
    "on",
    "of",
    "in",
    "new",
    "please",
    "up",
];

fn names(phrase: &str) -> Vec<String> {
    tokens(phrase)
        .into_iter()
        .filter(|w| !FILLER.contains(&w.as_str()))
        .collect()
}

/// Best similarity of `name` to any of `hay`, and whether it was exact or
/// only sounded alike.
fn closest(name: &str, hay: &[String]) -> (f64, bool) {
    let mut best: f64 = 0.0;
    let mut exact = false;
    let key = sounds_like(name);
    for h in hay {
        if h == name {
            return (1.0, true);
        }
        let mut s = similarity(name, h);
        if key.len() >= 2 && key == sounds_like(h) {
            s = s.max(0.9);
        }
        if s > best {
            best = s;
            exact = false;
        }
    }
    (best, exact)
}

struct Scored {
    base: f64,
    bonus: f64,
    why: Why,
}

fn by_score<T>(list: &mut [(Scored, T)]) {
    list.sort_by(|(a, _), (b, _)| (b.base + b.bonus).total_cmp(&(a.base + a.bonus)));
}

/// A deterministic best only when the first is plainly meant: strong, and
/// either clearly ahead or tied with something it outranks by focus, the
/// last reference, stacking or being the default of its kind.
fn plainly<T>(list: &[(Scored, T)]) -> bool {
    match list {
        [(top, _), rest @ ..] if top.base >= 0.85 => rest
            .first()
            .is_none_or(|(next, _)| next.base < top.base - 0.04 || next.base == top.base),
        _ => false,
    }
}

const REFER_THIS: &[&str] = &[
    "this",
    "it",
    "this one",
    "here",
    "current",
    "current one",
    "focused",
    "focused one",
    "active",
    "active one",
];
const REFER_THAT: &[&str] = &[
    "that",
    "that one",
    "last one",
    "previous",
    "previous one",
    "same",
];

pub(super) fn windows(desktop: &Desktop, phrase: &str) -> WindowChoice {
    let all = normal(phrase);
    let words = names(phrase);
    let joined = words.join(" ");
    let referenced = desktop
        .referenced
        .filter(|id| desktop.window(*id).is_some());
    let focused = desktop.focused.filter(|id| desktop.window(*id).is_some());
    let candidate = |w: &Win, score: f64, why: Why| WindowCandidate {
        id: w.id,
        app_id: w.app_id.clone(),
        title: w.title.clone(),
        app_name: w
            .desktop_id
            .as_deref()
            .and_then(|id| desktop.apps.get(id))
            .map(|a| a.name.clone()),
        output: w.output,
        focused: w.focused,
        referenced: referenced == Some(w.id),
        minimized: w.minimized,
        score: (score * 1000.).round() / 1000.,
        why,
    };
    let stack_top = |w: &Win| {
        let peers = desktop
            .windows
            .iter()
            .filter(|o| o.output == w.output && o.minimized == w.minimized)
            .count()
            .max(1);
        f64::from(w.stack) / peers as f64
    };
    let tie = |w: &Win| {
        (if w.focused { 0.02 } else { 0. })
            + (if referenced == Some(w.id) { 0.015 } else { 0. })
            + 0.01 * stack_top(w)
            - (if w.minimized { 0.03 } else { 0. })
    };

    // "this", "that one": by reference, the rest after as alternatives.
    let refer = if REFER_THIS.contains(&joined.as_str()) || words.is_empty() && !all.is_empty() {
        focused.map(|id| (id, Why::Focused))
    } else if REFER_THAT.contains(&joined.as_str()) {
        referenced
            .map(|id| (id, Why::Referenced))
            .or(focused.map(|id| (id, Why::Focused)))
    } else {
        None
    };
    if let Some((id, why)) = refer {
        let mut list: Vec<(Scored, &Win)> = desktop
            .windows
            .iter()
            .filter(|w| !w.minimized)
            .map(|w| {
                let base = if w.id == id { 1.0 } else { 0.5 };
                (
                    Scored {
                        base,
                        bonus: tie(w),
                        why: if w.id == id { why } else { Why::Position },
                    },
                    w,
                )
            })
            .collect();
        by_score(&mut list);
        list.truncate(CANDIDATES);
        return WindowChoice {
            best: Some(id),
            candidates: list
                .into_iter()
                .map(|(s, w)| candidate(w, s.base, s.why))
                .collect(),
        };
    }

    // "the one on the left", "the window at the top".
    let side = ["left", "right", "top", "bottom"]
        .into_iter()
        .find(|s| words.iter().any(|w| w == s));
    let rest: Vec<&String> = words
        .iter()
        .filter(|w| {
            !matches!(
                w.as_str(),
                "left" | "right" | "top" | "bottom" | "side" | "at" | "to"
            )
        })
        .collect();
    if let Some(side) = side
        && rest.is_empty()
    {
        let output = desktop
            .focused_window()
            .and_then(|w| w.output)
            .or_else(|| desktop.outputs.first().map(|o| o.id));
        let mut shown: Vec<&Win> = desktop
            .windows
            .iter()
            .filter(|w| !w.minimized && w.output == output)
            .collect();
        let centre = |w: &Win| (w.bounds[0] + w.bounds[2] / 2, w.bounds[1] + w.bounds[3] / 2);
        let key = |w: &&Win| {
            let (x, y) = centre(w);
            match side {
                "left" => x,
                "right" => -x,
                "top" => y,
                _ => -y,
            }
        };
        shown.sort_by_key(key);
        let distinct = match shown.as_slice() {
            [a, b, ..] => key(a) < key(b),
            [_] => true,
            [] => false,
        };
        let n = shown.len().max(1) as f64;
        return WindowChoice {
            best: distinct.then(|| shown[0].id),
            candidates: shown
                .iter()
                .take(CANDIDATES)
                .enumerate()
                .map(|(i, w)| candidate(w, 1.0 - i as f64 / n * 0.5, Why::Position))
                .collect(),
        };
    }

    // By name, kind, keywords, or a name that sounds alike.
    let kinds = categories_for(&joined);
    let mut list: Vec<(Scored, &Win)> = Vec::new();
    for w in &desktop.windows {
        let app = w.desktop_id.as_deref().and_then(|id| desktop.apps.get(id));
        let mut hay = tokens(&w.app_id);
        hay.extend(tokens(&w.title));
        let mut named = Vec::new();
        if let Some(app) = app {
            named.extend(tokens(&app.name));
            named.extend(tokens(&app.exec));
        }
        hay.extend(named.iter().cloned());
        let mut keyed: Vec<String> = Vec::new();
        if let Some(app) = app {
            keyed.extend(app.generic_name.iter().flat_map(|g| tokens(g)));
            keyed.extend(app.keywords.iter().flat_map(|k| tokens(k)));
        }
        let mut best = Scored {
            base: 0.,
            bonus: tie(w),
            why: Why::Name,
        };
        if !kinds.is_empty()
            && (app.is_some_and(|a| kinds.iter().any(|k| a.is(k)))
                || kind_alias(&joined, &w.app_id))
        {
            best.base = 0.95;
            best.why = Why::Kind;
        }
        if !words.is_empty() {
            let mut sum = 0.;
            let mut all_exact = true;
            for name in &words {
                let (s, exact) = closest(name, &hay);
                sum += s;
                all_exact &= exact;
            }
            let mut avg = sum / words.len() as f64;
            // "fire fox" for Firefox: the words run together.
            if words.len() > 1 {
                let (whole, exact) = closest(&joined.replace(' ', ""), &hay);
                all_exact |= exact;
                avg = avg.max(whole);
            }
            let (score, why) = if all_exact {
                (1.0, Why::Name)
            } else {
                (avg * 0.95, Why::SoundsLike)
            };
            if score > best.base {
                best.base = score;
                best.why = why;
            }
            let keyed_hits = words.iter().filter(|n| keyed.contains(n)).count();
            if keyed_hits == words.len() && 0.9 > best.base {
                best.base = 0.9;
                best.why = Why::Keyword;
            }
        }
        if best.base >= 0.7 {
            list.push((best, w));
        }
    }
    by_score(&mut list);
    let best = plainly(&list).then(|| list[0].1.id);
    list.truncate(CANDIDATES);
    WindowChoice {
        best,
        candidates: list
            .into_iter()
            .map(|(s, w)| candidate(w, s.base, s.why))
            .collect(),
    }
}

/// A kind of window by its application id alone, for windows the catalog
/// does not know (a terminal started by hand).
fn kind_alias(kind: &str, app_id: &str) -> bool {
    let app = app_id.to_lowercase();
    let aliases: &[&str] = match categories_for(kind).first().copied() {
        Some("TerminalEmulator") => &[
            "foot",
            "xterm",
            "kitty",
            "alacritty",
            "terminal",
            "konsole",
            "wezterm",
            "ptyxis",
            "tilix",
            "kgx",
        ],
        Some("WebBrowser") => &[
            "firefox", "chromium", "chrome", "brave", "epiphany", "browser",
        ],
        Some("Calculator") => &["calculator", "calc"],
        Some("FileManager") => &["nautilus", "thunar", "dolphin", "nemo", "pcmanfm", "files"],
        Some("TextEditor") => &["editor", "gedit", "kate", "mousepad"],
        _ => &[],
    };
    aliases.iter().any(|a| app.contains(a))
}

pub(super) fn apps(desktop: &Desktop, phrase: &str) -> AppChoice {
    let words = names(phrase);
    let joined = words.join(" ");
    let catalog = &desktop.apps;
    // "Show me my applications", "what apps do I have", "list all apps".
    let asking: String = words
        .iter()
        .filter(|w| {
            !matches!(
                w.as_str(),
                "show"
                    | "me"
                    | "list"
                    | "see"
                    | "which"
                    | "what"
                    | "do"
                    | "i"
                    | "we"
                    | "have"
                    | "are"
                    | "there"
                    | "installed"
                    | "open"
                    | "so"
                    | "can"
            )
        })
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    let mut choice = AppChoice {
        launcher: launcher_words(&joined)
            || launcher_words(&normal(phrase))
            || (!asking.is_empty() && launcher_words(&asking)),
        folder: folder_for(catalog, &joined).cloned(),
        ..AppChoice::default()
    };
    // "Finder" is both: the file manager first, the list as an alternative.
    if (choice.launcher && joined != "finder") || joined.is_empty() {
        return choice;
    }
    // "My browser", "the terminal": the application in that role first.
    let role = super::apps::role_for(&joined)
        .and_then(|r| catalog.in_role(r))
        .map(|a| a.desktop_id.clone());
    let kinds = categories_for(&joined);
    let default_kind = kinds
        .first()
        .and_then(|k| catalog.default_of(k))
        .map(|a| a.desktop_id.as_str());
    let key = sounds_like(&joined.replace(' ', ""));
    let mut list: Vec<(Scored, &super::App)> = Vec::new();
    for app in &catalog.entries {
        let name = normal(&app.name);
        let name_tokens = tokens(&app.name);
        let windows = desktop.windows_of(&app.desktop_id).len();
        let mut s = Scored {
            base: 0.,
            bonus: if windows > 0 { 0.01 } else { 0. },
            why: Why::Name,
        };
        let mut raise = |base: f64, why: Why| {
            if base > s.base {
                s.base = base;
                s.why = why;
            }
        };
        if name == joined {
            raise(1.0, Why::Name);
        }
        let role_hit = role.as_deref() == Some(app.desktop_id.as_str());
        if role_hit {
            raise(1.0, Why::Kind);
        }
        if words.iter().all(|w| name_tokens.contains(w)) {
            raise(0.95, Why::Name);
        }
        if app
            .generic_name
            .as_deref()
            .is_some_and(|g| normal(g) == joined)
        {
            raise(0.93, Why::Keyword);
        }
        if kinds.iter().any(|k| app.is(k)) {
            raise(0.92, Why::Kind);
            if default_kind == Some(app.desktop_id.as_str()) {
                s.bonus += 0.03;
            }
        }
        if app.keywords.iter().any(|k| normal(k) == joined) {
            raise(0.9, Why::Keyword);
        }
        let stem = app.desktop_id.trim_end_matches(".desktop");
        let last = stem.rsplit('.').next().unwrap_or(stem).to_lowercase();
        if app.exec.eq_ignore_ascii_case(&joined.replace(' ', "-"))
            || app.exec.eq_ignore_ascii_case(&joined.replace(' ', ""))
            || last == joined.replace(' ', "")
        {
            raise(0.9, Why::Name);
        }
        // A misheard name: the whole name, or each word against the name's.
        let whole = similarity(&joined, &name)
            .max(similarity(&joined.replace(' ', ""), &name.replace(' ', "")));
        if whole >= 0.86 {
            raise(whole * 0.93, Why::SoundsLike);
        }
        if key.len() >= 3 && key == sounds_like(&name.replace(' ', "")) {
            raise(0.89, Why::SoundsLike);
        }
        let per_word = words
            .iter()
            .map(|w| closest(w, &name_tokens).0)
            .sum::<f64>()
            / words.len().max(1) as f64;
        if per_word >= 0.88 {
            raise(per_word * 0.9, Why::SoundsLike);
        }
        if role_hit {
            s.bonus += 0.05;
        }
        if s.base >= 0.6 {
            list.push((s, app));
        }
    }
    by_score(&mut list);
    // A tie between members of a kind goes to the running one, then the
    // default: the bonus already ordered them.
    let tied_kind = matches!(list.as_slice(), [(a, _), (b, _), ..]
        if a.why == Why::Kind && b.why == Why::Kind && a.base == b.base && a.bonus > b.bonus);
    let best = (plainly(&list) || tied_kind).then(|| list[0].1.desktop_id.clone());
    // A site named exactly by the words ("open Grok") beats an installed
    // application that only contains the word in a longer name; an
    // application named exactly ("open Slack") beats its site.
    let exact_site = catalog.sites.iter().find(|s| s.name == joined);
    let strong = list.first().is_some_and(|(s, _)| {
        s.base >= 0.9 && (exact_site.is_none() || s.base >= 1.0 || s.why == Why::Kind)
    });
    if !strong {
        choice.site = catalog
            .sites
            .iter()
            .find(|s| s.name == joined)
            .or_else(|| {
                catalog
                    .sites
                    .iter()
                    .filter(|s| s.name.len() >= 3)
                    .find(|s| similarity(&s.name, &joined) >= 0.92)
            })
            .cloned()
            .or_else(|| sites::domain(phrase.trim().to_lowercase().trim_start_matches("the ")));
    }
    choice.best = if choice.site.is_some() && !strong {
        None
    } else {
        best
    };
    list.truncate(CANDIDATES);
    choice.candidates = list
        .into_iter()
        .map(|(s, app)| AppCandidate {
            desktop_id: app.desktop_id.clone(),
            name: app.name.clone(),
            generic_name: app.generic_name.clone(),
            windows: desktop
                .windows_of(&app.desktop_id)
                .iter()
                .map(|w| w.id)
                .collect(),
            score: (s.base * 1000.).round() / 1000.,
            why: s.why,
        })
        .collect();
    choice
}
