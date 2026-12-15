//! What the daemon times outside a turn (#197): its start, each wake and each dictation,
//! kept as records beside the turns' in `latency.jsonl` (`ghost_core::timing` names the
//! kinds and what each holds) so `ghostd latency --kind` reads them back. A run's record is
//! built by the runner itself (`ghost_voice::headless::run_record`) and kept here.
//!
//! Numbers, counts and Ghost's own fixed names only: never what was said, read, dictated or
//! answered, an app's text, a path or an agent's name. Each record is written off the path
//! it measures (`Daemon::keep_timing`), through the same writer and rotation as the turns'.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use ghost_api::dictation::DictationResult;
use ghost_core::memory::Load;
use ghost_core::timing::{DICTATION, STARTUP, WAKE};
use ghost_voice::latency::{ms, record_of};
use ghost_voice::wakeword::WakeTiming;
use serde_json::{Map, Value, json};

use crate::daemon::{Daemon, lock};

static PROCESS: OnceLock<Instant> = OnceLock::new();

/// Mark the process's start: the first thing `main` does, so a startup record counts from
/// there (the dynamic loader's few milliseconds before it are not counted).
pub fn mark_process_start() {
    PROCESS.get_or_init(Instant::now);
}

/// When the process started, as marked; the first ask when nothing marked it (a test).
pub fn process_start() -> Instant {
    *PROCESS.get_or_init(Instant::now)
}

/// How long the startup record waits for the passive listener to run before it is kept
/// without it: listening off, the file trigger, or no microphone.
pub const LISTENING_WAIT: Duration = Duration::from_secs(60);

/// A wake's session is the one it opened only this soon after the hit.
pub const WAKE_FRESH: Duration = Duration::from_secs(60);

// --- startup ------------------------------------------------------------------------------

/// The daemon's start, phase by phase, from the process's start.
#[derive(Debug, Clone)]
pub struct Startup {
    pub began: Instant,
    pub api: Option<Instant>,
    pub models: Option<Instant>,
    pub listening: Option<Instant>,
    pub model_tries: u32,
    pub wake_mode: &'static str,
    pub loads: Vec<Load>,
}

impl Startup {
    pub fn new(began: Instant) -> Self {
        Self {
            began,
            api: None,
            models: None,
            listening: None,
            model_tries: 0,
            wake_mode: "transcript",
            loads: Vec::new(),
        }
    }
}

/// `GHOST_WAKE_MODE` as one of Ghost's own names: the setting is the operator's text.
pub fn wake_mode_name(mode: &str) -> &'static str {
    match mode {
        "onnx" => "onnx",
        "transcript" => "transcript",
        "file" => "file",
        _ => "other",
    }
}

fn since(from: Instant, at: Option<Instant>) -> Value {
    match at {
        Some(at) => json!(ms(at.saturating_duration_since(from))),
        None => Value::Null,
    }
}

/// The startup record (`ghost_core::timing::STARTUP`).
pub fn startup_record(s: &Startup) -> Value {
    let mut m = Map::new();
    m.insert("api_ms".into(), since(s.began, s.api));
    m.insert("models_ms".into(), since(s.began, s.models));
    m.insert("listening_ms".into(), since(s.began, s.listening));
    m.insert("model_tries".into(), json!(s.model_tries));
    m.insert("wake_mode".into(), json!(s.wake_mode));
    let loads: Map<String, Value> = s
        .loads
        .iter()
        .map(|l| (l.model.clone(), json!({"ms": l.ms, "bytes": l.bytes})))
        .collect();
    m.insert("loads".into(), Value::Object(loads));
    record_of(STARTUP, m)
}

// --- the wake path ------------------------------------------------------------------------

/// A wake whose session opened, waiting for Ghost's first sound.
#[derive(Debug, Clone)]
pub struct WakeOpen {
    pub timing: WakeTiming,
    pub opened: Option<Instant>,
}

/// The wake record (`ghost_core::timing::WAKE`): from the hit (or the match) to each step.
/// `opened` is the session's start and `first_sound` Ghost's voice in it, when they were.
pub fn wake_record(w: &WakeTiming, opened: Option<Instant>, first_sound: Option<Instant>) -> Value {
    let at = w.at;
    let mut m = Map::new();
    m.insert("via".into(), json!(w.via.as_str()));
    m.insert("woke".into(), json!(w.woke));
    if w.via == ghost_voice::wakeword::WakeVia::Detector {
        m.insert(
            "model".into(),
            json!(if w.address { "address" } else { "hey" }),
        );
        m.insert("score".into(), json!(round2(w.score)));
        m.insert("threshold".into(), json!(round2(w.threshold)));
        m.insert("weak".into(), json!(w.weak));
        m.insert("checks".into(), json!(w.checks.len()));
        let first = w.checks.iter().find(|c| !c.final_);
        let last = w.checks.iter().find(|c| c.final_);
        m.insert("check_ms".into(), json!(first.map(|c| ms(c.took))));
        m.insert("check_final_ms".into(), json!(last.map(|c| ms(c.took))));
        m.insert("decide_ms".into(), since(at, w.decided));
        m.insert("read_ms".into(), json!(w.read.map(ms)));
        m.insert("match_ms".into(), since(at, w.matched));
    }
    if w.woke {
        m.insert("session_ms".into(), since(at, opened));
        m.insert("first_sound_ms".into(), since(at, first_sound));
    }
    record_of(WAKE, m)
}

fn round2(x: f32) -> f64 {
    (f64::from(x) * 100.0).round() / 100.0
}

// --- dictation ----------------------------------------------------------------------------

/// What a dictation measured, beside its result.
#[derive(Debug, Clone)]
pub struct DictationTiming {
    /// `key` or `command`.
    pub origin: &'static str,
    pub result: DictationResult,
    /// The microphone handed over by the passive loop, from the start.
    pub mic: Duration,
    /// The capture's open, after it.
    pub open: Duration,
    /// Each piece's read while recording went on.
    pub pieces: Vec<Duration>,
    /// The model's tidy: how it went (`taken`, `changed_too_much`, `timed_out`, `too_long`,
    /// `none`) and how long it took; None when there was none to ask for.
    pub tidy: Option<(&'static str, Duration)>,
    /// Typing the text or handing the draft to the tray.
    pub deliver: Option<Duration>,
    /// From the stop to the text delivered: what the operator waited.
    pub wait: Duration,
}

/// The dictation record (`ghost_core::timing::DICTATION`). `chars` is a count; the text is
/// never here.
pub fn dictation_record(t: &DictationTiming) -> Value {
    let r = &t.result;
    let mut m = Map::new();
    m.insert("origin".into(), json!(t.origin));
    m.insert(
        "outcome".into(),
        serde_json::to_value(r.outcome).unwrap_or(Value::Null),
    );
    m.insert(
        "reason".into(),
        serde_json::to_value(r.reason).unwrap_or(Value::Null),
    );
    m.insert("first_frame_ms".into(), json!(r.first_frame_ms));
    m.insert("mic_ms".into(), json!(ms(t.mic)));
    m.insert("open_ms".into(), json!(ms(t.open)));
    m.insert(
        "recorded_secs".into(),
        json!((r.seconds * 100.0).round() / 100.0),
    );
    m.insert("pieces".into(), json!(t.pieces.len()));
    m.insert(
        "pieces_read_ms".into(),
        json!(ms(t.pieces.iter().sum::<Duration>())),
    );
    m.insert(
        "piece_read_max_ms".into(),
        json!(t.pieces.iter().max().map(|d| ms(*d))),
    );
    m.insert("last_read_ms".into(), json!(r.read_ms));
    m.insert("last_queue_ms".into(), json!(r.queue_ms));
    m.insert("tidy".into(), json!(t.tidy.map(|(k, _)| k)));
    m.insert("tidy_ms".into(), json!(t.tidy.map(|(_, d)| ms(d))));
    m.insert("deliver_ms".into(), json!(t.deliver.map(ms)));
    m.insert("wait_ms".into(), json!(ms(t.wait)));
    m.insert("chars".into(), json!(r.chars));
    record_of(DICTATION, m)
}

// --- keeping them -------------------------------------------------------------------------

impl Daemon {
    /// Append one of #197's records to `latency.jsonl`, as a turn's is (on unless
    /// `GHOST_LATENCY` is off, rotated at `GHOST_LATENCY_MAX_MB`), off the caller's path.
    pub(crate) fn keep_timing(&self, record: Value) {
        let voice = self.voice();
        if !voice.latency {
            return;
        }
        let path = self.cfg().latency_path();
        let max = (voice.latency_max_mb * 1024.0 * 1024.0) as u64;
        let write = move || ghost_voice::latency::append_record(&path, &record, max);
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => drop(rt.spawn_blocking(write)),
            Err(_) => write(),
        }
    }

    /// A wake's timing from the passive listener: a refused hit is kept now; a wake waits
    /// for the passive loop to open its session.
    pub(crate) fn wake_timed(&self, t: WakeTiming) {
        if t.woke {
            *lock(&self.wake_pending) = Some(t);
        } else {
            self.keep_timing(wake_record(&t, None, None));
        }
    }

    /// The wake the passive loop just took, if it is fresh.
    pub(crate) fn take_wake(&self) -> Option<WakeTiming> {
        lock(&self.wake_pending)
            .take()
            .filter(|t| t.at.elapsed() < WAKE_FRESH)
    }

    /// The wake's session is opening: it waits for Ghost's first sound.
    pub(crate) fn wake_session_opens(&self, t: WakeTiming) {
        *lock(&self.wake_session) = Some(WakeOpen {
            timing: t,
            opened: None,
        });
    }

    /// The session has started (`session::run`).
    pub(crate) fn wake_session_opened(&self) {
        if let Some(w) = lock(&self.wake_session).as_mut() {
            w.opened.get_or_insert_with(Instant::now);
        }
    }

    /// Ghost's voice began in the session: the wake's record is kept with it.
    pub(crate) fn wake_first_sound(&self) {
        let open = lock(&self.wake_session).take();
        if let Some(w) = open {
            self.keep_timing(wake_record(&w.timing, w.opened, Some(Instant::now())));
        }
    }

    /// The session is over without Ghost's voice (or never opened): kept as far as it got.
    pub(crate) fn wake_session_over(&self) {
        let open = lock(&self.wake_session).take();
        if let Some(w) = open {
            self.keep_timing(wake_record(&w.timing, w.opened, None));
        }
    }
}

/// A wake the passive loop took, kept as far as it got unless its session takes it: a
/// phone call or a Call that came first in the same tick, or Ghost stopping.
pub(crate) struct Unopened<'a> {
    d: &'a Daemon,
    timing: Option<WakeTiming>,
}

impl<'a> Unopened<'a> {
    pub(crate) fn new(d: &'a Daemon, timing: Option<WakeTiming>) -> Self {
        Self { d, timing }
    }

    pub(crate) fn take(&mut self) -> Option<WakeTiming> {
        self.timing.take()
    }
}

impl Drop for Unopened<'_> {
    fn drop(&mut self) {
        if let Some(t) = self.timing.take() {
            self.d.keep_timing(wake_record(&t, None, None));
        }
    }
}

#[cfg(test)]
mod tests {
    use ghost_api::dictation::{DictationOutcome, DictationReason};
    use ghost_voice::wakeword::{CheckTiming, WakeVia};

    use super::*;

    /// Every string in a record is one of its fixed names, never anything else.
    fn only_fixed_strings(rec: &Value, allowed: &[&str]) {
        fn walk(path: &str, v: &Value, allowed: &[&str]) {
            match v {
                Value::String(s) => assert!(
                    allowed.contains(&path) || path == "ts",
                    "{path} is a string: {s:?}"
                ),
                Value::Object(o) => {
                    for (k, x) in o {
                        walk(k, x, allowed);
                    }
                }
                Value::Array(a) => {
                    for x in a {
                        walk(path, x, allowed);
                    }
                }
                _ => {}
            }
        }
        walk("", rec, allowed);
    }

    #[test]
    fn the_startup_record_counts_each_phase_from_the_process_start() {
        let t0 = Instant::now();
        let s = Startup {
            began: t0,
            api: Some(t0 + Duration::from_millis(120)),
            models: Some(t0 + Duration::from_millis(4100)),
            listening: None,
            model_tries: 1,
            wake_mode: wake_mode_name("onnx"),
            loads: vec![
                Load {
                    model: "parakeet".into(),
                    ms: 2100,
                    bytes: 1 << 30,
                },
                Load {
                    model: "onnxruntime".into(),
                    ms: 40,
                    bytes: 1 << 20,
                },
            ],
        };
        let rec = startup_record(&s);
        assert_eq!(rec["kind"], "startup");
        assert_eq!(rec["api_ms"], 120);
        assert_eq!(rec["models_ms"], 4100);
        assert_eq!(rec["listening_ms"], Value::Null);
        assert_eq!(
            rec["loads"]["parakeet"],
            json!({"ms": 2100, "bytes": 1 << 30})
        );
        assert_eq!(rec["loads"]["onnxruntime"]["ms"], 40);
        assert_eq!(rec["wake_mode"], "onnx");
        only_fixed_strings(&rec, &["kind", "wake_mode"]);
        assert_eq!(wake_mode_name("/home/someone/odd"), "other");
    }

    fn hit(woke: bool) -> WakeTiming {
        let at = Instant::now();
        WakeTiming {
            via: WakeVia::Detector,
            at,
            woke,
            address: false,
            score: 0.734,
            threshold: 0.6,
            weak: false,
            checks: vec![
                CheckTiming {
                    took: Duration::from_millis(180),
                    final_: false,
                    confirmed: false,
                },
                CheckTiming {
                    took: Duration::from_millis(410),
                    final_: true,
                    confirmed: woke,
                },
            ],
            decided: Some(at + Duration::from_millis(1900)),
            read: None,
            matched: woke.then(|| at + Duration::from_millis(1950)),
        }
    }

    #[test]
    fn a_wake_record_times_the_path_from_the_hit() {
        let w = hit(true);
        let rec = wake_record(
            &w,
            Some(w.at + Duration::from_millis(2300)),
            Some(w.at + Duration::from_millis(3400)),
        );
        assert_eq!(rec["kind"], "wake");
        assert_eq!(rec["via"], "detector");
        assert_eq!(rec["model"], "hey");
        assert_eq!(rec["woke"], true);
        assert_eq!(rec["score"], 0.73);
        assert_eq!(rec["checks"], 2);
        assert_eq!(rec["check_ms"], 180);
        assert_eq!(rec["check_final_ms"], 410);
        assert_eq!(rec["decide_ms"], 1900);
        assert_eq!(rec["match_ms"], 1950);
        assert_eq!(rec["session_ms"], 2300);
        assert_eq!(rec["first_sound_ms"], 3400);
        only_fixed_strings(&rec, &["kind", "via", "model"]);

        // A refused hit: its checks' cost, no session.
        let rec = wake_record(&hit(false), None, None);
        assert_eq!(rec["woke"], false);
        assert_eq!(rec["check_final_ms"], 410);
        assert!(rec.get("session_ms").is_none());

        // A transcript wake: from its match.
        let t = WakeTiming::transcript(Instant::now());
        let rec = wake_record(&t, Some(t.at + Duration::from_millis(300)), None);
        assert_eq!(rec["via"], "transcript");
        assert_eq!(rec["session_ms"], 300);
        assert_eq!(rec["first_sound_ms"], Value::Null);
        assert!(rec.get("checks").is_none());
        only_fixed_strings(&rec, &["kind", "via"]);
    }

    #[test]
    fn a_dictation_record_counts_characters_and_never_holds_text() {
        let t = DictationTiming {
            origin: "key",
            result: DictationResult {
                seconds: 7.456,
                chars: 82,
                first_frame_ms: Some(140),
                queue_ms: Some(3),
                read_ms: Some(210),
                ..DictationResult::of(DictationOutcome::Typed, Some(DictationReason::Limit))
            },
            mic: Duration::from_millis(60),
            open: Duration::from_millis(70),
            pieces: vec![Duration::from_millis(150), Duration::from_millis(250)],
            tidy: Some(("taken", Duration::from_millis(900))),
            deliver: Some(Duration::from_millis(35)),
            wait: Duration::from_millis(1200),
        };
        let rec = dictation_record(&t);
        assert_eq!(rec["kind"], "dictation");
        assert_eq!(rec["origin"], "key");
        assert_eq!(rec["outcome"], "typed");
        assert_eq!(rec["reason"], "limit");
        assert_eq!(rec["recorded_secs"], 7.46);
        assert_eq!(rec["pieces"], 2);
        assert_eq!(rec["pieces_read_ms"], 400);
        assert_eq!(rec["piece_read_max_ms"], 250);
        assert_eq!(rec["last_read_ms"], 210);
        assert_eq!(rec["tidy"], "taken");
        assert_eq!(rec["tidy_ms"], 900);
        assert_eq!(rec["wait_ms"], 1200);
        assert_eq!(rec["chars"], 82);
        only_fixed_strings(&rec, &["kind", "origin", "outcome", "reason", "tidy"]);
    }
}
