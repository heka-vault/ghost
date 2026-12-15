//! Partial words on this CPU (`ghost_voice::partial`, docs/benchmarks/2026-12-15-partial-words.md):
//! rendered utterances of about 2, 5, 10 and 20 seconds played into the real speech-in stage
//! in real time (20 ms frames), with partial words off and on at several cadences, on the
//! shared fp32 Parakeet and on a separate int8 copy. For each run: when the first stable
//! word arrived, how far stable words lag behind the end of each word as spoken, CPU used,
//! the final read's latency after the stop, and how late a 10 ms periodic thread woke (the
//! audio period's probe). No microphone and no speaker: Kokoro renders the speech.
//!
//! cargo run --release -p ghost-voice --example partial-probe -- [--reps 3] [--cache DIR]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ghost_infer::{Kokoro, Parakeet, ParakeetPaths, VadParams};
use ghost_voice::config::VoiceSettings;
use ghost_voice::frames::{Audio, Direction, Frame, Out, Stage};
use ghost_voice::partial::PartialConfig;
use ghost_voice::perf::audio::Voice;
use ghost_voice::stt::{ParakeetStt, SharedRecognizer};
use ghost_voice::tts::SharedSynth;

const LINES: &[(&str, &str)] = &[
    ("2s", "Open the file menu and choose save."),
    (
        "5s",
        "Scroll down to the second message from Dana and open the attachment in the viewer.",
    ),
    (
        "10s",
        "Switch to the browser, find the tab with the pull request about partial words, scroll to the review comments, and read me the last one that is still open.",
    ),
    (
        "20s",
        "Open the terminal on the left monitor, change to the ghost checkout, and run the voice tests for the speech stage. While that runs, switch to the browser, open the issue tracker, find the issue about words before silence, and add a comment saying the measurements are in the benchmarks folder and the cadence was chosen on this machine.",
    ),
];

struct Variant {
    name: &'static str,
    config: Option<PartialConfig>,
    int8: bool,
}

fn variants() -> Vec<Variant> {
    let at = |every: f64, trim: f64| PartialConfig {
        every_secs: every,
        trim_after_secs: trim,
        ..PartialConfig::default()
    };
    vec![
        Variant {
            name: "off",
            config: None,
            int8: false,
        },
        Variant {
            name: "fp32 0.3s trim3",
            config: Some(at(0.3, 3.0)),
            int8: false,
        },
        Variant {
            name: "fp32 0.4s trim3",
            config: Some(at(0.4, 3.0)),
            int8: false,
        },
        Variant {
            name: "fp32 0.4s trim6",
            config: Some(at(0.4, 6.0)),
            int8: false,
        },
        Variant {
            name: "fp32 0.6s trim3",
            config: Some(at(0.6, 3.0)),
            int8: false,
        },
        Variant {
            name: "int8 0.4s trim3",
            config: Some(at(0.4, 3.0)),
            int8: true,
        },
    ]
}

/// User plus system CPU seconds of this process so far.
fn cpu_secs() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let after = stat.rsplit_once(')').map(|(_, r)| r).unwrap_or("");
    let f: Vec<&str> = after.split_whitespace().collect();
    let ticks = |i: usize| f.get(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    // fields 14 and 15 of stat; after the ')' they are at 11 and 12
    (ticks(11) + ticks(12)) / 100.0
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn norm(w: &str) -> String {
    w.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[derive(Debug, Default, Clone)]
#[allow(dead_code)] // printed whole with `{:?}`
struct Run {
    variant: String,
    length: String,
    rep: usize,
    speech_secs: f64,
    first_stable_secs: f64,
    first_word_end_secs: f64,
    lag_p50: f64,
    lag_p90: f64,
    stable_before_stop: f64,
    revisions: usize,
    snapshots: u64,
    snapshot_ms_mean: f64,
    snapshot_audio_secs: f64,
    cpu_secs: f64,
    final_ms: f64,
    final_same: bool,
    period_p50_ms: f64,
    period_p99_ms: f64,
    period_max_ms: f64,
    preempted: u64,
    final_text: String,
}

fn stats_stopped(stt: &ParakeetStt) -> u64 {
    stt.partial_stats()
        .map_or(0, |s| s.stopped.load(Ordering::Relaxed))
}

#[allow(clippy::too_many_arguments)]
async fn run_one(
    model: &SharedRecognizer,
    int8: Option<&SharedRecognizer>,
    v: &Variant,
    pcm: &[i16],
    reference: &[(String, f64)],
    final_ref: &str,
    length: &str,
    rep: usize,
) -> Run {
    let mut stt = ParakeetStt::new(model.clone(), None, VadParams::default(), 0.0)
        .with_partials(v.config)
        .with_partials_model(if v.int8 { int8.cloned() } else { None });
    let (out, mut rx) = Out::capture();
    let seen: Arc<Mutex<Vec<(Instant, Frame)>>> = Arc::new(Mutex::new(Vec::new()));
    let collector = {
        let seen = seen.clone();
        tokio::spawn(async move {
            while let Some(p) = rx.recv().await {
                if matches!(p.frame, Frame::Partial(_) | Frame::Transcript(_)) {
                    seen.lock().unwrap().push((Instant::now(), p.frame));
                }
            }
        })
    };
    // One second of room before the speech: the stage's pre-roll.
    for _ in 0..50 {
        stt.process(
            Frame::AudioIn(Audio::new(vec![0; 320], 16_000)),
            Direction::Down,
            &out,
        )
        .await;
    }
    let lane = ghost_voice::partial::lane(model);
    let preempted0 = lane.preempted();
    // The audio period's probe: a thread that wants to wake every 10 ms.
    let stop = Arc::new(AtomicBool::new(false));
    let probe = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let start = Instant::now();
            let mut late = Vec::new();
            let mut k = 1u32;
            while !stop.load(Ordering::Relaxed) {
                let target = start + Duration::from_millis(10) * k;
                let now = Instant::now();
                if target > now {
                    std::thread::sleep(target - now);
                }
                late.push((Instant::now() - target).as_secs_f64() * 1000.0);
                k += 1;
            }
            late
        })
    };
    let cpu0 = cpu_secs();
    let t0 = Instant::now();
    stt.process(Frame::VadStarted { start_secs: 0.2 }, Direction::Down, &out)
        .await;
    let mut frames: Vec<Vec<i16>> = pcm.chunks(320).map(<[i16]>::to_vec).collect();
    // The VAD's stop: 0.3 s of quiet heard before it calls the segment over.
    frames.extend(std::iter::repeat_n(vec![0i16; 320], 15));
    for (k, f) in frames.into_iter().enumerate() {
        // A frame arrives once its 20 ms were captured.
        tokio::time::sleep_until((t0 + Duration::from_millis(20 * (k as u64 + 1))).into()).await;
        stt.process(Frame::AudioIn(Audio::new(f, 16_000)), Direction::Down, &out)
            .await;
    }
    let stop_at = Instant::now();
    stt.process(Frame::VadStopped { stop_secs: 0.3 }, Direction::Down, &out)
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let cpu = cpu_secs() - cpu0;
    stop.store(true, Ordering::Relaxed);
    let mut late = probe.join().unwrap();
    let stats = stt.partial_stats();
    let stopped = stats_stopped(&stt);
    drop(stt);
    drop(out);
    let _ = collector.await;
    let seen = std::mem::take(&mut *seen.lock().unwrap());
    let speech_secs = pcm.len() as f64 / 16_000.0;
    let mut r = Run {
        variant: v.name.into(),
        length: length.into(),
        rep,
        speech_secs,
        first_word_end_secs: reference.first().map_or(f64::NAN, |w| w.1),
        first_stable_secs: f64::NAN,
        lag_p50: f64::NAN,
        lag_p90: f64::NAN,
        preempted: lane.preempted() - preempted0 + stopped,
        cpu_secs: cpu,
        ..Run::default()
    };
    // When each reference word first became stable, against when it was said.
    let mut stable_at: Vec<Option<f64>> = vec![None; reference.len()];
    for (at, f) in &seen {
        match f {
            Frame::Partial(p) if !p.is_final => {
                r.revisions += 1;
                let t = (*at - t0).as_secs_f64();
                if !p.stable.is_empty() && r.first_stable_secs.is_nan() {
                    r.first_stable_secs = t;
                }
                for (i, w) in p.stable.iter().enumerate() {
                    if i < reference.len()
                        && stable_at[i].is_none()
                        && norm(w) == norm(&reference[i].0)
                    {
                        stable_at[i] = Some(t);
                    }
                }
            }
            Frame::Transcript(text) => {
                r.final_ms = (*at - stop_at).as_secs_f64() * 1000.0;
                r.final_same = text == final_ref;
                r.final_text = text.clone();
            }
            _ => {}
        }
    }
    let stop_secs = (stop_at - t0).as_secs_f64();
    let mut lags: Vec<f64> = stable_at
        .iter()
        .zip(reference)
        .filter_map(|(a, w)| a.map(|a| a - w.1))
        .collect();
    r.stable_before_stop = stable_at
        .iter()
        .filter(|a| a.is_some_and(|a| a <= stop_secs))
        .count() as f64
        / reference.len().max(1) as f64;
    r.lag_p50 = pct(&mut lags, 0.5);
    r.lag_p90 = pct(&mut lags, 0.9);
    if let Some(s) = stats {
        let read = s.read.load(Ordering::Relaxed);
        r.snapshots = read;
        r.snapshot_ms_mean =
            s.model_us.load(Ordering::Relaxed) as f64 / 1000.0 / read.max(1) as f64;
        r.snapshot_audio_secs = s.audio_ms.load(Ordering::Relaxed) as f64 / 1000.0;
    }
    r.period_p50_ms = pct(&mut late, 0.5);
    r.period_p99_ms = pct(&mut late, 0.99);
    r.period_max_ms = pct(&mut late, 1.0);
    r
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut reps = 3usize;
    let mut cache = std::path::PathBuf::from("/tmp/ghost-partials-cache");
    while let Some(a) = args.next() {
        match a.as_str() {
            "--reps" => reps = args.next().unwrap_or_default().parse()?,
            "--cache" => cache = args.next().unwrap_or_default().into(),
            other => anyhow::bail!("unknown argument {other}"),
        }
    }
    let s = VoiceSettings::from_env()?;
    eprintln!("loading fp32 Parakeet ({} threads)", s.stt_threads);
    let mut fp32 =
        Parakeet::load(&s.parakeet_paths(), s.stt_threads)?.english_only(s.stt_english_only);
    let int8: Option<SharedRecognizer> = match ParakeetPaths::huggingface_cache() {
        Some(p) => {
            eprintln!("loading int8 Parakeet for the snapshot comparison");
            let m = Parakeet::load(&p, s.stt_threads)?.english_only(s.stt_english_only);
            Some(Arc::new(Mutex::new(m)))
        }
        None => None,
    };
    let synth: SharedSynth = Arc::new(Mutex::new(Kokoro::load(&s.kokoro_paths())?));
    let voice = Voice::new(synth, &cache);
    let mut lines = Vec::new();
    for (name, text) in LINES {
        let u = voice.render(text)?;
        // The words as said: the whole utterance read once, with when each word ended.
        let mut audio = ghost_infer::audio::to_f32(&u.pcm);
        audio.extend(std::iter::repeat_n(0.0, 3200));
        let audio = ghost_voice::stt::dithered(&audio);
        let t = fp32.transcribe_tokens(&audio)?;
        let reference: Vec<(String, f64)> = t
            .words()
            .into_iter()
            .map(|w| (w.text.clone(), w.end_secs))
            .collect();
        eprintln!("{name}: {:.2} s, {} words", u.seconds(), reference.len());
        lines.push((name.to_string(), u.pcm, reference));
    }
    let model: SharedRecognizer = Arc::new(Mutex::new(fp32));
    // The final words with partials off, per line, to check the final is unchanged.
    let mut finals = std::collections::HashMap::new();
    let mut runs = Vec::new();
    // A warm-up read of each length, so the first run is not the arena's growth.
    for (name, pcm, reference) in &lines {
        let off = &variants()[0];
        let r = run_one(&model, int8.as_ref(), off, pcm, reference, "", name, 0).await;
        eprintln!("warm-up {name}: final {:.0} ms", r.final_ms);
        finals.insert(name.clone(), r.final_text.clone());
    }
    for rep in 1..=reps {
        for v in variants() {
            if v.int8 && int8.is_none() {
                continue;
            }
            for (name, pcm, reference) in &lines {
                // The stage's own final, with the pre-roll and the stop's quiet: as `off` read it.
                let final_ref = finals.get(name).cloned().unwrap_or_default();
                let r = run_one(
                    &model,
                    int8.as_ref(),
                    &v,
                    pcm,
                    reference,
                    &final_ref,
                    name,
                    rep,
                )
                .await;
                println!("{r:?}");
                runs.push(r);
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    }
    // Medians over the repetitions.
    println!();
    println!(
        "| variant | length | speech s | first stable s | lag p50 s | lag p90 s | stable before stop | snapshots | ms/snapshot | CPU s | final ms | 10 ms probe p99 / max ms |"
    );
    println!("|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    for v in variants() {
        for (name, _, _) in &lines {
            let rs: Vec<&Run> = runs
                .iter()
                .filter(|r| r.variant == v.name && &r.length == name)
                .collect();
            if rs.is_empty() {
                continue;
            }
            let m = |f: &dyn Fn(&Run) -> f64| {
                let mut x: Vec<f64> = rs.iter().map(|r| f(r)).filter(|x| !x.is_nan()).collect();
                pct(&mut x, 0.5)
            };
            println!(
                "| {} | {} | {:.1} | {:.2} | {:.2} | {:.2} | {:.0}% | {:.0} | {:.0} | {:.2} | {:.0} | {:.1} / {:.1} |",
                v.name,
                name,
                m(&|r| r.speech_secs),
                m(&|r| r.first_stable_secs),
                m(&|r| r.lag_p50),
                m(&|r| r.lag_p90),
                m(&|r| r.stable_before_stop) * 100.0,
                m(&|r| r.snapshots as f64),
                m(&|r| r.snapshot_ms_mean),
                m(&|r| r.cpu_secs),
                m(&|r| r.final_ms),
                m(&|r| r.period_p99_ms),
                m(&|r| r.period_max_ms),
            );
        }
    }
    let differing = runs.iter().filter(|r| !r.final_same).count();
    println!(
        "\nfinal transcript differs from the off read in {differing} of {} runs",
        runs.len()
    );
    let preempted: u64 = runs.iter().map(|r| r.preempted).sum();
    println!("snapshots stopped part-way by a final: {preempted}");
    Ok(())
}
