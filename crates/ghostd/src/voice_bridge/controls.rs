//! Ghost's own controls, read before anything reaches the router, and the words a line is
//! compared by for the 60-second deduplication. Fixed lists, whole utterances only; no model.

use ghost_core::confirmation::normalize;

/// A control Ghost handles itself, never sent to T3 Code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Local {
    /// Stop the speech playing now and drop what waits to be said. The work goes on.
    StopSpeaking,
    /// Close the microphone (ADR 0057).
    StopListening,
}

/// Words that may come around a control without changing it ("okay Ghost, stop talking
/// please").
const AROUND: &[&str] = &["ghost", "hey", "okay", "ok", "please", "now", "just"];

const STOP_SPEAKING: &[&str] = &[
    "stop",
    "stop speaking",
    "stop talking",
    "stop reading",
    "be quiet",
    "quiet",
    "hush",
    "shush",
    "shut up",
    "silence",
    "that's enough",
    "enough",
];

/// The whole utterance is one of Ghost's own controls. A control inside a longer sentence
/// ("…and then stop talking about it…") is not one.
pub fn local(text: &str) -> Option<Local> {
    let core = core_of(text);
    if core.is_empty() {
        return None;
    }
    if ghost_voice::intents::STOP_LISTENING
        .iter()
        .any(|p| core_of(p) == core)
    {
        return Some(Local::StopListening);
    }
    if STOP_SPEAKING.iter().any(|p| core_of(p) == core) {
        return Some(Local::StopSpeaking);
    }
    None
}

/// The utterance normalized, with the words that may come around a control taken off both
/// ends.
fn core_of(text: &str) -> String {
    let norm = normalize(text);
    let mut words: Vec<&str> = norm.split_whitespace().collect();
    while words.first().is_some_and(|w| AROUND.contains(w)) {
        words.remove(0);
    }
    while words.last().is_some_and(|w| AROUND.contains(w)) {
        words.pop();
    }
    words.join(" ")
}

/// A line's words as the deduplication compares them: lower case, no punctuation.
pub fn words(text: &str) -> Vec<String> {
    normalize(text)
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// What is left of `text` once the words `said` (already spoken) are taken off its start;
/// `None` when nothing new is left, the whole of `text` when it doesn't start with them.
pub fn after_said(text: &str, said: &[String]) -> Option<String> {
    if said.is_empty() {
        return Some(text.to_string());
    }
    let mine = words(text);
    if mine.len() < said.len() || mine[..said.len()] != *said {
        return Some(text.to_string());
    }
    if mine.len() == said.len() {
        return None;
    }
    // Drop as many raw words as it takes to cover the said ones (a raw word may normalize
    // to none, like a lone dash, or to more than one).
    let mut covered = 0usize;
    let mut rest = text;
    for (i, raw) in text.split_whitespace().enumerate() {
        if covered >= said.len() {
            let at = nth_word_start(text, i);
            rest = &text[at..];
            break;
        }
        covered += words(raw).len();
        rest = "";
    }
    let rest = rest.trim();
    (!rest.is_empty()).then(|| rest.to_string())
}

fn nth_word_start(text: &str, n: usize) -> usize {
    let mut seen = 0usize;
    let mut in_word = false;
    for (i, c) in text.char_indices() {
        if c.is_whitespace() {
            in_word = false;
        } else if !in_word {
            if seen == n {
                return i;
            }
            seen += 1;
            in_word = true;
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_control_is_the_whole_utterance() {
        assert_eq!(local("Stop talking."), Some(Local::StopSpeaking));
        assert_eq!(
            local("okay ghost, be quiet please"),
            Some(Local::StopSpeaking)
        );
        assert_eq!(local("Stop listening."), Some(Local::StopListening));
        assert_eq!(local("stop listening for now"), Some(Local::StopListening));
        assert_eq!(local("tell the thread to stop talking about it"), None);
        assert_eq!(local("stop the build"), None);
        assert_eq!(local("run the tests"), None);
        assert_eq!(local(""), None);
    }

    #[test]
    fn the_said_words_come_off_the_start() {
        let said = words("The build passed.");
        assert_eq!(after_said("The build passed.", &said), None);
        assert_eq!(after_said("the build passed", &said), None);
        assert_eq!(
            after_said("The build passed. Two tests were skipped.", &said).as_deref(),
            Some("Two tests were skipped.")
        );
        assert_eq!(
            after_said("Nothing like it.", &said).as_deref(),
            Some("Nothing like it.")
        );
        assert_eq!(after_said("The build", &said).as_deref(), Some("The build"));
    }
}
