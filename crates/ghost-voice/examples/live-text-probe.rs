//! A spoken passage's partial words over time, for desktop live text
//! (docs/benchmarks/2026-12-17-live-text.md): Kokoro renders each segment of a fixed
//! synthetic passage, each is played into the real speech-in stage in real time (20 ms
//! frames, 0.6 s of quiet between segments, the VAD's stop after 0.3 s of it), and every
//! partial and final event is written with the time it arrived, with when each word was
//! said. The lab replays the file into the seat. No microphone and no speaker.
//!
//! cargo run --release -p ghost-voice --example live-text-probe -- OUT.json [--cache DIR]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ghost_infer::{Kokoro, Parakeet, VadParams};
use ghost_voice::config::VoiceSettings;
use ghost_voice::frames::{Audio, Direction, Frame, Out, Stage};
use ghost_voice::partial::PartialConfig;
use ghost_voice::perf::audio::Voice;
use ghost_voice::stt::{ParakeetStt, SharedRecognizer};
use ghost_voice::tts::SharedSynth;
use serde_json::json;

/// Fixture text only: a filler, a spoken correction, a doubled word, a pause word.
const SEGMENTS: &[&str] = &[
    "Um, let's meet on Thursday, actually Friday at noon.",
    "Bring the the release notes and the test results.",
    "We can, uh, review the checklist together after lunch.",
];

/// One rendered segment: its speech and when each word ended.
type Rendered = (Vec<i16>, Vec<(String, f64)>);

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let out_path = args.next().ok_or_else(|| anyhow::anyhow!("OUT.json"))?;
    let mut cache = std::path::PathBuf::from("/tmp/ghost-partials-cache");
    while let Some(a) = args.next() {
        match a.as_str() {
            "--cache" => cache = args.next().unwrap_or_default().into(),
            other => anyhow::bail!("unknown argument {other}"),
        }
    }
    let s = VoiceSettings::from_env()?;
    let mut fp32 =
        Parakeet::load(&s.parakeet_paths(), s.stt_threads)?.english_only(s.stt_english_only);
    let synth: SharedSynth = Arc::new(Mutex::new(Kokoro::load(&s.kokoro_paths())?));
    let voice = Voice::new(synth, &cache);
    let mut rendered = Vec::new();
    for text in SEGMENTS {
        let u = voice.render(text)?;
        let mut audio = ghost_infer::audio::to_f32(&u.pcm);
        audio.extend(std::iter::repeat_n(0.0, 3200));
        let audio = ghost_voice::stt::dithered(&audio);
        let t = fp32.transcribe_tokens(&audio)?;
        let words: Vec<(String, f64)> = t
            .words()
            .into_iter()
            .map(|w| (w.text.clone(), w.end_secs))
            .collect();
        rendered.push((u.pcm, words));
    }
    let model: SharedRecognizer = Arc::new(Mutex::new(fp32));
    // A warm-up pass, so the arena's growth is not in the timeline.
    let _ = play(&model, &rendered[..1]).await;
    let timeline = play(&model, &rendered).await;
    std::fs::write(&out_path, serde_json::to_string_pretty(&timeline)?)?;
    eprintln!("wrote {out_path}");
    Ok(())
}

async fn play(model: &SharedRecognizer, rendered: &[Rendered]) -> serde_json::Value {
    let mut stt = ParakeetStt::new(model.clone(), None, VadParams::default(), 0.0)
        .with_partials(Some(PartialConfig::default()));
    let (out, mut rx) = Out::capture();
    let seen: Arc<Mutex<Vec<(Instant, Frame)>>> = Arc::new(Mutex::new(Vec::new()));
    let collector = {
        let seen = seen.clone();
        tokio::spawn(async move {
            while let Some(p) = rx.recv().await {
                if matches!(p.frame, Frame::Partial(_)) {
                    seen.lock().unwrap().push((Instant::now(), p.frame));
                }
            }
        })
    };
    for _ in 0..50 {
        stt.process(
            Frame::AudioIn(Audio::new(vec![0; 320], 16_000)),
            Direction::Down,
            &out,
        )
        .await;
    }
    let t0 = Instant::now();
    let mut k = 0u64;
    let mut segments = Vec::new();
    for (pcm, words) in rendered {
        let start = (Instant::now() - t0).as_secs_f64();
        stt.process(Frame::VadStarted { start_secs: 0.2 }, Direction::Down, &out)
            .await;
        let mut frames: Vec<Vec<i16>> = pcm.chunks(320).map(<[i16]>::to_vec).collect();
        frames.extend(std::iter::repeat_n(vec![0i16; 320], 15));
        for f in frames {
            k += 1;
            tokio::time::sleep_until((t0 + Duration::from_millis(20 * k)).into()).await;
            stt.process(Frame::AudioIn(Audio::new(f, 16_000)), Direction::Down, &out)
                .await;
        }
        stt.process(Frame::VadStopped { stop_secs: 0.3 }, Direction::Down, &out)
            .await;
        segments.push(json!({
            "start_s": start,
            "words": words.iter().map(|(w, end)| json!([w, start + end])).collect::<Vec<_>>(),
        }));
        // The rest of a 0.6 s pause before the next segment.
        for _ in 0..15 {
            k += 1;
            tokio::time::sleep_until((t0 + Duration::from_millis(20 * k)).into()).await;
            stt.process(
                Frame::AudioIn(Audio::new(vec![0; 320], 16_000)),
                Direction::Down,
                &out,
            )
            .await;
        }
    }
    tokio::time::sleep(Duration::from_millis(600)).await;
    drop(stt);
    drop(out);
    let _ = collector.await;
    let events: Vec<serde_json::Value> = seen
        .lock()
        .unwrap()
        .iter()
        .filter_map(|(at, f)| match f {
            Frame::Partial(p) => Some(json!({
                "t": (*at - t0).as_secs_f64(),
                "utterance": p.utterance,
                "stable": p.stable,
                "uncertain": p.uncertain,
                "final": p.is_final,
            })),
            _ => None,
        })
        .collect();
    json!({ "segments": segments, "events": events })
}
