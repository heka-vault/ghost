//! Replay benchmark for the evidence map. Built by run.py with plain rustc
//! from the std-only modules in crates/ghostd/src/desktop/evidence/.
//! Prints one JSON object per script, then a summary. Synthetic frames only.

use std::time::Instant;

use std::sync::Arc;

use crate::evidence::map::{Arrival, Map, Mark};
use crate::evidence::replay::{self, WHY_NAMES, percentile};

/// Cost at the 3840 x 2160 the capture ceiling allows: a reset (full
/// rebuild), an identical fresh frame, and one changed control.
fn uhd() -> String {
    let mut world = replay::desk();
    world.screens[0].scale = 3;
    let mut costs: [Vec<f64>; 3] = Default::default();
    for round in 0..7 {
        let mut map: Map<replay::Img> = Map::default();
        let s = world.screens[0].clone();
        let frame = |w: &replay::World, seq: u64| Arrival {
            node: s.node,
            mark: Mark {
                generation: 1,
                sequence: seq,
                pts: seq as i64 * 16_000_000,
            },
            layout: replay::layout(&s),
            image: Arc::new(replay::render(w, 0).img),
            damage: None,
            gap: false,
        };
        let mut changed = world.clone();
        changed.buttons[1].label = format!("Send {round}");
        for (i, (w, seq)) in [(&world, 1), (&world, 2), (&changed, 3)]
            .into_iter()
            .enumerate()
        {
            let a = frame(w, seq);
            let start = Instant::now();
            map.consume(a, &|| false).unwrap();
            costs[i].push(start.elapsed().as_secs_f64() * 1000.0);
        }
    }
    format!(
        "{{\"uhd_3840x2160\":true,\"reset_ms_p50\":{:.2},\"reset_ms_max\":{:.2},\"renew_ms_p50\":{:.2},\"renew_ms_max\":{:.2},\"one_control_ms_p50\":{:.2},\"one_control_ms_max\":{:.2}}}",
        percentile(&costs[0], 0.5),
        percentile(&costs[0], 1.0),
        percentile(&costs[1], 0.5),
        percentile(&costs[1], 1.0),
        percentile(&costs[2], 0.5),
        percentile(&costs[2], 1.0),
    )
}

fn json_list(values: &[f64]) -> String {
    let parts: Vec<String> = values.iter().map(|v| format!("{v:.3}")).collect();
    format!("[{}]", parts.join(","))
}

fn hwm_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
        })
        .unwrap_or(0)
}

pub fn main() {
    let rounds: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(1);
    println!("{}", uhd());
    let start = Instant::now();
    let mut totals = [0usize; 6];
    let mut ages = Vec::new();
    let mut costs = Vec::new();
    for round in 0..rounds {
        for script in replay::scripts() {
            let r = replay::run(script);
            totals[0] += r.stale;
            totals[1] += r.wrong_mapping;
            totals[2] += r.divergent;
            totals[3] += r.text_stale;
            totals[4] += r.current;
            totals[5] += r.queries;
            ages.extend_from_slice(&r.ages_ms);
            costs.extend_from_slice(&r.cost_ms);
            if round > 0 {
                continue;
            }
            let refused: Vec<String> = WHY_NAMES
                .iter()
                .zip(r.refused)
                .filter(|(_, n)| *n > 0)
                .map(|(k, n)| format!("\"{k}\":{n}"))
                .collect();
            println!(
                "{{\"script\":\"{}\",\"frames\":{},\"consumed\":{},\"abandoned\":{},\"queries\":{},\
\"current\":{},\"stale\":{},\"wrong_mapping\":{},\"divergent\":{},\"bg_divergent\":{},\
\"text_stale\":{},\"text_attached\":{},\"ocr_dropped\":{},\"undelivered_exposure\":{},\
\"damage_would_miss_tiles\":{},\"coverage\":{:.4},\"refused\":{{{}}},\
\"refuse_idle_ms\":{},\"usable_again_ms\":{},\"age_ms_p50\":{:.3},\"age_ms_p95\":{:.3},\
\"cost_ms_p50\":{:.3},\"cost_ms_p95\":{:.3},\"cost_ms_max\":{:.3},\"pointer\":[{},{},{}],\
\"effects\":[{},{},{},{}],\"peak_bytes\":{}}}",
                r.name,
                r.frames,
                r.consumed,
                r.abandoned,
                r.queries,
                r.current,
                r.stale,
                r.wrong_mapping,
                r.divergent,
                r.bg_divergent,
                r.text_stale,
                r.text_attached,
                r.ocr_dropped,
                r.undelivered_exposure,
                r.damage_would_miss,
                if r.coverage_of == 0 {
                    f64::NAN
                } else {
                    r.coverage_hits as f64 / r.coverage_of as f64
                },
                refused.join(","),
                json_list(&r.refuse_idle_ms),
                json_list(&r.usable_again_ms),
                percentile(&r.ages_ms, 0.5),
                percentile(&r.ages_ms, 0.95),
                percentile(&r.cost_ms, 0.5),
                percentile(&r.cost_ms, 0.95),
                percentile(&r.cost_ms, 1.0),
                r.pointer_fresh,
                r.pointer_stale,
                r.pointer_unknown,
                r.effects[0],
                r.effects[1],
                r.effects[2],
                r.effects[3],
                r.peak_bytes,
            );
        }
    }
    println!(
        "{{\"summary\":true,\"rounds\":{rounds},\"stale\":{},\"wrong_mapping\":{},\"divergent\":{},\
\"text_stale\":{},\"current\":{},\"queries\":{},\"age_ms_p95\":{:.3},\"cost_ms_p50\":{:.3},\
\"cost_ms_p95\":{:.3},\"wall_s\":{:.3},\"vm_hwm_kib\":{}}}",
        totals[0],
        totals[1],
        totals[2],
        totals[3],
        totals[4],
        totals[5],
        percentile(&ages, 0.95),
        percentile(&costs, 0.5),
        percentile(&costs, 0.95),
        start.elapsed().as_secs_f64(),
        hwm_kib(),
    );
}
