//! `ghostd latency`: where a turn's time went (ADR 0018), from the per-turn records the
//! voice pipeline appends to `latency.jsonl`: one JSON object per turn, timings, counts,
//! model ids and tool names only, never text. This is the reading side of
//! `ghost_voice.latency`: the records as the pipeline wrote them, the p50 and p95 per
//! stage, and one line per turn.
//!
//! The same file holds the records of what happens outside a turn (#197,
//! `ghost_core::timing`): the daemon's start, each wake, each dictation and each run. The
//! turn table reads turns only; the summary ends with a line per other kind, and
//! `--kind` shows one kind's fields with their p50 and p95 and a line per record.

use std::io::Write;
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{Value, json};

/// The flat stages a summary reports, in the order the table shows them.
pub const STAGES: [&str; 15] = [
    "reply",
    "hear",
    "stt",
    "turn",
    "hold",
    "pre",
    "confirm",
    "llm",
    "llm_ttfb",
    "llm_calls",
    "tools",
    "tts",
    "tts_synth",
    "other",
    "barge_in",
];

pub const USAGE: &str = "usage: ghostd latency [--file PATH] [--last N] [--since N] \
     [--origin desk|phone] [--kind startup|wake|dictation|run] [--json]";

/// Every record in `path` and its rotated generation, oldest first.
pub fn read_records(path: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    for p in [rotated(path), path.to_path_buf()] {
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(line) {
                out.push(v);
            }
        }
    }
    out
}

/// `latency.jsonl.1`: the generation the pipeline moved aside at its size limit.
fn rotated(path: &Path) -> PathBuf {
    path.with_file_name(format!(
        "{}.1",
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    ))
}

/// The records in the last `bytes` of `path` and, while `path` is shorter than that, of
/// its rotated generation before it, oldest first: the recent turns [`read_records`] ends
/// with, read in the same time however long the files have grown. What a session's end
/// reads for the slow note (#195), so a file just rotated still has its recent turns.
pub fn recent_records(path: &Path, bytes: u64) -> Vec<Value> {
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut out = if len < bytes {
        tail_records(&rotated(path), bytes - len)
    } else {
        Vec::new()
    };
    out.extend(tail_records(path, bytes));
    out
}

/// The records in the last `bytes` of `path` (its rotated generation left alone), oldest
/// first: what a session reads as it opens, so it costs the same however long the file has
/// grown. The first line, likely cut, is skipped.
pub fn tail_records(path: &Path, bytes: u64) -> Vec<Value> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let from = len.saturating_sub(bytes);
    if f.seek(SeekFrom::Start(from)).is_err() {
        return Vec::new();
    }
    let mut text = String::new();
    let mut raw = Vec::new();
    if f.read_to_end(&mut raw).is_err() {
        return Vec::new();
    }
    text.push_str(&String::from_utf8_lossy(&raw));
    let mut lines = text.lines();
    if from > 0 {
        lines.next();
    }
    lines
        .filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
        .collect()
}

/// Nearest-rank-with-interpolation percentile, `q` in [0, 100].
pub fn percentile(values: &[f64], q: f64) -> Option<f64> {
    let mut xs: Vec<f64> = values.iter().copied().filter(|v| !v.is_nan()).collect();
    if xs.is_empty() {
        return None;
    }
    xs.sort_by(f64::total_cmp);
    if xs.len() == 1 {
        return Some(xs[0]);
    }
    let k = (xs.len() - 1) as f64 * q / 100.0;
    let lo = k.floor() as usize;
    let hi = (lo + 1).min(xs.len() - 1);
    Some(xs[lo] + (xs[hi] - xs[lo]) * (k - lo as f64))
}

fn num(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

fn get<'a>(rec: &'a Value, key: &str) -> Option<&'a Value> {
    rec.get(key).filter(|v| !v.is_null())
}

/// Python's truth of a JSON value: null, false, 0, "" and empty containers are false.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

fn calls(rec: &Value) -> Vec<Value> {
    get(rec, "llm")
        .and_then(|l| l.get("calls"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// The flat stages a summary reports for one record.
pub fn stage_values(rec: &Value) -> Vec<(&'static str, Option<f64>)> {
    let sub = |key: &str, field: &str| num(get(rec, key).and_then(|v| v.get(field)));
    let calls = calls(rec);
    vec![
        ("reply", num(get(rec, "reply"))),
        ("hear", sub("hear", "total")),
        ("stt", sub("hear", "stt")),
        ("turn", sub("hear", "turn")),
        ("hold", sub("hear", "hold")),
        ("pre", sub("hear", "pre")),
        ("confirm", sub("confirm", "total")),
        ("llm", sub("llm", "total")),
        ("llm_ttfb", calls.first().and_then(|c| num(c.get("ttfb")))),
        (
            "llm_calls",
            (!calls.is_empty()).then_some(calls.len() as f64),
        ),
        ("tools", sub("tools", "total")),
        ("tts", sub("tts", "total")),
        ("tts_synth", sub("tts", "synth")),
        ("other", num(get(rec, "other"))),
        ("barge_in", num(get(rec, "barge_in"))),
    ]
}

/// p50, p95 and count of one stage.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stat {
    pub n: usize,
    pub p50: Option<f64>,
    pub p95: Option<f64>,
}

/// p50, p95 and count per stage, for the stages any record has.
pub fn summarize(records: &[Value]) -> IndexMap<&'static str, Stat> {
    let mut out = IndexMap::new();
    for stage in STAGES {
        let vals: Vec<f64> = records
            .iter()
            .filter_map(|r| {
                stage_values(r)
                    .into_iter()
                    .find(|(s, _)| *s == stage)
                    .and_then(|(_, v)| v)
            })
            .collect();
        if vals.is_empty() {
            continue;
        }
        out.insert(
            stage,
            Stat {
                n: vals.len(),
                p50: percentile(&vals, 50.0),
                p95: percentile(&vals, 95.0),
            },
        );
    }
    out
}

fn int(v: Option<&Value>) -> i64 {
    v.and_then(Value::as_f64).map_or(0, |f| f as i64)
}

/// Share of input tokens read from the prompt cache across `calls`.
pub fn cache_share(calls: &[Value]) -> Option<f64> {
    let read: i64 = calls.iter().map(|c| int(c.get("cache_read"))).sum();
    let total: i64 = calls
        .iter()
        .map(|c| int(c.get("in")) + int(c.get("cache_read")) + int(c.get("cache_write")))
        .sum();
    (total != 0).then(|| read as f64 / total as f64)
}

fn percent(share: f64) -> String {
    format!("{:.0}%", share * 100.0)
}

pub fn summary_table(records: &[Value], title: &str) -> Vec<String> {
    let s = summarize(records);
    let mut lines = vec![
        format!("{title} ({} turns)", records.len()),
        format!("  {:<10} {:>4} {:>7} {:>7}", "stage", "n", "p50", "p95"),
    ];
    for (stage, v) in &s {
        let cell = |x: Option<f64>| match x {
            Some(x) if *stage == "llm_calls" => format!("{x:7.0}"),
            Some(x) => format!("{x:7.2}"),
            None => "      -".to_string(),
        };
        lines.push(format!(
            "  {:<10} {:>4} {} {}",
            stage,
            v.n,
            cell(v.p50),
            cell(v.p95)
        ));
    }
    let all_calls: Vec<Value> = records.iter().flat_map(calls).collect();
    if let Some(share) = cache_share(&all_calls) {
        lines.push(format!(
            "  prompt cache: {} of input tokens read from cache",
            percent(share)
        ));
    }
    lines
}

/// A JSON scalar as Python's `str()` shows it.
fn text(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => if *b { "True" } else { "False" }.to_string(),
        Some(other) => other.to_string(),
    }
}

/// One log line per turn, timings only.
pub fn format_line(rec: &Value) -> String {
    let mut head = format!(
        "latency: turn {} {} {}",
        text(rec.get("turn")),
        text(rec.get("origin")),
        text(rec.get("kind"))
    );
    let reply = num(get(rec, "reply"));
    match reply {
        None => head.push_str(" no reply"),
        Some(r) => head.push_str(&format!(" reply {r:.2}s")),
    }
    let mut parts: Vec<String> = Vec::new();
    if let Some(hear) = get(rec, "hear").filter(|h| truthy(Some(h)))
        && let Some(total) = num(hear.get("total"))
    {
        let mut sub: Vec<String> = Vec::new();
        if let Some(stt) = num(hear.get("stt")) {
            sub.push(format!("stt {stt:.2}"));
        }
        if truthy(hear.get("pre")) {
            sub.push(format!("pre {:.2}", num(hear.get("pre")).unwrap_or(0.0)));
        }
        if truthy(hear.get("turn")) {
            sub.push(format!("turn {:.2}", num(hear.get("turn")).unwrap_or(0.0)));
        }
        if truthy(hear.get("hold")) {
            let kept = truthy(hear.get("speculation").and_then(|s| s.get("kept")));
            sub.push(format!(
                "hold {:.2}{}",
                num(hear.get("hold")).unwrap_or(0.0),
                if kept { ", answered during it" } else { "" }
            ));
        }
        parts.push(format!("hear {total:.2} ({})", sub.join(", ")));
    }
    if truthy(rec.get("intercepted")) {
        parts.push(format!("intercepted {}", text(rec.get("intercepted"))));
    }
    if let Some(c) = get(rec, "confirm").filter(|c| truthy(Some(c))) {
        parts.push(format!(
            "confirm {:.2} ({} {:.2})",
            num(c.get("total")).unwrap_or(0.0),
            text(c.get("classifier")),
            num(c.get("classify")).unwrap_or(0.0)
        ));
    }
    if let Some(llm) = get(rec, "llm").filter(|l| truthy(Some(l))) {
        let calls = calls(rec);
        let mut sub: Vec<String> = Vec::new();
        if let Some(first) = calls.first().and_then(|c| num(c.get("ttfb"))) {
            sub.push(format!("ttfb {first:.2}"));
        }
        sub.push(format!(
            "{} call{}",
            calls.len(),
            if calls.len() == 1 { "" } else { "s" }
        ));
        if let Some(share) = cache_share(&calls) {
            sub.push(format!("cache {}", percent(share)));
        }
        parts.push(format!(
            "llm {:.2} ({})",
            num(llm.get("total")).unwrap_or(0.0),
            sub.join(", ")
        ));
    }
    if let Some(tools) = get(rec, "tools").filter(|t| truthy(Some(t))) {
        let names: Vec<String> = tools
            .get("calls")
            .and_then(Value::as_array)
            .map(|cs| {
                cs.iter()
                    .map(|t| match num(t.get("secs")) {
                        Some(secs) => format!("{} {secs:.2}", text(t.get("name"))),
                        None => text(t.get("name")),
                    })
                    .collect()
            })
            .unwrap_or_default();
        parts.push(format!(
            "tools {:.2} ({})",
            num(tools.get("total")).unwrap_or(0.0),
            names.join(", ")
        ));
    }
    if let Some(tts) = get(rec, "tts").filter(|t| truthy(Some(t)))
        && let Some(total) = num(tts.get("total"))
    {
        parts.push(format!("tts {total:.2}"));
    }
    if let Some(other) = num(get(rec, "other"))
        && other.abs() >= 0.01
    {
        parts.push(format!("other {other:.2}"));
    }
    let mut line = head;
    if !parts.is_empty() {
        if reply.is_some() {
            line.push_str(" = ");
            line.push_str(&parts.join(" + "));
        } else {
            line.push_str(": ");
            line.push_str(&parts.join(", "));
        }
    }
    if let Some(cut) = num(get(rec, "barge_in")) {
        line.push_str(&format!(", cut off {cut:.2}s after the operator began"));
    }
    if let Some(flags) = get(rec, "flags").and_then(Value::as_array)
        && !flags.is_empty()
    {
        let names: Vec<String> = flags.iter().map(|f| text(Some(f))).collect();
        line.push_str(&format!(" [{}]", names.join(", ")));
    }
    line
}

struct Args {
    file: Option<PathBuf>,
    last: usize,
    since: usize,
    origin: Option<String>,
    kind: Option<&'static str>,
    json: bool,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut a = Args {
        file: None,
        last: 10,
        since: 0,
        origin: None,
        kind: None,
        json: false,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let value = |it: &mut std::slice::Iter<'_, String>| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "--file" => a.file = Some(PathBuf::from(value(&mut it)?)),
            "--last" => {
                a.last = value(&mut it)?
                    .parse()
                    .map_err(|_| "--last takes a number".to_string())?;
            }
            "--since" => {
                a.since = value(&mut it)?
                    .parse()
                    .map_err(|_| "--since takes a number".to_string())?;
            }
            "--origin" => {
                let o = value(&mut it)?;
                if o != "desk" && o != "phone" {
                    return Err("--origin is desk or phone".to_string());
                }
                a.origin = Some(o);
            }
            "--kind" => {
                let k = value(&mut it)?;
                a.kind = Some(
                    ghost_core::timing::OTHER_KINDS
                        .into_iter()
                        .find(|o| *o == k)
                        .ok_or("--kind is startup, wake, dictation or run")?,
                );
            }
            "--json" => a.json = true,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(a)
}

fn origin_of(r: &Value) -> String {
    text(r.get("origin"))
}

/// `ghostd latency [--last N] [--file PATH] [--origin desk|phone] [--json]`: p50/p95
/// per stage from the per-turn records, overall and per origin, then the last N turns.
/// `default_path` is where the daemon writes them. The exit code.
pub fn latency_command(
    args: &[String],
    default_path: &Path,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let a = match parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            let _ = writeln!(err, "{USAGE}\n{e}");
            return 2;
        }
    };
    let path = a.file.unwrap_or_else(|| default_path.to_path_buf());
    // #197: the turns for the table, the other kinds beside them.
    let (mut records, others): (Vec<Value>, Vec<Value>) = read_records(&path)
        .into_iter()
        .partition(ghost_core::timing::is_turn);
    if let Some(kind) = a.kind {
        let mut sub: Vec<Value> = others
            .into_iter()
            .filter(|r| ghost_core::timing::kind(r) == Some(kind))
            .collect();
        if a.since > 0 && sub.len() > a.since {
            sub = sub.split_off(sub.len() - a.since);
        }
        return kind_command(kind, &sub, &path, a.last, a.json, out);
    }
    if let Some(origin) = &a.origin {
        records.retain(|r| r.get("origin").and_then(Value::as_str) == Some(origin));
    }
    if a.since > 0 && records.len() > a.since {
        records = records.split_off(records.len() - a.since);
    }
    if records.is_empty() && others.is_empty() {
        let _ = writeln!(out, "no latency records in {}", path.display());
        return 1;
    }
    if records.is_empty() {
        let _ = writeln!(out, "no turns in {}", path.display());
        if !a.json {
            let _ = writeln!(out, "\n{}", kinds_lines(&others).join("\n"));
            return 0;
        }
    }
    let mut origins: Vec<String> = records.iter().map(origin_of).collect();
    origins.sort();
    origins.dedup();
    if a.json {
        let mut doc: IndexMap<String, IndexMap<&'static str, Stat>> = IndexMap::new();
        doc.insert("all".to_string(), summarize(&records));
        for o in &origins {
            let sub: Vec<Value> = records
                .iter()
                .filter(|r| origin_of(r) == *o)
                .cloned()
                .collect();
            doc.insert(o.clone(), summarize(&sub));
        }
        let _ = writeln!(
            out,
            "{}",
            serde_json::to_string_pretty(&json!(doc)).unwrap_or_default()
        );
        return 0;
    }
    let _ = writeln!(
        out,
        "{}",
        summary_table(&records, &format!("all turns in {}", path.display())).join("\n")
    );
    if origins.len() > 1 {
        for origin in &origins {
            let sub: Vec<Value> = records
                .iter()
                .filter(|r| origin_of(r) == *origin)
                .cloned()
                .collect();
            let _ = writeln!(out, "\n{}", summary_table(&sub, origin).join("\n"));
        }
    }
    for kind in ["voice", "text", "opening"] {
        let sub: Vec<Value> = records
            .iter()
            .filter(|r| r.get("kind").and_then(Value::as_str) == Some(kind))
            .cloned()
            .collect();
        if !sub.is_empty() && sub.len() != records.len() {
            let _ = writeln!(
                out,
                "\n{}",
                summary_table(&sub, &format!("{kind} turns")).join("\n")
            );
        }
    }
    if a.last > 0 {
        let n = a.last.min(records.len());
        let _ = writeln!(out, "\nlast {n} turns:");
        for r in &records[records.len() - n..] {
            let ts = r.get("ts").and_then(Value::as_str).unwrap_or("");
            let clock: String = ts.chars().skip(11).take(8).collect();
            let line = format_line(r);
            let _ = writeln!(
                out,
                "  {clock} {}",
                line.strip_prefix("latency: ").unwrap_or(&line)
            );
        }
    }
    if !others.is_empty() {
        let _ = writeln!(out, "\n{}", kinds_lines(&others).join("\n"));
    }
    0
}

// --- the records beside the turns (#197) ----------------------------------------------

/// Each kind's headline: the fields tried in order, and how the line names it.
fn headline(kind: &str) -> &'static [(&'static str, &'static str)] {
    match kind {
        "startup" => &[
            ("listening_ms", "to listening"),
            ("models_ms", "to the models"),
        ],
        "wake" => &[
            ("session_ms", "to the session"),
            ("decide_ms", "to the decision"),
        ],
        "dictation" => &[("last_read_ms", "last read")],
        "run" => &[("duration_ms", "duration")],
        _ => &[],
    }
}

/// A record's numbers, flattened with dotted names (`loads.parakeet.ms`), in the order they
/// appear; the version left out. Yes and no are not numbers here.
pub fn fields_of(rec: &Value) -> Vec<(String, f64)> {
    fn walk(prefix: &str, v: &Value, out: &mut Vec<(String, f64)>) {
        match v {
            Value::Number(n) => {
                if let Some(x) = n.as_f64() {
                    out.push((prefix.to_string(), x));
                }
            }
            Value::Object(o) => {
                for (k, x) in o {
                    let name = if prefix.is_empty() {
                        k.clone()
                    } else {
                        format!("{prefix}.{k}")
                    };
                    walk(&name, x, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Some(o) = rec.as_object() {
        for (k, v) in o.iter().filter(|(k, _)| k.as_str() != "v") {
            walk(k, v, &mut out);
        }
    }
    out
}

/// p50, p95 and count per field, over records of one kind.
pub fn kind_summary(records: &[Value]) -> IndexMap<String, Stat> {
    let mut values: IndexMap<String, Vec<f64>> = IndexMap::new();
    for r in records {
        for (name, x) in fields_of(r) {
            values.entry(name).or_default().push(x);
        }
    }
    values
        .into_iter()
        .map(|(name, xs)| {
            let stat = Stat {
                n: xs.len(),
                p50: percentile(&xs, 50.0),
                p95: percentile(&xs, 95.0),
            };
            (name, stat)
        })
        .collect()
}

/// One kind's table: each field's count, p50 and p95.
pub fn kind_table(records: &[Value], title: &str) -> Vec<String> {
    let s = kind_summary(records);
    let width = s.keys().map(String::len).max().unwrap_or(5).max(5);
    let mut lines = vec![
        format!("{title} ({} records)", records.len()),
        format!(
            "  {:<width$} {:>4} {:>11} {:>11}",
            "field", "n", "p50", "p95"
        ),
    ];
    for (name, v) in &s {
        let cell = |x: Option<f64>| match x {
            Some(x) if x.fract() == 0.0 => format!("{x:11.0}"),
            Some(x) => format!("{x:11.2}"),
            None => format!("{:>11}", "-"),
        };
        lines.push(format!(
            "  {name:<width$} {:>4} {} {}",
            v.n,
            cell(v.p50),
            cell(v.p95)
        ));
    }
    lines
}

/// The summary's last lines: one per other kind present, its count and its headline p50.
pub fn kinds_lines(others: &[Value]) -> Vec<String> {
    let mut lines = vec!["beside the turns:".to_string()];
    for kind in ghost_core::timing::OTHER_KINDS {
        let sub: Vec<&Value> = others
            .iter()
            .filter(|r| ghost_core::timing::kind(r) == Some(kind))
            .collect();
        if sub.is_empty() {
            continue;
        }
        let mut line = format!("  {kind:<10} {:>4} records", sub.len());
        if kind == ghost_core::timing::WAKE {
            let refused = sub.iter().filter(|r| r["woke"] == false).count();
            line.push_str(&format!(" ({refused} refused)"));
        }
        for (field, label) in headline(kind) {
            let xs: Vec<f64> = sub.iter().filter_map(|r| num(get(r, field))).collect();
            if let Some(p50) = percentile(&xs, 50.0) {
                line.push_str(&format!(", {label} p50 {p50:.0} ms"));
                break;
            }
        }
        line.push_str(&format!(" (--kind {kind})"));
        lines.push(line);
    }
    lines
}

fn ms_of(rec: &Value, key: &str) -> Option<String> {
    num(get(rec, key)).map(|x| format!("{x:.0} ms"))
}

/// One line per record of another kind, numbers and fixed names only.
pub fn format_other(rec: &Value) -> String {
    let kind = text(rec.get("kind"));
    let mut parts: Vec<String> = Vec::new();
    let push = |parts: &mut Vec<String>, label: &str, key: &str| {
        if let Some(v) = ms_of(rec, key) {
            parts.push(format!("{label} {v}"));
        }
    };
    let head = match kind.as_str() {
        "startup" => {
            push(&mut parts, "api", "api_ms");
            push(&mut parts, "models", "models_ms");
            push(&mut parts, "listening", "listening_ms");
            let loads: Vec<String> = get(rec, "loads")
                .and_then(Value::as_object)
                .map(|o| {
                    o.iter()
                        .map(|(m, l)| format!("{m} {:.0} ms", num(l.get("ms")).unwrap_or(0.0)))
                        .collect()
                })
                .unwrap_or_default();
            if !loads.is_empty() {
                parts.push(format!("loads: {}", loads.join(", ")));
            }
            format!("startup {}", text(rec.get("wake_mode")))
        }
        "wake" => {
            push(&mut parts, "check", "check_ms");
            push(&mut parts, "final check", "check_final_ms");
            push(&mut parts, "decided", "decide_ms");
            push(&mut parts, "read", "read_ms");
            push(&mut parts, "session", "session_ms");
            push(&mut parts, "first sound", "first_sound_ms");
            let woke = if truthy(rec.get("woke")) {
                "woke"
            } else {
                "refused"
            };
            match get(rec, "model") {
                Some(m) => format!(
                    "wake {} {} {:.2} {woke}",
                    text(rec.get("via")),
                    text(Some(m)),
                    num(get(rec, "score")).unwrap_or(0.0)
                ),
                None => format!("wake {} {woke}", text(rec.get("via"))),
            }
        }
        "dictation" => {
            if let Some(secs) = num(get(rec, "recorded_secs")) {
                parts.push(format!("{secs:.1} s recorded"));
            }
            push(&mut parts, "first frame", "first_frame_ms");
            if let Some(n) = num(get(rec, "pieces")).filter(|n| *n > 0.0) {
                parts.push(format!(
                    "{n:.0} pieces {:.0} ms",
                    num(get(rec, "pieces_read_ms")).unwrap_or(0.0)
                ));
            }
            push(&mut parts, "last read", "last_read_ms");
            if let Some(t) = get(rec, "tidy") {
                parts.push(format!(
                    "tidy {} {:.0} ms",
                    text(Some(t)),
                    num(get(rec, "tidy_ms")).unwrap_or(0.0)
                ));
            }
            push(&mut parts, "delivered", "deliver_ms");
            push(&mut parts, "waited", "wait_ms");
            if let Some(n) = num(get(rec, "chars")) {
                parts.push(format!("{n:.0} characters"));
            }
            format!(
                "dictation {} {}",
                text(rec.get("origin")),
                text(rec.get("outcome"))
            )
        }
        "run" => {
            push(&mut parts, "took", "duration_ms");
            for (key, label) in [
                ("model_calls", "model calls"),
                ("tool_calls", "tool calls"),
                ("retries", "retries"),
                ("set_aside", "set aside"),
            ] {
                if let Some(n) = num(get(rec, key)) {
                    parts.push(format!("{n:.0} {label}"));
                }
            }
            let asked = if truthy(rec.get("asked")) {
                " asked"
            } else {
                ""
            };
            format!("run{asked} {}", text(rec.get("ended")))
        }
        other => other.to_string(),
    };
    if parts.is_empty() {
        head
    } else {
        format!("{head}: {}", parts.join(", "))
    }
}

/// `ghostd latency --kind K`: that kind's fields with their p50 and p95, then its last N
/// records, or the fields as JSON.
fn kind_command(
    kind: &str,
    records: &[Value],
    path: &Path,
    last: usize,
    json_out: bool,
    out: &mut dyn Write,
) -> i32 {
    if records.is_empty() {
        let _ = writeln!(out, "no {kind} records in {}", path.display());
        return 1;
    }
    if json_out {
        let doc = json!({"kind": kind, "records": records.len(), "fields": kind_summary(records)});
        let _ = writeln!(
            out,
            "{}",
            serde_json::to_string_pretty(&doc).unwrap_or_default()
        );
        return 0;
    }
    let _ = writeln!(
        out,
        "{}",
        kind_table(records, &format!("{kind} records in {}", path.display())).join("\n")
    );
    if last > 0 {
        let n = last.min(records.len());
        let _ = writeln!(out, "\nlast {n} {kind} records:");
        for r in &records[records.len() - n..] {
            let ts = r.get("ts").and_then(Value::as_str).unwrap_or("");
            let clock: String = ts.chars().skip(11).take(8).collect();
            let _ = writeln!(out, "  {clock} {}", format_other(r));
        }
    }
    0
}

#[cfg(test)]
mod tests {
    //! The latency harness's model-free parts and `ghostd latency`.

    use super::*;

    /// A voice turn's record as the pipeline writes it (`tests/test_perf.py`).
    pub(crate) fn voice_record(
        turn: i64,
        reply: f64,
        tools: &[&str],
        status: Option<&str>,
    ) -> Value {
        let calls: Vec<Value> = tools
            .iter()
            .map(|t| json!({"name": t, "secs": 0.01, "status": status}))
            .collect();
        json!({
            "turn": turn,
            "kind": "voice",
            "origin": "desk",
            "spoke": true,
            "reply": reply,
            "hear": {
                "total": 1.2, "vad": 0.2, "stt": 0.15, "pre": 0.0, "turn": 0.05,
                "hold": 0.8, "segments": 1, "kept_open": 0,
            },
            "llm": {
                "total": reply - 1.6,
                "calls": [{
                    "ttfb": 1.0, "dur": 1.1, "in": 100, "cache_read": 3000,
                    "cache_write": 0, "out": 40, "tools": tools,
                }],
            },
            "tools": if calls.is_empty() { Value::Null } else { json!({"total": 0.01, "calls": calls}) },
            "tts": {"total": 0.4, "synth": 0.35},
            "other": 0.0,
        })
    }

    #[test]
    fn latency_command_summarizes_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("latency.jsonl");
        let lines: Vec<String> = (0..5)
            .map(|i| {
                let mut r = voice_record(i, 2.0 + i as f64 / 10.0, &[], None);
                r["ts"] = json!("2026-10-19T17:00:00Z");
                r.to_string()
            })
            .collect();
        std::fs::write(&path, lines.join("\n")).unwrap();
        let args: Vec<String> = ["--file", path.to_str().unwrap(), "--last", "2"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(
            latency_command(&args, Path::new("/dev/null"), &mut out, &mut err),
            0
        );
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("reply") && out.contains("p50") && out.contains("last 2 turns"));
        assert!(out.contains("prompt cache: 97% of input tokens read from cache"));
        assert!(out.contains("17:00:00 turn 4 desk voice reply 2.40s = hear 1.20"));
        let missing = dir.path().join("missing.jsonl");
        let args = vec!["--file".to_string(), missing.to_string_lossy().into_owned()];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(
            latency_command(&args, Path::new("/dev/null"), &mut out, &mut err),
            1
        );
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains("no latency records in")
        );
    }

    /// One record of each of #197's kinds, as the daemon writes them.
    fn others(i: u64) -> Vec<Value> {
        vec![
            json!({"v": 1, "ts": "2026-11-30T08:00:00.00Z", "kind": "startup", "api_ms": 100 + i,
                   "models_ms": 4000 + i, "listening_ms": 4300 + i, "model_tries": 1,
                   "wake_mode": "onnx",
                   "loads": {"onnxruntime": {"ms": 40, "bytes": 1048576},
                             "parakeet": {"ms": 2100 + i, "bytes": 1073741824}}}),
            json!({"v": 1, "ts": "2026-11-30T08:01:00.00Z", "kind": "wake", "via": "detector",
                   "woke": i.is_multiple_of(2), "model": "hey", "score": 0.73, "threshold": 0.6,
                   "weak": false, "checks": 1, "check_ms": 180, "check_final_ms": null,
                   "decide_ms": 1900, "read_ms": null, "match_ms": 1950,
                   "session_ms": 2300 + i, "first_sound_ms": 3400}),
            json!({"v": 1, "ts": "2026-11-30T08:02:00.00Z", "kind": "dictation",
                   "origin": "key", "outcome": "typed", "reason": null, "first_frame_ms": 140,
                   "mic_ms": 60, "open_ms": 70, "recorded_secs": 7.46, "pieces": 2,
                   "pieces_read_ms": 400, "piece_read_max_ms": 250, "last_read_ms": 210 + i,
                   "last_queue_ms": 3, "tidy": "taken", "tidy_ms": 900, "deliver_ms": 35,
                   "wait_ms": 1200, "chars": 82}),
            json!({"v": 1, "ts": "2026-11-30T08:03:00.00Z", "kind": "run", "ended": "done",
                   "asked": false, "duration_ms": 4250 + i, "model_calls": 3, "tool_calls": 5,
                   "retries": 0, "set_aside": 0, "notified": false,
                   // shaped as if it were a turn: still not one
                   "reply": 99.0, "llm": {"total": 99.0, "calls": [{"ttfb": 99.0}]}}),
        ]
    }

    fn write(path: &Path, records: &[Value]) {
        let lines: Vec<String> = records.iter().map(Value::to_string).collect();
        std::fs::write(path, lines.join("\n") + "\n").unwrap();
    }

    fn run(args: &[&str]) -> (i32, String) {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = latency_command(&args, Path::new("/dev/null"), &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap() + &String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn the_turn_table_is_unchanged_by_the_records_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let (only, mixed) = (
            dir.path().join("only.jsonl"),
            dir.path().join("mixed.jsonl"),
        );
        let turns: Vec<Value> = (0..5)
            .map(|i| {
                let mut r = voice_record(i, 2.0 + i as f64 / 10.0, &[], None);
                r["ts"] = json!("2026-10-19T17:00:00Z");
                r
            })
            .collect();
        write(&only, &turns);
        let mut all = Vec::new();
        for (i, t) in turns.iter().enumerate() {
            all.extend(others(i as u64));
            all.push(t.clone());
        }
        all.extend(others(9));
        write(&mixed, &all);
        for extra in [
            &["--last", "2"][..],
            &["--since", "3"],
            &["--json"],
            &["--origin", "desk"],
        ] {
            let mut a = vec!["--file", only.to_str().unwrap()];
            a.extend(extra);
            let (code, plain) = run(&a);
            a[1] = mixed.to_str().unwrap();
            let (code2, with) = run(&a);
            assert_eq!(code, code2);
            let plain = plain.replace("only.jsonl", "X");
            let with = with.replace("mixed.jsonl", "X");
            if extra == ["--json"] {
                assert_eq!(plain, with, "{extra:?}");
            } else {
                // The same table and lines, then one line per other kind.
                let (head, tail) = with.split_once("\nbeside the turns:\n").unwrap();
                assert_eq!(plain.trim_end(), head.trim_end(), "{extra:?}");
                assert_eq!(tail.lines().count(), 4, "{tail}");
            }
        }
        // The per-stage summary of the turns, through the reader's own functions.
        let read = read_records(&mixed);
        let turns_read: Vec<Value> = read
            .into_iter()
            .filter(ghost_core::timing::is_turn)
            .collect();
        assert_eq!(summarize(&turns_read), summarize(&turns));
        // The summary ends with a line per other kind.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("latency.jsonl");
        let mut all: Vec<Value> = (0..3).flat_map(others).collect();
        all.push(voice_record(1, 2.0, &[], None));
        write(&path, &all);
        let (code, out) = run(&["--file", path.to_str().unwrap()]);
        assert_eq!(code, 0);
        let tail = out.split_once("beside the turns:\n").unwrap().1;
        assert_eq!(
            tail.lines().collect::<Vec<_>>(),
            [
                "  startup       3 records, to listening p50 4301 ms (--kind startup)",
                "  wake          3 records (1 refused), to the session p50 2301 ms (--kind wake)",
                "  dictation     3 records, last read p50 211 ms (--kind dictation)",
                "  run           3 records, duration p50 4251 ms (--kind run)",
            ]
        );
        // Only other kinds: no turn table, still the lines.
        write(&path, &others(0));
        let (code, out) = run(&["--file", path.to_str().unwrap()]);
        assert_eq!(code, 0);
        assert!(out.starts_with("no turns in "), "{out}");
        assert!(out.contains("  run           1 records, duration p50 4250 ms"));
    }

    #[test]
    fn kind_shows_each_field_and_a_line_per_record() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("latency.jsonl");
        let mut all: Vec<Value> = (0..5).flat_map(others).collect();
        all.push(voice_record(1, 2.0, &[], None));
        write(&path, &all);
        let file = path.to_str().unwrap();

        let (code, out) = run(&["--file", file, "--kind", "startup", "--last", "1"]);
        assert_eq!(code, 0, "{out}");
        let lines: Vec<&str> = out.lines().collect();
        assert!(lines[0].starts_with("startup records in ") && lines[0].ends_with("(5 records)"));
        let row = |name: &str| -> Vec<String> {
            lines
                .iter()
                .map(|l| l.split_whitespace().map(String::from).collect::<Vec<_>>())
                .find(|w| w.first().map(String::as_str) == Some(name))
                .unwrap_or_else(|| panic!("no {name} in {out}"))
        };
        assert_eq!(row("field"), ["field", "n", "p50", "p95"]);
        assert_eq!(row("api_ms"), ["api_ms", "5", "102", "103.80"]);
        assert_eq!(
            row("loads.parakeet.ms"),
            ["loads.parakeet.ms", "5", "2102", "2103.80"]
        );
        assert_eq!(row("loads.parakeet.bytes")[2], "1073741824");
        assert!(!out.contains("wake_mode "), "a name is not a field");
        assert_eq!(
            *lines.last().unwrap(),
            "  08:00:00 startup onnx: api 104 ms, models 4004 ms, listening 4304 ms, \
             loads: onnxruntime 40 ms, parakeet 2104 ms"
        );

        let (_, out) = run(&["--file", file, "--kind", "wake", "--last", "2"]);
        assert!(out.contains("  08:01:00 wake detector hey 0.73 refused: check 180 ms, decided 1900 ms, session 2303 ms, first sound 3400 ms"), "{out}");
        assert!(out.contains("wake detector hey 0.73 woke: "), "{out}");
        let (_, out) = run(&["--file", file, "--kind", "dictation", "--last", "1"]);
        assert!(out.ends_with(
            "  08:02:00 dictation key typed: 7.5 s recorded, first frame 140 ms, 2 pieces 400 ms, \
             last read 214 ms, tidy taken 900 ms, delivered 35 ms, waited 1200 ms, 82 characters\n"
        ), "{out}");
        let (_, out) = run(&["--file", file, "--kind", "run", "--last", "1"]);
        assert!(out.ends_with(
            "  08:03:00 run done: took 4254 ms, 3 model calls, 5 tool calls, 0 retries, 0 set aside\n"
        ), "{out}");

        let (code, out) = run(&["--file", file, "--kind", "run", "--json"]);
        assert_eq!(code, 0);
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(doc["records"], 5);
        assert_eq!(doc["fields"]["duration_ms"]["p50"], 4252.0);
        assert_eq!(doc["fields"]["duration_ms"]["n"], 5);

        let (code, out) = run(&["--file", file, "--kind", "nap"]);
        assert_eq!(code, 2);
        assert!(out.contains("--kind is startup, wake, dictation or run"));
        write(&path, &[voice_record(1, 2.0, &[], None)]);
        let (code, out) = run(&["--file", file, "--kind", "wake"]);
        assert_eq!(code, 1);
        assert!(out.starts_with("no wake records in "));
    }

    #[test]
    fn a_line_reads_as_the_pipeline_logged_it() {
        let rec = voice_record(2, 3.0, &["list_awaiting_signoff"], Some("ok"));
        assert_eq!(
            format_line(&rec),
            "latency: turn 2 desk voice reply 3.00s = hear 1.20 (stt 0.15, turn 0.05, hold 0.80) \
             + llm 1.40 (ttfb 1.00, 1 call, cache 97%) + tools 0.01 (list_awaiting_signoff 0.01) + tts 0.40"
        );
        let opening = json!({"turn": 1, "kind": "opening", "origin": "phone", "spoke": true,
            "tts": {"total": 0.3}, "barge_in": 1.5, "flags": ["cut_off"]});
        assert_eq!(
            format_line(&opening),
            "latency: turn 1 phone opening no reply: tts 0.30, cut off 1.50s after the operator began [cut_off]"
        );
        assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0], 50.0), Some(2.5));
        assert_eq!(percentile(&[], 50.0), None);
        let table = summary_table(&[rec], "t");
        assert_eq!(table[0], "t (1 turns)");
        assert_eq!(table[1], "  stage         n     p50     p95");
        assert_eq!(table[2], "  reply         1    3.00    3.00");
        assert!(
            table
                .iter()
                .any(|l| l == "  llm_calls     1       1       1")
        );
    }

    #[test]
    fn the_tail_holds_the_last_records_whole_and_reaches_back_a_rotation_while_short() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("latency.jsonl");
        let lines: Vec<String> = (0..200)
            .map(|i| {
                serde_json::json!({"kind": "voice", "turn": i, "pad": "x".repeat(40)}).to_string()
            })
            .collect();
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let tail = tail_records(&path, 1024);
        assert!(!tail.is_empty() && tail.len() < 200, "{}", tail.len());
        assert_eq!(tail.last().unwrap()["turn"], 199);
        assert!(tail.iter().all(|r| r["kind"] == "voice"), "no cut line");
        assert_eq!(tail_records(&path, 1 << 20).len(), 200);
        assert!(tail_records(&dir.path().join("none"), 1024).is_empty());
        // The recent records reach into the rotated generation only while the file is short.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("latency.jsonl");
        let write = |p: &Path, turns: std::ops::Range<i32>| {
            let lines: Vec<String> = turns
                .map(|i| {
                    serde_json::json!({"kind": "voice", "turn": i, "pad": "x".repeat(40)})
                        .to_string()
                })
                .collect();
            std::fs::write(p, lines.join("\n") + "\n").unwrap();
        };
        // Just rotated: three turns in the file, the rest in its generation before.
        write(&rotated(&path), 0..200);
        write(&path, 200..203);
        assert_eq!(recent_records(&path, 1 << 20), read_records(&path));
        let recent = recent_records(&path, 2048);
        assert!(recent.len() > 3 && recent.len() < 203, "{}", recent.len());
        let turns: Vec<i64> = recent.iter().map(|r| r["turn"].as_i64().unwrap()).collect();
        assert!(turns.windows(2).all(|w| w[1] == w[0] + 1), "{turns:?}");
        assert_eq!(*turns.last().unwrap(), 202);
        // A file longer than the budget: its own tail only.
        write(&path, 200..400);
        let recent = recent_records(&path, 2048);
        assert!(recent.iter().all(|r| r["turn"].as_i64().unwrap() >= 200));
        assert_eq!(recent.last().unwrap()["turn"], 399);
        assert!(recent_records(&dir.path().join("none"), 1024).is_empty());
    }

    #[test]
    fn reading_the_tail_costs_the_same_however_long_the_file() {
        // A session opening reads it (`Daemon::first_word_secs`): it must stay a few
        // milliseconds when the file is at its 5 MB rotation size.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("latency.jsonl");
        let rec = serde_json::json!({"kind": "voice", "llm": {"calls": [{"ttfb": 1.2, "pad": "x".repeat(1200)}]}})
            .to_string();
        let n = 5 * 1024 * 1024 / rec.len();
        std::fs::write(&path, vec![rec; n].join("\n") + "\n").unwrap();
        let began = std::time::Instant::now();
        let tail = tail_records(&path, 64 * 1024);
        let took = began.elapsed();
        println!("tail of a 5 MB file: {} records in {took:?}", tail.len());
        assert!(tail.len() >= 40, "{}", tail.len());
        assert!(took < std::time::Duration::from_millis(100), "{took:?}");
    }
}
