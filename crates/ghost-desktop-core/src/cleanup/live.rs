//! Live text's cleanup (desktop live text, docs/benchmarks/2026-12-17-live-text.md):
//! [`clean`](super::clean) and then what a person does while talking that a typist
//! would never type. Deterministic, no model, no list the person writes:
//!
//! - "you know" set off as a filler (between commas, or opening a sentence);
//! - a word said twice ("the the"), except words English doubles ("that that");
//! - a phrase said twice ("I think I think");
//! - a false start: a clause cut off on a word that needs more ("I went to the,") and begun
//!   again with the same word ("I drove to the shop");
//! - a spoken correction: "Thursday, actually Friday", "the 5th, no, the 6th", "on Monday,
//!   I mean on Tuesday", "Bob, sorry, Alice", and "scratch that" (the sentence before it
//!   goes);
//! - "i" as a word written "I", and a capital at the start and after a sentence's end.
//!
//! F9 dictation keeps [`clean`](super::clean) exactly; this is for live text only.

use zeroize::Zeroizing;

use super::{SLACK, Tokens, capitalised, clean, ends_sentence, same_word, sanitize, split};

/// Words English says twice on purpose; a double of any other is a stumble.
const DOUBLES: &[&str] = &[
    "that", "had", "is", "very", "so", "no", "bye", "ha", "really", "too", "now", "yeah", "well",
    "hey", "knock", "there", "never", "far", "more", "again", "over", "round", "on", "out",
];

/// Words a clause cannot end on: a clause cut off on one was started again.
const UNFINISHED: &[&str] = &[
    "the", "a", "an", "to", "of", "in", "on", "at", "for", "with", "from", "by", "my", "your",
    "our", "their", "his", "her", "its", "this", "that", "and", "but", "or", "is", "was", "are",
    "were", "will", "would", "could", "should", "can", "about", "into", "we", "you", "they",
];

/// Words a correction may begin with and be matched again earlier in the clause
/// ("on Thursday, actually on Friday").
const ANCHORS: &[&str] = &[
    "on", "at", "in", "to", "the", "a", "an", "for", "by", "from", "with", "next", "this", "that",
    "until", "before", "after", "around", "about",
];

/// How far back a correction looks for its anchor, in words.
const ANCHOR_REACH: usize = 6;
/// The longest phrase a repeat or a positional correction covers, in words.
const PHRASE_MOST: usize = 4;

/// Live text, cleaned: [`clean`](super::clean), then the passes above. Empty when nothing
/// is left.
pub fn live(read: &str) -> Zeroizing<String> {
    let first = clean(read);
    let mut tokens: Tokens = Zeroizing::new(Vec::with_capacity(first.len() / 2 + 1));
    for t in first.split(' ').filter(|t| !t.is_empty()) {
        tokens.push(owned(t));
    }
    drop(first);
    let tokens = you_know(tokens);
    let tokens = scratch_that(tokens);
    let tokens = corrections(tokens);
    let tokens = false_starts(tokens);
    let tokens = phrase_repeats(tokens);
    let tokens = doubles(tokens);
    let tokens = capitals(tokens);
    // The filler pass again: "you know" became a filler token above.
    sanitize(&clean(&super::glue(tokens)))
}

fn owned(t: &str) -> String {
    let mut s = String::with_capacity(t.len() + SLACK);
    s.push_str(t);
    s
}

fn word(t: &str) -> &str {
    split(t).1
}

fn is(t: &str, w: &str) -> bool {
    same_word(word(t), w)
}

fn in_list(t: &str, list: &[&str]) -> bool {
    let w = word(t);
    list.iter().any(|l| same_word(w, l))
}

/// A token that ends a clause: a comma, a dash, a sentence's end.
fn ends_clause(t: &str) -> bool {
    t.ends_with([',', ';', ':', '.', '?', '!', '—', '–', '-', '…'])
}

/// A token after which the speaker broke off: a comma, a dash or an ellipsis.
fn breaks_off(t: &str) -> bool {
    t.ends_with([',', '—', '–', '-', '…']) || t.ends_with("...")
}

fn starts_capital(t: &str) -> bool {
    word(t).chars().next().is_some_and(char::is_uppercase)
}

/// Where the clause holding `i` begins: just after the last token before it that ends one.
fn clause_start(tokens: &[String], i: usize) -> usize {
    (0..i)
        .rev()
        .find(|&k| ends_clause(&tokens[k]))
        .map_or(0, |k| k + 1)
}

fn sentence_start(tokens: &[String], i: usize) -> usize {
    (0..i)
        .rev()
        .find(|&k| ends_sentence(&tokens[k]))
        .map_or(0, |k| k + 1)
}

/// "you know" set off by commas, or opening a sentence before a comma, becomes one filler
/// token ("uh") that the filler pass then takes out with its punctuation.
fn you_know(tokens: Tokens) -> Tokens {
    let mut out: Tokens = Zeroizing::new(Vec::with_capacity(tokens.len()));
    let mut i = 0;
    while i < tokens.len() {
        let pair = i + 1 < tokens.len()
            && is(&tokens[i], "you")
            && split(&tokens[i]).2.is_empty()
            && is(&tokens[i + 1], "know");
        let before = out
            .last()
            .is_none_or(|t| t.ends_with(',') || ends_sentence(t));
        let after = pair && {
            let trail = split(&tokens[i + 1]).2;
            trail.contains([',', '.', '?', '!']) || i + 2 == tokens.len()
        };
        if pair && before && after {
            let (lead, w, _) = split(&tokens[i]);
            let trail = split(&tokens[i + 1]).2;
            let mut t = String::with_capacity(lead.len() + trail.len() + 2 + SLACK);
            t.push_str(lead);
            t.push_str(if w.starts_with('Y') { "Uh" } else { "uh" });
            t.push_str(trail);
            out.push(t);
            i += 2;
            continue;
        }
        out.push(owned(&tokens[i]));
        i += 1;
    }
    out
}

/// "scratch that" takes the sentence (or clause) before it with it.
fn scratch_that(tokens: Tokens) -> Tokens {
    let mut out: Tokens = Zeroizing::new(Vec::with_capacity(tokens.len()));
    let mut i = 0;
    while i < tokens.len() {
        if i + 1 < tokens.len() && is(&tokens[i], "scratch") && is(&tokens[i + 1], "that") {
            // The sentence just said, whether it ended before "scratch that" or not.
            let end = out.len();
            let from = match out.last() {
                Some(t) if ends_sentence(t) => sentence_start(&out, end - 1),
                _ => sentence_start(&out, end),
            };
            out.truncate(from);
            i += 2;
            continue;
        }
        out.push(owned(&tokens[i]));
        i += 1;
    }
    out
}

/// The correction marker at `i`, and how many tokens it takes.
fn marker(tokens: &[String], i: usize) -> Option<(usize, bool)> {
    let w = |k: usize| tokens.get(k).map(|t| word(t)).unwrap_or("");
    let plain = |k: usize| tokens.get(k).is_some_and(|t| split(t).2.is_empty());
    // (length, strong): a strong marker may replace a phrase by position.
    if same_word(w(i), "or") && same_word(w(i + 1), "rather") && plain(i) {
        return Some((2, true));
    }
    if same_word(w(i), "I") && same_word(w(i + 1), "mean") && plain(i) {
        return Some((2, true));
    }
    if same_word(w(i), "no") && same_word(w(i + 1), "wait") {
        return Some((2, true));
    }
    if same_word(w(i), "wait") && same_word(w(i + 1), "no") {
        return Some((2, true));
    }
    for (m, strong) in [
        ("actually", true),
        ("sorry", true),
        ("rather", true),
        ("no", false),
    ] {
        if same_word(w(i), m) {
            return Some((1, strong));
        }
    }
    None
}

/// The same kind of word: both numbers, or both names (a capital not at a sentence's
/// start).
fn same_shape(x: &str, y: &str, x_starts_sentence: bool) -> bool {
    let number = |t: &str| word(t).chars().next().is_some_and(|c| c.is_ascii_digit());
    let name = |t: &str| starts_capital(t) && !in_list(t, &["I"]);
    (number(x) && number(y)) || (!x_starts_sentence && name(x) && name(y))
}

/// "X, actually Y": Y takes X's place. X is found by an anchor (Y's first word said again
/// earlier in the clause: "on Thursday, actually on Friday"), by the shape of a single word
/// ("Thursday, no, Friday"; "5, no, 6"), or, after a strong marker, by Y's length (up to two
/// words: "cheap, actually expensive").
fn corrections(tokens: Tokens) -> Tokens {
    let mut tokens = tokens;
    let mut i = 1;
    while i < tokens.len() {
        let Some((len, strong)) = marker(&tokens, i) else {
            i += 1;
            continue;
        };
        // After a full stop only by anchor or shape: the recogniser's
        // partial reads punctuate "Thursday. Actually Friday".
        let after_stop = ends_sentence(&tokens[i - 1]);
        if !breaks_off(&tokens[i - 1]) && !after_stop {
            i += 1;
            continue;
        }
        let y_start = i + len;
        let Some(y_end) = (y_start..tokens.len())
            .find(|&k| ends_clause(&tokens[k]))
            .map(|k| k + 1)
            .or((y_start < tokens.len()).then_some(tokens.len()))
        else {
            i += 1;
            continue;
        };
        let y_len = y_end - y_start;
        let sentence = sentence_start(&tokens, i - 1);
        let clause = if after_stop {
            sentence
        } else {
            clause_start(&tokens, i - 1)
        };
        // The anchor: Y's first word in the clause before the marker, near enough, at the
        // clause's start or a word that opens a phrase.
        let anchor = (sentence..i).rev().take(ANCHOR_REACH).find(|&k| {
            same_word(word(&tokens[k]), word(&tokens[y_start]))
                && (k == clause || k == sentence || in_list(&tokens[k], ANCHORS))
        });
        let x_start = if let Some(a) = anchor {
            Some(a)
        } else if same_shape(&tokens[i - 1], &tokens[y_start], i - 1 == sentence) {
            Some(i - 1)
        } else if strong
            && !after_stop
            && y_len <= 2
            && i >= y_len
            && i - y_len >= clause.max(sentence)
        {
            Some(i - y_len)
        } else {
            None
        };
        let Some(x_start) = x_start else {
            i += 1;
            continue;
        };
        let opens = x_start == sentence;
        let mut replaced: Tokens = Zeroizing::new(Vec::with_capacity(tokens.len()));
        for t in tokens[..x_start].iter() {
            replaced.push(owned(t));
        }
        for (n, t) in tokens[y_start..y_end].iter().enumerate() {
            let t = if n == 0 && opens {
                capitalised(t).unwrap_or_else(|| owned(t))
            } else {
                owned(t)
            };
            replaced.push(t);
        }
        let next = replaced.len();
        for t in tokens[y_end..].iter() {
            replaced.push(owned(t));
        }
        tokens = replaced;
        i = next.max(1);
    }
    tokens
}

/// A clause cut off on a word that needs more, then begun again with the same first word:
/// the cut-off clause goes ("I went to the, I drove to the shop").
fn false_starts(tokens: Tokens) -> Tokens {
    let mut tokens = tokens;
    let mut i = 0;
    while i + 1 < tokens.len() {
        let cut = breaks_off(&tokens[i]) && !ends_sentence(&tokens[i]);
        let start = clause_start(&tokens, i);
        let unfinished = in_list(&tokens[i], UNFINISHED) || tokens[i].ends_with(['-', '—', '–']);
        if cut && unfinished && start < i && is(&tokens[i + 1], word(&tokens[start])) {
            let opens = start == sentence_start(&tokens, start);
            let mut out: Tokens = Zeroizing::new(Vec::with_capacity(tokens.len()));
            for t in tokens[..start].iter() {
                out.push(owned(t));
            }
            let first = &tokens[i + 1];
            out.push(if opens {
                capitalised(first).unwrap_or_else(|| owned(first))
            } else {
                owned(first)
            });
            for t in tokens[i + 2..].iter() {
                out.push(owned(t));
            }
            tokens = out;
            i = start;
            continue;
        }
        i += 1;
    }
    tokens
}

/// A phrase of two to four words said twice in a row is kept once: the first copy's
/// capital, the second copy's punctuation.
fn phrase_repeats(tokens: Tokens) -> Tokens {
    let mut tokens = tokens;
    let mut i = 0;
    while i < tokens.len() {
        let mut found = None;
        for n in (2..=PHRASE_MOST).rev() {
            if i + 2 * n > tokens.len() {
                continue;
            }
            let first = &tokens[i..i + n];
            let second = &tokens[i + n..i + 2 * n];
            // Inside the first copy nothing ends a sentence.
            let whole = first[..n - 1].iter().all(|t| !ends_clause(t))
                && !ends_sentence(&first[n - 1])
                && first
                    .iter()
                    .zip(second)
                    .all(|(a, b)| !word(a).is_empty() && same_word(word(a), word(b)));
            if whole {
                found = Some(n);
                break;
            }
        }
        let Some(n) = found else {
            i += 1;
            continue;
        };
        let capital = starts_capital(&tokens[i]);
        let mut out: Tokens = Zeroizing::new(Vec::with_capacity(tokens.len()));
        for t in tokens[..i].iter() {
            out.push(owned(t));
        }
        for (k, t) in tokens[i + n..].iter().enumerate() {
            out.push(if k == 0 && capital {
                capitalised(t).unwrap_or_else(|| owned(t))
            } else {
                owned(t)
            });
        }
        tokens = out;
    }
    tokens
}

/// A word said twice in a row with nothing between, kept once, unless English doubles it.
fn doubles(tokens: Tokens) -> Tokens {
    let mut out: Tokens = Zeroizing::new(Vec::with_capacity(tokens.len()));
    for t in tokens.iter() {
        if let Some(prev) = out.last_mut() {
            let (_, w, _) = split(t);
            let (lead, pw, ptrail) = split(prev);
            let stumble = (ptrail.is_empty() || ptrail == ",")
                && !w.is_empty()
                && same_word(pw, w)
                && !in_list(t, DOUBLES)
                && w.chars().any(char::is_alphabetic);
            if stumble {
                // Keep the first's capital and lead, the second's punctuation.
                let mut merged = String::with_capacity(t.len() + lead.len() + SLACK);
                merged.push_str(lead);
                merged.push_str(pw);
                merged.push_str(split(t).2);
                *prev = merged;
                continue;
            }
        }
        out.push(owned(t));
    }
    out
}

/// "i" is written "I"; the first word and every word after a sentence's end begins with
/// a capital.
fn capitals(tokens: Tokens) -> Tokens {
    let mut out: Tokens = Zeroizing::new(Vec::with_capacity(tokens.len()));
    for (k, t) in tokens.iter().enumerate() {
        let (lead, w, trail) = split(t);
        let t = if w == "i" || w.starts_with("i'") {
            let mut s = String::with_capacity(t.len() + SLACK);
            s.push_str(lead);
            s.push('I');
            s.push_str(&w[1..]);
            s.push_str(trail);
            s
        } else {
            owned(t)
        };
        let opens = k == 0 || out.last().is_some_and(|p: &String| ends_sentence(p));
        out.push(if opens {
            capitalised(&t).unwrap_or(t)
        } else {
            t
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The live cleanup table: (heard, shown). The kinds the operator named first.
    pub(crate) const TABLE: &[(&str, &str)] = &[
        // fillers and pause words
        (
            "Um, so I think we should ship.",
            "So I think we should ship.",
        ),
        ("I was, uh, going to say", "I was going to say"),
        ("Er, the plan is fine.", "The plan is fine."),
        ("It was, you know, fine.", "It was fine."),
        ("You know, it works.", "It works."),
        ("Do you know what I mean?", "Do you know what I mean?"),
        ("you know what, let's go", "You know what, let's go"),
        // a word said twice or three times
        ("The the meeting is at noon.", "The meeting is at noon."),
        ("I I I think so.", "I think so."),
        ("We need to to finish it.", "We need to finish it."),
        ("I said that that was fine.", "I said that that was fine."),
        ("It had had a long day.", "It had had a long day."),
        ("It was very very good.", "It was very very good."),
        // a phrase said twice
        ("I think I think we should go.", "I think we should go."),
        ("Can you, can you send it?", "Can you send it?"),
        // false starts
        (
            "I went to the, I drove to the shop.",
            "I drove to the shop.",
        ),
        ("We should, we should leave now.", "We should leave now."),
        ("I came, I saw, I conquered.", "I came, I saw, I conquered."),
        ("Send it to the, send it to Sam.", "Send it to Sam."),
        // spoken corrections
        (
            "Let's meet on Thursday, actually Friday.",
            "Let's meet on Friday.",
        ),
        (
            "Let's meet on Thursday. Actually Friday.",
            "Let's meet on Friday.",
        ),
        (
            "It was late. Actually, I liked it.",
            "It was late. Actually, I liked it.",
        ),
        (
            "Um, schedule it for Thursday, actually Friday.",
            "Schedule it for Friday.",
        ),
        (
            "Let's meet on Thursday, actually on Friday.",
            "Let's meet on Friday.",
        ),
        ("Thursday, actually Friday.", "Friday."),
        ("The total is 5, no, 6 dollars.", "The total is 6 dollars."),
        ("Send it to Bob, sorry, Alice.", "Send it to Alice."),
        ("It was cheap, actually expensive.", "It was expensive."),
        ("We meet at noon, I mean at one.", "We meet at one."),
        ("It was good, actually it was great.", "It was great."),
        (
            "I liked it, actually it was great.",
            "I liked it, actually it was great.",
        ),
        ("I said, no, thanks.", "I said, no, thanks."),
        ("I actually liked it.", "I actually liked it."),
        ("No, that is fine.", "No, that is fine."),
        ("Buy milk. Scratch that. Buy bread.", "Buy bread."),
        // capitals and the recogniser's punctuation
        (
            "i think i'm ready. so is she.",
            "I think I'm ready. So is she.",
        ),
        ("hello there", "Hello there"),
        ("", ""),
    ];

    #[test]
    fn the_live_cleanup_table() {
        for (heard, want) in TABLE {
            assert_eq!(live(heard).as_str(), *want, "{heard:?}");
        }
    }

    #[test]
    fn live_cleanup_is_stable_on_its_own_output() {
        for (heard, want) in TABLE {
            assert_eq!(live(want).as_str(), *want, "again: {heard:?}");
        }
    }

    #[test]
    fn nothing_that_ends_a_line_survives_live_cleanup() {
        let out = live("one\ntwo\r\nthree \u{1b}[31m, actually four\u{2028}five");
        assert!(!out.chars().any(|c| c.is_control()), "{out:?}");
        assert_eq!(sanitize(&out).as_str(), out.as_str());
    }
}
