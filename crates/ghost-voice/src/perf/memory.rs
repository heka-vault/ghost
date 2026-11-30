//! `ghostd perf memory` (#196): what each speech model holds after inputs of growing length,
//! and whether it gives it back. #195 was decided on this table: ONNX Runtime's arena kept
//! the largest input a model had seen (Parakeet 120 s +750 MB, Kokoro 12 sentences +880 MB),
//! so a change to a model or its runtime settings is measured the same way.
//!
//! The models are loaded as the daemon loads them (`Models::load` from `VoiceSettings`), and
//! run as a session runs them: Parakeet through `stt::recognize`, dither included, Kokoro
//! through the shared `Synth`. After each run the process's anonymous memory is read, so a
//! row says what that run left behind, not what it used on the way. Parakeet hears
//! deterministic noise unless `--wav` names a recording, cut or looped to each length.
//!
//! Writes `memory.json` and `memory.txt` to the output folder; `--json` prints the JSON
//! instead of the table.

use std::path::{Path, PathBuf};
use std::time::Instant;

use ghost_core::memory::{self, human};
use serde::Serialize;

use super::audio::{IN_RATE, read_wav};
use crate::config::VoiceSettings;
use crate::pipeline::Models;
use crate::stt::recognize;

/// Parakeet's inputs, in seconds: from a short turn to the two minutes a dictation may run.
pub const PARAKEET_SECS: [f64; 6] = [1.0, 3.0, 10.0, 30.0, 60.0, 120.0];
/// Kokoro's inputs, in sentences of [`SENTENCE`].
pub const KOKORO_SENTENCES: [usize; 3] = [1, 4, 12];
pub const SENTENCE: &str = "The quick brown fox jumps over the lazy dog near the river bank. ";
/// What a short turn sounds like after the long ones, many times over: a model whose memory
/// came back stays flat here; one that kept its high-water mark stays up.
pub const SHORT_SECS: f64 = 2.0;
pub const SHORT_TEXT: &str = "Okay, done.";

#[derive(Debug, Clone)]
pub struct MemoryArgs {
    pub wav: Option<PathBuf>,
    /// Short runs after the long ones, for each model.
    pub repeat: usize,
    pub json: bool,
    pub out: PathBuf,
}

/// One run and the memory after it.
#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub model: &'static str,
    /// What it was given, as a person reads it: `30 s`, `12 sentences`, `2 s x10`.
    pub input: String,
    /// The run's time; for repeated runs, the last one's.
    pub ms: u64,
    /// Anonymous memory after it.
    pub anonymous: u64,
    /// ... less what it was once the models had loaded.
    pub since_loaded: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub date: String,
    pub input: String,
    /// Anonymous memory before any model loaded.
    pub start: u64,
    /// ... and after all of them had.
    pub loaded: u64,
    pub loads: Vec<memory::Load>,
    pub steps: Vec<Step>,
    /// After everything, less after loading: what the runs left behind.
    pub kept: i64,
    pub heap_free: Option<u64>,
}

/// `+12.0 MB` or `-3.1 MB`.
pub fn signed(bytes: i64) -> String {
    let sign = if bytes < 0 { "-" } else { "+" };
    format!("{sign}{}", human(bytes.unsigned_abs()))
}

/// The table, as a person reads it.
pub fn render(r: &Report) -> String {
    let mut out = format!(
        "perf memory {} ({}): anonymous {} before loading, {} loaded\n",
        r.date,
        r.input,
        human(r.start),
        human(r.loaded)
    );
    for l in &r.loads {
        out.push_str(&format!(
            "  {:<16} {:>9}  {:.1} s to load\n",
            l.model,
            human(l.bytes),
            l.ms as f64 / 1000.0
        ));
    }
    out.push_str("\nmodel     input              ms  anonymous MB  since loaded\n");
    for s in &r.steps {
        out.push_str(&format!(
            "{:<9} {:<14} {:>8} {:>13.1} {:>13}\n",
            s.model,
            s.input,
            s.ms,
            s.anonymous as f64 / (1024.0 * 1024.0),
            signed(s.since_loaded)
        ));
    }
    out.push_str(&format!(
        "\nkept: {} anonymous after everything less after loading",
        signed(r.kept)
    ));
    if let Some(free) = r.heap_free {
        out.push_str(&format!(" (malloc holds {} of it free)", human(free)));
    }
    out.push('\n');
    out
}

/// Noise at a quiet speaking level, the same every time for a seed (xorshift): Parakeet does
/// as much work on it as on speech of the same length, which is what memory follows.
pub fn noise(secs: f64, seed: &mut u64) -> Vec<f32> {
    (0..(secs * f64::from(IN_RATE)) as usize)
        .map(|_| {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            ((*seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.05
        })
        .collect()
}

/// `secs` of `source`, looped when it is shorter.
pub fn cut(source: &[f32], secs: f64) -> Vec<f32> {
    let n = (secs * f64::from(IN_RATE)) as usize;
    if source.is_empty() {
        return vec![0.0; n];
    }
    source.iter().copied().cycle().take(n).collect()
}

/// Parakeet's input of `secs`: the recording's, or noise.
struct Input {
    recording: Option<Vec<f32>>,
    seed: u64,
}

impl Input {
    fn take(&mut self, secs: f64) -> Vec<f32> {
        match &self.recording {
            Some(r) => cut(r, secs),
            None => noise(secs, &mut self.seed),
        }
    }
}

fn secs_label(secs: f64) -> String {
    format!("{secs:.0} s")
}

pub fn run(a: &MemoryArgs) -> anyhow::Result<i32> {
    let settings = VoiceSettings::from_env()?;
    let recording = match &a.wav {
        Some(path) => {
            let spec = hound::WavReader::open(path)?.spec();
            if spec.sample_rate != IN_RATE || spec.channels != 1 || spec.bits_per_sample != 16 {
                anyhow::bail!(
                    "{}: wants 16 kHz mono 16-bit, got {} Hz, {} channels, {} bits",
                    path.display(),
                    spec.sample_rate,
                    spec.channels,
                    spec.bits_per_sample
                );
            }
            Some(ghost_infer::audio::to_f32(&read_wav(path)?))
        }
        None => None,
    };
    let input_label = match &a.wav {
        Some(p) => format!(
            "Parakeet hears {}",
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        ),
        None => "Parakeet hears noise".to_string(),
    };
    let mut input = Input {
        recording,
        seed: 0x9e37_79b9_7f4a_7c15,
    };

    let start = memory::anonymous();
    // The daemon's load: Parakeet, Kokoro (windowed when its halves are there), Smart Turn.
    let models = Models::load(&settings)?;
    let loaded = memory::anonymous();
    let since = |anonymous: u64| anonymous as i64 - loaded as i64;
    let mut steps = Vec::new();
    let mut step = |model: &'static str, input: String, ms: u64| {
        let anonymous = memory::anonymous();
        let s = Step {
            model,
            input,
            ms,
            anonymous,
            since_loaded: since(anonymous),
        };
        if !a.json {
            println!(
                "  {:<9} {:<14} {:>6} ms  anonymous {:>8.1} MB ({})",
                s.model,
                s.input,
                s.ms,
                s.anonymous as f64 / (1024.0 * 1024.0),
                signed(s.since_loaded)
            );
        }
        steps.push(s);
    };

    for secs in PARAKEET_SECS {
        let audio = input.take(secs);
        let t = Instant::now();
        recognize(&models.stt, &audio, true);
        step("parakeet", secs_label(secs), t.elapsed().as_millis() as u64);
    }
    for i in 1..=a.repeat {
        let audio = input.take(SHORT_SECS);
        let t = Instant::now();
        recognize(&models.stt, &audio, true);
        let ms = t.elapsed().as_millis() as u64;
        if i % 10 == 0 || i == a.repeat {
            step("parakeet", format!("{} x{i}", secs_label(SHORT_SECS)), ms);
        }
    }

    let speak = |text: &str| -> anyhow::Result<u64> {
        let t = Instant::now();
        models
            .tts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .synthesize(text, &settings.tts_voice, settings.tts_speed as f32)?;
        Ok(t.elapsed().as_millis() as u64)
    };
    for n in KOKORO_SENTENCES {
        let ms = speak(&SENTENCE.repeat(n))?;
        let unit = if n == 1 { "sentence" } else { "sentences" };
        step("kokoro", format!("{n} {unit}"), ms);
    }
    for i in 1..=a.repeat {
        let ms = speak(SHORT_TEXT)?;
        if i % 10 == 0 || i == a.repeat {
            step("kokoro", format!("short x{i}"), ms);
        }
    }

    let report = Report {
        date: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
        input: input_label,
        start,
        loaded,
        loads: models.loads.clone(),
        kept: since(memory::anonymous()),
        heap_free: memory::heap().map(|h| h.free),
        steps,
    };
    let json = serde_json::to_string_pretty(&report)?;
    let text = render(&report);
    std::fs::create_dir_all(&a.out)?;
    std::fs::write(a.out.join("memory.json"), &json)?;
    std::fs::write(a.out.join("memory.txt"), &text)?;
    if a.json {
        println!("{json}");
    } else {
        println!("\n{text}\nmemory: {}", a.out.join("memory.txt").display());
    }
    Ok(0)
}

/// `ghost-perf memory [--wav FILE] [--repeat N] [--json] [--out DIR]`.
pub fn cli(argv: &[String], scratch: &Path) -> i32 {
    let usage =
        "usage: ghost-perf memory [--wav FILE.wav (16 kHz mono)] [--repeat N] [--json] [--out DIR]";
    let mut wav = None;
    let mut repeat = 30;
    let mut json = false;
    let mut out = None;
    let mut it = argv.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--wav" | "--repeat" | "--out" => {
                let Some(v) = it.next() else {
                    eprintln!("{arg} needs a value\n{usage}");
                    return 2;
                };
                match arg.as_str() {
                    "--wav" => wav = Some(PathBuf::from(v)),
                    "--out" => out = Some(PathBuf::from(v)),
                    _ => match v.parse() {
                        Ok(n) => repeat = n,
                        Err(_) => {
                            eprintln!("--repeat wants a number, got {v:?}");
                            return 2;
                        }
                    },
                }
            }
            other => {
                eprintln!("unknown argument {other:?}\n{usage}");
                return 2;
            }
        }
    }
    let out = out.unwrap_or_else(|| {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        scratch.join(format!("{stamp}-memory"))
    });
    let args = MemoryArgs {
        wav,
        repeat,
        json,
        out,
    };
    match run(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("memory: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_the_same_for_a_seed_and_the_length_asked() {
        let (mut a, mut b) = (7u64, 7u64);
        let x = noise(0.5, &mut a);
        assert_eq!(x.len(), 8000);
        assert_eq!(x, noise(0.5, &mut b));
        assert!(x.iter().all(|v| v.abs() <= 0.025));
    }

    #[test]
    fn a_recording_is_looped_to_the_length_asked() {
        let r: Vec<f32> = (0..16_000).map(|i| i as f32).collect();
        let three = cut(&r, 3.0);
        assert_eq!(three.len(), 48_000);
        assert_eq!(three[16_000], 0.0);
        assert_eq!(cut(&r, 0.5).len(), 8000);
        assert_eq!(cut(&[], 1.0), vec![0.0; 16_000]);
    }

    #[test]
    fn the_table_says_what_each_run_left_and_what_stayed() {
        let mb = 1 << 20;
        let r = Report {
            date: "2026-11-30 12:00".into(),
            input: "Parakeet hears noise".into(),
            start: 10 * mb,
            loaded: 2600 * mb,
            loads: vec![memory::Load {
                model: "parakeet".into(),
                ms: 2100,
                bytes: 2300 * mb,
            }],
            steps: vec![Step {
                model: "parakeet",
                input: "120 s".into(),
                ms: 3400,
                anonymous: 2610 * mb,
                since_loaded: 10 * mb as i64,
            }],
            kept: -(3 * mb as i64),
            heap_free: Some(mb),
        };
        let t = render(&r);
        assert!(t.contains("2.2 GB  2.1 s to load"), "{t}");
        assert!(t.contains("2610.0"), "{t}");
        assert!(t.contains("120 s"), "{t}");
        assert!(t.contains("+10.0 MB"), "{t}");
        assert!(t.contains("kept: -3.0 MB"), "{t}");
    }
}
