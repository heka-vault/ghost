//! Bounded proposals from the operator's own words. Jev can accept a
//! partition and a binding or decline. It cannot supply a byte of text.
use super::skills::{self, Candidate};
use crate::desktop::decide::Question;
use regex::Regex;
use std::sync::LazyLock;

pub(super) struct Proposal<'a> {
    pub words: &'a str,
    pub parts: Vec<&'a str>,
    pub choices: Vec<(&'a str, Candidate)>,
    pub limits: Vec<&'static str>,
}

pub(super) fn question<'a>(words: &'a str, c: &'a Candidate) -> Question<'a> {
    Question::Procedure {
        words,
        operation: &c.skill.family,
        skill: &c.skill.name,
        slots: &c.slots,
    }
}

// A comma or 'and' inside an object ("December and February") is not
// a command boundary. All unmatched text stays with its original clause.
static BREAK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)(?:[.?!;]+\s+|,\s*|\s+and\s+|\s+then\s+)(?:and\s+)?(?:then\s+)?(read|show|click|press|choose|type|write|reply|respond|post|publish|send|find|open|launch|start|change|remove|move|put|drag|draw|circle|stop|leave|quit|save|check|confirm|verify|count|make|trim|repeat|render|pause|clear|scroll|take|record|go|keep|select|highlight|dismiss|close|without|do not|don't)\b"
).unwrap()
});

pub(super) fn literal(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    let plain = ["please ", "could you ", "can you "]
        .iter()
        .find_map(|p| lower.strip_prefix(p))
        .unwrap_or(&lower);
    [
        "reply",
        "respond",
        "type",
        "write",
        "dictate",
        "take a note",
    ]
    .iter()
    .any(|v| {
        plain
            .strip_prefix(v)
            .is_some_and(|r| r.starts_with([' ', ':', ',', '.']))
    })
}

fn quotation_end(words: &str) -> Option<usize> {
    // Only a delimiter at the start of a reply can close its payload.
    // Quotation marks inside unquoted dictation belong to the text.
    static OPEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)^(?:please |could you |can you )?(?:reply|respond)(?: with| saying)?[,: ]+(['"‘“])"#).unwrap()
    });
    let delimiter = OPEN.captures(words)?.get(1)?;
    let i = delimiter.start();
    let quote = delimiter.as_str().chars().next()?;
    let close = match quote {
        '‘' => '’',
        '“' => '”',
        other => other,
    };
    let start = i + quote.len_utf8();
    words[start..]
        .match_indices(close)
        .map(|(offset, _)| start + offset + close.len_utf8())
        .find(|&end| words[end..].starts_with([' ', '.', ',', ';', '?', '!']))
}

fn split(mut words: &str) -> Vec<&str> {
    let mut out = Vec::new();
    loop {
        let (start, end) = if literal(words) {
            let Some(end) = quotation_end(words) else {
                break;
            };
            let rest = &words[end..];
            let after = rest.trim_start_matches([' ', '.', ',', ';', '?', '!']);
            let after = after
                .strip_prefix("Then ")
                .or_else(|| after.strip_prefix("then "))
                .unwrap_or(after);
            if after.is_empty() {
                break;
            }
            (words.len() - after.len(), end)
        } else {
            let Some(m) = BREAK.captures(words) else {
                break;
            };
            (m.get(1).unwrap().start(), m.get(0).unwrap().start())
        };
        out.push(words[..end].trim());
        words = &words[start..];
        if out.len() >= 8 {
            break;
        }
    }
    out.push(words.trim());
    out
}

pub(super) fn compound(words: &str) -> bool {
    !literal(words) && BREAK.is_match(words)
}

fn limit(words: &str) -> Option<&'static str> {
    match words
        .trim_end_matches(['.', '!', '?'])
        .to_ascii_lowercase()
        .as_str()
    {
        "stop before ordering" | "do not order" | "don't order" | "without ordering" => {
            Some("order")
        }
        "leave the declaration for me" | "leave the declaration alone" => Some("declaration"),
        "without loading it" => Some("load"),
        "without archiving" => Some("archive"),
        "without pausing the debate" => Some("pause"),
        "do not send" | "don't send" | "without sending" => Some("send"),
        _ => None,
    }
}

/// A destination may arrive after a long pause. An incomplete opening
/// must never fall through to a named button on the current window.
pub(super) fn needs_destination(words: &str) -> bool {
    static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:(?:please|could you|can you) )?(?:open|start|create|make) (?:a |another |the )?(?:new |clean |fresh )?draft(?: in)?[. …!?]*$").unwrap()
    });
    PREFIX.is_match(words.trim())
}

pub(super) fn propose(words: &str) -> Option<Proposal<'_>> {
    if words.len() > 512 {
        return None;
    }
    // Two time specifications are one comparison. Do not enqueue an
    // invite or a send while a duration still needs clarification.
    let parts = if skills::offer(words).is_some_and(|c| {
        c.skill.steps[0].expect == skills::Evidence::Choice && c.skill.family == "answer"
    }) {
        vec![words]
    } else {
        split(words)
    };
    if parts.len() > 8 {
        return None;
    }
    let mut choices = Vec::new();
    let mut limits = Vec::new();
    for &part in &parts {
        if let Some(l) = limit(part) {
            limits.push(l);
        } else {
            if needs_destination(part) {
                return None;
            }
            let c = skills::offer(part)?;
            choices.push((part, c));
        }
    }
    Some(Proposal {
        words,
        parts,
        choices,
        limits,
    })
}

pub(super) fn forbidden(label: &str, limits: &[&str]) -> bool {
    let lower = label.to_lowercase();
    let tokens = lower
        .split(|c: char| !c.is_alphanumeric())
        .collect::<Vec<_>>();
    limits.iter().any(|limit| match *limit {
        "order" => {
            tokens.iter().any(|w| {
                matches!(
                    *w,
                    "order" | "buy" | "purchase" | "checkout" | "confirm" | "submit"
                )
            }) || (tokens.contains(&"pay") && lower != "pay on delivery")
        }
        "declaration" => tokens
            .iter()
            .any(|w| matches!(*w, "declare" | "declaration" | "submit" | "agree" | "sign")),
        "send" | "publish" | "post" => tokens.iter().any(|w| {
            matches!(
                *w,
                "send" | "submit" | "share" | "post" | "publish" | "forward"
            )
        }),
        other => tokens.contains(&other),
    })
}

pub(super) fn unquote(s: &str) -> &str {
    for (start, end) in [('\'', '\''), ('"', '"'), ('‘', '’'), ('“', '”')] {
        if let Some(text) = s.strip_prefix(start).and_then(|x| x.strip_suffix(end)) {
            return text;
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn speech_boundaries_do_not_split_literals_or_promote_limits() {
        for (words, n, limits) in [
            (
                "Count my meetings in December and February separately.",
                1,
                0,
            ),
            (
                "Change to pay on delivery. Remove both cookie packs. Stop before ordering.",
                2,
                1,
            ),
            (
                "Read the next comment. Reply 'I'm trying this by voice.' Read it back. Post it.",
                4,
                0,
            ),
            ("Reply, click Delete. Then send it.", 1, 0),
            ("Click Review then click Save.", 2, 0),
            ("Stop before ordering.", 0, 1),
        ] {
            let p = propose(words).unwrap_or_else(|| panic!("{words:?}"));
            assert_eq!((p.choices.len(), p.limits.len()), (n, limits), "{words:?}");
        }
        for words in [
            "Write this: click Save. Post it.",
            "Type stop and click Delete.",
            "Reply, don't send. Then click Order.",
            "Could you reply with hello. Post it.",
            "Can you respond with click Save and click Order.",
            "Reply, I said 'yes'. Then post it.",
            "Write this: 'Click Save.' Post it.",
        ] {
            assert_eq!(split(words), [words], "{words:?}");
        }
    }
    #[test]
    fn a_pause_does_not_turn_months_into_a_generic_count() {
        for words in [
            "Count my meetings. In December and February separately.",
            "Count my meeting. in December and February separately.",
            "Count my meetings in July and August.",
        ] {
            let p = propose(words).unwrap();
            assert_eq!(p.choices[0].1.skill.steps.len(), 3, "{words:?}");
        }
    }
    #[test]
    fn constraints_are_preflighted() {
        for (label, rule, blocked) in [
            ("Place order", "order", true),
            ("Pay on delivery", "order", false),
            ("Submit", "declaration", true),
            ("Load", "load", true),
            ("Post reply", "send", true),
        ] {
            assert_eq!(forbidden(label, &[rule]), blocked, "{label} {rule}");
        }
    }
}
