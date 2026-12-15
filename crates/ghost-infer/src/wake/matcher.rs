//! Wake by transcript (`ghost_voice.wake`): a wake phrase as a contiguous word sequence,
//! case and punctuation ignored, with a phonetic near-miss rule for Parakeet's spellings,
//! and the name opening a sentence for "Ghost, …" (ADR 0025). A match returns the words
//! that followed the phrase, so "hey ghost, what needs me?" becomes the first turn.
//!
//! Transcripts that do not contain a phrase are dropped on the spot by the caller: not
//! logged, not stored, not sent anywhere.

use std::sync::LazyLock;

use regex::Regex;

use super::detector::DETECTOR_PHRASE;
use super::difflib;

pub const DEFAULT_WAKE_PHRASES: &[&str] = &[
    "hey ghost",
    "yo ghost",
    "okay ghost",
    "ok ghost",
    "ghost you there",
    "ghost are you there",
    "ghost wake up",
];

/// Words that may come before the name when the operator addresses Ghost ("so, Ghost, …").
/// Not "the" or "a": "the ghost story" isn't talking to Ghost.
pub const OPENING_LEAD: &[&str] = &[
    "so", "okay", "ok", "hey", "and", "um", "uh", "well", "oh", "alright", "right", "yo",
];

static NOT_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\w\s]").expect("fixed"));
static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\w+").expect("fixed"));
static SENTENCE_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[.!?]+\s+").expect("fixed"));
/// What Parakeet writes for "Ghost" as the first word of an utterance, in the operator's
/// voice: "Coach" (2026-10-24), "goes", "coast". The g/k onset and the o vowel come through;
/// the end doesn't. A word of that shape counts as the name only when an opener follows it.
static NAME_SHAPE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[gkc]h?o[a-z]{0,4}$").expect("fixed"));
/// "Ghost" with its onset lost, as Parakeet reads the operator's name at the very start of
/// what they said when the array takes the "G" (2026-11-26, #192: a `ghost_can_you` hit read
/// "Oh, can you tell me the capital of Michigan?", with no "G" among Parakeet's five best
/// first tokens, and "Host, can you …" from other cuts of the same audio; "Hey Ghost" loses
/// its "hey" the same way, `HEY_SPELLINGS`). It counts as the name only as the first word
/// heard and only when an opener follows it, so "oh, can you …" later in a sentence, or
/// "so" and "okay", never do.
static ONSETLESS_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^h?o(?:a?st|h)?$").expect("fixed"));

/// A phrase found in a transcript and what was said after it ("" if nothing).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakeMatch {
    pub phrase: String,
    pub remainder: String,
}

impl WakeMatch {
    pub fn new(phrase: &str, remainder: &str) -> Self {
        Self {
            phrase: phrase.to_string(),
            remainder: remainder.to_string(),
        }
    }
}

fn words(text: &str) -> Vec<String> {
    NOT_WORD
        .replace_all(&text.to_lowercase(), " ")
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// `text` from its `k`-th word (as `words` counts them) on, as it was written: the request
/// keeps its case and punctuation ("let's", not "let s").
fn after(text: &str, k: usize) -> String {
    let starts: Vec<usize> = WORD.find_iter(text).map(|m| m.start()).collect();
    match starts.get(k) {
        Some(&at) => text[at..].trim().to_string(),
        None => String::new(),
    }
}

/// Comma-separated phrases from the environment, normalised; empty -> defaults.
pub fn parse_phrases(spec: Option<&str>) -> Vec<String> {
    let defaults = || DEFAULT_WAKE_PHRASES.iter().map(|p| p.to_string()).collect();
    let Some(spec) = spec else { return defaults() };
    if spec.trim().is_empty() {
        return defaults();
    }
    let out: Vec<String> = spec
        .split(',')
        .map(words)
        .filter(|w| !w.is_empty())
        .map(|w| w.join(" "))
        .collect();
    if out.is_empty() { defaults() } else { out }
}

const PHONETIC_SUBS: &[(&str, &str)] = &[
    ("ph", "f"),
    ("gh", "g"),
    ("ck", "k"),
    ("wh", "w"),
    ("th", "t"),
    ("dg", "j"),
    ("c", "k"),
    ("q", "k"),
    ("x", "ks"),
    ("z", "s"),
];

/// A crude phonetic key: consonant skeleton after the first letter, common English
/// confusions folded. "ghost" -> "gst", "goes" and "guys" -> "gs", "hey" and "he" -> "h".
fn phonetic(word: &str) -> String {
    let mut w = word.to_lowercase();
    for (a, b) in PHONETIC_SUBS {
        w = w.replace(a, b);
    }
    let mut chars = w.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = String::new();
    out.push(first);
    let mut last = first;
    for ch in chars {
        if "aeiouyh".contains(ch) || ch == last {
            continue;
        }
        out.push(ch);
        last = ch;
    }
    out
}

fn similar(a: &str, b: &str) -> f64 {
    difflib::ratio(a, b)
}

/// Find the first wake phrase as a contiguous word sequence in `text`.
///
/// Case and punctuation are ignored, so "Ghost, you there?" matches "ghost you there".
/// Longer phrases are tried first so "hey ghost" wins over a plain "ghost" if both are
/// configured.
///
/// With `fuzzy` > 0, a window of the same word count whose phonetic key is at least that
/// similar to the phrase's also matches. 0 disables it. 0.9 (ghostd's default) takes
/// spellings with the phrase's own sounds, "he ghost" for "hey ghost"; 0.8 also takes "hey
/// guys" and "he goes", which a webcam mic needed, but they are ordinary speech too: 2.1
/// false wakes an hour of read speech, none at 0.9 (docs/benchmarks/2026-10-21-wake.md).
pub fn match_wake(text: &str, phrases: &[impl AsRef<str>], fuzzy: f64) -> Option<WakeMatch> {
    let words = words(text);
    if words.is_empty() {
        return None;
    }
    let mut ordered: Vec<&str> = phrases.iter().map(AsRef::as_ref).collect();
    ordered.sort_by_key(|p| std::cmp::Reverse(p.split_whitespace().count()));
    for phrase in &ordered {
        let pw: Vec<&str> = phrase.split_whitespace().collect();
        let n = pw.len();
        if n == 0 || words.len() < n {
            continue;
        }
        for i in 0..=words.len() - n {
            if words[i..i + n].iter().zip(&pw).all(|(w, p)| w == p) {
                return Some(WakeMatch::new(phrase, &after(text, i + n)));
            }
        }
    }
    if fuzzy <= 0.0 {
        return None;
    }
    let mut best: Option<(f64, WakeMatch)> = None;
    for phrase in &ordered {
        let pw: Vec<&str> = phrase.split_whitespace().collect();
        let n = pw.len();
        if n == 0 || words.len() < n {
            continue;
        }
        let keys: Vec<String> = pw.iter().map(|w| phonetic(w)).collect();
        let key = keys.concat();
        // The distinctive word ("ghost"), which must be present: the first longest key.
        let anchor = keys.iter().fold(&keys[0], |best, k| {
            if k.chars().count() > best.chars().count() {
                k
            } else {
                best
            }
        });
        for i in 0..=words.len() - n {
            let window: Vec<String> = words[i..i + n].iter().map(|w| phonetic(w)).collect();
            let closest = window
                .iter()
                .map(|w| similar(w, anchor))
                .fold(f64::NEG_INFINITY, f64::max);
            if closest < 0.66 {
                continue; // "see you there" is not "ghost you there"
            }
            let score = similar(&window.concat(), &key);
            if score >= fuzzy && best.as_ref().is_none_or(|(b, _)| score > *b) {
                best = Some((score, WakeMatch::new(phrase, &after(text, i + n))));
            }
        }
    }
    best.map(|(_, m)| m)
}

/// `words` begin with one of `openers`, each word exact or a phonetic near-miss.
fn opener_follows(words: &[String], openers: &[impl AsRef<str>]) -> bool {
    openers.iter().any(|opener| {
        let ow = self::words(opener.as_ref());
        words.len() >= ow.len()
            && words
                .iter()
                .zip(&ow)
                .all(|(w, o)| w == o || similar(&phonetic(w), &phonetic(o)) >= 0.8)
    })
}

/// `phrase` opening a sentence, or after one interjection ("so, Ghost, …"): the operator
/// addressing Ghost by name. The words after it are the request. Any sentence counts, since
/// what was heard can start a sentence before they turned to Ghost ("Let me try again.
/// Ghost, I need you …").
///
/// Unlike `match_wake` the name inside a sentence ("the ghost story") is no match. `fuzzy`
/// compares phonetic keys as `match_wake` does: at 0.8 "goes" is "ghost". With `openers`, a
/// first word merely shaped like the name (`NAME_SHAPE`, "Coach"), or the very first word
/// heard with the name's onset lost (`ONSETLESS_NAME`, "Oh"), also counts when one of them
/// follows it: the detector heard the name, and the opener's words are the part Parakeet
/// gets right.
pub fn match_opening(
    text: &str,
    phrase: &str,
    fuzzy: f64,
    openers: &[impl AsRef<str>],
) -> Option<WakeMatch> {
    let words = words(text);
    let pw: Vec<&str> = phrase.split_whitespace().collect();
    let n = pw.len();
    let key: String = pw.iter().map(|w| phonetic(w)).collect();
    let mut sentences = vec![0usize];
    for m in SENTENCE_END.find_iter(text) {
        sentences.push(self::words(&text[..m.end()]).len());
    }
    let mut seen = Vec::new();
    for s in sentences {
        if seen.contains(&s) {
            continue;
        }
        seen.push(s);
        let starts: Vec<usize> = if s < words.len() && OPENING_LEAD.contains(&words[s].as_str()) {
            vec![s, s + 1]
        } else {
            vec![s]
        };
        for i in starts {
            if i + n > words.len() {
                break;
            }
            let window = &words[i..i + n];
            let exact = window.iter().zip(&pw).all(|(w, p)| w == p);
            let near = fuzzy > 0.0
                && similar(
                    &window.iter().map(|w| phonetic(w)).collect::<String>(),
                    &key,
                ) >= fuzzy;
            if exact || near {
                return Some(WakeMatch::new(phrase, &after(text, i + n)));
            }
            let shaped = n == 1
                && !openers.is_empty()
                && (NAME_SHAPE.is_match(&window[0])
                    || (i == 0 && ONSETLESS_NAME.is_match(&window[0])));
            if shaped && opener_follows(&words[i + 1..], openers) {
                return Some(WakeMatch::new(phrase, &after(text, i + 1)));
            }
        }
    }
    None
}

/// What Parakeet writes for the "hey" of the operator's "Hey Ghost" on ghost.mic: "A
/// ghost." most of all (2026-10-30 clips, 2026-11-12 rubric run: the detector scored those
/// takes 0.32-0.92), then "Eh", "Ah" and the like. The "hey" is short and unstressed and
/// the canceller takes its onset; the "ghost" comes through.
pub const HEY_SPELLINGS: &[&str] = &[
    "a", "ah", "eh", "uh", "oh", "ay", "aye", "hey", "hay", "hi", "he", "yo", "ok", "okay",
];

/// "Hey ghost" as Parakeet reads the operator saying it: a sentence that opens with the
/// word "ghost", after one of `HEY_SPELLINGS` at most. Returns what followed, past a
/// repeat of the phrase ("A ghost. A ghost."), so the repeat is not the request.
///
/// This is no evidence alone: "A ghost story" opens a sentence too. It confirms only a
/// hit the "hey ghost" detector has already scored (a weak hit, under the threshold but at
/// its checked floor) and recovers the request after a hit that needed no check. The name
/// must be the whole word and open a sentence, so "I saw a ghost", "the ghost story",
/// "ghostly" and Parakeet's "It goes" for room talk are no match.
pub fn match_heys_spelling(text: &str) -> Option<WakeMatch> {
    let words = words(text);
    // where each sentence starts, in words
    let mut sentences = vec![0usize];
    for m in SENTENCE_END.find_iter(text) {
        sentences.push(self::words(&text[..m.end()]).len());
    }
    let opens_at = |s: usize| -> Option<usize> {
        let lead = usize::from(
            words
                .get(s)
                .is_some_and(|w| HEY_SPELLINGS.contains(&w.as_str())),
        );
        (words.get(s + lead).map(String::as_str) == Some("ghost")).then_some(s + lead + 1)
    };
    let mut end = sentences.iter().find_map(|&s| opens_at(s))?;
    // "A ghost. A ghost." or "a ghost a ghost": the phrase said again is not the request
    while let Some(next) = opens_at(end) {
        end = next;
    }
    Some(WakeMatch::new(DETECTOR_PHRASE, &after(text, end)))
}

#[cfg(test)]
mod tests {
    //! `packages/voice/tests/test_wake.py`, the matcher's cases.

    use super::*;

    const PHRASES: &[&str] = &[
        "hey ghost",
        "ghost you there",
        "ghost are you there",
        "okay ghost",
    ];
    const NONE: &[&str] = &[];

    fn wake(phrase: &str, remainder: &str) -> Option<WakeMatch> {
        Some(WakeMatch::new(phrase, remainder))
    }

    #[test]
    fn match_wake_takes_a_phrase_said_exactly_and_nothing_else_without_fuzz() {
        let cases: &[(&str, &[&str], Option<WakeMatch>)] = &[
            ("Hey Ghost.", PHRASES, wake("hey ghost", "")),
            ("hey, ghost!", PHRASES, wake("hey ghost", "")),
            ("Ghost, you there?", PHRASES, wake("ghost you there", "")),
            (
                "Ghost, are you there?",
                PHRASES,
                wake("ghost are you there", ""),
            ),
            (
                "Okay Ghost, what needs my sign-off?",
                PHRASES,
                wake("okay ghost", "what needs my sign-off?"),
            ),
            (
                "um hey ghost what's pending",
                PHRASES,
                wake("hey ghost", "what's pending"),
            ),
            // The longest phrase wins.
            ("hey ghost", &["ghost", "hey ghost"], wake("hey ghost", "")),
            ("", PHRASES, None),
            ("the ghost of christmas past", PHRASES, None),
            ("hey, is the ghost build green", PHRASES, None),
            ("you there ghost", PHRASES, None),
            ("ghostly", PHRASES, None),
            ("hey ghosts", PHRASES, None),
            // Fuzzy matching is off at 0.0.
            ("Hey guys.", DEFAULT_WAKE_PHRASES, None),
        ];
        for (text, phrases, expected) in cases {
            assert_eq!(&match_wake(text, phrases, 0.0), expected, "{text}");
        }
    }

    #[test]
    fn fuzzy_match_wake_takes_asr_spellings_and_the_strict_bar_refuses_measured_false_wakes() {
        for (heard, expected) in [
            // What Parakeet made of "hey ghost" through the AEC.
            ("Hey guys.", wake("hey ghost", "")),
            ("There he goes.", wake("hey ghost", "")),
            ("Hey ghosts.", wake("hey ghost", "")),
            (
                "He goes what a fear is.",
                wake("hey ghost", "what a fear is."),
            ),
            ("okay goes", wake("okay ghost", "")),
            // An exact match wins over a fuzzy one.
            ("hey ghost close it", wake("hey ghost", "close it")),
            ("There you go.", None),
            ("We go.", None),
            ("No see you there.", None),
            ("see you there", None),
            ("hey there", None),
            ("hey toast", None),
            ("the ghost", None),
            ("he gets it", None),
            ("", None),
        ] {
            assert_eq!(
                match_wake(heard, DEFAULT_WAKE_PHRASES, 0.8),
                expected,
                "{heard}"
            );
        }
        // Each woke Ghost at 0.8 in the 2026-10-21 measurements: LibriSpeech, then the
        // room's confusable sentences.
        for heard in [
            "He set off abruptly for the bull",
            "As she awaited her guests, she surveyed the table",
            "He sat down, weak, bewildered",
            "Here, they said is a rascal who has been harrying our coast",
            "Hey guys, what's up?",
            "He goes to the gym every morning.",
            "Hey Gus, how have you been?",
            "Okay, coast is clear.",
            "Hey goat cheese or cheddar.",
        ] {
            assert_eq!(
                match_wake(heard, DEFAULT_WAKE_PHRASES, 0.9),
                None,
                "{heard}"
            );
        }
        // The strict bar keeps the same-sound spellings.
        for heard in ["He ghost.", "Hay ghost, what's new?", "Ok, ghost."] {
            assert!(
                match_wake(heard, DEFAULT_WAKE_PHRASES, 0.9).is_some(),
                "{heard}"
            );
        }
    }

    #[test]
    fn test_parse_phrases_defaults_and_normalises() {
        let defaults: Vec<String> = DEFAULT_WAKE_PHRASES.iter().map(|p| p.to_string()).collect();
        assert_eq!(parse_phrases(None), defaults);
        assert_eq!(parse_phrases(Some("  ,  ")), defaults);
        assert_eq!(
            parse_phrases(Some("Hey Ghost, Ghost: you there?")),
            vec!["hey ghost".to_string(), "ghost you there".to_string()]
        );
    }

    #[test]
    fn heys_spelling_takes_parakeets_reading_of_hey_ghost_when_the_name_opens_a_sentence() {
        for (heard, remainder) in [
            // What Parakeet wrote for the operator's real "Hey Ghost" on ghost.mic, scored
            // 0.32-0.92 by the detector (2026-10-30 clips, 2026-11-12 rubric run).
            ("A ghost.", Some("")),
            ("A ghost?", Some("")),
            ("A ghost. A ghost.", Some("")),
            ("A ghost a ghost", Some("")),
            ("A Ghost", Some("")),
            (
                "Eh, ghost, what needs my sign-off?",
                Some("what needs my sign-off?"),
            ),
            ("Hey ghost.", Some("")),
            (
                "Okay. A ghost, list the open pull requests.",
                Some("list the open pull requests."),
            ),
            ("Ghost.", Some("")),
            ("", None),
            ("I saw a ghost.", None),
            ("There's a ghost in the hallway.", None),
            ("The ghost story was long.", None),
            ("A ghostly light.", None),
            ("A ghosts.", None),
            ("It goes.", None),
            ("He goes.", None),
            ("Eggs, please.", None),
            ("A goat.", None),
            ("So a ghost walked in.", None),
            ("Whatever, ghost.", None),
        ] {
            assert_eq!(
                match_heys_spelling(heard),
                remainder.map(|r| WakeMatch::new("hey ghost", r)),
                "{heard}"
            );
        }
    }

    #[test]
    fn the_name_opens_what_was_said_or_a_later_sentence() {
        for (heard, fuzzy, asked) in [
            (
                "Ghost, what is the status of the infra repo?",
                0.9,
                Some("what is the status of the infra repo?"),
            ),
            (
                "So, Ghost, let's work on the wake word.",
                0.9,
                Some("let's work on the wake word."),
            ),
            ("Ghost.", 0.9, Some("")),
            // The check reads from where the operator started talking, which can be a
            // sentence before they turned to Ghost.
            (
                "Let me try again. Ghost, I need you to look.",
                0.9,
                Some("I need you to look."),
            ),
            ("I read it. The ghost story was good.", 0.9, None),
            ("The ghost story was good.", 0.8, None), // the name inside a sentence
            ("We should fix that bug in Ghost.", 0.8, None),
            ("Coast, I need you.", 0.8, None), // not the name's sound
            ("", 0.8, None),
            // The check stays strict; splitting off the request may take "goes" for "ghost".
            ("Goes, I need you.", 0.9, None),
            ("Goes, I need you.", 0.8, Some("I need you.")),
        ] {
            assert_eq!(
                match_opening(heard, "ghost", fuzzy, NONE),
                asked.map(|a| WakeMatch::new("ghost", a)),
                "{heard} at {fuzzy}"
            );
        }
    }

    #[test]
    fn a_word_shaped_like_the_name_or_missing_its_onset_counts_only_before_an_opener() {
        const OPENERS: &[&str] = &["i need you", "let's work on", "what's the status of"];
        // #192: the shipped openers, for the operator's "Ghost, can you …" with the "G" lost.
        const SHIPPED: &[&str] = &["can you", "what", "what's"];
        for (heard, openers, asked) in [
            // Parakeet's own spelling of the operator's "Ghost" on 2026-10-24.
            (
                "Coach, I need you to work on the build.",
                OPENERS,
                Some("I need you to work on the build."),
            ),
            (
                "Coast, let's work on the wake word.",
                OPENERS,
                Some("let's work on the wake word."),
            ),
            (
                "Go. What's the status of the infra repo?",
                OPENERS,
                Some("What's the status of the infra repo?"),
            ),
            ("So, goes, I need you.", OPENERS, Some("I need you.")),
            (
                "Oh, can you tell me the capital of Michigan?",
                SHIPPED,
                Some("can you tell me the capital of Michigan?"),
            ),
            (
                "Host, can you tell me the capital admission?",
                SHIPPED,
                Some("can you tell me the capital admission?"),
            ),
            ("Oh what time is it?", SHIPPED, Some("what time is it?")),
            // The name's shape, but not an opener.
            ("Coach, can you check the build.", OPENERS, None),
            // An opener, but nothing like the name.
            ("Dave, I need you to look at this.", OPENERS, None),
            ("I need you to work on some things.", OPENERS, None), // no name at all
            ("Close the door, I need you to.", OPENERS, None),
            ("Right. Oh, can you pass the salt?", SHIPPED, None), // not the first word heard
            ("Oh, I'm not sure.", SHIPPED, None),                 // no opener after it
            ("So can you tell me the capital?", SHIPPED, None),   // "so" is not the name
            ("Okay, can you send it?", SHIPPED, None),            // nor "okay"
            ("Only can you know.", SHIPPED, None),
        ] {
            assert_eq!(
                match_opening(heard, "ghost", 0.9, openers),
                asked.map(|a| WakeMatch::new("ghost", a)),
                "{heard}"
            );
        }
        // Without openers (transcript wake's check) the shape alone is never the name.
        for heard in [
            "Coach, can you check the build.",
            "Dave, I need you to look at this.",
            "I need you to work on some things.",
            "Close the door, I need you to.",
            "Oh, can you tell me the capital of Michigan?",
            "Host, can you tell me.",
        ] {
            assert_eq!(match_opening(heard, "ghost", 0.9, NONE), None, "{heard}");
        }
    }

    #[test]
    fn phonetic_keys_fold_the_confusions() {
        assert_eq!(phonetic("ghost"), "gst");
        assert_eq!(phonetic("goes"), "gs");
        assert_eq!(phonetic("guys"), "gs");
        assert_eq!(phonetic("hey"), "h");
        assert_eq!(phonetic("he"), "h");
        assert_eq!(phonetic(""), "");
    }
}
