//! The end-to-end proof (docs/design/ghost-north-star.md, milestone 2): a
//! headless Ghost session, the seat worker attached to it, fixture apps with
//! accessibility off, and Kokoro speech played in real time through the real
//! Parakeet stage into the coordinator's seat loop. Each result is checked
//! in the fixture's own log; each stage is timed.
//!
//! Run it with `tools/desktop-access/e2e/run.sh`, which builds the
//! compositor prefix, sets `GHOST_E2E_PREFIX` and the model paths, and
//! (with `--live`) fetches the Jev key into this process's environment.
//! Without a key, or with `GHOST_E2E_JEV=fake`, a fixture Jev answers.
//! No microphone, speaker, accessibility bus or operator session is used.

mod facts;
mod know;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command as Std;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use ghost_core::jev::{Jev, JevError};
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, timeout};
use tokio_util::sync::CancellationToken;

use super::desk::{Desk, Trace};
use super::{Controls, Feedback, Local, Mode, reader};
use crate::daemon::Daemon;
use crate::desktop::{compositor, seat::now_ns};
use crate::wake::{PartialConfig, WakeListener};

const NAME: &str = "desktop::coordinator::e2e::spoken_requests_travel_the_whole_loop";
/// Single place for the #258 dictation punctuation rule: the recogniser's
/// sentence punctuation is kept (consistent with local voice notes).
const DICTATION_EXPECTED_TEXT: &str = "Ghost types every word I say. Then I send it.";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
#[ignore = "needs a compositor build and the speech models: tools/desktop-access/e2e/run.sh"]
fn spoken_requests_travel_the_whole_loop() {
    if let Ok(list) = std::env::var("GHOST_E2E_RENDER") {
        render_only(Path::new(&list));
        return;
    }
    if std::env::var_os(compositor::ENV).is_none() {
        // Outside the session: start one, with this test as its owner.
        let prefix = std::env::var("GHOST_E2E_PREFIX").expect("GHOST_E2E_PREFIX");
        let mut keep = vec![];
        for name in [
            "GHOST_CACHE_DIR",
            "ORT_DYLIB_PATH",
            "GHOST_ESPEAK_DATA",
            "GHOST_E2E_JEV",
            "GHOST_E2E_CLICKS",
            "GHOST_E2E_GHOSTD",
            "GHOST_E2E_OUT",
            "GHOST_E2E_UTTERANCES",
            "GHOST_E2E_AUDIO_DIR",
            "GHOST_E2E_AUDIO_REQUIRED",
            "GHOST_DESKTOP_ACCESSIBILITY",
            "GHOST_E2E_ELECTRON",
            "GHOST_SEAT_DEBUG",
            "GHOST_SEAT_DEBUG_FRAMES",
            "GHOST_E2E_PLAN",
            "GHOST_E2E_SLOW",
            "GHOST_E2E_RELAY_DELAY",
            "GHOST_E2E_RELAY_REPLY_DELAY",
            "GHOST_E2E_FRAME_DELAY_MS",
            "GHOST_LAB_REPLY_DELAY_MS",
            "GHOST_LAB_FRAME_DELAY_MS",
            "LIBGL_ALWAYS_SOFTWARE",
            "GALLIUM_DRIVER",
            "TYPESAFE_API_KEY",
            "GHOST_E2E_DESKTOP_TRACE",
            "GHOST_E2E_KNOW",
            "GHOST_E2E_WAYBAR",
            "GHOST_E2E_TRANSCRIPT",
        ] {
            keep.extend(["--keep-env".to_owned(), name.to_owned()]);
        }
        let status = Std::new(repo().join("compositor/session"))
            .arg("--demo")
            .args(keep)
            .arg(prefix)
            .arg(std::env::current_exe().unwrap())
            .args([
                NAME,
                "--exact",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .status()
            .expect("compositor/session");
        assert!(status.success(), "the session's owner failed: {status}");
        return;
    }
    let seat = compositor::inherited().expect("the launcher's descriptors at 80-83");
    compositor::install(seat);
    // The lab's trial trace: fixture content only, into the folder named.
    // The seat worker started below inherits the state folder and keeps
    // its frames there too.
    let trace_lab = std::env::var_os("GHOST_E2E_DESKTOP_TRACE").map(PathBuf::from);
    if let Some(state) = &trace_lab {
        // SAFETY: before the runtime and the seat worker start, on the
        // test's only thread of work (--test-threads=1).
        unsafe { std::env::set_var("XDG_STATE_HOME", state) };
        let root = crate::desktop::trial::root().unwrap();
        crate::desktop::trial::write_switch(
            &root,
            &crate::desktop::trial::Switch {
                on_at: chrono::Utc::now(),
                max_mb: crate::desktop::trial::DEFAULT_MAX_MB,
                session: crate::desktop::trial::SessionId::detect().map(|s| s.key()),
            },
        )
        .expect("the lab's trace folder");
    }
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap()
        .block_on(inside());
}

/// Render each line of `list` with Kokoro into the utterance cache, as the
/// proof would before playing it, and nothing else: for checks that play
/// the same speech into a virtual microphone (compositor/session.d/try-check).
fn render_only(list: &Path) {
    let cache = std::env::var("GHOST_CACHE_DIR").expect("GHOST_CACHE_DIR");
    let vars = |name: &str| match name {
        "GHOST_CACHE_DIR" => Some(cache.clone()),
        "GHOST_ESPEAK_DATA" => std::env::var(name).ok(),
        _ => None,
    };
    let voice = ghost_voice::VoiceSettings::from_vars(vars).unwrap();
    let synth: ghost_voice::tts::SharedSynth = Arc::new(Mutex::new(
        ghost_infer::Kokoro::load(&voice.kokoro_paths()).expect("Kokoro"),
    ));
    let utterances = PathBuf::from(
        std::env::var("GHOST_E2E_UTTERANCES")
            .unwrap_or_else(|_| "/tmp/ghost-e2e-utterances".into()),
    );
    let speaker = ghost_voice::perf::audio::Voice::new(synth, &utterances);
    for line in std::fs::read_to_string(list).unwrap().lines() {
        if !line.trim().is_empty() {
            speaker.render(line.trim()).expect("Kokoro");
        }
    }
}

/// What Ghost said, and when it was handed to the voice.
#[derive(Clone, Default)]
struct Spoken(Arc<Mutex<Vec<(u64, String)>>>);

#[async_trait]
impl Feedback for Spoken {
    async fn say(&mut self, line: &str, _d: &Daemon, _stop: &CancellationToken) -> bool {
        self.0.lock().unwrap().push((now_ns(), line.to_owned()));
        true
    }
    async fn read(
        &mut self,
        _command: reader::Command,
        _controls: &mut dyn Controls,
        _d: &Daemon,
        _stop: &CancellationToken,
    ) {
    }
}

/// The fixture Jev for offline runs: the answers a confident Jev gives
/// for this fixture content, after a typical warm delay.
struct FixtureJev;

fn fixture_separator(s: &str) -> bool {
    s.split(|c: char| c.is_whitespace() || ".,;?!".contains(c))
        .all(|p| p.is_empty() || p.eq_ignore_ascii_case("and") || p.eq_ignore_ascii_case("then"))
}

fn fixture_partition_faithful(words: &str, parts: &[&str]) -> bool {
    if parts.is_empty() {
        return false;
    }
    let mut rest = words;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            return false;
        }
        let Some((gap, tail)) = rest.split_once(part) else {
            return false;
        };
        if !fixture_separator(gap) || (i == 0 && !gap.trim().is_empty()) {
            return false;
        }
        rest = tail;
    }
    rest.trim_matches([' ', '.', ',', ';', '?', '!']).is_empty()
}

fn fixture_procedure_choice(state: &Value) -> Option<(usize, &str)> {
    let words = state["words"].as_str().unwrap_or_default();
    let options = state["options"].as_array()?;
    for (i, opt) in options.iter().enumerate() {
        let skill = opt["skill"].as_str().unwrap_or_default();
        let operation = opt["operation"].as_str().unwrap_or_default();
        if skill.is_empty() || operation.is_empty() || operation == "none" {
            continue;
        }
        let slots_ok = opt["slots"].as_object().is_none_or(|slots| {
            slots.values().all(|v| {
                v.as_str()
                    .is_some_and(|s| !s.is_empty() && words.contains(s))
            })
        });
        if slots_ok {
            return Some((i + 1, operation));
        }
    }
    None
}

fn fixture_target_number(state: &Value) -> Option<u64> {
    let reference = state["reference"].as_str().unwrap_or_default().trim();
    let pointed = state["pointed"].as_u64();
    let highlighted = state["highlighted"].as_u64();
    let mut matches = state["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let num = c["number"].as_u64()?;
            let label = c["label"].as_str().unwrap_or_default().trim();
            let hit = match reference {
                "this" => pointed == Some(num),
                "that" => highlighted == Some(num),
                "the other one" => highlighted.is_some() && highlighted != Some(num),
                name => !name.is_empty() && label.eq_ignore_ascii_case(name),
            };
            hit.then_some(num)
        });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

#[async_trait]
impl Jev for FixtureJev {
    async fn ask(&self, state: Value, questions: Map<String, Value>) -> Result<Value, JevError> {
        sleep(Duration::from_millis(90)).await;
        let text = state[0].as_str().unwrap_or_default();
        let state: Value = serde_json::from_str(text).unwrap_or_default();
        if questions.keys().any(|key| super::desk::intent_key(key)) {
            return super::desk::fixture_intent(&state, &questions);
        }
        let choice = |name: &str| json!({"type":"choice","choice":name,"confidence":0.99,"probabilities":{name:0.99}});
        let noul = |p: f64| json!({"type":"noul","noul":p});
        let words = state["words"].as_str().unwrap_or_default();
        let mut answers = Map::new();
        for key in questions.keys() {
            let row = match key.as_str() {
                "addressed" => noul(0.95),
                "complete" => choice("finished"),
                "cut" => noul(0.05),
                "mode" => {
                    let literal = state["mode"].as_str() == Some("literal")
                        || words.to_lowercase().starts_with("write this");
                    choice(if literal { "literal" } else { "command" })
                }
                "supported" => noul(if fixture_target_number(&state).is_some() {
                    0.95
                } else {
                    0.05
                }),
                "target" => match fixture_target_number(&state) {
                    Some(n) => choice(&n.to_string()),
                    None => choice("none"),
                },
                "present" => noul(
                    if state["reference"]
                        .as_str()
                        .is_some_and(|r| !r.trim().is_empty())
                    {
                        0.95
                    } else {
                        0.05
                    },
                ),
                "location" => json!({
                    "type": "box",
                    "confidence": 0.99,
                    "box": {"left": 0.1, "top": 0.1, "right": 0.5, "bottom": 0.5}
                }),
                "risk" => choice("ordinary"),
                "change" => choice("stable"),
                "effect" => choice("observed"),
                "icon" => choice("search"),
                "family" => {
                    if let Some((_, op)) = fixture_procedure_choice(&state) {
                        choice(op)
                    } else if let Some(op) = state["operation"].as_str().filter(|s| !s.is_empty()) {
                        choice(op)
                    } else {
                        // A bare family question has no proposed binding offline.
                        choice("none")
                    }
                }
                "skill" => {
                    if state["options"].is_array() {
                        match fixture_procedure_choice(&state) {
                            Some((idx, _)) => choice(&idx.to_string()),
                            None => choice("none"),
                        }
                    } else if state["skill"].as_str().is_some_and(|s| !s.is_empty()) {
                        choice("match")
                    } else {
                        choice("none")
                    }
                }
                "partition" => {
                    if let Some(options) = state["options"].as_array() {
                        let picked = options.iter().enumerate().find_map(|(i, opt)| {
                            let parts: Vec<&str> =
                                opt.as_array()?.iter().filter_map(Value::as_str).collect();
                            fixture_partition_faithful(words, &parts).then_some(i + 1)
                        });
                        match picked {
                            Some(idx) => choice(&idx.to_string()),
                            None => choice("none"),
                        }
                    } else if let Some(parts) = state["parts"].as_array() {
                        let parts: Vec<&str> = parts.iter().filter_map(Value::as_str).collect();
                        choice(if fixture_partition_faithful(words, &parts) {
                            "match"
                        } else {
                            "none"
                        })
                    } else {
                        choice("none")
                    }
                }
                // While writing: what the person meant (desk/control.rs).
                "writing" => choice(super::desk::fixture_writing(&state)),
                // Whether a sentence opens a draft (desk/control.rs).
                "opening" => choice(super::desk::fixture_opening(&state)),
                "slots" => {
                    let ok = state["slots"].as_object().is_some_and(|slots| {
                        slots.values().all(|v| {
                            v.as_str()
                                .is_some_and(|s| !s.is_empty() && words.contains(s))
                        })
                    });
                    choice(if ok { "match" } else { "none" })
                }
                _ => return Err(JevError::Status(400)),
            };
            answers.insert(key.clone(), row);
        }
        Ok(json!({"answers": answers}))
    }

    fn model(&self) -> &str {
        "fixture"
    }
}

/// Live Jev, with each answer's choice and confidence on stderr: the
/// proof's record of how close a judgment came. Never the state sent.
struct Recording(Box<dyn Jev>);

#[async_trait]
impl Jev for Recording {
    async fn ask(&self, state: Value, questions: Map<String, Value>) -> Result<Value, JevError> {
        let started = std::time::Instant::now();
        let reply = self.0.ask(state, questions).await;
        let rows: Vec<String> = reply
            .as_ref()
            .ok()
            .and_then(|r| r["answers"].as_object())
            .into_iter()
            .flatten()
            .map(|(k, v)| {
                let choice = v["choice"].as_str().map(str::to_owned).unwrap_or_default();
                format!(
                    "{k}:{choice}@{}/{}",
                    v["confidence"]
                        .as_f64()
                        .or(v["noul"].as_f64())
                        .unwrap_or(-1.0),
                    v["probabilities"][choice.as_str()].as_f64().unwrap_or(-1.0)
                )
            })
            .collect();
        eprintln!(
            "e2e jev {} ms {}{}",
            started.elapsed().as_millis(),
            rows.join(" "),
            if reply.is_err() { " ERROR" } else { "" }
        );
        reply
    }

    fn model(&self) -> &str {
        self.0.model()
    }
}

/// Routes to `FixtureJev` only while the harness is running a synthetic
/// per-scenario desktop reset (e.g. moving a helper window back to output 1),
/// so live Jev quota is never spent on harness cleanup.
struct ResetBypassJev {
    inner: Arc<dyn Jev>,
    resetting: Arc<std::sync::atomic::AtomicBool>,
}

#[async_trait]
impl Jev for ResetBypassJev {
    async fn ask(&self, state: Value, questions: Map<String, Value>) -> Result<Value, JevError> {
        if self.resetting.load(std::sync::atomic::Ordering::SeqCst) {
            return FixtureJev.ask(state, questions).await;
        }
        self.inner.ask(state, questions).await
    }

    fn model(&self) -> &str {
        self.inner.model()
    }
}

fn transcript_mode_enabled() -> bool {
    std::env::var("GHOST_E2E_TRANSCRIPT")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

enum UtteranceDriver {
    Audio {
        speaker: ghost_voice::perf::audio::Voice,
        mouth: ghost_voice::transport::Mouth,
    },
    Transcript {
        tx: mpsc::Sender<crate::wake::Utterance>,
    },
}

impl UtteranceDriver {
    fn is_transcript(&self) -> bool {
        matches!(self, Self::Transcript { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct UtteranceTimeouts {
    trace_settle: Duration,
    endpoint_settle: Duration,
    spoken_settle: Duration,
    quiet_timeout: Duration,
    max_wait: Duration,
}

impl UtteranceTimeouts {
    const fn audio() -> Self {
        Self {
            trace_settle: Duration::from_millis(350),
            endpoint_settle: Duration::from_millis(2000),
            spoken_settle: Duration::from_millis(2000),
            quiet_timeout: Duration::from_secs(8),
            max_wait: Duration::from_secs(30),
        }
    }

    const fn transcript() -> Self {
        Self {
            trace_settle: Duration::from_millis(150),
            endpoint_settle: Duration::from_millis(250),
            spoken_settle: Duration::from_millis(400),
            quiet_timeout: Duration::from_secs(2),
            max_wait: Duration::from_secs(20),
        }
    }
}

async fn inject_utterance(tx: &mpsc::Sender<crate::wake::Utterance>, words: &str) {
    let now = Instant::now();
    let u = crate::wake::Utterance {
        words: zeroize::Zeroizing::new(words.to_owned()),
        began: now,
        endpoint: now,
        recognized: now,
    };
    tx.send(u)
        .await
        .expect("seat loop utterance channel closed");
}

/// Primary monitor output ID from a `Probe::snapshot` (`HEADLESS-1`, or the
/// output anchored at `(0, 0)`).
fn primary_output_from_snapshot(snap: &Value) -> Option<u64> {
    let windows = snap["scene"]["windows"].as_array()?;
    let outputs: Vec<&Value> = windows
        .iter()
        .filter(|w| w["id"].as_u64() == Some(0) && w["output"].as_u64().is_some_and(|o| o > 0))
        .collect();
    outputs
        .iter()
        .find(|w| w["output_name"].as_str() == Some("HEADLESS-1"))
        .or_else(|| {
            outputs
                .iter()
                .find(|w| w["x"].as_i64() == Some(0) && w["y"].as_i64() == Some(0))
        })
        .or_else(|| outputs.first())
        .and_then(|w| w["output"].as_u64())
}

fn snapshot_focused_output(snap: &Value) -> Option<u64> {
    snap["world"]["focused_output"]
        .as_u64()
        .filter(|&id| id > 0)
}

/// Reset desktop, compositor overlays/marks, coordinator state, and output
/// focus cleanly to output 1 (`HEADLESS-1`) before a scenario starts so
/// scenarios within one SwayFX session never inherit another scenario's state.
#[allow(clippy::too_many_arguments)]
async fn reset_desktop(
    scenario_name: &str,
    reset_coordinator: bool,
    probe: &mut facts::Probe,
    reset_stop: &compositor::Stop,
    inject_tx: &mpsc::Sender<crate::wake::Utterance>,
    resetting: &std::sync::atomic::AtomicBool,
    traced: &mut mpsc::UnboundedReceiver<Trace>,
    spoken: &Spoken,
    here: &Path,
) {
    if reset_coordinator {
        while traced.try_recv().is_ok() {}
        let lines_before = spoken.0.lock().unwrap().len();
        let stop_started = now_ns();
        sleep(Duration::from_millis(2)).await;
        inject_utterance(inject_tx, "Ghost, stop.").await;
        let deadline = Instant::now() + Duration::from_millis(1200);
        let mut saw_stop = false;
        let mut saw_resumed = false;
        while Instant::now() < deadline {
            if let Ok(t) = traced.try_recv()
                && trace_belongs_to_step(&t, stop_started)
                && t.kind == "stop"
            {
                saw_stop = true;
                break;
            }
            if spoken.0.lock().unwrap()[lines_before..]
                .iter()
                .any(|(_, l)| l.contains("Back."))
            {
                saw_resumed = true;
                break;
            }
            sleep(Duration::from_millis(15)).await;
        }
        if saw_resumed && !saw_stop {
            let stop_started = now_ns();
            sleep(Duration::from_millis(2)).await;
            inject_utterance(inject_tx, "Ghost, stop.").await;
            let deadline = Instant::now() + Duration::from_millis(1200);
            while Instant::now() < deadline {
                if let Ok(t) = traced.try_recv()
                    && trace_belongs_to_step(&t, stop_started)
                    && t.kind == "stop"
                {
                    break;
                }
                sleep(Duration::from_millis(15)).await;
            }
        }
    }

    // Plain Stop signal (value 1 < SPOKEN_STOP): revokes seat input, cancels
    // pre-edit, and calls ghost_clear() + ghost_revoke_answers() without
    // showing a "Stopped" banner.
    let _ = reset_stop.signal();
    if !probe.close_all_windows().await {
        eprintln!("e2e warning: leftover windows remained before {scenario_name}");
    }

    let snap = probe.snapshot(&Value::Null);
    if let (Some(primary_id), Some(focused_id)) = (
        primary_output_from_snapshot(&snap),
        snapshot_focused_output(&snap),
    ) && focused_id != primary_id
    {
        eprintln!(
            "e2e reset: {scenario_name} found focused output {focused_id} != primary {primary_id}; resetting focus to output 1"
        );
        let mut helper = launch("calculator");
        let open_deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < open_deadline && probe.open_windows().is_empty() {
            sleep(Duration::from_millis(40)).await;
        }
        sleep(Duration::from_millis(150)).await;

        resetting.store(true, std::sync::atomic::Ordering::SeqCst);
        while traced.try_recv().is_ok() {}
        let move_started = now_ns();
        sleep(Duration::from_millis(2)).await;
        inject_utterance(inject_tx, "Move this to the other monitor.").await;
        let move_deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < move_deadline {
            if let Ok(t) = traced.try_recv()
                && trace_belongs_to_step(&t, move_started)
            {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        resetting.store(false, std::sync::atomic::Ordering::SeqCst);

        let _ = helper.kill();
        let _ = helper.wait();
        let _ = std::fs::remove_file(here.join("calculator.jsonl"));
        let _ = probe.close_all_windows().await;
        let _ = reset_stop.signal();

        let after_snap = probe.snapshot(&Value::Null);
        let after_focused = snapshot_focused_output(&after_snap);
        if after_focused == Some(primary_id) {
            eprintln!("e2e reset: focus restored to primary output {primary_id}");
        } else {
            eprintln!(
                "e2e warning: {scenario_name} focus reset ended on output {after_focused:?} (wanted {primary_id})"
            );
        }
    }

    while traced.try_recv().is_ok() {}
    super::desk::HEARD.lock().unwrap().clear();
}

/// One fixture app started in the session (`ghost-demo <kind>`).
fn launch(kind: &str) -> std::process::Child {
    Std::new("/usr/bin/python3")
        .args(["-IB", "ghost-demo", kind])
        .spawn()
        .expect("fixture")
}

fn events(kind: &str) -> Vec<Value> {
    std::fs::read_to_string(format!("{kind}.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

async fn until(what: &str, limit: Duration, test: impl Fn() -> bool) {
    let end = Instant::now() + limit;
    while !test() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        sleep(Duration::from_millis(20)).await;
    }
}

/// The session's own catalog: fixture apps by visible name only.
fn catalog() {
    let fixture = repo().join("tools/desktop-access/day/fixtures/desktop.py");
    std::fs::copy(&fixture, "ghost-demo").unwrap();
    let data = PathBuf::from(std::env::var("XDG_DATA_HOME").expect("--demo catalog"));
    let apps = data.join("applications");
    std::fs::create_dir_all(&apps).unwrap();
    let here = std::env::current_dir().unwrap();
    let exec = format!(
        "/usr/bin/python3 -IB {}/ghost-demo calculator",
        here.display()
    );
    std::fs::write(
        apps.join("calculator.desktop"),
        format!("[Desktop Entry]\nName=Calculator\nType=Application\nExec={exec}\n"),
    )
    .unwrap();
}

struct Request {
    /// Started before this request is said.
    app: Option<&'static str>,
    /// A known failure, reported with its reason instead of failing the run.
    known: Option<&'static str>,
    /// Whether this endpoint expects a seat trace (false while dictation is still open).
    expect_trace: bool,
    /// What is said.
    said: &'static str,
    /// Checked in the fixture's own log after the request.
    check: fn(&Trace) -> Result<(), String>,
}

/// The T3 stand-in's own log.
fn lab() -> Vec<Value> {
    std::fs::read_to_string("threads.jsonl")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn receipts() -> usize {
    lab().iter().filter(|e| e["kind"] == "receipt").count()
}

/// Electron on Wayland with text input v3, so the compositor's exact text
/// reaches the page. Generated local content only, so no sandbox.
fn threads() -> std::process::Child {
    let electron = PathBuf::from(std::env::var("GHOST_E2E_ELECTRON").unwrap());
    let here = std::env::current_dir().unwrap();
    Std::new(electron)
        .args([
            "--no-sandbox",
            "--ozone-platform=wayland",
            "--enable-wayland-ime",
            "--wayland-text-input-version=3",
        ])
        // The session's accessibility switch: Electron builds its tree only
        // when told (docs/benchmarks/2026-12-17-accessibility-evidence.md).
        .args(
            (std::env::var("GHOST_DESKTOP_ACCESSIBILITY").as_deref() == Ok("on"))
                .then_some("--force-renderer-accessibility"),
        )
        .arg(repo().join("tools/desktop-access/electron/main.js"))
        .env("LAB_PAGE", "threads.html")
        // Fully inside the 800 x 600 output: text goes only to a visible field.
        .env("LAB_WIDTH", "760")
        .env("LAB_HEIGHT", "540")
        .env("LAB_LOG", here.join("threads.jsonl"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("electron")
}

fn saves() -> usize {
    events("drafts").iter().filter(|e| e[0] == "save").count()
}

async fn inside() {
    let out =
        PathBuf::from(std::env::var("GHOST_E2E_OUT").unwrap_or_else(|_| "/tmp/ghost-e2e".into()));
    std::fs::create_dir_all(&out).unwrap();
    catalog();
    let tmp = tempfile::tempdir().unwrap();
    let d = crate::daemon::tests::daemon(tmp.path());

    let know_mode = std::env::var_os("GHOST_E2E_KNOW").is_some();
    let transcript_mode = transcript_mode_enabled() && !know_mode;
    let (inject_tx, mut rx) = mpsc::channel::<crate::wake::Utterance>(32);

    // Decide: Jev, live with the key this process was given, or fixture.
    let live = std::env::var("GHOST_E2E_JEV").as_deref() != Ok("fake")
        && std::env::var("TYPESAFE_API_KEY").is_ok_and(|k| !k.trim().is_empty());
    let base_jev: Arc<dyn Jev> = if live {
        let settings =
            crate::config::GhostdSettings::from_env(&std::env::vars().collect()).unwrap();
        Arc::new(Recording(
            crate::desktop::decide::client(Some(&settings.typesafe_api_key), None).unwrap(),
        ))
    } else {
        Arc::new(FixtureJev)
    };
    let resetting = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let jev: Arc<dyn Jev> = Arc::new(ResetBypassJev {
        inner: base_jev,
        resetting: resetting.clone(),
    });
    eprintln!(
        "e2e: Jev {}, speech {}",
        if live {
            "live (TypeSafe direct)"
        } else {
            "fixture"
        },
        if transcript_mode {
            "transcript (skip-audio)"
        } else {
            "real audio (Kokoro/WAV -> Parakeet)"
        }
    );
    let mut desk = Desk::new(Some(jev));
    let (traces, mut traced) = mpsc::unbounded_channel();
    desk.traces = Some(traces);
    if std::env::var_os("GHOST_E2E_DESKTOP_TRACE").is_some() {
        desk.trial = super::desk::trace::Recorder::start();
        eprintln!("e2e: desktop trace on");
    }

    // Act: the seat worker, attached to this session's descriptors.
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
    assert!(ghostd.exists(), "build ghostd first: {}", ghostd.display());
    let seat = compositor::adopted().unwrap();
    let [_, _, stop, _] = seat.0;
    let reset_stop = compositor::Stop::from_fd(stop.try_clone().expect("clone stop eventfd"));
    match facts::seat_renewal_fd() {
        Some(fd) => eprintln!("e2e: seat ABI 2 renewal fd {fd} present"),
        None => eprintln!("e2e: seat ABI 1 (no GHOST_SEAT_RENEWAL)"),
    }
    let store = ghost_core::store::Store::in_memory().unwrap();
    store.migrate_desktop_memory().unwrap();
    let store = Arc::new(store);
    let mut controls = Local {
        seat_stop: Some(compositor::Stop::from_fd(stop)),
        seat_command: Some(Arc::new(move || {
            let mut c = tokio::process::Command::new(&ghostd);
            c.args(["--desktop-worker", "--seat"]);
            c
        })),
        memory: Some(crate::desktop::memory::Memory::new(Some(store.clone()))),
        ..Default::default()
    };
    let mut spoken = Spoken::default();
    let mut mode = Mode::Navigation;

    // Speech: either direct transcript injection (`GHOST_E2E_TRANSCRIPT=1`),
    // or Kokoro/WAV audio played at 1x real time through Parakeet.
    let (utterance_driver, partials) = if transcript_mode {
        (
            UtteranceDriver::Transcript {
                tx: inject_tx.clone(),
            },
            None,
        )
    } else {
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
        let model: ghost_voice::stt::SharedRecognizer = Arc::new(Mutex::new(parakeet));
        let synth: ghost_voice::tts::SharedSynth = Arc::new(Mutex::new(
            ghost_infer::Kokoro::load(&voice.kokoro_paths()).expect("Kokoro"),
        ));
        let utterances = PathBuf::from(
            std::env::var("GHOST_E2E_UTTERANCES")
                .unwrap_or_else(|_| "/tmp/ghost-e2e-utterances".into()),
        );
        let speaker = ghost_voice::perf::audio::Voice::new(synth, &utterances);
        let (media, mouth, _ear) = ghost_voice::transport::scripted_media();
        let input = Arc::new(Mutex::new(Some(media.input)));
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
        let (mut wake_rx, wake_partials) = listener
            .commands_with_partials(PartialConfig::default())
            .expect("command stream");

        // The drawn note, state and pause (`know`): their own short plan.
        if know_mode {
            know::run(
                &d,
                &mut desk,
                &mut controls,
                &mut spoken,
                &mouth,
                &speaker,
                &mut wake_rx,
                wake_partials,
                &out,
            )
            .await;
            return;
        }

        let fwd_tx = inject_tx.clone();
        tokio::spawn(async move {
            while let Some(u) = wake_rx.recv().await {
                if fwd_tx.send(u).await.is_err() {
                    break;
                }
            }
        });
        (
            UtteranceDriver::Audio { speaker, mouth },
            Some(wake_partials),
        )
    };

    // The scenario feed (issue #259): the plan from score.py, each step
    // spoken and recorded for the scorer, in place of the fixed requests.
    if let Ok(plan) = std::env::var("GHOST_E2E_PLAN") {
        let plan: Vec<Value> =
            serde_json::from_str(&std::fs::read_to_string(&plan).unwrap()).unwrap();
        let record = out.join("steps.jsonl");
        let heard_by = spoken.clone();
        // The driver starts its first response deadline at playback.
        // Do not charge the initial connection and OCR warmup to it.
        let probe = facts::Probe::install(store.clone());
        desk.warm(&mut controls).await;
        let driver = scenarios(
            &plan,
            &utterance_driver,
            &inject_tx,
            &reset_stop,
            &resetting,
            &mut traced,
            &heard_by,
            &record,
            probe,
        );
        tokio::select! {
            biased;
            () = driver => {}
            _ = super::desk::listen(&d, &mut mode, &mut controls, &mut spoken, &mut rx, partials, &mut desk) => {
                panic!("the seat loop ended early");
            }
        }
        return;
    }

    let relay_delay = facts::RelayDelay::from_env();
    if relay_delay.active() {
        eprintln!(
            "e2e: slow-mode rig relay active (reply={}ms, frame={}ms, LIBGL_ALWAYS_SOFTWARE={})",
            relay_delay.reply.as_millis(),
            relay_delay.frame.as_millis(),
            std::env::var("LIBGL_ALWAYS_SOFTWARE").unwrap_or_default(),
        );
        facts::install_slow_relay(relay_delay);
    } else if std::env::var("GHOST_E2E_SLOW").as_deref() == Ok("1") {
        eprintln!(
            "e2e: slow-mode compositor latency active (reply={}ms, frame={}ms, LIBGL_ALWAYS_SOFTWARE={})",
            std::env::var("GHOST_LAB_REPLY_DELAY_MS").unwrap_or_default(),
            std::env::var("GHOST_LAB_FRAME_DELAY_MS").unwrap_or_default(),
            std::env::var("LIBGL_ALWAYS_SOFTWARE").unwrap_or_default(),
        );
    }

    // The apps, accessibility off (the launcher sets GTK_A11Y=none).
    let mut apps = vec![launch("drafts")];
    until("the drafts fixture", Duration::from_secs(10), || {
        events("drafts").iter().any(|e| e[0] == "paint")
    })
    .await;
    sleep(Duration::from_millis(500)).await;

    let clicks: usize = std::env::var("GHOST_E2E_CLICKS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20);
    let mut plan: Vec<Request> = Vec::new();
    for _ in 0..clicks {
        plan.push(Request {
            app: None,
            known: None,
            expect_trace: true,
            said: "Click Save draft.",
            check: |_| Ok(()),
        });
    }
    plan.push(Request {
        app: None,
        known: None,
        expect_trace: false,
        said: "Write this. I'm trying this by voice, smiley face.",
        check: |_| {
            let texts: Vec<_> = events("drafts")
                .into_iter()
                .filter(|e| e[0] == "text")
                .collect();
            if texts.is_empty() {
                Ok(())
            } else {
                Err(format!("early insert before stop dictating: {texts:?}"))
            }
        },
    });
    plan.push(Request {
        app: None,
        known: None,
        expect_trace: true,
        said: "Ghost, stop dictating.",
        check: |_| {
            let last = events("drafts").into_iter().rev().find(|e| e[0] == "text");
            match last.as_ref().and_then(|e| e[1].as_str()) {
                Some("I'm trying this by voice 🙂") => Ok(()),
                other => Err(format!("field holds {other:?}")),
            }
        },
    });
    plan.push(Request {
        app: None,
        known: None,
        expect_trace: true,
        said: "Tile this to the left half of the screen.",
        check: |_| {
            let last = events("drafts").into_iter().rev().find(|e| e[0] == "paint");
            match last.as_ref().map(|e| (e[1].as_i64(), e[2].as_i64())) {
                // The left half of the 800-wide output, less Dracula's
                // 2 px border on each side when the theme draws one.
                Some((Some(396..=400), Some(_))) => Ok(()),
                other => Err(format!("last paint {other:?}")),
            }
        },
    });
    plan.push(Request {
        app: None,
        known: None,
        expect_trace: true,
        said: "Move this to the other monitor.",
        // The compositor's scene: the window's output changed (the worker
        // read it on a fresh export). GTK keeps reporting scale 1 here.
        check: |t| match t.outcome {
            Some(crate::desktop::seat::Outcome::Verified) => Ok(()),
            other => Err(format!("scene shows {other:?}")),
        },
    });
    plan.push(Request {
        app: Some("chat"),
        known: None,
        expect_trace: true,
        said: "Find all the comments that mention ghost.",
        check: |t| {
            if t.count == 2 {
                Ok(())
            } else {
                Err(format!("{} marked", t.count))
            }
        },
    });
    plan.push(Request {
        app: None,
        known: None,
        expect_trace: true,
        said: "Open the calculator.",
        check: |_| {
            let log = events("calculator");
            eprintln!(
                "e2e calculator paints: {:?}",
                log.iter()
                    .filter(|e| e[0] == "paint")
                    .take(2)
                    .collect::<Vec<_>>()
            );
            if log.iter().any(|e| e[0] == "open") {
                Ok(())
            } else {
                Err("no calculator opened".into())
            }
        },
    });

    // Seventh: T3's stand-in (issue 258). Dictation buffered across endpoints
    // until "Ghost, stop dictating.", one explicit send, the sidebar, a thread by name.
    if std::env::var_os("GHOST_E2E_ELECTRON").is_some() {
        plan.push(Request {
            app: Some("threads"),
            known: None,
            expect_trace: false,
            said: "Write this down for me. Ghost types every word I say.",
            check: |_| {
                let bad: Vec<_> = lab()
                    .into_iter()
                    .filter(|e| matches!(e["kind"].as_str(), Some("text" | "send")))
                    .collect();
                if bad.is_empty() {
                    Ok(())
                } else {
                    Err(format!("early input while dictating: {bad:?}"))
                }
            },
        });
        plan.push(Request {
            app: None,
            known: None,
            expect_trace: false,
            said: "Then I send it.",
            check: |_| {
                let bad: Vec<_> = lab()
                    .into_iter()
                    .filter(|e| matches!(e["kind"].as_str(), Some("text" | "send" | "sidebar")))
                    .collect();
                if bad.is_empty() {
                    Ok(())
                } else {
                    Err(format!("dictated sentence acted on early: {bad:?}"))
                }
            },
        });
        plan.push(Request {
            app: None,
            known: None,
            expect_trace: true,
            said: "Ghost, stop dictating.",
            check: |_| {
                let texts: Vec<_> = lab().into_iter().filter(|e| e["kind"] == "text").collect();
                if texts.len() != 1 {
                    return Err(format!("expected 1 insert, saw {}", texts.len()));
                }
                let text = texts[0]["text"].as_str().unwrap_or_default();
                if text != DICTATION_EXPECTED_TEXT {
                    return Err(format!("message box holds {text:?}"));
                }
                if text.contains('\n') {
                    return Err("a line break reached the message box".into());
                }
                if lab().iter().any(|e| e["kind"] == "send") {
                    return Err("sent before explicit Send it".into());
                }
                Ok(())
            },
        });
        plan.push(Request {
            app: None,
            known: None,
            expect_trace: true,
            said: "Send it.",
            check: |_| match receipts() {
                1 => Ok(()),
                n => Err(format!("{n} receipts")),
            },
        });
        plan.push(Request {
            app: None,
            // Known failure: the stand-in's sidebar toggle is found only when
            // the map's shape finder sees it as a filled control, and a text
            // line alone is not yet a click target with its own ticket.
            known: Some("needs text lines as revalidated click targets"),
            expect_trace: true,
            said: "Open the sidebar.",
            check: |_| {
                let open = lab()
                    .iter()
                    .rev()
                    .find(|e| e["kind"] == "sidebar")
                    .map(|e| e["open"] == true);
                if open == Some(true) {
                    Ok(())
                } else {
                    Err(format!("sidebar {open:?}"))
                }
            },
        });
        plan.push(Request {
            app: None,
            // Known failure: depends on the sidebar opening, and the thread's
            // name is a list item rather than a filled control.
            known: Some("needs the sidebar and list items as click targets"),
            expect_trace: true,
            said: "Switch to the thread about release notes.",
            check: |_| {
                let name = lab().into_iter().rev().find(|e| e["kind"] == "switch");
                match name.as_ref().and_then(|e| e["name"].as_str()) {
                    Some("Release notes") => Ok(()),
                    other => Err(format!("switched to {other:?}")),
                }
            },
        });
    }

    let mut results: Vec<(String, Trace, u64, Result<(), String>)> = Vec::new();
    let mut known: Vec<String> = Vec::new();
    let driver = async {
        for (i, request) in plan.iter().enumerate() {
            match request.app {
                Some("chat") => {
                    // The chat fixture comes up on the focused output.
                    apps.push(launch("chat"));
                    until("the chat fixture", Duration::from_secs(10), || {
                        events("chat").iter().any(|e| e[0] == "paint")
                    })
                    .await;
                    sleep(Duration::from_millis(600)).await;
                }
                Some("threads") => {
                    apps.push(threads());
                    until("the T3 stand-in", Duration::from_secs(20), || {
                        lab().iter().any(|e| e["kind"] == "ready")
                    })
                    .await;
                    sleep(Duration::from_millis(1200)).await;
                }
                _ => {}
            }
            let saves_before = saves();
            let (step_started_ns, last_syllable) = match &utterance_driver {
                UtteranceDriver::Audio { speaker, mouth } => {
                    let pcm = speaker.render(request.said).expect("Kokoro");
                    let pcm = trim(&pcm.pcm);
                    // A quiet lead-in, as a person draws breath; then the request.
                    let mut audio = vec![0i16; 16_000 / 2];
                    audio.extend_from_slice(&pcm);
                    let started = now_ns();
                    let played = mouth.say(&audio);
                    played.await.ok();
                    (started, now_ns())
                }
                UtteranceDriver::Transcript { tx } => {
                    let started = now_ns();
                    sleep(Duration::from_millis(2)).await;
                    inject_utterance(tx, request.said).await;
                    (started, now_ns())
                }
            };
            let wait = if request.expect_trace {
                Duration::from_secs(15)
            } else if utterance_driver.is_transcript() {
                Duration::from_millis(500)
            } else {
                Duration::from_millis(2500)
            };
            let drain = if utterance_driver.is_transcript() {
                Duration::from_millis(250)
            } else {
                Duration::from_millis(1500)
            };
            let (collected, late) =
                collect_step_trace(&mut traced, step_started_ns, wait, drain).await;
            attribute_late_traces(&mut results, &late);
            let mut trace = match collected {
                Some(t) => t,
                None if !request.expect_trace => Trace::default(),
                None => {
                    results.push((
                        request.said.into(),
                        Trace::default(),
                        last_syllable,
                        Err("no trace".into()),
                    ));
                    continue;
                }
            };
            // A held click is settled by voice: the operator says yes.
            let mut last_syllable = last_syllable;
            if trace.said.contains("Say yes") {
                let yes_started_ns = match &utterance_driver {
                    UtteranceDriver::Audio { speaker, mouth } => {
                        let yes = speaker.render("Yes.").expect("Kokoro");
                        let mut audio = vec![0i16; 16_000 / 2];
                        audio.extend_from_slice(&trim(&yes.pcm));
                        let started = now_ns();
                        mouth.say(&audio).await.ok();
                        last_syllable = now_ns();
                        started
                    }
                    UtteranceDriver::Transcript { tx } => {
                        let started = now_ns();
                        sleep(Duration::from_millis(2)).await;
                        inject_utterance(tx, "Yes.").await;
                        last_syllable = now_ns();
                        started
                    }
                };
                let (yes_trace, yes_late) = collect_step_trace(
                    &mut traced,
                    yes_started_ns,
                    Duration::from_secs(10),
                    Duration::from_millis(350),
                )
                .await;
                if !yes_late.is_empty() {
                    trace.bubbles += yes_late.iter().map(|t| t.bubbles).sum::<u32>();
                }
                if let Some(t) = yes_trace {
                    trace = Trace {
                        said: format!("{} (after yes)", t.said),
                        ..t
                    };
                }
            }
            sleep(Duration::from_millis(250)).await;
            let mut checked = (request.check)(&trace);
            if request.said.starts_with("Click") && checked.is_ok() {
                let after = saves();
                if after != saves_before + 1 {
                    checked = Err(format!("{} saves for one click", after - saves_before));
                }
            }
            eprintln!(
                "e2e {i:>2} {:<48} {:?} effect={:?} said={:?} {} jev={:?}",
                request.said,
                trace.outcome,
                trace.effect,
                trace.said,
                if checked.is_ok() { "ok" } else { "FAILED" },
                trace.jev,
            );
            let checked = match (checked, request.known) {
                (Err(e), Some(why)) => {
                    known.push(format!("{}: {e} ({why})", request.said));
                    Ok(())
                }
                (other, _) => other,
            };
            results.push((request.said.into(), trace, last_syllable, checked));
            // Let Ghost's reply finish before the next request.
            sleep(Duration::from_millis(400)).await;
        }
    };
    tokio::select! {
        biased;
        () = driver => {}
        _ = super::desk::listen(&d, &mut mode, &mut controls, &mut spoken, &mut rx, partials, &mut desk) => {
            panic!("the seat loop ended early");
        }
    }
    // Nothing sent twice, and text entry never pressed Enter.
    if std::env::var_os("GHOST_E2E_ELECTRON").is_some() {
        let log = lab();
        let sends = log.iter().filter(|e| e["kind"] == "send").count();
        let enter = log.iter().any(|e| {
            e["key"] == "Enter"
                || matches!(
                    e["type"].as_str(),
                    Some("insertParagraph" | "insertLineBreak")
                )
        });
        let duplicate = log.iter().any(|e| e["duplicate"] == true);
        let audit = if sends == 1 && receipts() == 1 && !enter && !duplicate {
            Ok(())
        } else {
            Err(format!(
                "{sends} sends, {} receipts, enter={enter}, duplicate={duplicate}",
                receipts()
            ))
        };
        results.push((
            "T3 stand-in: one send, no Enter".into(),
            Trace::default(),
            0,
            audit,
        ));
    }
    for mut app in apps {
        let _ = app.kill();
        let _ = app.wait();
    }
    let mut report = report(&results);
    if !known.is_empty() {
        report.push_str("\nKnown failures (expected, not counted):\n\n");
        for k in &known {
            report.push_str(&format!("- {k}\n"));
        }
    }
    std::fs::write(out.join("timings.md"), &report).unwrap();
    eprintln!("{report}");
    let failed: Vec<String> = results
        .iter()
        .filter_map(|(said, _, _, r)| r.as_ref().err().map(|e| format!("{said}: {e}")))
        .collect();
    assert!(failed.is_empty(), "failed requests:\n{}", failed.join("\n"));
}

/// True when `trace` belongs to an utterance that started at or after
/// `step_started_ns`. Coordinator traces record `endpoint_ns` (VAD stop) and
/// `final_ns` (recognizer final) on the same monotonic clock as `now_ns()`, so
/// any trace whose timestamps precede `step_started_ns` is a late trace from an
/// earlier step and must never be attributed to the current step.
fn trace_belongs_to_step(trace: &Trace, step_started_ns: u64) -> bool {
    if step_started_ns == 0 {
        return true;
    }
    if trace.endpoint_ns != 0 {
        return trace.endpoint_ns >= step_started_ns;
    }
    if trace.final_ns != 0 {
        return trace.final_ns >= step_started_ns;
    }
    true
}

/// Attribute any late traces from the preceding utterance back to that step's
/// entry in `results`, never to the current step.
fn attribute_late_traces(results: &mut [(String, Trace, u64, Result<(), String>)], late: &[Trace]) {
    if late.is_empty() {
        return;
    }
    for t in late {
        eprintln!(
            "e2e late trace attributed back to previous step: kind={} outcome={:?} endpoint_ns={}",
            t.kind, t.outcome, t.endpoint_ns
        );
    }
    if let Some((_, prev, _, _)) = results.last_mut() {
        for t in late {
            prev.bubbles += t.bubbles;
            if prev.outcome.is_none() && t.outcome.is_some() {
                let bubbles = prev.bubbles;
                *prev = Trace {
                    bubbles,
                    ..t.clone()
                };
            }
        }
    }
}

/// Collect the trace(s) belonging to one fixed-request step (bound to
/// `step_started_ns`), keeping any late traces from the previous utterance
/// separate so they are attributed back and never scored on this step.
async fn collect_step_trace(
    traced: &mut mpsc::UnboundedReceiver<Trace>,
    step_started_ns: u64,
    wait: Duration,
    drain: Duration,
) -> (Option<Trace>, Vec<Trace>) {
    let deadline = Instant::now() + wait;
    let mut late = Vec::new();
    let mut trace = loop {
        let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
            return (None, late);
        };
        if rem.is_zero() {
            return (None, late);
        }
        match timeout(rem, traced.recv()).await {
            Ok(Some(t)) if trace_belongs_to_step(&t, step_started_ns) => break t,
            Ok(Some(stale)) => late.push(stale),
            _ => return (None, late),
        }
    };
    // A dictation is typed in pieces, one per sentence the recognizer closes;
    // drain follow-up pieces belonging to this step until quiet for `drain`.
    while let Ok(Some(more)) = timeout(drain, traced.recv()).await {
        if !trace_belongs_to_step(&more, step_started_ns) {
            late.push(more);
            continue;
        }
        let bubbles = trace.bubbles + more.bubbles;
        trace = Trace { bubbles, ..more };
    }
    (Some(trace), late)
}

/// Count sentence-like segments in a spoken prompt so multi-sentence utterances
/// (e.g. a dictation trigger followed by a dictated sentence) wait for all
/// recognizer endpoints rather than returning after the first wordless trace.
fn expected_sentence_endpoints(said: &str) -> usize {
    said.split(['.', '?', '!'])
        .filter(|seg| seg.chars().any(|c| c.is_alphanumeric()))
        .count()
        .max(1)
}

/// Wait for one utterance's traces and/or spoken reply after playback.
///
/// Traces whose recognizer timestamps precede `step_started_ns` belong to the
/// previous utterance and are kept separate (returned in the third tuple item)
/// so they never trigger early completion or score on this step.
/// Once every expected recognizer endpoint has arrived, any trace belonging to
/// this step completes promptly after `TRACE_SETTLE`; while more endpoints from
/// the step's audio are still expected, wait up to `ENDPOINT_SETTLE` of quiet
/// after the last audio/event so trailing endpoints are captured in `HEARD`.
async fn wait_for_utterance<F: Fn() -> usize>(
    traced: &mut mpsc::UnboundedReceiver<Trace>,
    spoken: &Spoken,
    lines_before: usize,
    step_started_ns: u64,
    expected_endpoints: usize,
    heard_count: F,
) -> (Vec<Trace>, Vec<String>, Vec<Trace>) {
    wait_for_utterance_with(
        traced,
        spoken,
        lines_before,
        step_started_ns,
        expected_endpoints,
        heard_count,
        UtteranceTimeouts::audio(),
    )
    .await
}

async fn wait_for_utterance_with<F: Fn() -> usize>(
    traced: &mut mpsc::UnboundedReceiver<Trace>,
    spoken: &Spoken,
    lines_before: usize,
    step_started_ns: u64,
    expected_endpoints: usize,
    heard_count: F,
    timeouts: UtteranceTimeouts,
) -> (Vec<Trace>, Vec<String>, Vec<Trace>) {
    let mut traces = Vec::new();
    let mut late = Vec::new();
    let quiet = |n: usize| spoken.0.lock().unwrap().len() == n;
    let start = Instant::now();
    let mut seen = lines_before + heard_count();
    let mut since = Instant::now();
    loop {
        if let Ok(t) = traced.try_recv() {
            if trace_belongs_to_step(&t, step_started_ns) {
                traces.push(t);
                since = Instant::now();
            } else {
                late.push(t);
            }
            continue;
        }
        // Ghost speaking, or the recognizer closing another segment of the
        // same request (a pause splits it), keeps the step open.
        let heard_now = heard_count();
        let now = spoken.0.lock().unwrap().len() + heard_now;
        if now != seen {
            seen = now;
            since = Instant::now();
        }
        let has_trace = !traces.is_empty();
        let has_speech = !quiet(lines_before);
        let trace_settle = if heard_now < expected_endpoints {
            timeouts.endpoint_settle
        } else {
            timeouts.trace_settle
        };
        if (has_trace && since.elapsed() >= trace_settle)
            || (!has_trace && has_speech && since.elapsed() >= timeouts.spoken_settle)
            || (!has_trace
                && !has_speech
                && now == lines_before
                && start.elapsed() > timeouts.quiet_timeout)
            || start.elapsed() > timeouts.max_wait
        {
            break;
        }
        sleep(Duration::from_millis(20)).await;
    }
    let lines: Vec<String> = spoken.0.lock().unwrap()[lines_before..]
        .iter()
        .map(|(_, l)| l.clone())
        .collect();
    (traces, lines, late)
}

/// One utterance, played as the proof plays requests (or injected directly in
/// `--transcript` skip-audio mode), and what followed it: the traces of seat
/// work and every line Ghost said (and whether it was actually spoken aloud).
/// When `recorded_wav` is provided (`GHOST_E2E_AUDIO_DIR`), the human recording
/// is loaded and played through the exact same Parakeet recognition stage
/// instead of Kokoro synthetic speech.
async fn utter(
    said: &str,
    recorded_wav: Option<&Path>,
    driver: &UtteranceDriver,
    traced: &mut mpsc::UnboundedReceiver<Trace>,
    spoken: &Spoken,
) -> Value {
    let lines_before = spoken.0.lock().unwrap().len();
    super::desk::HEARD.lock().unwrap().clear();
    let (step_started_ns, last, expected_endpoints, timeouts, audio_source, audio_file) =
        match driver {
            UtteranceDriver::Transcript { tx } => {
                let started = now_ns();
                sleep(Duration::from_millis(2)).await;
                inject_utterance(tx, said).await;
                let last = now_ns();
                (
                    started,
                    last,
                    1usize,
                    UtteranceTimeouts::transcript(),
                    "transcript",
                    None,
                )
            }
            UtteranceDriver::Audio { speaker, mouth } => {
                let (raw_pcm, audio_source, audio_file) = if let Some(wav_path) = recorded_wav {
                    let samples = facts::load_wav_pcm_16k(wav_path)
                        .unwrap_or_else(|e| panic!("failed to load recorded speech WAV: {e}"));
                    (samples, "recorded", Some(wav_path.display().to_string()))
                } else {
                    let pcm = speaker.render(said).expect("Kokoro");
                    (pcm.pcm, "synthetic", None)
                };
                let mut audio = vec![0i16; 16_000 / 2];
                audio.extend_from_slice(&trim(&raw_pcm));
                let started = now_ns();
                mouth.say(&audio).await.ok();
                let last = now_ns();
                // Trailing silence is trimmed from `audio`, so any endpoint already present
                // in `HEARD` when playback ends came from an earlier mid-utterance pause;
                // at least one more endpoint is still due for the audio that just finished.
                let heard_during_playback = super::desk::HEARD.lock().unwrap().len();
                let expected_endpoints = expected_sentence_endpoints(said)
                    .max(heard_during_playback + usize::from(heard_during_playback > 0));
                (
                    started,
                    last,
                    expected_endpoints,
                    UtteranceTimeouts::audio(),
                    audio_source,
                    audio_file,
                )
            }
        };
    let (traces, lines, late) = wait_for_utterance_with(
        traced,
        spoken,
        lines_before,
        step_started_ns,
        expected_endpoints,
        || super::desk::HEARD.lock().unwrap().len(),
        timeouts,
    )
    .await;
    for t in &late {
        eprintln!(
            "e2e late trace from previous step ignored on {said:?}: kind={} outcome={:?} endpoint_ns={}",
            t.kind, t.outcome, t.endpoint_ns
        );
    }
    let trace_said: Vec<String> = traces
        .iter()
        .filter(|t| !t.said.is_empty())
        .map(|t| t.said.clone())
        .collect();
    let actually_spoken = !lines.is_empty();
    json!({
        "said": said,
        "heard": super::desk::HEARD.lock().unwrap().clone(),
        "audio_source": audio_source,
        "audio_file": audio_file,
        "last_syllable_ns": last,
        "spoken": lines,
        "actually_spoken": actually_spoken,
        "trace_said": trace_said,
        "traces": traces.iter().map(utterance_trace).collect::<Vec<_>>(),
        "late_traces": late.iter().map(utterance_trace).collect::<Vec<_>>(),
    })
}

fn utterance_trace(t: &Trace) -> Value {
    json!({
            "kind": t.kind,
            "outcome": t.outcome.map(|o| format!("{o:?}")),
            "effect": t.effect,
            "field_source": t.field_source,
            "proof": t.proof,
            "count": t.count,
            "said": t.said,
            "endpoint_ns": t.endpoint_ns,
            "final_ns": t.final_ns,
            "understand_ns":t.understand_ns,
            "questions":t.questions,
            "evidence_ns": t.view_ns.max(t.evidence_ns),
            "permit_ns": t.permit_ns,
            "motion_ns": t.motion_ns,
            "input_ns": t.input_ns,
            "verified_ns": t.verified_ns,
            "feedback_ns": t.feedback_ns,
            "jev": t.jev,
    })
}

#[test]
fn utterance_record_preserves_field_source_and_model_proof() {
    use crate::desktop::{evidence::model::ModelProof, vision::field::FieldSource};
    let t = Trace {
        field_source: Some(FieldSource::Pixels),
        proof: Some(ModelProof::FieldFocused),
        ..Default::default()
    };
    let row = utterance_trace(&t);
    assert_eq!(row["field_source"], "Pixels");
    assert_eq!(row["proof"], "FieldFocused");
}

/// The newest plain-view frame per output the worker wrote
/// (GHOST_SEAT_DEBUG_FRAMES), for the ledger's picture of a failure.
fn newest_frames() -> Vec<String> {
    let Some(dir) = std::env::var_os("GHOST_SEAT_DEBUG_FRAMES") else {
        return vec![];
    };
    let mut newest: BTreeMap<String, (std::time::SystemTime, PathBuf)> = BTreeMap::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(output) = name.strip_suffix(".png").and_then(|n| n.rsplit('-').next()) else {
            continue;
        };
        // Whole-output frames end in the output's number; crops and other
        // debug pictures end in a timestamp and are not a view of the screen.
        if output.len() > 3 || !output.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(at) = entry.metadata().and_then(|m| m.modified()) else {
            continue;
        };
        if newest.get(output).is_none_or(|(t, _)| *t < at) {
            newest.insert(output.to_owned(), (at, entry.path()));
        }
    }
    newest
        .into_values()
        .map(|(_, p)| p.display().to_string())
        .collect()
}

fn state(path: &Path) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

fn state_has_active_preedit(st: &Value) -> bool {
    for key in ["notes_preedit", "t3_preedit_text", "live_preedit"] {
        if st[key].as_str().is_some_and(|s| !s.is_empty()) {
            return true;
        }
    }
    false
}

/// Decide when a live-text/dictation step has given enough room for the commit
/// to land (LIVE TEXT measured 2.2 s median, 3.4 s p90 spoken-to-committed).
/// Never finishes while pre-edit text is still actively composing unless the
/// hard ceiling (`commit_wait_ms + 1500`) has elapsed.
fn live_text_commit_ready(
    has_changed: bool,
    preedit_active: bool,
    elapsed_ms: u64,
    quiet_ms: u64,
    commit_wait_ms: u64,
) -> bool {
    if commit_wait_ms == 0 {
        return true;
    }
    let hard_cap = commit_wait_ms.saturating_add(1500);
    if elapsed_ms >= hard_cap {
        return true;
    }
    if preedit_active {
        return false;
    }
    if has_changed && elapsed_ms >= 1200 && quiet_ms >= 1000 {
        return true;
    }
    elapsed_ms >= commit_wait_ms && quiet_ms >= 800
}

/// Each scenario of the plan: its real fixture app started with a log and
/// a state file, each step spoken, and one record per step appended to
/// `record` for tools/desktop-access/e2e/score.py, which judges it. A step's
/// `recover` is spoken only when score.py says the outcome did not hold.
/// A disturbance belongs to the starting state only after the fixture
/// acknowledges the command. Neither state nor probe reaches the coordinator.
#[allow(clippy::too_many_arguments)]
async fn scenarios(
    plan: &[Value],
    driver: &UtteranceDriver,
    inject_tx: &mpsc::Sender<crate::wake::Utterance>,
    reset_stop: &compositor::Stop,
    resetting: &std::sync::atomic::AtomicBool,
    traced: &mut mpsc::UnboundedReceiver<Trace>,
    spoken: &Spoken,
    record: &Path,
    mut probe: facts::Probe,
) {
    use std::io::Write as _;
    let here = std::env::current_dir().unwrap();
    let score = repo().join("tools/desktop-access/e2e/score.py");
    let real_apps = repo().join("tools/desktop-access/e2e/real_apps.py");
    let prefix_arg = std::env::var("GHOST_E2E_PREFIX").ok();
    let audio_dir = std::env::var("GHOST_E2E_AUDIO_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    let audio_required = std::env::var("GHOST_E2E_AUDIO_REQUIRED")
        .ok()
        .is_some_and(|v| matches!(v.as_str(), "1" | "true" | "TRUE" | "yes"));
    let accessibility_arm = match std::env::var("GHOST_DESKTOP_ACCESSIBILITY")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "on" | "1" | "true" | "yes" => "on",
        _ => "off",
    };
    let transcript_mode = driver.is_transcript();
    for (scenario_idx, scenario) in plan.iter().enumerate() {
        let name = scenario["name"].as_str().unwrap_or_default().to_owned();
        let is_real_app = scenario["real_app"].as_bool().unwrap_or(false);
        reset_desktop(
            &name,
            scenario_idx > 0,
            &mut probe,
            reset_stop,
            inject_tx,
            resetting,
            traced,
            spoken,
            &here,
        )
        .await;
        let start_windows = probe.open_windows();
        let start_open_windows = start_windows.len();
        let start_open_window_titles: Vec<String> = start_windows
            .iter()
            .map(|(_, app_id, title)| format!("{app_id}: {title}"))
            .collect();
        if start_open_windows > 0 {
            eprintln!(
                "e2e warning: {name} started with {start_open_windows} leftover window(s): {:?}",
                start_open_window_titles
            );
        }
        let log = here.join(format!("{name}.jsonl"));
        let state_file = here.join(format!("{name}.state.json"));
        let ctrl = here.join(format!("{name}.ctrl.jsonl"));
        let baseline = here.join(format!("{name}.before.json"));
        let real_work = here.join(format!("real-home-{name}"));
        let mut ping = 0;
        let mut app = None;
        let launch_on_demand = scenario["launch_on_demand"].as_bool().unwrap_or(false);
        if is_real_app {
            let scen_file = repo().join(scenario["file"].as_str().unwrap_or_default());
            let mut chk = Std::new("/usr/bin/python3");
            chk.arg("-IB").arg(&real_apps).arg("check").arg(&scen_file);
            if let Some(p) = &prefix_arg {
                chk.arg("--prefix").arg(p);
            }
            let avail: Value = chk
                .output()
                .ok()
                .and_then(|o| serde_json::from_slice(&o.stdout).ok())
                .unwrap_or_else(|| json!({"available": false, "missing": ["check failed"]}));
            if !avail["available"].as_bool().unwrap_or(false) {
                eprintln!(
                    "e2e scenario {name}: SKIPPED (missing {:?}; package: {})",
                    avail["missing"],
                    avail["requires_packages"].as_str().unwrap_or_default()
                );
                let mut f = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(record)
                    .unwrap();
                writeln!(
                    f,
                    "{}",
                    json!({
                        "scenario": name,
                        "skipped": true,
                        "accessibility": accessibility_arm,
                        "missing": avail["missing"],
                        "requires_packages": avail["requires_packages"],
                    })
                )
                .unwrap();
                continue;
            }
            let catalog_dir = PathBuf::from(
                std::env::var("XDG_DATA_HOME").unwrap_or_else(|_| here.display().to_string()),
            )
            .join("applications");
            let mut prep = Std::new("/usr/bin/python3");
            prep.arg("-IB")
                .arg(&real_apps)
                .arg("prepare")
                .arg(&scen_file)
                .arg(&real_work)
                .arg("--catalog")
                .arg(&catalog_dir);
            if let Some(p) = &prefix_arg {
                prep.arg("--prefix").arg(p);
            }
            let status = prep.status().expect("real_apps prepare");
            assert!(status.success(), "real_apps prepare failed for {name}");
            let _ = Std::new("/usr/bin/python3")
                .args(["-IB"])
                .arg(&real_apps)
                .arg("observe")
                .arg(&real_work)
                .arg("--out")
                .arg(&state_file)
                .status();
        } else if let Some(fixture) = scenario["fixture_app"].as_str() {
            let args: Vec<String> = scenario["fixture_args"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| a.as_str().map(str::to_owned))
                .collect();
            if launch_on_demand {
                if let Some(desktop_name) = scenario["desktop_name"].as_str()
                    && let Ok(data) = std::env::var("XDG_DATA_HOME")
                {
                    let apps = PathBuf::from(data).join("applications");
                    let _ = std::fs::create_dir_all(&apps);
                    let mut cmd = vec![
                        "/usr/bin/python3".to_owned(),
                        "-IB".to_owned(),
                        repo().join(fixture).display().to_string(),
                    ];
                    cmd.extend(args);
                    cmd.extend([
                        "--log".to_owned(),
                        log.display().to_string(),
                        "--state-out".to_owned(),
                        state_file.display().to_string(),
                        "--control".to_owned(),
                        ctrl.display().to_string(),
                    ]);
                    let slug = desktop_name.to_lowercase().replace(' ', "-");
                    let _ = std::fs::write(
                        apps.join(format!("{slug}.desktop")),
                        format!(
                            "[Desktop Entry]\nName={desktop_name}\nType=Application\nStartupWMClass={slug}\nExec={}\n",
                            cmd.join(" ")
                        ),
                    );
                }
            } else {
                app = Std::new("/usr/bin/python3")
                    .arg("-IB")
                    .arg(repo().join(fixture))
                    .args(&args)
                    .arg("--log")
                    .arg(&log)
                    .arg("--state-out")
                    .arg(&state_file)
                    .arg("--control")
                    .arg(&ctrl)
                    .stdout(std::process::Stdio::null())
                    .spawn()
                    .ok();
                let end = Instant::now() + Duration::from_secs(15);
                while Instant::now() < end
                    && !std::fs::read_to_string(&log).is_ok_and(|l| l.contains("\"ready\""))
                {
                    sleep(Duration::from_millis(50)).await;
                }
                sleep(Duration::from_millis(800)).await;
            }
        }
        eprintln!("e2e scenario {name}");
        for step in scenario["steps"].as_array().into_iter().flatten() {
            let mut applied = false;
            if let Some(event) = step["event"].as_str() {
                ping += 1;
                applied = facts::event(&ctrl, &log, ping, event, &step["event_args"]).await;
                sleep(Duration::from_millis(150)).await;
            }
            if is_real_app {
                let _ = Std::new("/usr/bin/python3")
                    .args(["-IB"])
                    .arg(&real_apps)
                    .arg("observe")
                    .arg(&real_work)
                    .arg("--out")
                    .arg(&state_file)
                    .status();
            }
            let starting = state(&state_file);
            std::fs::write(&baseline, starting.to_string()).unwrap();
            let mut before = probe.snapshot(&starting);
            before["state"] = starting;
            let says: Vec<&str> = step["say"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str())
                .collect();
            let mut attempts = Vec::new();
            for list in [says.clone(), vec![]] {
                let list = if attempts.is_empty() {
                    list
                } else {
                    let recover: Vec<&str> = step["recover"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.as_str())
                        .collect();
                    if recover.is_empty() {
                        break;
                    }
                    // Only when the first attempt's outcome did not hold.
                    let spoken_so_far = attempts
                        .last()
                        .map(|a: &Value| {
                            let mut parts: Vec<String> = a["spoken"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|v| v.as_str().map(str::to_owned))
                                .collect();
                            for t in a["trace_said"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|v| v.as_str())
                            {
                                if !t.is_empty() && !parts.iter().any(|p| p == t) {
                                    parts.push(t.to_owned());
                                }
                            }
                            parts.join(" ")
                        })
                        .unwrap_or_default();
                    let held = Std::new("/usr/bin/python3")
                        .arg("-IB")
                        .arg(&score)
                        .arg("holds")
                        .arg(repo().join(scenario["file"].as_str().unwrap_or_default()))
                        .arg(step["index"].to_string())
                        .arg(&state_file)
                        .arg(spoken_so_far)
                        .arg("--before")
                        .arg(&baseline)
                        .status()
                        .is_ok_and(|s| s.success());
                    if held {
                        break;
                    }
                    recover
                };
                let is_recover = !attempts.is_empty();
                let step_idx = step["index"].as_u64().unwrap_or(0) as usize;
                let observe_wait_ms = step["observe_wait_ms"].as_u64().unwrap_or(0);
                let observe_watch_keys: Vec<String> = step["observe_watch_keys"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect();
                let paint_wait_ms = step["paint_wait_ms"].as_u64().unwrap_or(0);
                let before_paint_hash = if paint_wait_ms > 0 {
                    probe.capture_content_hash()
                } else {
                    None
                };
                let mut said = Vec::new();
                let mut heard = Vec::new();
                let mut lines = Vec::new();
                let mut trace_said = Vec::new();
                let mut traces = Vec::new();
                let mut late_traces = Vec::new();
                let mut audio_sources = Vec::new();
                let mut audio_files = Vec::new();
                let mut last = 0;
                probe.begin_step();
                for (utt_idx, words) in list.iter().enumerate() {
                    let recorded = if transcript_mode {
                        None
                    } else {
                        audio_dir.as_deref().and_then(|dir| {
                            facts::resolve_recorded_wav(
                                dir, &name, step_idx, is_recover, utt_idx, words,
                            )
                        })
                    };
                    if !transcript_mode
                        && audio_required
                        && audio_dir.is_some()
                        && recorded.is_none()
                    {
                        panic!(
                            "GHOST_E2E_AUDIO_REQUIRED=1 but missing recorded WAV for {name} step {step_idx} utterance {} ({words:?})",
                            utt_idx + 1
                        );
                    }
                    let u = utter(words, recorded.as_deref(), driver, traced, spoken).await;
                    said.push(words.to_string());
                    heard.extend(u["heard"].as_array().cloned().unwrap_or_default());
                    lines.extend(u["spoken"].as_array().cloned().unwrap_or_default());
                    trace_said.extend(u["trace_said"].as_array().cloned().unwrap_or_default());
                    traces.extend(u["traces"].as_array().cloned().unwrap_or_default());
                    late_traces.extend(u["late_traces"].as_array().cloned().unwrap_or_default());
                    if let Some(src) = u["audio_source"].as_str() {
                        audio_sources.push(src.to_owned());
                    }
                    if let Some(file) = u["audio_file"].as_str() {
                        audio_files.push(file.to_owned());
                    }
                    last = u["last_syllable_ns"].as_u64().unwrap_or(0);
                }
                let audio_source = if audio_sources.is_empty() {
                    if transcript_mode {
                        "transcript"
                    } else {
                        "synthetic"
                    }
                } else if audio_sources.iter().all(|s| s == "transcript") {
                    "transcript"
                } else if audio_sources.iter().all(|s| s == "recorded") {
                    "recorded"
                } else if audio_sources.iter().any(|s| s == "recorded") {
                    "mixed"
                } else {
                    "synthetic"
                };
                let step_settle_ms = if transcript_mode { 150 } else { 500 };
                sleep(Duration::from_millis(step_settle_ms)).await;
                let commit_wait_ms = step["commit_wait_ms"].as_u64().unwrap_or(0);
                if commit_wait_ms > 0 {
                    let wait_start = Instant::now();
                    let mut last_change = Instant::now();
                    let mut prev_st = state(&state_file);
                    let baseline_st = state(&baseline);
                    loop {
                        if is_real_app {
                            let _ = Std::new("/usr/bin/python3")
                                .args(["-IB"])
                                .arg(&real_apps)
                                .arg("observe")
                                .arg(&real_work)
                                .arg("--out")
                                .arg(&state_file)
                                .status();
                        }
                        let cur_st = state(&state_file);
                        if cur_st != prev_st {
                            prev_st = cur_st.clone();
                            last_change = Instant::now();
                        }
                        let has_changed = cur_st != baseline_st;
                        let preedit_active = state_has_active_preedit(&cur_st);
                        let elapsed_ms = wait_start.elapsed().as_millis() as u64 + 500;
                        let quiet_ms = last_change.elapsed().as_millis() as u64;
                        if live_text_commit_ready(
                            has_changed,
                            preedit_active,
                            elapsed_ms,
                            quiet_ms,
                            commit_wait_ms,
                        ) {
                            break;
                        }
                        sleep(Duration::from_millis(150)).await;
                    }
                }
                let journal = probe.finish_step();
                let lost = lines
                    .iter()
                    .chain(trace_said.iter())
                    .any(|l| l.as_str() == Some("The desktop session isn't available."));
                let actually_spoken = !lines.is_empty();
                if is_real_app {
                    let mut obs_cmd = Std::new("/usr/bin/python3");
                    obs_cmd
                        .args(["-IB"])
                        .arg(&real_apps)
                        .arg("observe")
                        .arg(&real_work)
                        .arg("--out")
                        .arg(&state_file);
                    if observe_wait_ms > 0 && !observe_watch_keys.is_empty() {
                        obs_cmd
                            .arg("--wait-ms")
                            .arg(observe_wait_ms.to_string())
                            .arg("--baseline")
                            .arg(&baseline)
                            .arg("--watch-keys")
                            .arg(observe_watch_keys.join(","));
                    }
                    let _ = obs_cmd.status();
                }
                let final_state = state(&state_file);
                let observe_wait_elapsed_ms = final_state["observe_wait_ms"].as_u64();
                let (screenshots, paint_wait_elapsed_ms, paint_changed) = if paint_wait_ms > 0 {
                    let frames_dir = std::env::var_os("GHOST_SEAT_DEBUG_FRAMES").map(PathBuf::from);
                    let (captured, waited_ms, changed) = probe
                        .wait_for_paint_and_capture(
                            before_paint_hash,
                            frames_dir.as_deref(),
                            paint_wait_ms,
                        )
                        .await;
                    let shots = if captured.is_empty() {
                        newest_frames()
                    } else {
                        captured
                    };
                    (shots, Some(waited_ms), Some(changed))
                } else {
                    (newest_frames(), None, None)
                };
                let mut observed = probe.snapshot(&final_state);
                let stopped = heard
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|s| matches!(super::route(s, None), super::Action::Stop(_)));
                if stopped
                    && observed["idle"] == true
                    && observed["generation"].as_u64() > before["generation"].as_u64()
                {
                    ping += 1;
                    observed["stop_released"] =
                        json!(facts::event(&ctrl, &log, ping, "stop-released", &json!({})).await);
                }
                attempts.push(json!({
                    "say": said,
                    "heard": heard,
                    "audio_source": audio_source,
                    "audio_files": audio_files,
                    "spoken": lines,
                    "actually_spoken": actually_spoken,
                    "trace_said": trace_said,
                    "traces": traces,
                    "late_traces": late_traces,
                    "last_syllable_ns": last,
                    "state": final_state,
                    "observe_wait_ms": observe_wait_elapsed_ms,
                    "paint_wait_ms": paint_wait_elapsed_ms,
                    "paint_changed": paint_changed,
                    "worker_alive": !lost,
                    "idle": observed["idle"],
                    "generation": observed["generation"],
                    "scene": observed["scene"],
                    "marks": observed["marks"],
                    "launcher": observed["launcher"],
                    "world": observed["world"],
                    "drawn_answers": observed["drawn_answers"],
                    "stop_released": observed["stop_released"],
                    "journal": journal,
                    "screenshots": screenshots,
                }));
            }
            let mut line = json!({
                "scenario": name,
                "index": step["index"],
                "accessibility": accessibility_arm,
                "event": step["event"],
                "event_applied": applied,
                "before": before,
                "attempts": attempts,
            });
            if step["index"].as_u64() == Some(1) {
                line["start_open_windows"] = json!(start_open_windows);
                line["start_open_window_titles"] = json!(start_open_window_titles);
            }
            eprintln!(
                "e2e step {name} {}: {}",
                step["index"],
                attempts
                    .last()
                    .map(|a| a["spoken"].to_string())
                    .unwrap_or_default()
            );
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(record)
                .unwrap();
            writeln!(f, "{line}").unwrap();
        }
        if is_real_app {
            let _ = Std::new("/usr/bin/python3")
                .args(["-IB"])
                .arg(&real_apps)
                .arg("cleanup")
                .arg(&real_work)
                .status();
        }
        if launch_on_demand
            && let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&ctrl)
        {
            let _ = writeln!(f, r#"{{"op":"quit"}}"#);
        }
        if let Some(mut app) = app {
            let _ = app.kill();
            let _ = app.wait();
        }
        // Close any windows launched during this scenario (including stand-ins or
        // real apps launched via the compositor) and verify the session is empty
        // before the next scenario starts.
        if !probe.close_all_windows().await {
            eprintln!("e2e warning: windows remained open after {name}");
        }
        // Fixture dialogs are owned by this GTK process. Killing it
        // leaves other isolated sessions using the same script alone.
        let _ = std::fs::copy(&log, record.with_file_name(format!("{name}.fixture.jsonl")));
        sleep(Duration::from_millis(if transcript_mode {
            100
        } else {
            400
        }))
        .await;
    }
}

/// Drop trailing quiet so the end of the audio is the last syllable.
fn trim(pcm: &[i16]) -> Vec<i16> {
    let end = pcm
        .iter()
        .rposition(|s| s.unsigned_abs() > 600)
        .map_or(0, |i| i + 1);
    pcm[..end].to_vec()
}

fn ms(from: u64, to: u64) -> Option<f64> {
    (from != 0 && to != 0 && to >= from).then(|| (to - from) as f64 / 1e6)
}

fn percentile(values: &mut [f64], p: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let i = ((values.len() - 1) as f64 * p).round() as usize;
    Some(values[i])
}

/// Per request and stage, milliseconds after the last syllable.
fn report(results: &[(String, Trace, u64, Result<(), String>)]) -> String {
    let cell = |v: Option<f64>| v.map_or("—".into(), |v| format!("{v:.0}"));
    let mut text = String::from(
        "| request | result | speech end | final words | Jev speech | Jev target | Jev risk | evidence ready | permit | pointer motion | input delivered | effect verified | Jev effect | first feedback |\n|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n",
    );
    let mut stages: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    let mut clicks = Vec::new();
    for (said, t, last, result) in results {
        let at = |ns| ms(*last, ns);
        let row = [
            at(t.endpoint_ns),
            at(t.final_ns),
            at(t.jev_speech_ns),
            at(t.jev_target_ns),
            at(t.jev_risk_ns),
            at(t.view_ns.max(t.evidence_ns)),
            at(t.permit_ns),
            at(t.motion_ns),
            at(t.input_ns),
            at(t.verified_ns),
            at(t.jev_effect_ns),
            at(t.feedback_ns),
        ];
        // The headline is the request the brief names: "click Save draft".
        if t.kind == "click" && said.starts_with("Click") {
            if let Some(v) = row[7] {
                clicks.push(v);
            }
            for (name, v) in [
                "speech end",
                "final words",
                "Jev target",
                "pointer motion",
                "input delivered",
                "effect verified",
                "first feedback",
            ]
            .iter()
            .zip([row[0], row[1], row[3], row[7], row[8], row[9], row[11]])
            {
                if let Some(v) = v {
                    stages.entry(name).or_default().push(v);
                }
            }
        }
        let outcome = match result {
            Ok(()) if t.outcome.is_none() => "ok".to_owned(),
            Ok(()) => format!(
                "{:?}{}",
                t.outcome
                    .unwrap_or(crate::desktop::seat::Outcome::Unavailable),
                match t.effect {
                    Some(true) => ", Jev observed",
                    Some(false) => ", Jev absent",
                    None => "",
                }
            ),
            Err(e) => format!("FAILED: {e}"),
        };
        text.push_str(&format!(
            "| {said} | {outcome} | {} |\n",
            row.map(cell).join(" | ")
        ));
    }
    text.push_str("\nClick, all runs (ms after the last syllable):\n\n| stage | median | p95 | n |\n|---|---:|---:|---:|\n");
    for (name, mut values) in stages {
        let n = values.len();
        text.push_str(&format!(
            "| {name} | {} | {} | {n} |\n",
            cell(percentile(&mut values.clone(), 0.5)),
            cell(percentile(&mut values, 0.95))
        ));
    }
    let n = clicks.len();
    text.push_str(&format!(
        "\n**Last syllable to pointer motion, click:** median {} ms, p95 {} ms over {n} runs.\n",
        cell(percentile(&mut clicks.clone(), 0.5)),
        cell(percentile(&mut clicks, 0.95)),
    ));
    text
}

#[cfg(test)]
mod commit_wait_tests {
    use super::*;

    #[test]
    fn live_text_commit_wait_respects_preedit_and_p90_delay() {
        // Non-live-text steps return immediately.
        assert!(live_text_commit_ready(false, false, 500, 500, 0));
        // Active pre-edit keeps waiting past 2.2s median and 3.4s p90.
        assert!(!live_text_commit_ready(true, true, 2200, 1200, 4500));
        assert!(!live_text_commit_ready(true, true, 3600, 1500, 4500));
        // Hard cap always finishes even if pre-edit never clears.
        assert!(live_text_commit_ready(true, true, 6000, 200, 4500));
        // Once commit landed (changed + preedit cleared + quiet >= 1s after 1.2s), finishes promptly.
        assert!(!live_text_commit_ready(true, false, 1500, 400, 4500));
        assert!(live_text_commit_ready(true, false, 2400, 1000, 4500));
        // No change at all waits full commit_wait_ms before giving up.
        assert!(!live_text_commit_ready(false, false, 3500, 3500, 4500));
        assert!(live_text_commit_ready(false, false, 4500, 1000, 4500));
        // Pre-edit detection covers GTK, web /t3, and Electron T3 state shapes.
        assert!(state_has_active_preedit(
            &json!({"notes_preedit": "Schedule it"})
        ));
        assert!(state_has_active_preedit(
            &json!({"t3_preedit_text": "keep scroll"})
        ));
        assert!(state_has_active_preedit(
            &json!({"live_preedit": "Ghost types"})
        ));
        assert!(!state_has_active_preedit(
            &json!({"notes_preedit": "", "t3_preedit_text": ""})
        ));
    }

    #[test]
    fn primary_output_helper_prefers_headless_1_then_origin_zero() {
        let snap = json!({
            "world": {"focused_output": 22},
            "scene": {
                "windows": [
                    {"id": 0, "output": 22, "output_name": "HEADLESS-2", "x": 800, "y": 0},
                    {"id": 0, "output": 11, "output_name": "HEADLESS-1", "x": 0, "y": 0},
                    {"id": 99, "output": 22, "output_name": "HEADLESS-2", "x": 800, "y": 28},
                ]
            }
        });
        assert_eq!(primary_output_from_snapshot(&snap), Some(11));
        assert_eq!(snapshot_focused_output(&snap), Some(22));

        let custom = json!({
            "world": {"focused_output": 5},
            "scene": {
                "windows": [
                    {"id": 0, "output": 9, "output_name": "DP-2", "x": 1920, "y": 0},
                    {"id": 0, "output": 5, "output_name": "DP-1", "x": 0, "y": 0},
                ]
            }
        });
        assert_eq!(primary_output_from_snapshot(&custom), Some(5));
        assert_eq!(snapshot_focused_output(&custom), Some(5));
    }

    #[tokio::test(start_paused = true)]
    async fn transcript_mode_wait_completes_promptly_with_short_settle() {
        use crate::desktop::seat::Outcome;

        let (tx, mut rx) = mpsc::unbounded_channel();
        let spoken = Spoken::default();
        let heard = Arc::new(std::sync::atomic::AtomicUsize::new(1));
        tx.send(Trace {
            kind: "click",
            outcome: Some(Outcome::Verified),
            endpoint_ns: 2000,
            final_ns: 2050,
            said: "Clicked Save.".into(),
            ..Default::default()
        })
        .unwrap();
        let began = Instant::now();
        let h = heard.clone();
        let (traces, lines, late) = wait_for_utterance_with(
            &mut rx,
            &spoken,
            0,
            1000,
            1,
            move || h.load(std::sync::atomic::Ordering::Relaxed),
            UtteranceTimeouts::transcript(),
        )
        .await;
        let elapsed = began.elapsed();
        assert!(
            elapsed < Duration::from_millis(300),
            "transcript mode wait took too long: {elapsed:?}"
        );
        assert_eq!(traces.len(), 1);
        assert!(lines.is_empty());
        assert!(late.is_empty());

        // Quiet timeout in transcript mode is 2s (not 8s).
        let began_quiet = Instant::now();
        let (q_traces, q_lines, _) = wait_for_utterance_with(
            &mut rx,
            &spoken,
            0,
            5000,
            1,
            || 0,
            UtteranceTimeouts::transcript(),
        )
        .await;
        let quiet_elapsed = began_quiet.elapsed();
        assert!(
            quiet_elapsed < Duration::from_secs(3),
            "transcript mode quiet timeout too slow: {quiet_elapsed:?}"
        );
        assert!(q_traces.is_empty());
        assert!(q_lines.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn reset_bypass_jev_uses_fixture_only_while_resetting() {
        struct FailingJev;
        #[async_trait]
        impl Jev for FailingJev {
            async fn ask(&self, _: Value, _: Map<String, Value>) -> Result<Value, JevError> {
                Err(JevError::Status(503))
            }
            fn model(&self) -> &str {
                "failing"
            }
        }

        let resetting = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let wrapped = ResetBypassJev {
            inner: Arc::new(FailingJev),
            resetting: resetting.clone(),
        };
        let state = json!([serde_json::to_string(&json!({"words": "Move this"})).unwrap()]);
        let mut q = Map::new();
        q.insert("addressed".into(), json!({"type": "noul"}));

        assert!(wrapped.ask(state.clone(), q.clone()).await.is_err());
        resetting.store(true, std::sync::atomic::Ordering::SeqCst);
        let ok = wrapped.ask(state.clone(), q.clone()).await;
        assert!(ok.is_ok(), "resetting should route to FixtureJev: {ok:?}");
        resetting.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(wrapped.ask(state, q).await.is_err());
    }
}
