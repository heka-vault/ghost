//! Closed choices over reviewed procedures and complete, ordered spans.
//! Only reviewed text becomes a criterion. Speech stays in the state.
use super::*;

#[derive(Serialize)]
pub struct Procedure<'a> {
    pub skill: &'a str,
    pub operation: &'a str,
    pub slots: &'a std::collections::BTreeMap<String, String>,
}

#[derive(Serialize)]
struct Offer<'a, T> {
    words: &'a str,
    options: &'a [T],
}

fn offer<T: Serialize>(words: &str, options: &[T]) -> Option<Value> {
    let words = bounded(words)?;
    let state = serde_json::to_string(&Offer { words, options }).ok()?;
    Some(json!([state]))
}

pub(super) fn procedures(
    words: &str,
    options: &[Procedure<'_>],
    questions: &mut Map<String, Value>,
) -> Option<Value> {
    if !(1..=8).contains(&options.len()) {
        return None;
    }
    let mut families = Map::new();
    families.insert(
        "none".into(),
        QUESTIONS["family"]["criteria"]["none"].clone(),
    );
    for (i, p) in options.iter().enumerate() {
        if p.operation == "none"
            || p.slots.len() > 8
            || p.slots.values().any(|v| v.is_empty() || !words.contains(v))
        {
            return None;
        }
        let criterion = QUESTIONS["family"]["criteria"].get(p.operation)?;
        families.insert(p.operation.to_owned(), criterion.clone());
        questions["skill"]["criteria"][(i + 1).to_string()] = json!(bounded(p.skill)?);
    }
    questions["family"]["criteria"] = Value::Object(families);
    offer(words, options)
}

// A boundary may remove punctuation and conjunctions, never omit content.
fn separator(s: &str) -> bool {
    s.split(|c: char| c.is_whitespace() || ".,;?!".contains(c))
        .all(|s| s.is_empty() || s.eq_ignore_ascii_case("and") || s.eq_ignore_ascii_case("then"))
}

pub(super) fn partitions(
    words: &str,
    options: &[Vec<&str>],
    questions: &mut Map<String, Value>,
) -> Option<Value> {
    if !(1..=8).contains(&options.len()) {
        return None;
    }
    for (i, parts) in options.iter().enumerate() {
        if !(1..=8).contains(&parts.len()) {
            return None;
        }
        let mut rest = bounded(words)?;
        for (j, part) in parts.iter().enumerate() {
            let (gap, tail) = rest.split_once(bounded(part)?)?;
            if !separator(gap) || (j == 0 && !gap.trim().is_empty()) {
                return None;
            }
            rest = tail;
        }
        if !rest.trim_matches([' ', '.', ',', ';', '?', '!']).is_empty() {
            return None;
        }
        questions["partition"]["criteria"][(i + 1).to_string()] = json!(format!(
            "Option {} has {} requests with all words in the same order",
            i + 1,
            parts.len()
        ));
    }
    if let [only] = options
        && only.len() > 1
    {
        questions["partition"] = WORDING["split"].clone();
    }
    offer(words, options)
}

pub(super) fn index(name: &str, len: usize) -> Option<usize> {
    (0..len).find(|i| (i + 1).to_string() == name)
}
