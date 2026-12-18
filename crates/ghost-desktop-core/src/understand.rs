//! Bounded proposals from the operator's own words. Jev chooses a complete
//! partition and a reviewed binding for each span or declines. It cannot supply a byte of text.
use super::skills::{self, Candidate};
use regex::Regex;
use std::sync::LazyLock;

/// Each unique span is judged once, even when several partitions use it.
pub struct Proposal<'a> {
    #[cfg(any(test, feature = "test-helpers"))]
    pub words: &'a str,
    pub partitions: Vec<Vec<&'a str>>,
    pub choices: Vec<(&'a str, Vec<Candidate>)>,
    pub limits: Vec<&'static str>,
}

#[cfg(any(test, feature = "test-helpers"))]
impl<'a> Proposal<'a> {
    pub fn needs_partition(&self) -> bool {
        self.partitions.len() > 1 || self.choices.len() > 1
    }

    /// The action selector needs only the affirmative words. The split
    /// selector must see each restriction attached to its request, never
    /// as an independent command. Limits apply across the entire queue.
    pub fn menu(&self) -> Vec<Vec<&'a str>> {
        let offset = |s: &str| s.as_ptr().addr() - self.words.as_ptr().addr();
        self.partitions
            .iter()
            .map(|path| {
                let mut requests: Vec<&str> = Vec::new();
                for &span in path {
                    if limit(span).is_some() {
                        if let Some(last) = requests.last_mut() {
                            *last = &self.words[offset(last)..offset(span) + span.len()];
                        }
                    } else if requests.is_empty() {
                        requests.push(self.words[..offset(span) + span.len()].trim_start());
                    } else {
                        requests.push(span);
                    }
                }
                requests
            })
            .collect()
    }
}

// A comma or 'and' inside an object ("December and February") is not
// a command boundary. All unmatched text stays with its original clause.
static BREAK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)(?:[.?!;]+\s+(?:now\s+)?|,\s*|\s+and\s+|\s+then\s+)(?:and\s+)?(?:then\s+)?(read|show|click|press|choose|type|write|reply|respond|post|publish|send|find|open|launch|start|while that runs|prepare|draft|change|remove|delete|overwrite|copy|export|submit|pay|move|put|drag|draw|circle|stop|leave|quit|save|check|confirm|verify|count|make|trim|repeat|render|pause|clear|scroll|take|record|go|keep|select|highlight|dismiss|close|follow|focus|tile|snap|bring|pull up|without|do not|don't)\b|\s+(without|do not|don't)\b"
).unwrap()
});

pub fn literal(s: &str) -> bool {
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
        "jot down",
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
            (
                m.get(1).or_else(|| m.get(2)).unwrap().start(),
                m.get(0).unwrap().start(),
            )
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

pub fn compound(words: &str) -> bool {
    !literal(words) && BREAK.is_match(words)
}

/// Keep explicitly stated restrictions even when no full procedure matches.
pub fn limits(words: &str) -> Vec<&'static str> {
    split(words).into_iter().filter_map(limit).collect()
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
        "without loading it" | "do not load" | "don't load" => Some("load"),
        "without closing" | "without closing it" | "do not close" | "don't close"
        | "don't close it" | "do not close it" => Some("close"),
        "without deleting" | "do not delete" | "don't delete" => Some("delete"),
        "without saving again" => Some("save"),
        "without archiving" => Some("archive"),
        "without pausing the debate" => Some("pause"),
        "do not send" | "don't send" | "without sending" => Some("send"),
        _ => None,
    }
}

/// A destination may arrive after a long pause. An incomplete opening
/// must never fall through to a named button on the current window.
pub fn needs_destination(words: &str) -> bool {
    static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:(?:please|could you|can you) )?(?:open|start|create|make) (?:a |another |the )?(?:new |clean |fresh )?draft(?:[., …!?]+in)?[., …!?]*$").unwrap()
    });
    PREFIX.is_match(words.trim())
}

/// A scheduling request can span several speech endpoints. Keep the
/// spoken duration as data until both times are available. A timeout
/// can only request clarification, never create an event.
pub fn pending_duration(words: &str) -> Option<&str> {
    static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)^(?:(?:please|could you|can you) )?(?:set up|schedule) (?:a )?([0-9]{1,3})[- ]minute (?:call|meeting)(?:[., ]+put the same link in the reply and invite)?[., …!?]*$"
    ).unwrap()
    });
    Some(PREFIX.captures(words.trim())?.get(1)?.as_str())
}

/// Only an explicit preposition can finish the earlier request. A new
/// command, Stop, or another incomplete answer never inherits its verb.
pub fn complete_draft(words: &str) -> Option<String> {
    static DESTINATION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^in [\w-]+[.!?]*$").unwrap());
    let words = words.trim();
    DESTINATION
        .is_match(words)
        .then(|| format!("Open a draft {words}"))
}

pub fn propose(words: &str) -> Option<Proposal<'_>> {
    if words.len() > 512 {
        return None;
    }
    let parts = split(words);
    if parts.len() > 8 || parts.iter().any(|p| p.is_empty() || needs_destination(p)) {
        return None;
    }
    // Enumerate paths over command boundaries. Only a reviewed compound
    // pattern can absorb a boundary. Limits and literal spans stand alone.
    let mut paths = vec![Vec::<Vec<&str>>::new(); parts.len() + 1];
    paths[0].push(Vec::new());
    let mut choices = Vec::new();
    let limits = parts.iter().filter_map(|p| limit(p)).collect();
    for (i, first) in parts.iter().enumerate() {
        if paths[i].is_empty() {
            continue;
        }
        for (j, last) in parts.iter().enumerate().skip(i) {
            if i != j
                && (literal(first)
                    || literal(last)
                    || limit(first).is_some()
                    || limit(last).is_some())
            {
                break;
            }
            // split returns subslices of words. Keep even the exact
            // intervening punctuation in a joined span.
            let offset = |s: &str| s.as_ptr().addr() - words.as_ptr().addr();
            let part = &words[offset(first)..offset(last) + last.len()];
            if limit(part).is_none() {
                let mut candidates = skills::offers(part);
                if i != j {
                    candidates.retain(|c| c.skill.compound);
                }
                if candidates.is_empty() {
                    continue;
                }
                choices.push((part, candidates));
            }
            for mut path in paths[i].clone() {
                path.push(part);
                paths[j + 1].push(path);
                if paths[j + 1].len() > 8 {
                    return None;
                }
            }
        }
    }
    let partitions = paths.pop()?;
    choices.retain(|(span, _)| partitions.iter().flatten().any(|p| std::ptr::eq(*p, *span)));
    if partitions.is_empty() || choices.len() > 12 {
        return None;
    }
    Some(Proposal {
        #[cfg(any(test, feature = "test-helpers"))]
        words,
        partitions,
        choices,
        limits,
    })
}

pub fn forbidden(label: &str, limits: &[&str]) -> bool {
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
        "close" => tokens
            .iter()
            .any(|w| matches!(*w, "close" | "quit" | "exit")),
        "delete" => tokens
            .iter()
            .any(|w| matches!(*w, "delete" | "discard" | "erase" | "remove")),
        other => tokens.contains(&other),
    })
}

pub fn unquote(s: &str) -> &str {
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
            ("Read the screen. Then click Review.", 2, 0),
            (
                "Take both attachments to the review window. While that runs, prepare a reply to Eve.",
                2,
                0,
            ),
            ("Stop before ordering.", 0, 1),
            ("Close the archive prompt without archiving.", 1, 1),
            ("Dismiss the audio notice without pausing the debate.", 1, 1),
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
            assert_eq!(p.choices[0].1[0].skill.steps.len(), 2, "{words:?}");
        }
    }
    #[test]
    fn now_can_start_the_next_request_at_a_sentence_boundary() {
        assert_eq!(
            split("Next photo. Now move the board to the other side."),
            ["Next photo", "move the board to the other side."]
        );
        assert_eq!(split("Click pay now."), ["Click pay now."]);
    }

    #[test]
    fn only_bound_readings_are_offered() {
        for (words, partitions, skills) in [
            ("Open a draft. In Typefully.", 1, vec!["open a new draft"]),
            ("Close the reminder.", 1, vec!["dismiss a notice"]),
            (
                "Move the budget card to the archive folder.",
                1,
                vec!["move a card", "move a file to a folder"],
            ),
            (
                "Open the reply box on this thread.",
                1,
                vec!["open the reply box"],
            ),
            ("Read the next comment.", 1, vec!["read the next comment"]),
            ("Move the login bug card into Done.", 1, vec!["move a card"]),
            (
                "Go back to May and confirm the count.",
                1,
                vec!["return to a month and confirm the meeting count"],
            ),
            (
                "Count my meetings in May and confirm the count.",
                2,
                vec!["count meetings in a month"],
            ),
            (
                "Find tomorrow's appointment and show me parking nearby.",
                2,
                vec!["find an appointment and nearby parking"],
            ),
        ] {
            let p = propose(words).unwrap_or_else(|| panic!("{words}"));
            assert_eq!(p.partitions.len(), partitions, "{words}");
            let candidates = &p.choices.iter().find(|(part, _)| *part == words).unwrap().1;
            assert_eq!(
                candidates
                    .iter()
                    .map(|c| c.skill.name.as_str())
                    .collect::<Vec<_>>(),
                skills,
                "{words}"
            );
        }
        for words in [
            "A quiet morning",
            "Open a draft...",
            "Start a new draft in",
            "Please create another clean draft!",
        ] {
            assert!(propose(words).is_none(), "{words}");
        }
    }
    #[test]
    fn partition_options_keep_restrictions_with_requests() {
        for (words, parts) in [
            (
                "Close the archive prompt without archiving.",
                vec!["Close the archive prompt without archiving."],
            ),
            (
                "Read the screen. Dismiss the audio notice without pausing the debate.",
                vec![
                    "Read the screen",
                    "Dismiss the audio notice without pausing the debate.",
                ],
            ),
            (
                "Do not send. Read the screen. Click Review.",
                vec!["Do not send. Read the screen", "Click Review."],
            ),
            (
                "Select Bay 03 without loading it.",
                vec!["Select Bay 03 without loading it."],
            ),
        ] {
            let p = propose(words).unwrap_or_else(|| panic!("{words}"));
            assert_eq!(p.needs_partition(), parts.len() > 1, "{words}");
            assert_eq!(p.choices.len(), parts.len(), "{words}");
            assert_eq!(p.menu(), [parts], "{words}");
            assert_eq!(p.limits.len(), 1, "{words}");
        }
        assert!(propose("Go back to May.").is_none());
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
