//! `ghostd memory [--history [HOURS]] [--json]` (#196): what the running daemon's memory is
//! made of now, or its 15-minute samples with how much each part moved.

use std::io::Write;

use ghost_api::GhostClient;
use ghost_core::memory::human;
use serde_json::Value;

pub const USAGE: &str = "usage: ghostd memory [--history [HOURS]] [--json]";

fn bytes(v: &Value) -> Option<u64> {
    v.as_u64()
}

fn b(v: &Value) -> String {
    bytes(v).map(human).unwrap_or_else(|| "?".into())
}

/// `GET /memory` as a person reads it.
pub fn render_now(v: &Value) -> String {
    let p = &v["process"];
    let mut out = String::new();
    out.push_str(&format!(
        "resident     {:>9}  (peak {}, swapped {})\n",
        b(&p["resident"]),
        b(&p["peak_resident"]),
        b(&p["swapped"])
    ));
    out.push_str(&format!("anonymous    {:>9}\n", b(&p["anonymous"])));
    let heap = &v["heap"];
    if let Some(in_use) = bytes(&heap["in_use"]) {
        match (bytes(&v["rust_heap"]), bytes(&v["native_heap"])) {
            (Some(rust), Some(native)) => out.push_str(&format!(
                "  heap in use  {:>9}  Rust {}, native {} (ONNX Runtime, espeak-ng, PipeWire)\n",
                human(in_use),
                human(rust),
                human(native)
            )),
            _ => out.push_str(&format!("  heap in use  {:>9}\n", human(in_use))),
        }
        let free = bytes(&heap["free"]).unwrap_or(0);
        out.push_str(&format!(
            "  held free    {:>9}  malloc's, not given back\n",
            human(free)
        ));
        let anonymous = bytes(&p["anonymous"]).unwrap_or(0);
        out.push_str(&format!(
            "  other        {:>9}  thread stacks, mappings outside malloc\n",
            human(anonymous.saturating_sub(in_use + free))
        ));
    }
    if let Some(models) = v["models"].as_array().filter(|m| !m.is_empty()) {
        out.push_str("models, as loaded\n");
        for m in models {
            out.push_str(&format!(
                "  {:<16} {:>9}  {:.1} s\n",
                m["model"].as_str().unwrap_or("?"),
                b(&m["bytes"]),
                m["ms"].as_u64().unwrap_or(0) as f64 / 1000.0
            ));
        }
    }
    let tasks = match (v["tasks"]["alive"].as_u64(), v["tasks"]["workers"].as_u64()) {
        (Some(alive), Some(workers)) => format!(", {alive} tasks on {workers} workers"),
        _ => String::new(),
    };
    out.push_str(&format!(
        "threads {}, open files {}{tasks}\n",
        p["threads"], p["open_files"]
    ));
    out
}

/// `GET /memory/history` as a table, and how much each part moved from first to last.
pub fn render_history(v: &Value) -> String {
    let samples = v["samples"].as_array().cloned().unwrap_or_default();
    if samples.is_empty() {
        return "no samples yet: the daemon keeps one every 15 minutes\n".into();
    }
    let mut out = String::from(
        "at                  resident  anonymous    swapped  heap free  Rust heap  tasks\n",
    );
    for s in &samples {
        let at = s["at"].as_str().unwrap_or("?");
        out.push_str(&format!(
            "{:<19} {:>9} {:>10} {:>10} {:>10} {:>10} {:>6}\n",
            at.get(..16).unwrap_or(at).replace('T', " "),
            b(&s["resident"]),
            b(&s["anonymous"]),
            b(&s["swapped"]),
            b(&s["heap_free"]),
            b(&s["rust_heap"]),
            s["tasks"]
                .as_u64()
                .map(|t| t.to_string())
                .unwrap_or_else(|| "?".into())
        ));
    }
    let (first, last) = (&samples[0], &samples[samples.len() - 1]);
    let moved = |key: &str| -> Option<String> {
        let (a, z) = (first[key].as_i64()?, last[key].as_i64()?);
        let d = z - a;
        let sign = if d < 0 { "-" } else { "+" };
        Some(format!("{key} {sign}{}", human(d.unsigned_abs())))
    };
    let parts: Vec<String> = ["anonymous", "swapped", "heap_free", "rust_heap"]
        .into_iter()
        .filter_map(moved)
        .collect();
    out.push_str(&format!(
        "over {} samples: {}\n",
        samples.len(),
        parts.join(", ")
    ));
    out
}

pub async fn cli(
    args: &[String],
    client: &GhostClient,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let json = args.iter().any(|a| a == "--json");
    let rest: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--json")
        .collect();
    let history = match rest.as_slice() {
        [] => None,
        ["--history"] => Some(24),
        ["--history", hours] => match hours.parse::<i64>() {
            Ok(h) => Some(h),
            Err(_) => {
                let _ = writeln!(err, "{USAGE}");
                return 2;
            }
        },
        _ => {
            let _ = writeln!(err, "{USAGE}");
            return 2;
        }
    };
    match client.memory(history).await {
        Ok(v) => {
            let text = if json {
                serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
            } else if history.is_some() {
                render_history(&v)
            } else {
                render_now(&v)
            };
            let _ = out.write_all(text.as_bytes());
            0
        }
        Err(e) => {
            let _ = writeln!(err, "ghostd memory: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const GB: u64 = 1 << 30;
    const MB: u64 = 1 << 20;

    #[test]
    fn now_reads_as_parts_that_add_up_and_history_as_how_each_moved() {
        let v = json!({
            "process": {"resident": 4 * GB, "anonymous": 3 * GB + 600 * MB, "file": 300 * MB,
                        "swapped": 0, "peak_resident": 4 * GB, "threads": 41, "open_files": 50},
            "heap": {"in_use": 3 * GB, "free": 500 * MB, "mapped": 2 * GB},
            "rust_heap": 80 * MB,
            "native_heap": 3 * GB - 80 * MB,
            "tasks": {"alive": 230, "workers": 8},
            "models": [{"model": "parakeet", "ms": 1900, "bytes": 2 * GB + 100 * MB}],
        });
        let text = render_now(&v);
        assert!(text.contains("Rust 80.0 MB, native 2.9 GB"), "{text}");
        assert!(text.contains("held free       500 MB"), "{text}");
        assert!(text.contains("other           100 MB"), "{text}");
        assert!(text.contains("parakeet            2.1 GB  1.9 s"), "{text}");
        assert!(text.contains("230 tasks on 8 workers"), "{text}");
        // History says how much each part moved.
        let v = json!({"every_secs": 900, "samples": [
            {"at": "2026-11-30T10:00:00Z", "resident": 4 * GB, "anonymous": 3 * GB,
             "swapped": 0, "heap_free": 10 * MB, "rust_heap": 80 * MB, "threads": 41,
             "open_files": 50, "tasks": 230},
            {"at": "2026-11-30T10:15:00Z", "resident": 4 * GB, "anonymous": 3 * GB + 512 * MB,
             "swapped": 0, "heap_free": 5 * MB, "rust_heap": null, "threads": 41,
             "open_files": 50, "tasks": 231},
        ]});
        let text = render_history(&v);
        assert!(text.contains("2026-11-30 10:15"), "{text}");
        assert!(text.contains("anonymous +512 MB"), "{text}");
        assert!(text.contains("heap_free -5.0 MB"), "{text}");
        assert!(
            !text.contains("rust_heap"),
            "an unknown has no change: {text}"
        );
        assert_eq!(
            render_history(&json!({"samples": []})),
            "no samples yet: the daemon keeps one every 15 minutes\n"
        );
    }
}
