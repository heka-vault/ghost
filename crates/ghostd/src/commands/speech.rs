//! What the router hands back to be said.

use std::fmt;

/// Whose words a line is. A thread's words (its reply, its question, a thread's title) are
/// untrusted data: they are spoken and nothing else. The router never reads them as an
/// instruction, a control or an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
    /// Ghost's own sentence.
    Ghost,
    /// Text that came from T3 Code.
    Thread,
}

/// One line to speak.
#[derive(Clone, PartialEq, Eq)]
pub struct Speech {
    pub voice: Voice,
    pub text: String,
}

impl Speech {
    pub(crate) fn ghost(text: impl Into<String>) -> Self {
        Self {
            voice: Voice::Ghost,
            text: text.into(),
        }
    }

    pub(crate) fn thread(text: impl Into<String>) -> Self {
        Self {
            voice: Voice::Thread,
            text: text.into(),
        }
    }
}

impl fmt::Debug for Speech {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Speech {{ voice: {:?}, chars: {} }}",
            self.voice,
            self.text.chars().count()
        )
    }
}

/// Splits a reply into pieces to speak one at a time: each paragraph, and a paragraph longer
/// than `max` characters at its last sentence end (or space) before `max`.
pub(crate) fn chunks(text: &str, max: usize) -> Vec<String> {
    let max = max.max(80);
    let text = text.replace("\r\n", "\n");
    let mut out = Vec::new();
    for paragraph in text.split("\n\n") {
        let paragraph = paragraph.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut rest = paragraph.as_str();
        while rest.chars().count() > max {
            let cut = cut_point(rest, max);
            let head = rest[..cut].trim();
            if !head.is_empty() {
                out.push(head.to_string());
            }
            rest = rest[cut..].trim_start();
        }
        if !rest.is_empty() {
            out.push(rest.to_string());
        }
    }
    out
}

fn cut_point(s: &str, max: usize) -> usize {
    let limit = s.char_indices().nth(max).map_or(s.len(), |(i, _)| i);
    let head = &s[..limit];
    if let Some(i) = head.rfind(['.', '!', '?']).filter(|&i| i >= limit / 2) {
        return i + 1;
    }
    match head.rfind(' ') {
        Some(i) if i > 0 => i,
        _ => limit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paragraphs_then_sentences() {
        let long = "One sentence here. ".repeat(10);
        let parts = chunks(&format!("Short first.\n\n{long}\r\n\r\nLast."), 80);
        assert_eq!(parts[0], "Short first.");
        assert!(
            parts[1..parts.len() - 1]
                .iter()
                .all(|p| p.chars().count() <= 80)
        );
        assert!(parts[1].ends_with('.'));
        assert_eq!(parts.last().map(String::as_str), Some("Last."));
        assert_eq!(chunks("  \n\n ", 80), Vec::<String>::new());
    }

    #[test]
    fn a_word_longer_than_the_limit_is_cut_on_a_char_boundary() {
        let parts = chunks(&"é".repeat(200), 80);
        assert_eq!(parts.iter().map(|p| p.chars().count()).sum::<usize>(), 200);
    }
}
