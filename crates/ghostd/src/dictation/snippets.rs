//! Deterministic voice snippets (zero LLM latency).
//!
//! Expands user-defined trigger phrases into arbitrary single- or multi-line text using
//! longest-trigger-first, case-insensitive, whole-phrase word-boundary matching in a single
//! left-to-right pass (so expansions never re-trigger recursively).

use std::collections::HashSet;

use ghost_api::dictation::{
    DictationSnippet, SNIPPET_EXPANSION_MAX, SNIPPET_TRIGGER_MAX, SNIPPETS_MAX,
};

/// Sanitize and bound user-supplied snippets for persistence.
///
/// - At most [`SNIPPETS_MAX`] (200) snippets.
/// - Trigger: single-line sanitized, non-empty, `<= SNIPPET_TRIGGER_MAX` (120) chars,
///   deduplicated case-insensitively (first wins).
/// - Expansion: preserves `\n` and `\t`, strips other control characters, non-empty,
///   `<= SNIPPET_EXPANSION_MAX` (4000) chars.
/// - Missing `id` gets a fresh UUID v4.
pub fn snippets_ok(snippets: &[DictationSnippet]) -> Vec<DictationSnippet> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for s in snippets {
        let trigger = super::cleanup::sanitize(&s.trigger);
        if trigger.is_empty() || trigger.chars().count() > SNIPPET_TRIGGER_MAX {
            continue;
        }
        if !seen.insert(trigger.to_lowercase()) {
            continue;
        }
        let expansion = sanitize_expansion(&s.expansion);
        if expansion.is_empty() || expansion.chars().count() > SNIPPET_EXPANSION_MAX {
            continue;
        }
        let id = sanitize_id(&s.id);
        out.push(DictationSnippet {
            id,
            trigger: trigger.to_string(),
            expansion,
            enabled: s.enabled,
        });
        if out.len() == SNIPPETS_MAX {
            break;
        }
    }
    out
}

fn sanitize_id(raw: &str) -> String {
    let clean: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(64)
        .collect();
    if clean.is_empty() {
        uuid::Uuid::new_v4().to_string()
    } else {
        clean
    }
}

/// Preserve intentional multi-line formatting (`\n`, `\t`), normalize `\r\n`/`\r` to `\n`,
/// and strip all other control characters.
fn sanitize_expansion(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let clean: String = normalized
        .chars()
        .filter(|&c| c == '\n' || c == '\t' || !c.is_control())
        .collect();
    if clean.trim().is_empty() {
        String::new()
    } else {
        clean
    }
}

/// Apply enabled snippets to `text`, returning `(expanded_text, applied_triggers)`.
///
/// Matches longest trigger first, case-insensitively on word boundaries, in one left-to-right
/// pass. `applied_triggers` lists each matched snippet's trigger once in order of first match.
pub fn apply_snippets(text: &str, snippets: &[DictationSnippet]) -> (String, Vec<String>) {
    let mut active: Vec<(usize, &DictationSnippet)> = snippets
        .iter()
        .enumerate()
        .filter(|(_, s)| s.enabled && !s.trigger.trim().is_empty() && !s.expansion.is_empty())
        .collect();
    if active.is_empty() || text.is_empty() {
        return (text.to_string(), Vec::new());
    }
    // Longest trigger first (by char count), preserving original order for ties.
    active.sort_by(|(ia, a), (ib, b)| {
        b.trigger
            .chars()
            .count()
            .cmp(&a.trigger.chars().count())
            .then_with(|| ia.cmp(ib))
    });

    let mut out = String::with_capacity(text.len());
    let mut applied: Vec<String> = Vec::new();
    let mut applied_seen: HashSet<String> = HashSet::new();

    let mut idx = 0usize;
    let mut prev_char: Option<char> = None;

    while idx < text.len() {
        let mut matched = None;
        for &(_, snippet) in &active {
            let trig = snippet.trigger.trim();
            if let Some(end) = match_trigger_at(text, idx, prev_char, trig) {
                matched = Some((end, snippet));
                break;
            }
        }
        if let Some((end, snippet)) = matched {
            out.push_str(&snippet.expansion);
            let key = snippet.trigger.to_lowercase();
            if applied_seen.insert(key) {
                applied.push(snippet.trigger.clone());
            }
            prev_char = text[idx..end].chars().next_back();
            idx = end;
        } else {
            let ch = text[idx..].chars().next().unwrap();
            out.push(ch);
            prev_char = Some(ch);
            idx += ch.len_utf8();
        }
    }

    (out, applied)
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Match `trigger` at `start` in `text`, case-insensitively, enforcing word boundaries when
/// the trigger starts or ends with a word character.
fn match_trigger_at(
    text: &str,
    start: usize,
    prev_char: Option<char>,
    trigger: &str,
) -> Option<usize> {
    let mut trig_chars = trigger.chars();
    let first_trig = trig_chars.next()?;
    if is_word_char(first_trig) && prev_char.is_some_and(is_word_char) {
        return None;
    }

    let mut last_trig = first_trig;
    let mut rest_idx = start;
    let mut text_iter = text[start..].char_indices();

    // Check first char, then remaining trigger chars.
    for tc in std::iter::once(first_trig).chain(trig_chars) {
        last_trig = tc;
        let (rel, ch) = text_iter.next()?;
        if !char_eq_ignore_case(ch, tc) {
            return None;
        }
        rest_idx = start + rel + ch.len_utf8();
    }

    // Right boundary: if trigger ends with a word char, next char in text must not be one.
    if is_word_char(last_trig)
        && let Some((_, next_ch)) = text_iter.next()
        && is_word_char(next_ch)
    {
        return None;
    }

    Some(rest_idx)
}

fn char_eq_ignore_case(a: char, b: char) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(&b)
    } else {
        a.to_lowercase().eq(b.to_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snip(id: &str, trigger: &str, expansion: &str, enabled: bool) -> DictationSnippet {
        DictationSnippet {
            id: id.into(),
            trigger: trigger.into(),
            expansion: expansion.into(),
            enabled,
        }
    }

    #[test]
    fn longest_match_case_insensitive_word_boundaries_and_multiline() {
        let snippets = vec![
            snip("1", "my email", "eric@example.com", true),
            snip("2", "my work email", "eric@heka.dev", true),
            snip("3", "sign off", "Best regards,\nEric", true),
            snip("4", "off", "DISABLED", false),
            snip("5", "cat", "feline", true),
        ];

        // Longest trigger wins over shorter prefix trigger.
        let (out, applied) = apply_snippets("Send to MY WORK EMAIL and my email.", &snippets);
        assert_eq!(out, "Send to eric@heka.dev and eric@example.com.");
        assert_eq!(applied, vec!["my work email", "my email"]);

        // Word boundaries prevent partial-word expansion ("category" != "cat").
        let (out, applied) = apply_snippets("The cat is in a category, scatter cat!", &snippets);
        assert_eq!(out, "The feline is in a category, scatter feline!");
        assert_eq!(applied, vec!["cat"]);

        // Multi-line expansion is preserved intact, disabled snippet ignored.
        let (out, applied) = apply_snippets("Thanks, Sign Off", &snippets);
        assert_eq!(out, "Thanks, Best regards,\nEric");
        assert_eq!(applied, vec!["sign off"]);
    }

    #[test]
    fn expansion_never_recursively_reexpands() {
        let snippets = vec![
            snip("1", "ping", "ping pong", true),
            snip("2", "pong", "boom", true),
        ];
        let (out, applied) = apply_snippets("ping", &snippets);
        assert_eq!(out, "ping pong");
        assert_eq!(applied, vec!["ping"]);
    }

    #[test]
    fn snippets_ok_enforces_bounds_and_dedup() {
        let long_trig = "a".repeat(SNIPPET_TRIGGER_MAX + 1);
        let long_exp = "b".repeat(SNIPPET_EXPANSION_MAX + 1);
        let raw = vec![
            snip("", "  Hello\nWorld  ", "Line 1\r\nLine 2\u{0}\t!", true),
            snip("dup", "hello world", "duplicate", true),
            snip("bad1", "", "x", true),
            snip("bad2", &long_trig, "x", true),
            snip("bad3", "ok", &long_exp, true),
            snip("bad4", "blank", "   \n  ", true),
        ];
        let kept = snippets_ok(&raw);
        assert_eq!(kept.len(), 1);
        assert!(!kept[0].id.is_empty());
        assert_eq!(kept[0].trigger, "Hello World");
        assert_eq!(kept[0].expansion, "Line 1\nLine 2\t!");

        let many: Vec<_> = (0..SNIPPETS_MAX + 25)
            .map(|i| snip(&format!("s{i}"), &format!("trig{i}"), "val", true))
            .collect();
        assert_eq!(snippets_ok(&many).len(), SNIPPETS_MAX);
    }
}
