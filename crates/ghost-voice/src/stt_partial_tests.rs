//! The speech-in stage's partial words (`crate::partial`): what they carry, that the final
//! read goes first, and that nothing stale or unasked for is published.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ghost_infer::VadParams;
use ghost_infer::parakeet::Preempt;

use super::{ParakeetStt, Recognizer, SharedRecognizer, TRAILING_SECS};
use crate::frames::{Audio, Direction, Frame, Out, Stage, drain};
use crate::partial::{HeardWord, PartialConfig, PartialWords};
use crate::speaking::Speaking;

const SCRIPT: &str = "open the file menu and then choose save as";
/// One word of the script per this much audio (the trailing pad left out).
const WORD_SECS: f64 = 0.25;

/// A model that reads one more word of `SCRIPT` per `WORD_SECS` of audio, a snapshot
/// taking `snapshot` (stopped part-way by a preempt), the final read `final_` whole.
struct Scripted {
    snapshot: Duration,
    final_: Duration,
    snapshots: Arc<AtomicUsize>,
    stopped: Arc<AtomicUsize>,
}

impl Recognizer for Scripted {
    fn transcribe(&mut self, _audio: &[f32]) -> ghost_infer::Result<String> {
        std::thread::sleep(self.final_);
        Ok(SCRIPT.into())
    }

    fn transcribe_words(
        &mut self,
        audio: &[f32],
        preempt: &Preempt,
    ) -> ghost_infer::Result<Option<Vec<HeardWord>>> {
        self.snapshots.fetch_add(1, Ordering::SeqCst);
        let began = Instant::now();
        while began.elapsed() < self.snapshot {
            if preempt.is_set() {
                self.stopped.fetch_add(1, Ordering::SeqCst);
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let secs = audio.len() as f64 / 16_000.0 - TRAILING_SECS;
        let n = (secs / WORD_SECS).floor().max(0.0) as usize;
        Ok(Some(
            SCRIPT
                .split_whitespace()
                .take(n)
                .map(|w| HeardWord {
                    text: w.into(),
                    span: None,
                })
                .collect(),
        ))
    }
}

struct Fake {
    model: SharedRecognizer,
    snapshots: Arc<AtomicUsize>,
    stopped: Arc<AtomicUsize>,
}

fn fake(snapshot_ms: u64, final_ms: u64) -> Fake {
    let (snapshots, stopped) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let model: SharedRecognizer = Arc::new(Mutex::new(Scripted {
        snapshot: Duration::from_millis(snapshot_ms),
        final_: Duration::from_millis(final_ms),
        snapshots: snapshots.clone(),
        stopped: stopped.clone(),
    }));
    Fake {
        model,
        snapshots,
        stopped,
    }
}

fn config() -> PartialConfig {
    PartialConfig {
        every_secs: 0.25,
        first_secs: 0.25,
        trim_after_secs: 100.0,
        lead_secs: 0.5,
    }
}

fn stage(f: &Fake, partials: Option<PartialConfig>) -> ParakeetStt {
    ParakeetStt::new(f.model.clone(), None, VadParams::default(), 0.0).with_partials(partials)
}

/// Feed a segment of `secs` (20 ms frames, a pause after each so snapshots come back).
async fn speak(stt: &mut ParakeetStt, out: &Out, secs: f64, pause_ms: u64) {
    stt.process(Frame::VadStarted { start_secs: 0.2 }, Direction::Down, out)
        .await;
    for _ in 0..((secs / 0.02).round() as usize) {
        stt.process(
            Frame::AudioIn(Audio::new(vec![0; 320], 16_000)),
            Direction::Down,
            out,
        )
        .await;
        if pause_ms > 0 {
            tokio::time::sleep(Duration::from_millis(pause_ms)).await;
        }
    }
}

fn partials(frames: &[Frame]) -> Vec<PartialWords> {
    frames
        .iter()
        .filter_map(|f| match f {
            Frame::Partial(p) => Some(p.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn partial_words_grow_by_agreement_and_end_with_the_final_after_its_transcript() {
    let f = fake(0, 0);
    let mut stt = stage(&f, Some(config()));
    let (out, mut rx) = Out::capture();
    speak(&mut stt, &out, 2.6, 4).await;
    stt.process(Frame::VadStopped { stop_secs: 0.2 }, Direction::Down, &out)
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let frames = drain(&mut rx).await;
    let ps = partials(&frames);
    assert!(ps.len() >= 3, "{ps:?}");
    let (last, mid) = ps.split_last().unwrap();
    // Revisions increase; stable words only grow mid-segment; uncertain follows them.
    for w in ps.windows(2) {
        assert!(w[1].revision > w[0].revision, "{ps:?}");
        assert_eq!(w[0].utterance, w[1].utterance, "{ps:?}");
    }
    for w in mid.windows(2) {
        assert!(
            w[1].stable.starts_with(&w[0].stable),
            "{:?} then {:?}",
            w[0].stable,
            w[1].stable
        );
    }
    assert!(mid.iter().all(|p| !p.is_final), "{ps:?}");
    let spoken: Vec<&str> = SCRIPT.split_whitespace().collect();
    assert!(
        mid.iter().any(|p| !p.stable.is_empty()),
        "some words agreed before the stop: {ps:?}"
    );
    for p in mid {
        let all: Vec<String> = p.stable.iter().chain(&p.uncertain).cloned().collect();
        assert_eq!(
            all,
            spoken[..all.len()],
            "a snapshot reads the script's start: {p:?}"
        );
    }
    // The final event closes the segment, after its transcript, with the final's words.
    assert!(last.is_final);
    assert_eq!(last.stable, spoken);
    assert!(last.uncertain.is_empty());
    assert_eq!(last.retracted_from, None);
    let at = |pred: &dyn Fn(&Frame) -> bool| frames.iter().position(pred).unwrap();
    assert!(
        at(&|f| matches!(f, Frame::Transcript(_)))
            < at(&|f| matches!(f, Frame::Partial(p) if p.is_final)),
        "the final event follows the transcript"
    );
    // Nothing of the words reaches a frame's Debug.
    for fr in &frames {
        let d = format!("{fr:?}");
        if matches!(fr, Frame::Partial(_)) {
            assert!(!d.contains("menu") && !d.contains("open"), "{d}");
        }
    }
    // A second segment is a new utterance, its revisions starting again.
    speak(&mut stt, &out, 1.0, 4).await;
    stt.process(Frame::VadStopped { stop_secs: 0.2 }, Direction::Down, &out)
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let next = partials(&drain(&mut rx).await);
    assert!(!next.is_empty());
    assert!(
        next.iter().all(|p| p.utterance == last.utterance + 1),
        "{next:?}"
    );
    assert_eq!(next[0].revision, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_final_read_goes_first_and_a_stopped_snapshot_never_publishes() {
    // A snapshot that would take a second is in flight when the segment ends.
    let f = fake(1_000, 0);
    let mut stt = stage(&f, Some(config()));
    let (out, mut rx) = Out::capture();
    speak(&mut stt, &out, 0.4, 0).await;
    // Let the snapshot take the model.
    let began = Instant::now();
    while f.snapshots.load(Ordering::SeqCst) == 0 && began.elapsed() < Duration::from_secs(2) {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert_eq!(
        f.snapshots.load(Ordering::SeqCst),
        1,
        "a snapshot is in flight"
    );
    let stop = Instant::now();
    stt.process(Frame::VadStopped { stop_secs: 0.2 }, Direction::Down, &out)
        .await;
    let waited = stop.elapsed();
    let frames = drain(&mut rx).await;
    assert!(
        frames
            .iter()
            .any(|f| matches!(f, Frame::Transcript(t) if t == SCRIPT)),
        "{frames:?}"
    );
    assert!(
        waited < Duration::from_millis(300),
        "the final waited {waited:?} for a snapshot"
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        f.stopped.load(Ordering::SeqCst),
        1,
        "the snapshot was stopped part-way"
    );
    let late = drain(&mut rx).await;
    assert!(
        partials(&frames).is_empty() && partials(&late).is_empty(),
        "{late:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_partial_words_where_they_were_not_asked_for_or_are_stale() {
    // (case, partials on, Ghost speaking, how the segment ends)
    #[derive(Debug, Clone, Copy)]
    enum Ends {
        Stop,
        Cancel,
        End,
    }
    let cases: &[(&str, bool, bool, Ends)] = &[
        (
            "not asked for (the passive wake, a session)",
            false,
            false,
            Ends::Stop,
        ),
        ("while Ghost speaks (its own echo)", true, true, Ends::Stop),
        ("cancelled mid-segment", true, false, Ends::Cancel),
        ("the session ended mid-segment", true, false, Ends::End),
    ];
    for &(name, on, ghost, ends) in cases {
        // Snapshots take 150 ms, so one is in flight when a cancel comes.
        let f = fake(150, 0);
        let speaking = Speaking::new();
        speaking.set(ghost);
        let mut stt = stage(&f, on.then(config)).with_speaking(speaking);
        let (out, mut rx) = Out::capture();
        speak(&mut stt, &out, 0.6, 2).await;
        match ends {
            Ends::Stop => {
                stt.process(Frame::VadStopped { stop_secs: 0.2 }, Direction::Down, &out)
                    .await
            }
            Ends::Cancel => stt.process(Frame::Cancel, Direction::Down, &out).await,
            Ends::End => stt.process(Frame::End, Direction::Down, &out).await,
        }
        let before = partials(&drain(&mut rx).await).len();
        tokio::time::sleep(Duration::from_millis(400)).await;
        let after = partials(&drain(&mut rx).await);
        match (on, ghost, ends) {
            (false, ..) | (_, true, _) => {
                assert_eq!(before, 0, "{name}");
                assert!(after.is_empty(), "{name}: {after:?}");
                assert_eq!(
                    f.snapshots.load(Ordering::SeqCst),
                    0,
                    "{name}: no snapshot read"
                );
            }
            _ => assert!(
                after.is_empty(),
                "{name}: published after it ended: {after:?}"
            ),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_snapshot_never_waits_for_the_model_and_a_waited_read_is_never_queued_behind_one() {
    // The model held by someone else's read: a due snapshot is skipped, not queued, and
    // taken again (with the newest audio) once the model is free.
    let f = fake(0, 0);
    let mut stt = stage(&f, Some(config()));
    let (out, mut rx) = Out::capture();
    let held = f.model.clone();
    let (tx, rx_done) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let _g = held.lock().unwrap();
        let _ = rx_done.recv_timeout(Duration::from_secs(5));
    });
    speak(&mut stt, &out, 1.0, 2).await;
    assert_eq!(
        f.snapshots.load(Ordering::SeqCst),
        0,
        "nothing read while the model is held"
    );
    assert!(partials(&drain(&mut rx).await).is_empty());
    tx.send(()).unwrap();
    holder.join().unwrap();
    // The next frames take the snapshot that was due.
    speak_more(&mut stt, &out, 0.3).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(f.snapshots.load(Ordering::SeqCst) >= 1);
    stt.process(Frame::Cancel, Direction::Down, &out).await;
}

async fn speak_more(stt: &mut ParakeetStt, out: &Out, secs: f64) {
    for _ in 0..((secs / 0.02).round() as usize) {
        stt.process(
            Frame::AudioIn(Audio::new(vec![0; 320], 16_000)),
            Direction::Down,
            out,
        )
        .await;
        tokio::time::sleep(Duration::from_millis(3)).await;
    }
}
