//! Offline stand-in for closed intent questions. No scenario data.
use super::*;

pub(in crate::desktop::coordinator) fn intent_key(key: &str) -> bool {
    matches!(
        key,
        "intent" | "then" | "limit" | "window" | "app" | "secondary"
    )
}

pub(in crate::desktop::coordinator) fn fixture_intent(
    state: &Value,
    questions: &serde_json::Map<String, Value>,
) -> Result<Value, ghost_core::jev::JevError> {
    // A plain stand-in for offline seat and coordinator tests. Never read
    // scenario identities, expectations, event names, or application state.
    let words = normal(state["words"].as_str().unwrap_or_default());
    let named = |list: &str, field: &str| {
        state[list]
            .as_array()
            .into_iter()
            .flatten()
            .find(|v| v[field].as_str().is_some_and(|s| rank(&words, s) >= 1000))
            .and_then(|v| v["number"].as_u64())
            .map(|n| n.to_string())
            .unwrap_or_else(|| "none".into())
    };
    let kind = if !addressed(&words) {
        "none"
    } else if state["plans"][0].is_object() {
        "plan"
    } else if named("candidates", "label") != "none" {
        "activate"
    } else if words.starts_with("close ") {
        "close"
    } else {
        "none"
    };
    let mut answers = serde_json::Map::new();
    for key in questions.keys() {
        let choice = match key.as_str() {
            "intent" => kind.to_owned(),
            "skill" if state["catalog"] == true => {
                let purpose = if words.starts_with("what ") || words.starts_with("read ") {
                    "read"
                } else if words.contains("applications") || words.contains("apps") {
                    "show"
                } else {
                    "open"
                };
                state["plans"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|p| p["skill"].as_str().is_some_and(|s| s.starts_with(purpose)))
                    .and_then(|p| p["number"].as_u64())
                    .map_or_else(|| "1".into(), |i| i.to_string())
            }
            "skill" => if state["plans"][0].is_object() {
                "1"
            } else {
                "none"
            }
            .to_owned(),
            "target" => {
                let name = named("candidates", "label");
                if name == "none" {
                    named("candidates", "colour")
                } else {
                    name
                }
            }
            "window" => named("windows", "title"),
            "app" => named("apps", "name"),
            "then" if words.contains("and close") => "close".into(),
            "secondary" | "limit" | "then" => "none".into(),
            "risk" => "ordinary".into(),
            "complete" => "finished".into(),
            "cut" | "supported" => {
                let value = if key == "cut" { 0.05 } else { 0.95 };
                answers.insert(key.clone(), json!({"type":"noul","noul":value}));
                continue;
            }
            _ => return Err(ghost_core::jev::JevError::Status(400)),
        };
        answers.insert(key.clone(),json!({"type":"choice","choice":choice,"confidence":0.99,"probabilities":{choice:0.99}}));
    }
    Ok(json!({"answers":answers}))
}
