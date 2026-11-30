//! `ghostd perf soak` (#196): the latency harness's scripted sessions, round after round,
//! with the process's memory read after each round, failing when it climbs.
//!
//! Every round runs each scenario once through `Bench::run`, in this process, so
//! `/proc/self` is the pipeline's own: the real Silero, Parakeet, Smart Turn and Kokoro, the
//! real gate, the mock GitHub app and a scripted model, a fresh temporary state directory per
//! run. The long inputs (`long_turn`, `long_reply`) are in the default set, since #195's
//! growth was the longest input a model had seen. After each round the soak waits for the
//! sessions' stragglers to wind down and takes a sample: anonymous memory, glibc's heap in
//! use and held free, what Rust code holds, threads and the runtime's live tasks.
//!
//! The first rounds are a warm-up (caches filled, the allocator's arenas grown, the
//! utterances rendered once). Over the rest, a least-squares line through anonymous memory
//! gives the growth a round; the soak fails when that line rises by more than the bound
//! across those rounds, or when threads or live tasks end above where the warm-up left
//! them by more than a small margin: a task left behind per session shows as one more every
//! round. What a long input costs once is the warm-up's; what a session leaves behind is
//! the line's.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ghost_core::memory::{self, human};
use serde::{Deserialize, Serialize};

use super::harness::{Bench, RunConfig};
use super::memory::signed;
use super::scenarios::{by_name, scenarios};

/// The default set: a read, a change with a spoken yes, and the two long inputs. About a
/// minute and a half a round on the workstation.
pub const DEFAULT_SCENARIOS: [&str; 4] = ["lookup", "confirm_yes", "long_turn", "long_reply"];
pub const DEFAULT_ROUNDS: usize = 20;
pub const DEFAULT_WARMUP: usize = 4;
/// How far anonymous memory's fitted line may rise after the warm-up, and the heap in use's.
/// Measured on the workstation on 2026-11-30 (docs/benchmarks/perf/2026-11-30-soak.md, the
/// reasons in `docs/performance.md`): anonymous flat within ±13 MB after the warm-up, the
/// heap in use rising 2.4 MB a round. The heap has its own bound because a leak is paid
/// out of what malloc holds free first, so anonymous memory shows it only once that is spent.
pub const DEFAULT_MAX_GROWTH_MB: f64 = 48.0;
pub const DEFAULT_MAX_HEAP_GROWTH_MB: f64 = 64.0;
/// Threads and live tasks may end this many above where the warm-up left them: a session
/// still winding down as the sample is taken, not one left behind every round.
pub const DEFAULT_MARGIN: u64 = 2;
/// How long after a round the sample waits: the sessions' last tasks end and the runtime's
/// idle blocking threads (kept alive one second here) exit.
pub const SETTLE: Duration = Duration::from_secs(3);

/// One round's sample.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub round: usize,
    /// Seconds since the soak started, at the sample.
    pub at_secs: f64,
    pub anonymous: u64,
    pub heap_in_use: Option<u64>,
    pub heap_free: Option<u64>,
    pub rust_heap: Option<u64>,
    pub threads: u64,
    pub tasks: u64,
    /// Runs this round that reported a problem (a missing reply, a stalled microphone).
    pub problems: usize,
}

/// Least-squares slope of `ys` against their index: the growth a round.
pub fn slope(ys: &[f64]) -> f64 {
    let n = ys.len() as f64;
    if ys.len() < 2 {
        return 0.0;
    }
    let mean_x = (n - 1.0) / 2.0;
    let mean_y = ys.iter().sum::<f64>() / n;
    let (mut num, mut den) = (0.0, 0.0);
    for (i, y) in ys.iter().enumerate() {
        let dx = i as f64 - mean_x;
        num += dx * (y - mean_y);
        den += dx * dx;
    }
    num / den
}

/// How one number moved over the rounds after the warm-up.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Growth {
    /// Least-squares, a round.
    pub slope: f64,
    /// The fitted line's rise from the first round after the warm-up to the last.
    pub fitted: f64,
    pub last_minus_first: f64,
}

impl Growth {
    pub fn of(ys: &[f64]) -> Self {
        let slope = slope(ys);
        Self {
            slope,
            fitted: slope * ys.len().saturating_sub(1) as f64,
            last_minus_first: match (ys.first(), ys.last()) {
                (Some(a), Some(z)) => z - a,
                _ => 0.0,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Bounds {
    pub warmup: usize,
    /// Bytes the fitted anonymous line may rise after the warm-up.
    pub max_growth: f64,
    /// ... and the fitted line of glibc's heap in use.
    pub max_heap_growth: f64,
    pub max_tasks_over: u64,
    pub max_threads_over: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Verdict {
    pub pass: bool,
    /// Why it failed, one sentence each; empty when it passed.
    pub failures: Vec<String>,
    /// Rounds measured after the warm-up.
    pub rounds: usize,
    pub anonymous: Growth,
    pub heap_in_use: Option<Growth>,
    pub heap_free: Option<Growth>,
    pub rust_heap: Option<Growth>,
    pub threads: Growth,
    pub tasks: Growth,
    /// Where the warm-up left them, and where they ended.
    pub threads_after_warmup: u64,
    pub threads_at_end: u64,
    pub tasks_after_warmup: u64,
    pub tasks_at_end: u64,
}

fn mb(bytes: f64) -> String {
    format!("{:.1} MB", bytes / (1024.0 * 1024.0))
}

fn signed_mb(bytes: f64) -> String {
    let sign = if bytes < 0.0 { "-" } else { "+" };
    format!("{sign}{}", mb(bytes.abs()))
}

/// The samples judged against the bounds. Err when there are too few rounds past the
/// warm-up to fit a line.
pub fn judge(samples: &[Sample], b: &Bounds) -> Result<Verdict, String> {
    let after = samples.get(b.warmup..).unwrap_or_default();
    if after.len() < 3 {
        return Err(format!(
            "{} rounds after a warm-up of {}: at least 3 are needed to fit a line",
            after.len(),
            b.warmup
        ));
    }
    let series = |f: fn(&Sample) -> f64| after.iter().map(f).collect::<Vec<_>>();
    let optional = |f: fn(&Sample) -> Option<u64>| -> Option<Growth> {
        let ys: Option<Vec<f64>> = after.iter().map(|s| f(s).map(|v| v as f64)).collect();
        ys.map(|ys| Growth::of(&ys))
    };
    let anonymous = Growth::of(&series(|s| s.anonymous as f64));
    let threads = Growth::of(&series(|s| s.threads as f64));
    let tasks = Growth::of(&series(|s| s.tasks as f64));
    let (first, last) = (after[0], after[after.len() - 1]);
    let mut failures = Vec::new();
    if anonymous.fitted > b.max_growth {
        failures.push(format!(
            "anonymous memory rose {} over {} rounds after the warm-up ({} a round), past the bound of {}",
            signed_mb(anonymous.fitted),
            after.len(),
            signed_mb(anonymous.slope),
            mb(b.max_growth)
        ));
    }
    let heap_in_use = optional(|s| s.heap_in_use);
    if let Some(g) = heap_in_use.filter(|g| g.fitted > b.max_heap_growth) {
        failures.push(format!(
            "the heap in use rose {} over {} rounds after the warm-up ({} a round), past the bound of {}; \
             malloc's free memory pays for it first, so anonymous memory follows once that is spent",
            signed_mb(g.fitted),
            after.len(),
            signed_mb(g.slope),
            mb(b.max_heap_growth)
        ));
    }
    if last.tasks > first.tasks + b.max_tasks_over {
        failures.push(format!(
            "{} tasks alive at the end against {} after the warm-up: more than {} over, a task left behind",
            last.tasks, first.tasks, b.max_tasks_over
        ));
    }
    if last.threads > first.threads + b.max_threads_over {
        failures.push(format!(
            "{} threads at the end against {} after the warm-up: more than {} over, a thread left behind",
            last.threads, first.threads, b.max_threads_over
        ));
    }
    Ok(Verdict {
        pass: failures.is_empty(),
        failures,
        rounds: after.len(),
        anonymous,
        heap_in_use,
        heap_free: optional(|s| s.heap_free),
        rust_heap: optional(|s| s.rust_heap),
        threads,
        tasks,
        threads_after_warmup: first.threads,
        threads_at_end: last.threads,
        tasks_after_warmup: first.tasks,
        tasks_at_end: last.tasks,
    })
}

/// Megabytes to one decimal: a round's growth is a few MB of a few GB, which `human`'s
/// "2.6 GB" would hide.
fn mib(v: u64) -> String {
    format!("{:.1}", v as f64 / (1024.0 * 1024.0))
}

fn opt(v: Option<u64>) -> String {
    v.map(mib).unwrap_or_else(|| "-".into())
}

/// One round's line as the soak goes.
pub fn row(s: &Sample) -> String {
    format!(
        "| {} | {:.0} | {} | {} | {} | {} | {} | {} | {} |",
        s.round,
        s.at_secs,
        mib(s.anonymous),
        opt(s.heap_in_use),
        opt(s.heap_free),
        opt(s.rust_heap),
        s.threads,
        s.tasks,
        s.problems
    )
}

pub const ROW_HEAD: &str = "| round | at s | anonymous MB | heap in use MB | heap free MB | Rust heap MB | threads | tasks | problems |\n|---|---|---|---|---|---|---|---|---|";

/// The report, in the shape of `make perf`'s: what ran, the verdict, how each part moved,
/// every round.
pub fn render(meta: &[(String, String)], samples: &[Sample], v: &Verdict, b: &Bounds) -> String {
    let mut out = String::from("# `make perf-soak`\n\n");
    for (k, val) in meta {
        out.push_str(&format!("- {k}: {val}\n"));
    }
    out.push_str(&format!(
        "\n## Verdict: {}\n\n",
        if v.pass { "pass" } else { "FAIL" }
    ));
    if v.failures.is_empty() {
        out.push_str(&format!(
            "Over the {} rounds after a warm-up of {}, anonymous memory's fitted line rose {} \
             (bound {}) and the heap in use's {} (bound {}); threads went {} to {} and live \
             tasks {} to {} (margin {} and {}).\n",
            v.rounds,
            b.warmup,
            signed_mb(v.anonymous.fitted),
            mb(b.max_growth),
            v.heap_in_use
                .map(|g| signed_mb(g.fitted))
                .unwrap_or_else(|| "-".into()),
            mb(b.max_heap_growth),
            v.threads_after_warmup,
            v.threads_at_end,
            v.tasks_after_warmup,
            v.tasks_at_end,
            b.max_threads_over,
            b.max_tasks_over
        ));
    } else {
        for f in &v.failures {
            out.push_str(&format!("- {f}\n"));
        }
    }
    out.push_str(
        "\n### After the warm-up\n\n| | a round (least squares) | fitted rise | last − first |\n|---|---|---|---|\n",
    );
    let mut line = |name: &str, g: &Growth, bytes: bool| {
        let f = |x: f64| {
            if bytes {
                signed_mb(x)
            } else {
                format!("{x:+.2}")
            }
        };
        out.push_str(&format!(
            "| {name} | {} | {} | {} |\n",
            f(g.slope),
            f(g.fitted),
            f(g.last_minus_first)
        ));
    };
    line("anonymous", &v.anonymous, true);
    if let Some(g) = &v.heap_in_use {
        line("heap in use", g, true);
    }
    if let Some(g) = &v.heap_free {
        line("heap held free", g, true);
    }
    if let Some(g) = &v.rust_heap {
        line("Rust heap", g, true);
    }
    line("threads", &v.threads, false);
    line("live tasks", &v.tasks, false);
    out.push_str("\n### Every round\n\nSampled ");
    out.push_str(&format!(
        "{} s after the round's last session ended. Round 0 is after the models loaded, before any session.\n\n",
        SETTLE.as_secs()
    ));
    out.push_str(ROW_HEAD);
    out.push('\n');
    for s in samples {
        out.push_str(&row(s));
        out.push('\n');
    }
    out
}

#[derive(Debug, Clone)]
pub struct SoakArgs {
    pub scenarios: Vec<String>,
    pub rounds: usize,
    pub bounds: Bounds,
    pub jev: bool,
    pub out: PathBuf,
}

fn sample(round: usize, began: Instant, problems: usize) -> Sample {
    let s = memory::snapshot();
    Sample {
        round,
        at_secs: began.elapsed().as_secs_f64(),
        anonymous: s.process.anonymous,
        heap_in_use: s.heap.map(|h| h.in_use),
        heap_free: s.heap.map(|h| h.free),
        rust_heap: s.rust_heap,
        threads: s.process.threads,
        tasks: tokio::runtime::Handle::current()
            .metrics()
            .num_alive_tasks() as u64,
        problems,
    }
}

pub async fn run(a: &SoakArgs, scratch: &Path, infra_dir: &Path) -> anyhow::Result<i32> {
    let names: Vec<_> = a
        .scenarios
        .iter()
        .map(|n| by_name(n).ok_or_else(|| anyhow::anyhow!("unknown scenario {n:?}")))
        .collect::<anyhow::Result<_>>()?;
    std::fs::create_dir_all(&a.out)?;
    println!(
        "soak: {} rounds of {} (warm-up {}), output in {}",
        a.rounds,
        a.scenarios.join(", "),
        a.bounds.warmup,
        a.out.display()
    );
    let bench = Bench::new(&a.out, scratch, infra_dir, false)?;
    let cfg = RunConfig {
        jev: a.jev,
        ..RunConfig::default()
    };
    let began = Instant::now();
    let mut samples = vec![sample(0, began, 0)];
    println!("{ROW_HEAD}\n{}", row(&samples[0]));
    for round in 1..=a.rounds {
        let mut problems = 0;
        for s in &names {
            // The run's records are dropped here: keeping them would be the soak's own growth.
            let res = bench.run(s, &cfg, round).await;
            if !res.problems.is_empty() {
                problems += 1;
                eprintln!("  {} #{round}: {}", s.name, res.problems.join("; "));
            }
        }
        tokio::time::sleep(SETTLE).await;
        let s = sample(round, began, problems);
        println!("{}", row(&s));
        samples.push(s);
        let _ = std::fs::write(
            a.out.join("soak.json"),
            serde_json::to_string(&serde_json::json!({ "samples": samples }))?,
        );
    }
    let mut meta: Vec<(String, String)> = vec![
        (
            "date".into(),
            chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
        ),
        (
            "host".into(),
            format!(
                "the workstation ({} CPUs)",
                std::thread::available_parallelism()
                    .map(|p| p.get())
                    .unwrap_or(1)
            ),
        ),
        ("scenarios a round".into(), a.scenarios.join(", ")),
        (
            "model loads".into(),
            bench
                .models
                .loads
                .iter()
                .map(|l| format!("{} {}", l.model, human(l.bytes)))
                .collect::<Vec<_>>()
                .join(", "),
        ),
        (
            "anonymous".into(),
            format!(
                "{} after loading, {} at the end ({})",
                human(samples[0].anonymous),
                human(samples[samples.len() - 1].anonymous),
                signed(samples[samples.len() - 1].anonymous as i64 - samples[0].anonymous as i64)
            ),
        ),
        (
            "confirmation".into(),
            if a.jev {
                "Jev when a key is set, else regex".into()
            } else {
                "regex only".into()
            },
        ),
        (
            "wall".into(),
            format!("{:.0} s", began.elapsed().as_secs_f64()),
        ),
    ];
    let (report, verdict) = judged(&mut meta, &samples, &a.bounds)?;
    std::fs::write(a.out.join("report.md"), &report)?;
    std::fs::write(
        a.out.join("soak.json"),
        serde_json::to_string_pretty(&serde_json::json!({
            "meta": meta
                .iter()
                .map(|(k, v)| (k.clone(), serde_json::Value::from(v.as_str())))
                .collect::<serde_json::Map<_, _>>(),
            "bounds": a.bounds,
            "samples": samples,
            "verdict": verdict,
        }))?,
    )?;
    println!("\nsoak: report {}", a.out.join("report.md").display());
    if verdict.pass {
        println!(
            "soak: pass: anonymous {} over {} rounds after the warm-up ({} a round, bound {}); threads {} -> {}, tasks {} -> {}",
            signed_mb(verdict.anonymous.fitted),
            verdict.rounds,
            signed_mb(verdict.anonymous.slope),
            mb(a.bounds.max_growth),
            verdict.threads_after_warmup,
            verdict.threads_at_end,
            verdict.tasks_after_warmup,
            verdict.tasks_at_end
        );
        Ok(0)
    } else {
        for f in &verdict.failures {
            eprintln!("soak: FAIL: {f}");
        }
        Ok(1)
    }
}

/// A report's heading lines, in order: name and value.
type Meta = Vec<(String, String)>;

/// The samples (round 0 first) judged, with the rounds and the bounds added to `meta`, and
/// the report rendered: shared by a soak and `soak-report`.
fn judged(meta: &mut Meta, samples: &[Sample], b: &Bounds) -> anyhow::Result<(String, Verdict)> {
    meta.retain(|(k, _)| k != "rounds" && k != "bound");
    meta.push((
        "rounds".into(),
        format!("{} (warm-up {})", samples.len().saturating_sub(1), b.warmup),
    ));
    meta.push((
        "bound".into(),
        format!(
            "the fitted line after the warm-up: anonymous memory {}, the heap in use {}; threads +{}, live tasks +{}",
            mb(b.max_growth),
            mb(b.max_heap_growth),
            b.max_threads_over,
            b.max_tasks_over
        ),
    ));
    // Round 0 (the models loaded, nothing run) is not a round of the soak's.
    let verdict = judge(samples.get(1..).unwrap_or_default(), b).map_err(|e| anyhow::anyhow!(e))?;
    Ok((render(meta, samples, &verdict, b), verdict))
}

const USAGE: &str = "usage: ghost-perf soak [--rounds N] [--warmup N] [--max-growth-mb MB] \
    [--max-heap-growth-mb MB] [--max-tasks-over N] [--max-threads-over N] [--scenario a,b] \
    [--no-jev] [--out DIR]";

fn default_bounds() -> Bounds {
    Bounds {
        warmup: DEFAULT_WARMUP,
        max_growth: DEFAULT_MAX_GROWTH_MB * 1024.0 * 1024.0,
        max_heap_growth: DEFAULT_MAX_HEAP_GROWTH_MB * 1024.0 * 1024.0,
        max_tasks_over: DEFAULT_MARGIN,
        max_threads_over: DEFAULT_MARGIN,
    }
}

/// A bound's flag into `b`; Ok(false) when `arg` is not one.
fn bound(b: &mut Bounds, arg: &str, v: &str) -> Result<bool, String> {
    let number = || -> Result<u64, String> {
        v.parse()
            .map_err(|_| format!("{arg} wants a number, got {v:?}"))
    };
    let megabytes = || -> Result<f64, String> {
        v.parse::<f64>()
            .map(|m| m * 1024.0 * 1024.0)
            .map_err(|_| format!("{arg} wants megabytes, got {v:?}"))
    };
    match arg {
        "--warmup" => b.warmup = number()? as usize,
        "--max-growth-mb" => b.max_growth = megabytes()?,
        "--max-heap-growth-mb" => b.max_heap_growth = megabytes()?,
        "--max-tasks-over" => b.max_tasks_over = number()?,
        "--max-threads-over" => b.max_threads_over = number()?,
        _ => return Ok(false),
    }
    Ok(true)
}

fn parse(argv: &[String], scratch: &Path) -> Result<SoakArgs, String> {
    let mut a = SoakArgs {
        scenarios: DEFAULT_SCENARIOS.iter().map(|s| s.to_string()).collect(),
        rounds: DEFAULT_ROUNDS,
        bounds: default_bounds(),
        jev: true,
        out: scratch.join(format!(
            "{}-soak",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        )),
    };
    let mut it = argv.iter();
    while let Some(arg) = it.next() {
        if arg == "--no-jev" {
            a.jev = false;
            continue;
        }
        let v = it
            .next()
            .ok_or_else(|| format!("{arg} needs a value\n{USAGE}"))?;
        if bound(&mut a.bounds, arg, v)? {
            continue;
        }
        match arg.as_str() {
            "--rounds" => {
                a.rounds = v
                    .parse()
                    .map_err(|_| format!("{arg} wants a number, got {v:?}"))?
            }
            "--scenario" => {
                a.scenarios = v
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect()
            }
            "--out" => a.out = PathBuf::from(v),
            other => return Err(format!("unknown argument {other:?}\n{USAGE}")),
        }
    }
    if let Some(n) = a.scenarios.iter().find(|n| by_name(n).is_none()) {
        return Err(format!(
            "unknown scenario {n:?}; known: {}",
            scenarios()
                .iter()
                .map(|s| s.name)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if a.rounds < a.bounds.warmup + 3 {
        return Err(format!(
            "--rounds {} leaves fewer than 3 rounds after a warm-up of {}",
            a.rounds, a.bounds.warmup
        ));
    }
    Ok(a)
}

/// `ghost-perf soak`: its own runtime, whose idle blocking threads exit after a second, so
/// a sample counts the threads something holds and not the pool's spares.
pub fn cli(argv: &[String], scratch: &Path, infra_dir: &Path) -> i32 {
    let a = match parse(argv, scratch) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_keep_alive(Duration::from_secs(1))
        .build()
        .expect("a runtime");
    match rt.block_on(run(&a, scratch, infra_dir)) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("soak: {e}");
            2
        }
    }
}

/// `ghost-perf soak-report DIR/soak.json [bounds]`: a soak's report again from its samples,
/// judged under the bounds given (the defaults otherwise), running nothing. Exit 1 when it
/// fails them, as the soak would have.
pub fn report_cli(argv: &[String]) -> i32 {
    let usage = "usage: ghost-perf soak-report DIR/soak.json [--warmup N] [--max-growth-mb MB] \
        [--max-heap-growth-mb MB] [--max-tasks-over N] [--max-threads-over N]";
    let mut b = default_bounds();
    let mut path = None;
    let mut it = argv.iter();
    while let Some(arg) = it.next() {
        if !arg.starts_with("--") {
            path = Some(PathBuf::from(arg));
            continue;
        }
        let Some(v) = it.next() else {
            eprintln!("{arg} needs a value\n{usage}");
            return 2;
        };
        match bound(&mut b, arg, v) {
            Ok(true) => {}
            Ok(false) => {
                eprintln!("unknown argument {arg:?}\n{usage}");
                return 2;
            }
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        }
    }
    let Some(path) = path else {
        eprintln!("{usage}");
        return 2;
    };
    let read = || -> anyhow::Result<(Meta, Vec<Sample>)> {
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
        let samples: Vec<Sample> = serde_json::from_value(v["samples"].clone())?;
        let meta = v["meta"]
            .as_object()
            .map(|m| {
                m.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                    .collect()
            })
            .unwrap_or_default();
        Ok((meta, samples))
    };
    let result = read().and_then(|(mut meta, samples)| judged(&mut meta, &samples, &b));
    match result {
        Ok((report, verdict)) => {
            print!("{report}");
            if verdict.pass { 0 } else { 1 }
        }
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: f64 = 1024.0 * 1024.0;

    fn rounds(anonymous_mb: &[f64], threads: &[u64], tasks: &[u64]) -> Vec<Sample> {
        anonymous_mb
            .iter()
            .enumerate()
            .map(|(i, a)| Sample {
                round: i + 1,
                anonymous: (a * MB) as u64,
                threads: threads[i.min(threads.len() - 1)],
                tasks: tasks[i.min(tasks.len() - 1)],
                ..Sample::default()
            })
            .collect()
    }

    fn bounds() -> Bounds {
        Bounds {
            warmup: 2,
            max_growth: 48.0 * MB,
            max_heap_growth: 64.0 * MB,
            max_tasks_over: 2,
            max_threads_over: 2,
        }
    }

    #[test]
    fn the_slope_is_least_squares_a_round() {
        assert_eq!(slope(&[]), 0.0);
        assert_eq!(slope(&[5.0]), 0.0);
        assert!((slope(&[1.0, 3.0, 5.0, 7.0]) - 2.0).abs() < 1e-9);
        // Noise around a flat line fits flat.
        assert!(slope(&[10.0, 12.0, 8.0, 12.0, 8.0, 10.0]).abs() < 0.5);
        let g = Growth::of(&[100.0, 104.0, 102.0, 106.0]);
        assert!((g.fitted - 3.0 * g.slope).abs() < 1e-9);
        assert_eq!(g.last_minus_first, 6.0);
    }

    #[test]
    fn a_climb_during_the_warm_up_alone_passes() {
        // The arenas grow over the first rounds, then hold.
        let s = rounds(
            &[3000.0, 3400.0, 3450.0, 3452.0, 3449.0, 3455.0, 3451.0],
            &[40],
            &[3],
        );
        let v = judge(&s, &bounds()).unwrap();
        assert!(v.pass, "{:?}", v.failures);
        assert_eq!(v.rounds, 5);
    }

    #[test]
    fn memory_that_climbs_every_round_fails() {
        // 20 MB a round over 8 rounds after the warm-up: 140 MB, past 48.
        let anon: Vec<f64> = (0..10).map(|i| 3000.0 + 20.0 * i as f64).collect();
        let v = judge(&rounds(&anon, &[40], &[3]), &bounds()).unwrap();
        assert!(!v.pass);
        assert!((v.anonymous.slope / MB - 20.0).abs() < 1e-6);
        assert!(
            v.failures[0].contains("anonymous memory rose +140.0 MB"),
            "{:?}",
            v.failures
        );
    }

    #[test]
    fn one_late_spike_does_not_fail_a_flat_line() {
        // A round that ends with a long reply's buffers still held reads high once.
        let anon = [
            3000.0, 3000.0, 3400.0, 3401.0, 3399.0, 3400.0, 3402.0, 3401.0, 3400.0, 3460.0,
        ];
        let v = judge(&rounds(&anon, &[40], &[3]), &bounds()).unwrap();
        assert!(v.pass, "{:?}", v.failures);
        assert!(v.anonymous.last_minus_first > 48.0 * MB);
    }

    #[test]
    fn a_task_left_behind_each_round_fails() {
        let anon = [3000.0; 8];
        let tasks: Vec<u64> = (0..8).map(|i| 3 + i).collect();
        let v = judge(&rounds(&anon, &[40], &tasks), &bounds()).unwrap();
        assert!(!v.pass);
        assert_eq!((v.tasks_after_warmup, v.tasks_at_end), (5, 10));
        assert!(
            v.failures[0].contains("task left behind"),
            "{:?}",
            v.failures
        );
    }

    #[test]
    fn a_thread_left_behind_fails_and_a_straggler_does_not() {
        let anon = [3000.0; 8];
        let ok = judge(
            &rounds(&anon, &[40, 40, 40, 41, 40, 42, 40, 42], &[3]),
            &bounds(),
        )
        .unwrap();
        assert!(ok.pass, "{:?}", ok.failures);
        let threads: Vec<u64> = (0..8).map(|i| 40 + i).collect();
        let bad = judge(&rounds(&anon, &threads, &[3]), &bounds()).unwrap();
        assert!(!bad.pass);
        assert!(
            bad.failures[0].contains("thread left behind"),
            "{:?}",
            bad.failures
        );
    }

    #[test]
    fn a_heap_that_climbs_while_anonymous_holds_fails() {
        // A leak paid out of malloc's free memory: anonymous flat, the heap in use 10 MB a
        // round over 8 rounds after the warm-up, 70 MB, past 64.
        let mut s = rounds(&[3000.0; 10], &[40], &[3]);
        for (i, r) in s.iter_mut().enumerate() {
            r.heap_in_use = Some(((2500.0 + 10.0 * i as f64) * MB) as u64);
        }
        let v = judge(&s, &bounds()).unwrap();
        assert!(!v.pass);
        assert!(
            v.failures[0].contains("the heap in use rose +70.0 MB"),
            "{:?}",
            v.failures
        );
        // 2.4 MB a round, as measured on 2026-11-30, passes.
        for (i, r) in s.iter_mut().enumerate() {
            r.heap_in_use = Some(((2500.0 + 2.4 * i as f64) * MB) as u64);
        }
        assert!(judge(&s, &bounds()).unwrap().pass);
    }

    #[test]
    fn a_kept_soak_is_judged_again_from_its_samples() {
        let anon: Vec<f64> = (0..11).map(|i| 3000.0 + 20.0 * i as f64).collect();
        let samples = rounds(&anon, &[40], &[3]);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("soak.json");
        let json = serde_json::json!({"meta": {"date": "2026-11-30 13:00"}, "samples": samples});
        std::fs::write(&path, json.to_string()).unwrap();
        let path = path.to_string_lossy().into_owned();
        assert_eq!(
            report_cli(std::slice::from_ref(&path)),
            1,
            "20 MB a round fails the default"
        );
        let loose: Vec<String> = [path.as_str(), "--max-growth-mb", "1000", "--warmup", "2"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(report_cli(&loose), 0);
        let mut meta = vec![("date".to_string(), "x".to_string())];
        let (report, _) = judged(&mut meta, &samples, &bounds()).unwrap();
        assert!(report.contains("- rounds: 10 (warm-up 2)"), "{report}");
        assert!(report.contains("the heap in use 64.0 MB"), "{report}");
    }

    #[test]
    fn too_few_rounds_after_the_warm_up_is_an_error() {
        assert!(judge(&rounds(&[1.0, 2.0, 3.0, 4.0], &[1], &[1]), &bounds()).is_err());
    }

    #[test]
    fn the_report_says_the_verdict_and_every_round() {
        let anon: Vec<f64> = (0..10).map(|i| 3000.0 + 20.0 * i as f64).collect();
        let s = rounds(&anon, &[40], &[3]);
        let v = judge(&s, &bounds()).unwrap();
        let r = render(&[("rounds".into(), "10".into())], &s, &v, &bounds());
        assert!(r.contains("## Verdict: FAIL"), "{r}");
        assert!(
            r.contains("| anonymous | +20.0 MB | +140.0 MB | +140.0 MB |"),
            "{r}"
        );
        let rows = r
            .lines()
            .filter(|l| {
                l.strip_prefix("| ")
                    .is_some_and(|x| x.starts_with(|c: char| c.is_ascii_digit()))
            })
            .count();
        assert_eq!(rows, 10, "{r}");
    }

    #[test]
    fn the_arguments_parse_and_refuse_a_soak_too_short_to_judge() {
        let scratch = Path::new("/tmp");
        let a = parse(&[], scratch).unwrap();
        assert_eq!(a.rounds, DEFAULT_ROUNDS);
        assert!(a.scenarios.iter().any(|s| s == "long_turn"));
        let argv: Vec<String> = [
            "--rounds",
            "6",
            "--warmup",
            "2",
            "--max-growth-mb",
            "10",
            "--no-jev",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let a = parse(&argv, scratch).unwrap();
        assert_eq!((a.rounds, a.bounds.warmup, a.jev), (6, 2, false));
        assert_eq!(a.bounds.max_growth, 10.0 * MB);
        let short: Vec<String> = ["--rounds", "4"].iter().map(|s| s.to_string()).collect();
        assert!(parse(&short, scratch).is_err());
        let unknown: Vec<String> = ["--scenario", "nope"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(parse(&unknown, scratch).is_err());
    }
}
