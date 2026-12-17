//! `ghostd desktop-trace show`: the trace as a plain timeline, one request per
//! block, the failing stage named first. Kinds and words, no JSON (`--json`
//! gives the records for tools).

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{FRAMES, RECORDS, frame_ns};

/// A session's records, oldest first, with each flag folded into its record.
pub fn records(dir: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(dir.join(RECORDS)).unwrap_or_default();
    let mut out: Vec<Value> = Vec::new();
    let mut flags = Vec::new();
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(id) = v.get("flag").and_then(Value::as_u64) {
            flags.push(id);
        } else {
            out.push(v);
        }
    }
    for r in &mut out {
        let id = r.get("id").and_then(Value::as_u64);
        if id.is_some_and(|id| flags.contains(&id)) {
            r["flagged"] = Value::Bool(true);
        }
    }
    out
}

/// Every session folder under the trace, oldest first.
pub fn sessions(root: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs
}

/// The stage that failed, its kind, and why, from a record alone.
#[derive(Debug, PartialEq, Eq)]
pub struct Verdict {
    /// heard, understood, seen, done, verified, or none.
    pub stage: &'static str,
    /// worked, ended in silence, did not understand, refused, could not find
    /// or do it, did it but could not verify, stopped, no request.
    pub kind: &'static str,
    pub why: String,
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn n(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

/// The reason Ghost records when it drew the words it heard and said it did
/// not understand them (a longer reason starts with it): not silence, not a
/// refusal.
pub const DID_NOT_UNDERSTAND: &str = "Ghost did not understand the words and drew what it heard";

pub fn verdict(r: &Value) -> Verdict {
    let traces: Vec<&Value> = r["traces"].as_array().into_iter().flatten().collect();
    let shown = s(&r["shown"], "line");
    let heard = s(&r["heard"], "words");
    if heard.trim().is_empty() {
        return Verdict {
            stage: "heard",
            kind: "no request",
            why: "no words reached Ghost".into(),
        };
    }
    if traces.iter().any(|t| s(t, "kind") == "stop") {
        return Verdict {
            stage: "none",
            kind: "stopped",
            why: "the person said stop".into(),
        };
    }
    let acted: Vec<&&Value> = traces.iter().filter(|t| s(t, "kind") != "intent").collect();
    if acted.is_empty() {
        let last = r["understood"].as_array().and_then(|u| u.last());
        let why = last
            .map(|u| s(u, "why").to_owned())
            .filter(|w| !w.is_empty())
            .or_else(|| {
                traces
                    .iter()
                    .any(|t| s(t, "kind") == "intent")
                    .then(|| "no plan was chosen".to_owned())
            });
        if let Some(why) = why {
            return Verdict {
                stage: "understood",
                kind: if shown.trim().is_empty() {
                    "ended in silence"
                } else if why.starts_with(DID_NOT_UNDERSTAND) {
                    "did not understand"
                } else {
                    "refused"
                },
                why,
            };
        }
        // Nothing done and nothing shown for a request is silence, whatever
        // looks, drawings or questions to the worker came with it.
        if matches!(s(r, "route"), "natural" | "literal")
            && shown.trim().is_empty()
            && !did_something(r)
        {
            return Verdict {
                stage: "understood",
                kind: "ended in silence",
                why: "nothing was planned or done".into(),
            };
        }
        return Verdict {
            stage: "none",
            kind: "worked",
            why: String::new(),
        };
    }
    for t in &acted {
        let outcome = s(t, "outcome");
        let said = s(t, "said").to_owned();
        let effect = t.get("effect").and_then(Value::as_bool);
        let completed = effect != Some(false)
            && (outcome == "Verified"
                || s(t, "kind") == "note" && n(t, "input_ns") != 0 && outcome == "Unverified");
        if completed {
            continue;
        }
        let kind = s(t, "kind");
        return match outcome {
            "Refused" | "Changed" | "Unavailable" if n(t, "input_ns") == 0 => {
                let looked = r["seen"].as_array().is_some_and(|v| !v.is_empty());
                let empty = r["seen"]
                    .as_array()
                    .and_then(|v| v.last())
                    .is_some_and(|v| n(v, "labels") == 0 && n(v, "readings") == 0);
                Verdict {
                    stage: if looked && empty { "seen" } else { "done" },
                    kind: if outcome == "Refused" && said.is_empty() {
                        "refused"
                    } else {
                        "could not find or do it"
                    },
                    why: format!("{kind}: {}", if said.is_empty() { outcome } else { &said }),
                }
            }
            "Verified" if effect == Some(false) => Verdict {
                stage: "verified",
                kind: "did it but could not verify",
                why: format!("{kind}: the effect was not seen"),
            },
            _ => Verdict {
                stage: "verified",
                kind: "did it but could not verify",
                why: format!("{kind}: {}", if said.is_empty() { outcome } else { &said }),
            },
        };
    }
    Verdict {
        stage: "none",
        kind: "worked",
        why: String::new(),
    }
}

/// Requests to the seat that act on the desktop (not looks, drawings, the
/// desktop model or the trace's own question).
const ACTIONS: &[&str] = &[
    "click",
    "click if",
    "type",
    "window",
    "manage window",
    "launch",
    "find",
    "find next",
    "open",
    "apps",
    "keys",
    "focus field",
    "drag",
    "scroll",
    "annotate",
    "compose",
];

/// The request did something on the desktop.
fn did_something(r: &Value) -> bool {
    r["done"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|d| ACTIONS.contains(&s(d, "request")))
}

fn ms(a: u64, b: u64) -> Option<String> {
    (a != 0 && b > a).then(|| format!("{} ms", (b - a) / 1_000_000))
}

fn frames_for(dir: &Path, r: &Value) -> Vec<String> {
    let seen: Vec<Value> = r["seen"].as_array().cloned().unwrap_or_default();
    let views = super::look_views(&seen);
    let (start, end) = (n(r, "start_ns"), n(r, "end_ns"));
    // Per look and output the newest picture: the one the view was read from.
    let mut newest: std::collections::BTreeMap<(String, String), (u64, String)> =
        std::collections::BTreeMap::new();
    for e in std::fs::read_dir(dir.join(FRAMES))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = e.file_name().to_string_lossy().into_owned();
        // Only published pictures: pending ones may still be withdrawn.
        if !name.ends_with(".png") || !super::belongs(&name, start, end, &views) {
            continue;
        }
        let ns = frame_ns(&name).unwrap_or(0);
        let stem = name
            .rsplit_once('-')
            .map_or(name.as_str(), |(a, _)| a)
            .to_owned();
        let key = if name.starts_with("look-") {
            (stem, String::new())
        } else {
            (stem, ns.to_string())
        };
        if newest.get(&key).is_none_or(|(at, _)| *at < ns) {
            newest.insert(key, (ns, format!("{FRAMES}/{name}")));
        }
    }
    let mut out: Vec<(u64, String)> = newest.into_values().collect();
    out.sort();
    out.into_iter().map(|(_, f)| f).collect()
}

fn line(out: &mut String, label: &str, text: &str) {
    if !text.is_empty() {
        out.push_str(&format!("  {label:<11}{text}\n"));
    }
}

/// One request as a block of plain lines.
pub fn block(dir: &Path, r: &Value) -> String {
    let v = verdict(r);
    let mut out = String::new();
    let flagged = r["flagged"].as_bool() == Some(true);
    let head = match (v.stage, flagged) {
        ("none", false) => v.kind.to_owned(),
        ("none", true) => format!("FLAGGED WRONG by the person ({})", v.kind),
        (stage, false) => format!("FAILED at {stage}: {} ({})", v.kind, v.why),
        (stage, true) => format!("FLAGGED WRONG; failed at {stage}: {} ({})", v.kind, v.why),
    };
    let at = s(r, "at");
    let time = at.get(11..19).unwrap_or(at);
    out.push_str(&format!("#{} {time}  {head}\n", n(r, "id")));
    if let Some(w) = r.get("withheld").and_then(Value::as_str) {
        line(&mut out, "withheld", &format!("words and frames ({w})"));
    }
    let h = &r["heard"];
    let segments = h["segments"].as_array().map_or(0, Vec::len);
    line(
        &mut out,
        "heard",
        &format!(
            "\"{}\"{}{}",
            s(h, "words"),
            if segments > 1 {
                format!(", in {segments} segments")
            } else {
                String::new()
            },
            match (h["addressed"].as_bool() == Some(true), h.get("name")) {
                (true, _) => ", addressed to Ghost".to_owned(),
                (false, Some(n)) if n.is_object() => format!(
                    ", a name-like word \"{}\" at word {}",
                    s(n, "word"),
                    n["position"]
                ),
                _ => ", no name heard".to_owned(),
            }
        ),
    );
    let p = &r["where"];
    if !p.is_null() {
        let focus = &p["focused"];
        let outputs: Vec<String> = p["outputs"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|o| format!("{} @{}", s(o, "name"), n(o, "scale_milli") as f64 / 1000.0))
            .collect();
        let mut text = if focus.is_null() {
            "nothing focused".to_owned()
        } else {
            format!("focus {} \"{}\"", s(focus, "app_id"), s(focus, "title"))
        };
        text.push_str(&format!(
            "; {} windows; outputs {}",
            p["windows"].as_array().map_or(0, Vec::len),
            outputs.join(", ")
        ));
        if p["field"].is_object() {
            text.push_str(&format!(
                "; a text field has the keyboard{}",
                if p["field"]["protected"].as_bool() == Some(true) {
                    " (protected)"
                } else {
                    ""
                }
            ));
        }
        line(&mut out, "where", &text);
    }
    line(&mut out, "route", s(r, "route"));
    for u in r["understood"].as_array().into_iter().flatten() {
        let offered: Vec<&str> = u["offered"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let heads: Vec<String> = u["heads"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|h| {
                format!(
                    "{}={}@{:.2}",
                    s(h, "head"),
                    s(h, "choice"),
                    h["confidence"].as_f64().unwrap_or(0.0)
                )
            })
            .collect();
        let mut text = format!("\"{}\"", s(u, "words"));
        if !offered.is_empty() {
            text.push_str(&format!("; offered: {}", offered.join(" | ")));
        }
        if !heads.is_empty() {
            text.push_str(&format!("; answers: {}", heads.join(" ")));
        }
        match (s(u, "chosen"), s(u, "why")) {
            (c, _) if !c.is_empty() => text.push_str(&format!("; chosen: {c}")),
            (_, w) if !w.is_empty() => text.push_str(&format!("; none chosen: {w}")),
            _ => {}
        }
        line(&mut out, "understood", &text);
    }
    for t in r["traces"].as_array().into_iter().flatten() {
        for j in t["jev"].as_array().into_iter().flatten() {
            line(&mut out, "asked", j.as_str().unwrap_or_default());
        }
    }
    for seen in r["seen"].as_array().into_iter().flatten() {
        let mut text = format!(
            "{} view {}: {} controls, {} lines read{}",
            s(seen, "source"),
            n(seen, "view"),
            n(seen, "labels"),
            n(seen, "readings"),
            if seen["partial"].as_bool() == Some(true) {
                ", partial"
            } else {
                ""
            }
        );
        let words: Vec<&str> = seen["words"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .take(12)
            .collect();
        if !words.is_empty() {
            text.push_str(&format!(": {}", words.join(" · ")));
        }
        line(&mut out, "seen", &text);
    }
    for d in r["done"].as_array().into_iter().flatten() {
        let mut text = s(d, "request").to_owned();
        if let Some(detail) = d.get("detail").filter(|v| !v.is_null()) {
            let detail = detail.to_string();
            let detail: String = detail.chars().take(120).collect();
            text.push_str(&format!(" {detail}"));
        }
        let outcome = s(d, "outcome");
        if !outcome.is_empty() {
            text.push_str(&format!(" -> {outcome}"));
        }
        for key in ["proof", "reason"] {
            if let Some(x) = d.get(key).filter(|v| !v.is_null()) {
                text.push_str(&format!(" {key} {x}"));
            }
        }
        line(&mut out, "done", &text);
    }
    let shown = s(&r["shown"], "line");
    line(
        &mut out,
        "shown",
        &if shown.trim().is_empty() {
            format!("nothing ({})", s(&r["shown"], "kind"))
        } else {
            format!("{} \"{shown}\"", s(&r["shown"], "kind"))
        },
    );
    let mut timings = Vec::new();
    for t in r["traces"].as_array().into_iter().flatten() {
        let fin = n(t, "final_ns");
        let mut parts = vec![format!("{} {}", s(t, "kind"), s(t, "outcome"))];
        if n(t, "understand_ns") != 0 {
            parts.push(format!(
                "understand {} ms",
                n(t, "understand_ns") / 1_000_000
            ));
        }
        for (name, key) in [
            ("view", "view_ns"),
            ("input", "input_ns"),
            ("verified", "verified_ns"),
            ("feedback", "feedback_ns"),
        ] {
            if let Some(x) = ms(fin, n(t, key)) {
                parts.push(format!("{name} {x}"));
            }
        }
        timings.push(parts.join(", "));
    }
    line(&mut out, "timings", &timings.join("; "));
    let frames = frames_for(dir, r);
    if !frames.is_empty() {
        line(&mut out, "frames", &frames.join(" "));
    }
    out
}

pub struct Filter {
    pub last: usize,
    pub flagged: bool,
    pub failed: bool,
}

/// The records `show` prints, oldest first, each with its session folder.
pub fn select(root: &Path, f: &Filter) -> Vec<(PathBuf, Value)> {
    let mut all: Vec<(PathBuf, Value)> = sessions(root)
        .into_iter()
        .flat_map(|d| records(&d).into_iter().map(move |r| (d.clone(), r)))
        .filter(|(_, r)| !f.flagged || r["flagged"].as_bool() == Some(true))
        .filter(|(_, r)| !f.failed || verdict(r).stage != "none")
        .collect();
    let skip = all.len().saturating_sub(f.last);
    all.drain(..skip);
    all
}
