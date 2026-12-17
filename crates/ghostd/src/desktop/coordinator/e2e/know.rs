//! The rig's proof that the person always knows what Ghost is doing with
//! their words (`GHOST_E2E_KNOW=1`): a request Ghost does not understand
//! draws the words it heard, the drawn state follows the microphone's real
//! owner, and the pause holds until the person comes back by voice. Fixture
//! content only; `grim` pictures of the person's view go to
//! `$GHOST_E2E_OUT/know/`, and the timings to `know.json` there.
//!
//! With `GHOST_E2E_WAYBAR=DIR` (a folder holding an unpacked Waybar and its
//! libraries under `DIR/root`) the session's own state bar
//! (`compositor/session.d/ghost-state.jsonc`) runs too, so the pictures show
//! the mark as the person sees it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::sleep;

use super::super::desk::{self, Desk};
use super::super::{Local, Mode};
use super::{Spoken, events, launch, repo, saves, trim, until};
use crate::daemon::Daemon;
use crate::desktop::seat::now_ns;
use crate::desktop::state::{Mark, State};
use crate::wake::{PartialWatch, Utterance};

/// What is said, the picture's name, and how long after the last syllable
/// the picture is taken (the drawn note lasts about five seconds).
const STEPS: &[(&str, &str, u64)] = &[
    (
        "Make the purple elephant dance on the ceiling.",
        "unheard",
        2500,
    ),
    ("Stop listening.", "paused", 1500),
    ("Tell Sam I'm back in five minutes.", "paused-talk", 1500),
    (
        "Ghost, read me the letter about the budget.",
        "paused-name",
        1500,
    ),
    ("Ghost, I'm back.", "resumed", 900),
    ("Click Save draft.", "after-resume", 2500),
    ("Turn the microphone off.", "mic-off", 1500),
];

fn shot(dir: &Path, name: &str) {
    let file = dir.join(format!("{name}.png"));
    match std::process::Command::new("grim").arg(&file).status() {
        Ok(s) if s.success() => {}
        other => eprintln!("e2e know: grim {name}: {other:?}"),
    }
}

fn waybar() -> Option<std::process::Child> {
    let dir = PathBuf::from(std::env::var_os("GHOST_E2E_WAYBAR")?);
    let root = dir.join("root");
    let session = repo().join("compositor/session.d");
    let ghostd = std::env::var("GHOST_E2E_GHOSTD")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            std::env::current_exe()
                .unwrap()
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("ghostd")
        });
    let child = std::process::Command::new(root.join("usr/bin/waybar"))
        .arg("-c")
        .arg(session.join("ghost-state.jsonc"))
        .arg("-s")
        .arg(session.join("ghost-state.css"))
        .env("LD_LIBRARY_PATH", root.join("usr/lib/x86_64-linux-gnu"))
        .env("GHOST_DESKTOP_GHOSTD", ghostd)
        .stdout(std::process::Stdio::null())
        .stderr(
            std::fs::File::create(
                PathBuf::from(std::env::var_os("GHOST_E2E_OUT").unwrap_or_default())
                    .join("waybar.log"),
            )
            .map(std::process::Stdio::from)
            .unwrap_or_else(|_| std::process::Stdio::null()),
        )
        .spawn();
    match child {
        Ok(c) => Some(c),
        Err(e) => {
            eprintln!("e2e know: waybar did not start: {e}");
            None
        }
    }
}

/// Every state shown since `from`, with its time after `from` in ms.
fn shown_since(mark: &Mark, log: &Mutex<Vec<(u64, State)>>, from: u64) -> Vec<Value> {
    let _ = mark;
    log.lock()
        .unwrap()
        .iter()
        .filter(|(at, _)| *at >= from)
        .map(|(at, s)| json!({"state": format!("{s:?}"), "ms": (at - from) as f64 / 1e6}))
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn run(
    d: &Daemon,
    desk: &mut Desk,
    controls: &mut Local,
    spoken: &mut Spoken,
    mouth: &ghost_voice::transport::Mouth,
    speaker: &ghost_voice::perf::audio::Voice,
    rx: &mut mpsc::Receiver<Utterance>,
    partials: PartialWatch,
    out: &Path,
) {
    let dir = out.join("know");
    std::fs::create_dir_all(&dir).unwrap();
    let mut app = launch("drafts");
    until("the drafts fixture", Duration::from_secs(10), || {
        events("drafts").iter().any(|e| e[0] == "paint")
    })
    .await;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let mark = Arc::new(Mark::at(Some(runtime.join("ghost-desktop").join("state"))));
    desk.state = mark.clone();
    // The mark's own history, timed: a watcher of the shown list.
    let log: Arc<Mutex<Vec<(u64, State)>>> = Arc::default();
    let watcher = {
        let (mark, log) = (mark.clone(), log.clone());
        tokio::spawn(async move {
            let mut seen = 0;
            loop {
                let shown = mark.shown.lock().unwrap().clone();
                for s in &shown[seen..] {
                    log.lock().unwrap().push((now_ns(), *s));
                }
                seen = shown.len();
                sleep(Duration::from_millis(2)).await;
            }
        })
    };
    let mut bar = waybar();
    sleep(Duration::from_millis(1500)).await;
    desk.warm(controls).await;
    let mut mode = Mode::Navigation;
    let mut rows = Vec::new();
    let driver = async {
        sleep(Duration::from_millis(800)).await;
        shot(&dir, "listening");
        for (i, (said, name, after)) in STEPS.iter().enumerate() {
            let saves_before = saves();
            let pcm = speaker.render(said).expect("Kokoro");
            let mut audio = vec![0i16; 16_000 / 2];
            audio.extend_from_slice(&trim(&pcm.pcm));
            let lines_before = spoken.0.lock().unwrap().len();
            let started = now_ns();
            let playing = mouth.say(&audio);
            if i == 0 {
                // Mid-utterance: the mark says Hearing.
                let dir = dir.clone();
                tokio::spawn(async move {
                    sleep(Duration::from_millis(1700)).await;
                    shot(&dir, "hearing");
                });
            }
            playing.await.ok();
            let last = now_ns();
            if i == 0 {
                sleep(Duration::from_millis(350)).await;
                shot(&dir, "working");
                sleep(Duration::from_millis(after.saturating_sub(350))).await;
            } else {
                sleep(Duration::from_millis(*after)).await;
            }
            shot(&dir, name);
            sleep(Duration::from_millis(1200)).await;
            let row = json!({
                "said": said,
                "picture": format!("{name}.png"),
                "audio_ms": (last - started) as f64 / 1e6,
                "mark_after_last_syllable": shown_since(&mark, &log, last),
                "mark_during_speech": shown_since(&mark, &log, started)
                    .into_iter()
                    .filter(|v| v["ms"].as_f64().unwrap() <= (last - started) as f64 / 1e6)
                    .collect::<Vec<_>>(),
                "spoken": spoken.0.lock().unwrap()[lines_before..]
                    .iter()
                    .map(|(_, l)| l.clone())
                    .collect::<Vec<_>>(),
                "saves": saves() - saves_before,
            });
            eprintln!("e2e know {i}: {row}");
            rows.push(row);
        }
        // The loop has ended on "mic off": the mark is the last thing left.
        sleep(Duration::from_millis(1000)).await;
        shot(&dir, "mic-off-later");
    };
    let mut voice = spoken.clone();
    tokio::select! {
        biased;
        () = driver => {}
        _ = async {
            desk::listen(d, &mut mode, controls, &mut voice, rx, Some(partials), desk).await;
            // Keep the driver running after the loop ends (microphone off).
            std::future::pending::<()>().await;
        } => {}
    }
    watcher.abort();
    std::fs::write(
        dir.join("know.json"),
        serde_json::to_vec_pretty(&json!({
            "steps": rows,
            "final": format!("{:?}", mark.current()),
            "waybar": bar.is_some(),
        }))
        .unwrap(),
    )
    .unwrap();
    if let Some(b) = bar.as_mut() {
        let _ = b.kill();
        let _ = b.wait();
    }
    let _ = app.kill();
    let _ = app.wait();
}

/// The pause and resume tests (`desktop::hold`) on what the recogniser
/// writes, made the way the rig makes it: each line of
/// `tools/desktop-access/hold/corpus.json` rendered by Kokoro (two voices),
/// played in real time into the same `commands_with_partials` pipeline the
/// daemon listens on, read by Parakeet. No compositor. Prints the counts and
/// every miss; writes `hold.json` into `$GHOST_E2E_OUT` (default /tmp/ghost-e2e).
#[test]
#[ignore = "needs the speech models: GHOST_CACHE_DIR"]
fn pause_and_resume_on_recognized_speech() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap()
        .block_on(corpus());
}

async fn corpus() {
    use crate::desktop::hold;
    use crate::wake::{PartialConfig, WakeListener};
    let out =
        PathBuf::from(std::env::var("GHOST_E2E_OUT").unwrap_or_else(|_| "/tmp/ghost-e2e".into()));
    std::fs::create_dir_all(&out).unwrap();
    // `GHOST_HOLD_CORPUS` names another set (`fresh.json`, written after
    // the rules were tuned and never used to tune them).
    let file = std::env::var("GHOST_HOLD_CORPUS").unwrap_or_else(|_| "corpus.json".into());
    let corpus: Value = serde_json::from_str(
        &std::fs::read_to_string(repo().join("tools/desktop-access/hold").join(&file)).unwrap(),
    )
    .unwrap();
    let voices: Vec<String> = corpus["voices"]
        .as_array()
        .map(|v| {
            v.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_else(|| vec!["am_michael".into(), "af_heart".into()]);
    let cache = std::env::var("GHOST_CACHE_DIR").expect("GHOST_CACHE_DIR");
    let vars = |name: &str| match name {
        "GHOST_CACHE_DIR" => Some(cache.clone()),
        "GHOST_ESPEAK_DATA" => std::env::var(name).ok(),
        _ => None,
    };
    let voice = ghost_voice::VoiceSettings::from_vars(vars).unwrap();
    let parakeet = ghost_infer::Parakeet::load(&voice.parakeet_paths(), voice.stt_threads)
        .expect("Parakeet")
        .english_only(voice.stt_english_only);
    let model: ghost_voice::stt::SharedRecognizer = Arc::new(std::sync::Mutex::new(parakeet));
    let synth: ghost_voice::tts::SharedSynth = Arc::new(std::sync::Mutex::new(
        ghost_infer::Kokoro::load(&voice.kokoro_paths()).expect("Kokoro"),
    ));
    let utterances = PathBuf::from(
        std::env::var("GHOST_E2E_UTTERANCES")
            .unwrap_or_else(|_| "/tmp/ghost-e2e-utterances".into()),
    );
    let speaker = ghost_voice::perf::audio::Voice::new(synth, &utterances);
    let (media, mouth, _ear) = ghost_voice::transport::scripted_media();
    let input = Arc::new(std::sync::Mutex::new(Some(media.input)));
    let factory: crate::wake::MediaFactory = Arc::new(move || {
        input
            .lock()
            .unwrap()
            .take()
            .ok_or_else(|| "one capture per run".to_owned())
    });
    let stt = {
        let model = model.clone();
        Arc::new(move |params| {
            Box::new(ghost_voice::stt::ParakeetStt::new(
                model.clone(),
                None,
                params,
                0.0,
            )) as Box<dyn ghost_voice::frames::Stage>
        })
    };
    let listener = WakeListener::new(Arc::new(voice.clone()), stt, vec![], factory, 0.9, None);
    {
        let model = model.clone();
        listener.set_partial_stt(Some(Arc::new(move |params, config| {
            Box::new(
                ghost_voice::stt::ParakeetStt::new(model.clone(), None, params, 0.0)
                    .with_partials(Some(config)),
            ) as Box<dyn ghost_voice::frames::Stage>
        })));
    }
    let (mut rx, _partials) = listener
        .commands_with_partials(PartialConfig::default())
        .expect("command stream");
    let mut rows = Vec::new();
    let mut counts = serde_json::Map::new();
    for name in &voices {
        let speaker = speaker.with_voice(name);
        for (set, test, want) in [
            ("resume", hold::resumes as fn(&str) -> bool, true),
            ("talk", hold::resumes, false),
            ("pause", hold::pauses, true),
            ("requests", hold::pauses, false),
        ] {
            let (mut right, mut total) = (0, 0);
            for line in corpus[set].as_array().unwrap() {
                let said = line.as_str().unwrap();
                let Ok(pcm) = speaker.render(said) else {
                    eprintln!("hold: no voice {name}");
                    break;
                };
                let mut audio = vec![0i16; 16_000 / 2];
                audio.extend_from_slice(&trim(&pcm.pcm));
                audio.extend(std::iter::repeat_n(0i16, 16_000));
                mouth.say(&audio).await.ok();
                let mut finals = Vec::new();
                while let Ok(Some(u)) =
                    tokio::time::timeout(Duration::from_millis(1500), rx.recv()).await
                {
                    finals.push(u.words.to_string());
                }
                // A sentence counts as the decision on any of its finals,
                // as the loop would take each in turn.
                let decided = finals.iter().any(|f| test(f));
                total += 1;
                if decided == want {
                    right += 1;
                } else {
                    eprintln!("hold miss [{name} {set}] said {said:?} heard {finals:?}");
                }
                rows.push(json!({"voice": name, "set": set, "said": said, "heard": finals, "decided": decided, "want": want}));
            }
            eprintln!("hold [{name}] {set}: {right} of {total} right");
            counts.insert(
                format!("{name} {set}"),
                json!({"right": right, "total": total}),
            );
        }
    }
    std::fs::write(
        out.join(format!("hold-{}", file)),
        serde_json::to_vec_pretty(&json!({"counts": counts, "rows": rows})).unwrap(),
    )
    .unwrap();
}
