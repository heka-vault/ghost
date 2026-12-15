//! Positions are byte offsets into this observation only. AT-SPI character
//! offsets are converted at the worker boundary.
use super::{Command, Document, Unit, VecDeque};

#[derive(Clone, Copy)]
pub(super) struct Position {
    byte: usize,
    heading: Option<usize>,
}

impl Position {
    pub fn new(doc: &Document) -> Self {
        Self {
            byte: doc.caret.unwrap_or(0),
            heading: None,
        }
    }
}

pub(super) struct Chunk {
    pub position: Position,
    words: String,
    prefix: String,
}

impl Chunk {
    pub fn line(&self) -> String {
        format!("{}{}", self.prefix, self.words)
    }
}

/// Take a short breath at punctuation, preserving every word and never
/// cutting through a UTF-8 character, including in an unbroken long token.
fn split(text: &str) -> (&str, &str) {
    let mut boundary = None;
    for (i, c) in text.char_indices().take(81) {
        if c.is_whitespace() {
            if text[..i].ends_with(['.', '!', '?']) {
                return text.split_at(i);
            }
            boundary = Some(i);
        }
    }
    if let Some((limit, _)) = text.char_indices().nth(80) {
        text.split_at(boundary.filter(|&i| i > 0).unwrap_or(limit))
    } else {
        (text, "")
    }
}

fn append(
    chunks: &mut VecDeque<Chunk>,
    mut text: &str,
    position: Position,
    mut prefix: &str,
    track_text: bool,
) {
    let total = text.len();
    while !text.is_empty() {
        text = text.trim_start();
        if text.is_empty() {
            break;
        }
        let (words, rest) = split(text);
        chunks.push_back(Chunk {
            words: words.trim_end().into(),
            position: Position {
                byte: if track_text {
                    position.byte.saturating_add(total - text.len())
                } else {
                    position.byte
                },
                ..position
            },
            prefix: prefix.into(),
        });
        prefix = "";
        text = rest;
    }
}

fn ranges(text: &str, unit: Unit) -> Vec<(usize, &str)> {
    let mut result = vec![];
    let mut start = 0;
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        let boundary = match unit {
            Unit::Line => c == '\n',
            Unit::Paragraph => {
                c == '\u{2029}' || (c == '\n' && text[end..].starts_with(['\n', '\r']))
            }
            Unit::Sentence => {
                matches!(c, '.' | '!' | '?') && text[end..].starts_with(char::is_whitespace)
            }
            Unit::Heading => unreachable!(),
        };
        if boundary || end == text.len() {
            let part = &text[start..end];
            if !part.trim().is_empty() {
                result.push((start, part));
            }
            start = end;
        }
    }
    result
}

pub(super) fn plan(
    doc: &Document,
    at: Position,
    command: Command,
) -> Result<VecDeque<Chunk>, &'static str> {
    let mut chunks = VecDeque::new();
    let text = || {
        doc.text
            .as_deref()
            .ok_or("Text unavailable. Say where am I or show choices.")
    };
    match command {
        Command::Selection => {
            let selection = doc
                .selection
                .as_deref()
                .ok_or("I couldn't read a selection here.")?;
            append(&mut chunks, selection, at, "Selected text. ", false);
        }
        Command::Headings | Command::Move(Unit::Heading, _) => {
            let index = match command {
                Command::Move(_, step) => Some(match at.heading {
                    None if step >= 0 => 0,
                    _ => at
                        .heading
                        .and_then(|i| i.checked_add_signed(step.into()))
                        .ok_or("No previous heading.")?,
                }),
                _ => None,
            };
            for (i, heading) in doc.headings.iter().enumerate() {
                if index.is_none_or(|n| n == i) {
                    append(
                        &mut chunks,
                        heading,
                        Position {
                            heading: Some(i),
                            ..at
                        },
                        &format!("Heading {}. ", i + 1),
                        false,
                    );
                }
            }
            if chunks.is_empty() {
                return Err("No matching heading exposed here.");
            }
        }
        Command::Text => {
            if doc.text.is_none()
                && let Some(value) = &doc.value
            {
                append(&mut chunks, value, at, "Value. ", false);
            } else {
                append(
                    &mut chunks,
                    text()?,
                    Position { byte: 0, ..at },
                    "Exact text. ",
                    true,
                );
            }
        }
        Command::Move(unit, step) => {
            let parts = ranges(text()?, unit);
            let current = parts
                .partition_point(|(start, _)| *start <= at.byte)
                .saturating_sub(1);
            let (byte, part) = current
                .checked_add_signed(step.into())
                .and_then(|n| parts.get(n))
                .ok_or("No matching passage here.")?;
            append(
                &mut chunks,
                part,
                Position { byte: *byte, ..at },
                "Exact text. ",
                true,
            );
        }
        _ => unreachable!("only passage commands start a new reading"),
    }
    if chunks.is_empty() {
        return Err("There's no text here.");
    }
    Ok(chunks)
}

pub(super) fn spell(doc: &Document, last: Option<&Chunk>) -> Option<String> {
    let words = doc
        .selection
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| last.map(|c| c.words.as_str()))?;
    let letters: Vec<_> = words
        .chars()
        .take(80)
        .map(|c| match c {
            ' ' => "space".into(),
            '\n' => "new line".into(),
            '\t' => "tab".into(),
            '.' => "period".into(),
            ',' => "comma".into(),
            '-' => "dash".into(),
            '_' => "underscore".into(),
            c if c.is_uppercase() => format!("capital {c}"),
            c if c.is_alphanumeric() => c.to_string(),
            c => format!("Unicode {:04X}", u32::from(c)),
        })
        .collect();
    let scope = if words.chars().nth(80).is_some() {
        "First 80 characters"
    } else {
        "Spelling"
    };
    Some(format!("{scope}. {}", letters.join(", ")))
}
