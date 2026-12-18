//! The coordinator over a fake host: a microphone that plays what the test says, a
//! recognizer that reads a fixed sentence (or waits to be let go), and the tray's composer,
//! a fake desktop that records every live view it was shown (C5: a command's words end as a
//! private draft there, never on the clipboard).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::stt::{Audio, Recognizer};

use super::*;

/// Frames of `value`, 20 ms each; `fast` gives them as quickly as they are asked for.
struct Mic {
    value: i16,
    fast: bool,
    frames: Option<usize>,
    /// Gives this many frames, then nothing ever again (a capture that stalls).
    stall_after: Option<usize>,
    /// Gives this many frames, then panics (a fault in the recording).
    panic_after: Option<usize>,
    open: Arc<AtomicUsize>,
}

#[async_trait]
impl MediaIn for Mic {
    async fn next_frame(&mut self) -> Option<Audio> {
        if let Some(n) = self.panic_after.as_mut() {
            if *n == 0 {
                panic!("a fault in the capture");
            }
            *n -= 1;
        }
        if let Some(n) = self.stall_after.as_mut() {
            if *n == 0 {
                std::future::pending::<()>().await;
            }
            *n -= 1;
        }
        if let Some(n) = self.frames.as_mut() {
            if *n == 0 {
                return None;
            }
            *n -= 1;
        }
        if self.fast {
            tokio::task::yield_now().await;
        } else {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Some(Audio::new(vec![self.value; 320], RATE))
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.open.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Reads `text`; with `gate` set, waits until it is let go.
struct Reader {
    text: String,
    gate: Option<Arc<AtomicBool>>,
    reads: Arc<AtomicUsize>,
    /// Snapshots of the open piece, for its partial words in the live view.
    snapshots: Arc<AtomicUsize>,
    /// The longest read asked for, in samples (the trailing silence included).
    longest: Arc<Mutex<usize>>,
}

impl Recognizer for Reader {
    fn transcribe(&mut self, audio: &[f32]) -> ghost_infer::Result<String> {
        {
            let mut l = self.longest.lock().unwrap();
            *l = (*l).max(audio.len());
        }
        if let Some(g) = &self.gate {
            while !g.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        self.reads.fetch_add(1, Ordering::SeqCst);
        Ok(self.text.clone())
    }

    /// A snapshot of the open piece (`partial`) is not a piece's read: what it
    /// shows is the live view's only, and the reads counted here are the pieces'.
    fn transcribe_words(
        &mut self,
        _audio: &[f32],
        preempt: &ghost_infer::parakeet::Preempt,
    ) -> ghost_infer::Result<Option<Vec<super::partial::HeardWord>>> {
        if preempt.is_set() {
            return Ok(None);
        }
        self.snapshots.fetch_add(1, Ordering::SeqCst);
        Ok(Some(
            self.text
                .split_whitespace()
                .map(|w| super::partial::HeardWord {
                    text: w.to_string(),
                    span: None,
                })
                .collect(),
        ))
    }
}

/// The tray's composer: open (a desktop is there to hold a draft) unless closed, and every
/// live view it was shown, in order.
struct Composer {
    open: AtomicBool,
    views: Mutex<Vec<DictationLiveView>>,
}

impl Default for Composer {
    fn default() -> Self {
        Self {
            open: AtomicBool::new(true),
            views: Mutex::new(Vec::new()),
        }
    }
}

impl Composer {
    /// No desktop running.
    fn closed() -> Self {
        let c = Self::default();
        c.open.store(false, Ordering::SeqCst);
        c
    }

    /// The drafts handed over, each the final view's text.
    fn drafts(&self) -> Vec<String> {
        self.views
            .lock()
            .unwrap()
            .iter()
            .filter(|v| v.scene == DictationScene::Draft)
            .filter_map(|v| v.text.clone())
            .collect()
    }

    /// The scenes shown, a run of the same one counted once.
    fn scenes(&self) -> Vec<DictationScene> {
        let mut out: Vec<DictationScene> = Vec::new();
        for v in self.views.lock().unwrap().iter() {
            if out.last() != Some(&v.scene) {
                out.push(v.scene);
            }
        }
        out
    }
}

impl Live for Composer {
    fn available(&self) -> bool {
        self.open.load(Ordering::SeqCst)
    }
    fn show(&self, view: DictationLiveView) {
        self.views.lock().unwrap().push(view);
    }
}

/// A coordinator whose desktop is `composer`; nothing else of `Parts` (no typing, no tidy).
fn coordinator(
    host: Arc<Fake>,
    composer: &Arc<Composer>,
    notes: &Arc<Notes>,
    limit: Duration,
) -> Arc<Dictation> {
    Dictation::with_parts(
        host,
        notes.clone(),
        Parts {
            live: composer.clone(),
            ..Parts::default()
        },
        limit,
    )
}

#[derive(Default)]
struct Notes(Mutex<Vec<Note>>);

impl Notifier for Notes {
    fn show(&self, note: Note) {
        self.0.lock().unwrap().push(note);
    }
}

struct Fake {
    refusal: Mutex<Option<DictationReason>>,
    model: SharedRecognizer,
    fast: bool,
    frames: Option<usize>,
    stall_after: Option<usize>,
    panic_after: Option<usize>,
    /// While set, `open` waits for it to be let go (a capture slow to open).
    open_gate: Option<Arc<AtomicBool>>,
    /// Opens begun.
    opening: Arc<AtomicUsize>,
    /// Captures open now.
    open: Arc<AtomicUsize>,
    /// Holds of the passive loop's microphone alive now.
    held: Arc<AtomicUsize>,
    /// The timing records kept (#197).
    timed: Mutex<Vec<serde_json::Value>>,
}

#[async_trait]
impl Host for Fake {
    fn refusal(&self, _origin: Origin) -> Option<DictationReason> {
        *self.refusal.lock().unwrap()
    }
    fn still_allowed(&self, _origin: Origin) -> Option<DictationReason> {
        *self.refusal.lock().unwrap()
    }
    async fn take_mic(&self) -> Result<MicHold, DictationReason> {
        self.held.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        let held = self.held.clone();
        tokio::spawn(async move {
            let _ = rx.await;
            held.fetch_sub(1, Ordering::SeqCst);
        });
        Ok(MicHold(Some(tx)))
    }
    async fn open(&self) -> Result<Box<dyn MediaIn>, DictationReason> {
        self.opening.fetch_add(1, Ordering::SeqCst);
        self.open.fetch_add(1, Ordering::SeqCst);
        if let Some(g) = &self.open_gate {
            while !g.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
        Ok(Box::new(Mic {
            value: 900,
            fast: self.fast,
            frames: self.frames,
            stall_after: self.stall_after,
            panic_after: self.panic_after,
            open: self.open.clone(),
        }))
    }
    fn recognizer(&self) -> Option<SharedRecognizer> {
        Some(self.model.clone())
    }
    fn timing(&self, record: serde_json::Value) {
        self.timed.lock().unwrap().push(record);
    }
    fn dictate_into(&self) -> DictationInto {
        DictationInto::Ghost
    }
}

struct World {
    d: Arc<Dictation>,
    host: Arc<Fake>,
    composer: Arc<Composer>,
    notes: Arc<Notes>,
    gate: Arc<AtomicBool>,
    reads: Arc<AtomicUsize>,
    snapshots: Arc<AtomicUsize>,
    longest: Arc<Mutex<usize>>,
}

fn world_with(text: &str, gated: bool, fast: bool, limit: Duration, composer: Composer) -> World {
    let gate = Arc::new(AtomicBool::new(!gated));
    let reads = Arc::new(AtomicUsize::new(0));
    let longest = Arc::new(Mutex::new(0));
    let snapshots = Arc::new(AtomicUsize::new(0));
    let model: SharedRecognizer = Arc::new(Mutex::new(Reader {
        text: text.into(),
        gate: Some(gate.clone()),
        reads: reads.clone(),
        snapshots: snapshots.clone(),
        longest: longest.clone(),
    }));
    let host = Arc::new(Fake {
        refusal: Mutex::new(None),
        model,
        fast,
        frames: None,
        stall_after: None,
        panic_after: None,
        open_gate: None,
        opening: Arc::new(AtomicUsize::new(0)),
        open: Arc::new(AtomicUsize::new(0)),
        held: Arc::new(AtomicUsize::new(0)),
        timed: Mutex::new(Vec::new()),
    });
    let composer = Arc::new(composer);
    let notes = Arc::new(Notes::default());
    let d = coordinator(host.clone(), &composer, &notes, limit);
    World {
        d,
        host,
        composer,
        notes,
        gate,
        reads,
        snapshots,
        longest,
    }
}

fn world(text: &str) -> World {
    world_with(text, false, false, LIMIT, Composer::default())
}

async fn settle(what: impl Fn() -> bool) {
    for _ in 0..400 {
        if what() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("never settled");
}

fn outcome(v: &DictationView) -> (DictationOutcome, Option<DictationReason>) {
    let r = v.result.expect("a result");
    (r.outcome, r.reason)
}

#[tokio::test]
async fn a_command_reads_once_cleans_up_and_lands_in_the_composer_as_a_draft() {
    let w = world("Um, so pick up milk.\nAnd eggs.");
    let v = w.d.start().await;
    assert_eq!(v.state, DictationState::Recording);
    assert!(v.result.is_none());
    assert!(v.first_frame_ms.is_some());
    assert_eq!(w.host.open.load(Ordering::SeqCst), 1);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let v = w.d.stop().await;
    assert_eq!(v.state, DictationState::Idle);
    let r = v.result.unwrap();
    // The host would have the key's words typed (`dictate_into` is the cursor): a command's
    // never are, and never reach the clipboard.
    assert_eq!(r.outcome, DictationOutcome::Draft);
    assert_eq!(r.reason, None, "no typing was tried");
    assert!(!r.clipboard);
    assert_eq!(w.composer.drafts(), ["So pick up milk. And eggs."]);
    assert_eq!(
        w.composer.scenes(),
        [
            DictationScene::Starting,
            DictationScene::Listening,
            DictationScene::Writing,
            DictationScene::Draft
        ]
    );
    {
        let views = w.composer.views.lock().unwrap();
        assert!(
            views
                .iter()
                .all(|v| !v.key && v.into == DictationInto::Ghost),
            "a command's views are the composer's"
        );
        let last = views.last().unwrap();
        assert_eq!(
            last.sentence.as_deref(),
            Some("Open Ghost to edit or copy your draft.")
        );
    }
    assert_eq!(r.chars, "So pick up milk. And eggs.".len());
    assert!(r.seconds > 0.05, "{}", r.seconds);
    assert!(r.read_ms.is_some() && r.queue_ms.is_some());
    // the capture is closed and the passive loop has the microphone back
    settle(|| w.host.open.load(Ordering::SeqCst) == 0).await; // closed off the runtime (ADR 0077)
    settle(|| w.host.held.load(Ordering::SeqCst) == 0).await;
    assert_eq!(w.reads.load(Ordering::SeqCst), 1, "one whole read");
    assert_eq!(
        *w.notes.0.lock().unwrap(),
        [Note::Recording, Note::Ended(r)]
    );
    // the last result is there to read, as kinds and numbers
    assert_eq!(w.d.view().result, Some(r));

    // #197: what dictation measured, as one record beside the turns', with a count and never
    // its words.
    let timed = w.host.timed.lock().unwrap().clone();
    assert_eq!(timed.len(), 1);
    let rec = &timed[0];
    assert_eq!(rec["kind"], "dictation");
    assert_eq!(rec["origin"], "command");
    assert_eq!(rec["outcome"], "draft");
    assert_eq!(rec["reason"], serde_json::Value::Null);
    assert_eq!(rec["chars"], r.chars);
    assert_eq!(rec["first_frame_ms"], r.first_frame_ms.unwrap());
    assert_eq!(rec["last_read_ms"], r.read_ms.unwrap());
    assert_eq!(
        rec["tidy"],
        serde_json::json!("none"),
        "with NoReviewer, tidy reports none"
    );
    assert!(rec["mic_ms"].is_u64() && rec["open_ms"].is_u64() && rec["wait_ms"].is_u64());
    assert!(rec["deliver_ms"].is_u64());
    let text = rec.to_string().to_lowercase();
    for word in ["milk", "eggs", "pick"] {
        assert!(!text.contains(word), "{word}: {text}");
    }
    // A cancelled one read nothing and keeps nothing.
    w.d.start().await;
    w.d.cancel(DictationReason::Operator).await;
    assert_eq!(w.host.timed.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn start_stop_and_cancel_are_idempotent_and_a_second_start_is_refused() {
    let w = world_with("Hello there.", true, false, LIMIT, Composer::default());
    assert_eq!(
        outcome(&w.d.stop().await),
        (
            DictationOutcome::Refused,
            Some(DictationReason::NotDictating)
        )
    );
    assert_eq!(
        outcome(&w.d.cancel(DictationReason::Operator).await),
        (
            DictationOutcome::Refused,
            Some(DictationReason::NotDictating)
        )
    );
    w.d.start().await;
    assert_eq!(
        outcome(&w.d.start().await),
        (
            DictationOutcome::Refused,
            Some(DictationReason::AlreadyDictating)
        )
    );
    assert_eq!(w.host.open.load(Ordering::SeqCst), 1, "no second capture");
    // stop while the read is held: a start, a toggle and a second stop wait or refuse
    let d = w.d.clone();
    let stopping = tokio::spawn(async move { d.stop().await });
    settle(|| w.d.state() == DictationState::Reading).await;
    assert_eq!(
        outcome(&w.d.start().await),
        (
            DictationOutcome::Refused,
            Some(DictationReason::StillReading)
        )
    );
    assert_eq!(
        outcome(&w.d.toggle().await),
        (
            DictationOutcome::Refused,
            Some(DictationReason::StillReading)
        )
    );
    let d = w.d.clone();
    let again = tokio::spawn(async move { d.stop().await });
    w.gate.store(true, Ordering::SeqCst);
    let first = stopping.await.unwrap();
    let second = again.await.unwrap();
    assert_eq!(outcome(&first).0, DictationOutcome::Draft);
    assert_eq!(
        first.result, second.result,
        "the second stop answers with the same read"
    );
    assert_eq!(w.reads.load(Ordering::SeqCst), 1);
    assert_eq!(w.composer.drafts().len(), 1);
}

#[tokio::test]
async fn a_cancelled_recording_or_read_keeps_nothing_even_when_the_read_finishes_late() {
    let w = world("Never read.");
    w.d.start().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    let v = w.d.cancel(DictationReason::ListeningTurnedOff).await;
    assert_eq!(
        outcome(&v),
        (
            DictationOutcome::Cancelled,
            Some(DictationReason::ListeningTurnedOff)
        )
    );
    settle(|| w.host.open.load(Ordering::SeqCst) == 0).await;
    settle(|| w.host.held.load(Ordering::SeqCst) == 0).await;
    assert_eq!(w.reads.load(Ordering::SeqCst), 0, "nothing was read");
    assert!(w.composer.drafts().is_empty());
    w.d.end(DictationReason::Stopping).await; // nothing going on: nothing to do
    assert_eq!(
        w.d.view().result.unwrap().reason,
        Some(DictationReason::ListeningTurnedOff)
    );

    let w = world_with("Do not paste me.", true, false, LIMIT, Composer::default());
    w.d.start().await;
    let d = w.d.clone();
    let stopping = tokio::spawn(async move { d.stop().await });
    settle(|| w.d.state() == DictationState::Reading).await;
    let v = w.d.cancel(DictationReason::Operator).await;
    assert_eq!(v.state, DictationState::Idle);
    assert_eq!(
        outcome(&v),
        (DictationOutcome::Cancelled, Some(DictationReason::Operator))
    );
    // a new dictation starts while the old read is still running
    let started = w.d.start().await;
    assert_eq!(started.state, DictationState::Recording);
    w.gate.store(true, Ordering::SeqCst);
    let late = stopping.await.unwrap();
    assert_eq!(outcome(&late).0, DictationOutcome::Cancelled);
    assert!(
        w.composer.drafts().is_empty(),
        "nothing reached the composer"
    );
    assert_eq!(
        w.d.state(),
        DictationState::Recording,
        "the new one goes on"
    );
    w.d.cancel(DictationReason::Operator).await;
}

#[tokio::test]
async fn the_limit_or_the_microphone_ending_stops_it_and_what_was_said_is_read() {
    let w = world_with(
        "A long thought.",
        false,
        true,
        Duration::from_millis(500),
        Composer::default(),
    );
    w.d.start().await;
    settle(|| w.d.view().result.is_some()).await;
    let r = w.d.view().result.unwrap();
    assert_eq!(r.outcome, DictationOutcome::Draft);
    assert_eq!(r.reason, Some(DictationReason::Limit));
    assert!((r.seconds - 0.5).abs() < 1e-9, "{}", r.seconds);
    assert_eq!(w.d.state(), DictationState::Idle);
    settle(|| w.host.open.load(Ordering::SeqCst) == 0).await; // closed off the runtime (ADR 0077)
    // stopping after the limit has nothing to stop
    assert_eq!(
        outcome(&w.d.stop().await).1,
        Some(DictationReason::NotDictating)
    );

    // Finding 8: the limit is a time as well as a count of samples.
    let host = host_with(w.host.model.clone(), |f| f.stall_after = Some(2));
    let d = coordinator(
        host.clone(),
        &w.composer,
        &w.notes,
        Duration::from_millis(300),
    );
    d.start().await;
    let ended = tokio::time::timeout(Duration::from_secs(3), async {
        while d.view().result.is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(ended.is_ok(), "a stalled capture never ended");
    assert_eq!(
        d.view().result.unwrap().reason,
        Some(DictationReason::Limit)
    );
    settle(|| host.open.load(Ordering::SeqCst) == 0).await; // closed off the runtime (ADR 0077)

    // The microphone going away ends it and reads what there is.
    let host = host_with(w.host.model.clone(), |f| f.frames = Some(3));
    let d = coordinator(host.clone(), &w.composer, &w.notes, LIMIT);
    d.start().await;
    settle(|| d.view().result.is_some()).await;
    let r = d.view().result.unwrap();
    assert_eq!(r.outcome, DictationOutcome::Draft);
    assert_eq!(r.reason, Some(DictationReason::MicrophoneEnded));
}

#[tokio::test]
async fn speech_with_no_pause_is_read_a_piece_at_a_time_and_never_held_whole() {
    // Ten minutes from 2026-12-09: what a dictation holds must not grow with it. With no pause
    // to cut at (no speech detector here), the audio is cut every PIECE_MOST and read while
    // recording goes on, so no read is ever longer than a piece.
    let w = world_with(
        "A long thought.",
        false,
        true,
        Duration::from_secs(75),
        Composer::default(),
    );
    w.d.start().await;
    settle_long(|| w.d.view().result.is_some()).await;
    let r = w.d.view().result.unwrap();
    assert_eq!(r.outcome, DictationOutcome::Draft);
    assert_eq!(r.reason, Some(DictationReason::Limit));
    assert!((r.seconds - 75.0).abs() < 1e-9, "{}", r.seconds);
    // 75 s in pieces of at most 30 s: three reads at least, the last at the end.
    let reads = w.reads.load(Ordering::SeqCst);
    assert!((3..=8).contains(&reads), "{reads} reads");
    let longest = *w.longest.lock().unwrap();
    assert!(
        longest <= samples_in(PIECE_MOST) + samples_in(TRAILING_PAD),
        "a read of {longest} samples"
    );
    let drafts = w.composer.drafts();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].matches("A long thought.").count(), reads);
    // While a piece runs on, its partial words reach the live view, and only it.
    assert!(w.snapshots.load(Ordering::SeqCst) > 0);
    let first = w
        .composer
        .views
        .lock()
        .unwrap()
        .iter()
        .find_map(|v| v.text.clone());
    assert_eq!(
        first.as_deref(),
        Some("A long thought."),
        "the first words shown"
    );
}

/// The trailing silence every read is given (`read` adds it).
const TRAILING_PAD: Duration = Duration::from_millis((TRAILING_SECS * 1000.0) as u64);

async fn settle_long(what: impl Fn() -> bool) {
    for _ in 0..2_000 {
        if what() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never settled");
}

#[test]
fn a_piece_with_no_pause_is_cut_at_its_quietest_moment_and_keeps_the_rest() {
    let second = RATE as usize;
    // Loud everywhere but a quiet stretch from 25.0 s to 25.2 s.
    let mut s = vec![8_000i16; 30 * second];
    for x in &mut s[25 * second..25 * second + second / 5] {
        *x = 10;
    }
    let at = quietest_cut(&s, 10 * second);
    assert!(
        (25 * second..25 * second + second / 5).contains(&at),
        "cut at {:.3} s",
        at as f64 / second as f64
    );
    // The quiet before the window is not chosen.
    let mut s = vec![8_000i16; 30 * second];
    for x in &mut s[5 * second..6 * second] {
        *x = 0;
    }
    assert!(quietest_cut(&s, 10 * second) >= 20 * second);
    // Too short to choose: its end.
    assert_eq!(quietest_cut(&[1, 2, 3], 10 * second), 3);
    // A split keeps what comes after the cut.
    let mut rest = Zeroizing::new((0..10i16).collect::<Vec<_>>());
    let piece = split_piece(&mut rest, 6, Zeroizing::new(Vec::with_capacity(16)));
    assert_eq!(*piece, [0, 1, 2, 3, 4, 5]);
    assert_eq!(*rest, [6, 7, 8, 9]);
    let piece = split_piece(&mut rest, 99, Zeroizing::new(Vec::new()));
    assert_eq!(*piece, [6, 7, 8, 9]);
    assert!(rest.is_empty());
}

#[tokio::test]
async fn a_refusal_opens_nothing_and_says_why() {
    for why in [
        DictationReason::NotListening,
        DictationReason::Busy,
        DictationReason::HearingTest,
        DictationReason::NoSpeechModel,
        DictationReason::NoMicrophone,
    ] {
        let w = world("Hello.");
        *w.host.refusal.lock().unwrap() = Some(why);
        let v = w.d.start().await;
        assert_eq!(v.state, DictationState::Idle);
        assert_eq!(outcome(&v), (DictationOutcome::Refused, Some(why)));
        settle(|| w.host.open.load(Ordering::SeqCst) == 0).await; // closed off the runtime (ADR 0077)
        assert_eq!(w.host.held.load(Ordering::SeqCst), 0);
        assert_eq!(
            *w.notes.0.lock().unwrap(),
            [Note::Ended(DictationResult::refused(why))]
        );
    }
}

#[tokio::test]
async fn nothing_heard_and_no_desktop_are_said_as_such() {
    let w = world("Um. Uh.");
    w.d.start().await;
    let v = w.d.stop().await;
    assert_eq!(outcome(&v), (DictationOutcome::NothingHeard, None));
    assert!(w.composer.drafts().is_empty());

    // C5: no desktop to hold the draft, so a command is refused before the microphone opens.
    let w = world_with("Hello.", false, false, LIMIT, Composer::closed());
    let v = w.d.start().await;
    assert_eq!(v.state, DictationState::Idle);
    assert_eq!(
        outcome(&v),
        (DictationOutcome::Refused, Some(DictationReason::NoDesktop))
    );
    assert_eq!(w.host.opening.load(Ordering::SeqCst), 0, "nothing opened");
    assert_eq!(w.host.held.load(Ordering::SeqCst), 0);
    assert_eq!(w.reads.load(Ordering::SeqCst), 0);
    assert_eq!(
        *w.notes.0.lock().unwrap(),
        [Note::Ended(DictationResult::refused(
            DictationReason::NoDesktop
        ))]
    );

    // The desktop went away while recording: what was read is dropped, never kept elsewhere.
    let w = world("Hello.");
    w.d.start().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    w.composer.open.store(false, Ordering::SeqCst);
    let v = w.d.stop().await;
    assert_eq!(
        outcome(&v),
        (DictationOutcome::Refused, Some(DictationReason::NoDesktop))
    );
    assert_eq!(v.result.unwrap().chars, 6);
    assert!(w.composer.drafts().is_empty(), "no draft was kept");
    assert!(
        w.composer
            .views
            .lock()
            .unwrap()
            .iter()
            .all(|v| v.text.is_none()),
        "no view carried the words"
    );
    settle(|| w.host.open.load(Ordering::SeqCst) == 0).await;
    settle(|| w.host.held.load(Ordering::SeqCst) == 0).await;
}

#[tokio::test]
async fn toggle_starts_then_stops() {
    let w = world("Toggle me.");
    assert_eq!(w.d.toggle().await.state, DictationState::Recording);
    let v = w.d.toggle().await;
    assert_eq!(outcome(&v).0, DictationOutcome::Draft);
    assert_eq!(w.composer.drafts(), ["Toggle me."]);
}

#[test]
fn the_read_is_the_recognize_path() {
    // Dictation times the wait for the model and the read apart, so it takes the lock
    // itself; what Parakeet is given must stay what `stt::recognize` gives it for a segment
    // with its trailing silence: the same samples, dithered the same way.
    struct Echo;
    impl Recognizer for Echo {
        fn transcribe(&mut self, audio: &[f32]) -> ghost_infer::Result<String> {
            let sum: f64 = audio.iter().map(|&x| f64::from(x) * 1e6).sum();
            Ok(format!(" {} {sum:.3} ", audio.len()))
        }
    }
    let model: SharedRecognizer = Arc::new(Mutex::new(Echo));
    let samples: Vec<i16> = (0..8000).map(|i| ((i * 37) % 2000) as i16 - 1000).collect();
    let (ours, _, _) = read(&model, &samples);
    let mut audio = ghost_infer::audio::to_f32(&samples);
    audio.extend(std::iter::repeat_n(
        0.0f32,
        (TRAILING_SECS * f64::from(RATE)) as usize,
    ));
    let theirs = super::stt::recognize(&model, &audio, true).unwrap();
    assert_eq!(ours.as_str(), theirs);
}

#[tokio::test]
async fn a_lease_is_given_back_when_the_hold_drops_and_withdrawn_when_nobody_takes_it() {
    let leases = Arc::new(Leases::default());
    // nobody takes it: withdrawn, so a later loop does not grant a stale one
    assert!(leases.ask(Duration::from_millis(50)).await.is_none());
    let l2 = leases.clone();
    let taker = tokio::spawn(async move {
        let lease = l2.next().await;
        lease.granted.send(()).unwrap();
        lease.release.await.is_ok()
    });
    let hold = leases.ask(Duration::from_secs(2)).await.expect("granted");
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(
        !taker.is_finished(),
        "the loop waits while dictation holds it"
    );
    drop(hold);
    assert!(taker.await.unwrap(), "dropping the hold gives it back");
}

#[test]
fn the_command_line_says_kinds_and_numbers() {
    let recording = DictationView {
        state: DictationState::Recording,
        limit_secs: 30.0,
        recording_secs: Some(0.0),
        first_frame_ms: Some(41),
        result: None,
    };
    let (line, code) = describe(&recording);
    assert_eq!(code, 0);
    assert!(line.contains("41 ms"), "{line}");
    let done = DictationView {
        state: DictationState::Idle,
        recording_secs: None,
        first_frame_ms: None,
        result: Some(DictationResult {
            seconds: 4.2,
            chars: 17,
            first_frame_ms: Some(41),
            queue_ms: Some(0),
            read_ms: Some(160),
            ..DictationResult::of(DictationOutcome::Draft, None)
        }),
        ..recording
    };
    let (line, code) = describe(&done);
    assert_eq!(code, 0);
    assert!(
        line.starts_with("Open Ghost to edit or copy your draft."),
        "{line}"
    );
    assert!(line.contains("160 ms"), "{line}");
    let refused = DictationView {
        result: Some(DictationResult::refused(DictationReason::NotListening)),
        ..done
    };
    assert_eq!(
        describe(&refused),
        (
            "Ghost isn't listening. Turn listening on to dictate.".to_string(),
            1
        )
    );
    // The limit is said in minutes.
    assert_eq!(span(600.0), "10 minutes");
    assert_eq!(span(60.0), "1 minute");
    assert_eq!(span(90.0), "90 seconds");
}

#[tokio::test]
async fn status_says_the_dictation_going_on_not_the_last_one() {
    // #177: `GET /dictation` carries the last result beside the state, and the status
    // printed that result while a new dictation recorded, so a shortcut's script read
    // "Dictation cancelled" and started again instead of stopping.
    let w = world_with("Hello there.", true, false, LIMIT, Composer::default());
    let (line, code) = describe_status(&w.d.view());
    assert_eq!((line.as_str(), code), ("Not dictating.", 0));
    w.d.start().await;
    w.d.cancel(DictationReason::Operator).await;
    let (line, code) = describe_status(&w.d.view());
    assert_eq!(code, 0, "the status answered: {line}");
    assert!(line.starts_with("Not dictating."), "{line}");
    assert!(line.contains("cancelled"), "how the last one ended: {line}");

    w.d.start().await;
    let v = w.d.view();
    assert_eq!(v.state, DictationState::Recording);
    assert!(
        v.result.is_some(),
        "the last result is still beside the state"
    );
    let (line, code) = describe_status(&v);
    assert!(line.starts_with("Dictating:"), "{line}");
    assert_eq!(code, 0);

    let d = w.d.clone();
    let stopping = tokio::spawn(async move { d.stop().await });
    settle(|| w.d.state() == DictationState::Reading).await;
    let (line, code) = describe_status(&w.d.view());
    assert_eq!((line.as_str(), code), ("Writing it down…", 0));
    w.gate.store(true, Ordering::SeqCst);
    stopping.await.unwrap();
    let (line, _) = describe_status(&w.d.view());
    assert!(
        line.starts_with("Not dictating. Last time: Open Ghost to edit or copy your draft."),
        "{line}"
    );

    // A request still answers with its own result: a second start is refused.
    w.d.start().await;
    let (line, code) = describe(&w.d.start().await);
    assert_eq!(
        (line.as_str(), code),
        ("Already dictating. Stop it first.", 0)
    );
    w.d.cancel(DictationReason::Operator).await;
}

fn host_with(model: SharedRecognizer, tweak: impl FnOnce(&mut Fake)) -> Arc<Fake> {
    let mut f = Fake {
        refusal: Mutex::new(None),
        model,
        fast: false,
        frames: None,
        stall_after: None,
        panic_after: None,
        open_gate: None,
        opening: Arc::new(AtomicUsize::new(0)),
        open: Arc::new(AtomicUsize::new(0)),
        held: Arc::new(AtomicUsize::new(0)),
        timed: Mutex::new(Vec::new()),
    };
    tweak(&mut f);
    Arc::new(f)
}

#[tokio::test]
async fn listening_off_or_a_session_while_the_microphone_opens_cancels_the_start() {
    // A start between asking for the microphone and its first frame is a dictation too.
    // Ending it (listening off, a session, Ghost stopping) returns at once and the start
    // never turns into a recording; the open under way is let finish and what it opened is
    // closed, then the microphone given back. (Who waits for that closing is the passive
    // loop, through the live-capture registry: `barrier_tests`.)
    for why in [
        DictationReason::ListeningTurnedOff,
        DictationReason::SessionOpened,
        DictationReason::Stopping,
    ] {
        let w = world("Never.");
        let gate = Arc::new(AtomicBool::new(false));
        let host = host_with(w.host.model.clone(), |f| f.open_gate = Some(gate.clone()));
        let d = coordinator(host.clone(), &w.composer, &w.notes, LIMIT);
        let starting = tokio::spawn({
            let d = d.clone();
            async move { d.start().await }
        });
        settle(|| host.opening.load(Ordering::SeqCst) == 1).await;
        assert_ne!(
            d.state(),
            DictationState::Idle,
            "a start under way is not idle"
        );
        let ending = tokio::spawn({
            let d = d.clone();
            async move { d.end(why).await }
        });
        tokio::time::timeout(Duration::from_secs(1), ending)
            .await
            .expect("an end does not wait for an open")
            .unwrap();
        assert_eq!(d.state(), DictationState::Idle);
        assert_eq!(host.held.load(Ordering::SeqCst), 1, "still opening: held");
        gate.store(true, Ordering::SeqCst); // the open completes after the cancel
        settle(|| host.open.load(Ordering::SeqCst) == 0).await; // and is closed
        settle(|| host.held.load(Ordering::SeqCst) == 0).await;
        let v = starting.await.unwrap();
        assert_eq!(v.state, DictationState::Idle);
        assert_eq!(outcome(&v), (DictationOutcome::Cancelled, Some(why)));
        assert_eq!(d.state(), DictationState::Idle);
        settle(|| host.open.load(Ordering::SeqCst) == 0).await; // closed off the runtime (ADR 0077)
    }

    // Finding 1: the passive loop's wait ends when listening goes off; a start that then
    // finishes opening must check again and not record.
    // Finding 1: the passive loop's wait ends when listening goes off; a start that then
    // finishes opening must check again and not record.
    let w = world("Never.");
    let gate = Arc::new(AtomicBool::new(false));
    let host = host_with(w.host.model.clone(), |f| f.open_gate = Some(gate.clone()));
    let d = coordinator(host.clone(), &w.composer, &w.notes, LIMIT);
    let starting = tokio::spawn({
        let d = d.clone();
        async move { d.start().await }
    });
    settle(|| host.opening.load(Ordering::SeqCst) == 1).await;
    *host.refusal.lock().unwrap() = Some(DictationReason::NotListening);
    gate.store(true, Ordering::SeqCst);
    let v = starting.await.unwrap();
    assert_eq!(v.state, DictationState::Idle);
    assert_eq!(outcome(&v).1, Some(DictationReason::NotListening));
    settle(|| host.open.load(Ordering::SeqCst) == 0).await; // closed off the runtime (ADR 0077)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_request_dropped_mid_open_changes_nothing() {
    // The re-check, design 4: the coordinator owns a dictation, not the request. A request
    // dropped while the microphone opens (the CLI killed, the HTTP client gone) leaves the
    // start to finish or settle by itself; the stage never stays Starting.
    let w = world("Hello.");
    let gate = Arc::new(AtomicBool::new(false));
    let host = host_with(w.host.model.clone(), |f| f.open_gate = Some(gate.clone()));
    let d = coordinator(host.clone(), &w.composer, &w.notes, LIMIT);
    let request = tokio::spawn({
        let d = d.clone();
        async move { d.start().await }
    });
    settle(|| host.opening.load(Ordering::SeqCst) == 1).await;
    request.abort();
    let _ = request.await;
    gate.store(true, Ordering::SeqCst);
    settle(|| d.state() == DictationState::Recording).await;
    // the dictation goes on as if the request were there, and ends normally
    let v = d.stop().await;
    assert_eq!(outcome(&v).0, DictationOutcome::Draft);
    settle(|| host.held.load(Ordering::SeqCst) == 0 && host.open.load(Ordering::SeqCst) == 0).await;
    assert_eq!(
        d.start().await.state,
        DictationState::Recording,
        "a later start works"
    );
    d.cancel(DictationReason::Operator).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_panic_in_the_recording_settles_the_stage_and_returns_the_lease() {
    let w = world("Never.");
    let host = host_with(w.host.model.clone(), |f| f.panic_after = Some(3));
    let d = coordinator(host.clone(), &w.composer, &w.notes, LIMIT);
    d.start().await;
    settle(|| d.state() == DictationState::Idle).await;
    settle(|| host.held.load(Ordering::SeqCst) == 0).await;
    assert_eq!(host.open.load(Ordering::SeqCst), 0, "the capture is closed");
    let r = d.view().result.unwrap();
    assert_eq!(
        (r.outcome, r.reason),
        (DictationOutcome::Cancelled, Some(DictationReason::Failed))
    );
    assert!(w.composer.drafts().is_empty());
}
