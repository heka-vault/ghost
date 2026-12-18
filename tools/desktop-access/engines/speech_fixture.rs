//! Standalone rustc --test bridge. Only generated TSV from speech.py.
#[path = "../../../crates/ghost-desktop-core/src/anticipate.rs"]
mod anticipate;
use anticipate::*;
use std::hint::black_box;
use std::time::Instant;

fn controls<'a>(labels: &'a [[&'a str; 1]], swap: bool) -> Vec<Control<'a>> {
    labels
        .iter()
        .enumerate()
        .map(|(i, name)| Control {
            id: i as u64 + 1,
            role: "button",
            labels: name,
            bounds: [if swap { 1 - i as i32 } else { i as i32 } * 80, 0, 70, 25],
            activatable: true,
            observer: Observer::Focus(42),
        })
        .collect()
}

const TURN: Context = Context {
    session: 1,
    turn: 1,
    mode: Mode::Desktop,
    epoch: 1,
    revision: 1,
};

#[test]
fn replay() {
    let Ok(path) = std::env::var("GHOST_SYNTHETIC_TRACE") else {
        return;
    };
    for line in std::fs::read_to_string(path).unwrap().lines() {
        let fields: Vec<_> = line.split('\t').collect();
        let [
            key,
            at,
            previous,
            words,
            labels,
            change,
            mode,
            final_at,
            final_words,
            exact,
            quality,
            margin,
            left,
        ] = fields[..]
        else {
            panic!("bad generated row")
        };
        let at: u64 = at.parse().unwrap();
        let now: u64 = final_at.parse().unwrap();
        let context = Context {
            mode: if mode == "desktop" {
                Mode::Desktop
            } else {
                Mode::Literal
            },
            ..TURN
        };
        let names: Vec<_> = labels.split('|').map(|s| [s]).collect();
        let before = controls(&names, false);
        let scan = Scan {
            at,
            controls: &before,
        };
        let mut after = controls(&names, change == "swap");
        if change == "duplicate" {
            after.push(Control {
                id: 99,
                bounds: [350, 0, 70, 25],
                ..before[0]
            })
        }
        let fresh = Scan {
            at: now,
            controls: &after,
        };
        let start = Instant::now();
        let end = endpoint(context.mode, 30, previous, words, &scan, at + 30);
        let first = start.elapsed().as_nanos();
        let start = Instant::now();
        black_box(endpoint(context.mode, 30, previous, words, &scan, at + 30));
        println!("ENDPOINT {key} {first} {}", start.elapsed().as_nanos());
        let kind = repair(final_words);
        let quality = match quality {
            "reliable" => Quality::Reliable,
            "weak" => Quality::Weak,
            _ => Quality::Missing,
        };
        let path = route(
            context.mode,
            kind,
            exact.parse().unwrap(),
            quality,
            margin.parse().unwrap(),
            left.parse().unwrap(),
        );
        for threshold in [101, 100, 90, 80, 60] {
            let hints = prepare(context, at, words, &scan, threshold);
            let ids = hints
                .hints()
                .iter()
                .map(|c| c.id.to_string())
                .collect::<Vec<_>>()
                .join(",");
            let hit = hints
                .confirm(context, now, final_words, &fresh)
                .map_or(0, |c| c.id);
            println!("ROW {key}\t{threshold}\t{end:?}\t{kind:?}\t{path:?}\t{ids}\t{hit}");
        }
    }
}

#[test]
fn cpu() {
    let labels: Vec<_> = (0..200).map(|i| format!("Review draft {i}")).collect();
    let names: Vec<_> = labels.iter().map(|s| [s.as_str()]).collect();
    let controls = controls(&names, false);
    let scan = Scan {
        at: 0,
        controls: &controls,
    };
    let mut samples = vec![];
    for _ in 0..501 {
        let start = Instant::now();
        black_box(prepare(
            TURN,
            1,
            black_box("click revue draft"),
            black_box(&scan),
            60,
        ));
        samples.push(start.elapsed().as_nanos());
    }
    let cold = samples.remove(0);
    samples.sort_unstable();
    println!(
        "CPU ns first={cold} p50={} p95={}",
        samples[249], samples[474]
    );
}

// Compute envelope only, with synthetic activations and weights. Keep the
// output live so the compiler cannot drop either layer. No accuracy claim.
fn linear<const N: usize>(input: &[f32; N], weights: &[f32; N]) -> f32 {
    input.iter().zip(weights).map(|(a, b)| a * b).sum()
}

#[test]
fn student_cost() {
    let hidden = black_box([[0.02_f32; 32]; 16]);
    let output = black_box([[0.03_f32; 16]; 4]);
    let rows = black_box([[0.1_f32; 32]; 200]);
    let mut samples = Vec::new();
    for _ in 0..501 {
        let start = Instant::now();
        for row in &rows {
            let x = hidden
                .each_ref()
                .map(|w| linear(black_box(row), w).max(0.0));
            black_box(output.each_ref().map(|w| linear(&x, w)));
        }
        samples.push(start.elapsed().as_nanos());
    }
    let cold = samples.remove(0);
    samples.sort_unstable();
    println!(
        "CPU ns student first={cold} p50={} p95={}",
        samples[249], samples[474]
    );
}
