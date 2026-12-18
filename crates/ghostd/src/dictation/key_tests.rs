//! Dictation from the key (ADR 0077 as amended 2026-11-25): typed (never the clipboard),
//! the model's tidy, the pieces read at pauses and shown live, the sound muted and put back,
//! and the key's exception to Not listening. A fake host whose microphone the test speaks
//! into and goes quiet on, a recognizer that reads one text per piece, and fakes for the
//! typing, the model, the live view and the sound.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::stt::{Audio, Recognizer};

use super::*;

/// 20 ms frames, loud while `talking` is set and silent otherwise.
/// When `scripted` is present, frames come deterministically from the channel
/// instead of wall-clock sleeps so tests cannot race under CPU load.
struct Mic {
    talking: Arc<AtomicBool>,
    frames: Option<usize>,
    scripted: Option<tokio::sync::mpsc::UnboundedReceiver<Audio>>,
    taken: Arc<AtomicUsize>,
}

#[async_trait]
impl MediaIn for Mic {
    async fn next_frame(&mut self) -> Option<Audio> {
        if let Some(rx) = self.scripted.as_mut() {
            let frame = rx.recv().await?;
            self.taken.fetch_add(1, Ordering::SeqCst);
            return Some(frame);
        }
        if let Some(left) = self.frames.as_mut() {
            if *left == 0 {
                return None;
            }
            *left -= 1;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        let v = if self.talking.load(Ordering::SeqCst) {
            4000
        } else {
            0
        };
        self.taken.fetch_add(1, Ordering::SeqCst);
        Some(Audio::new(vec![v; 320], RATE))
    }
}

/// Speech while the frame is loud; the pause ends a piece after three quiet frames.
struct Loud {
    quiet: usize,
}

impl Pauses for Loud {
    fn speaking(&mut self, frame: &[i16]) -> bool {
        if frame.iter().any(|&s| s != 0) {
            self.quiet = 0;
            true
        } else {
            self.quiet += 1;
            self.quiet < 3
        }
    }
}

/// Reads the next of `texts` each time, then empty.
struct Reader {
    texts: Mutex<Vec<&'static str>>,
    reads: Arc<AtomicUsize>,
}

impl Recognizer for Reader {
    fn transcribe(&mut self, _audio: &[f32]) -> ghost_infer::Result<String> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let mut t = self.texts.lock().unwrap();
        Ok(if t.is_empty() {
            String::new()
        } else {
            t.remove(0).to_string()
        })
    }
}

struct Host {
    off: AtomicBool,
    model: SharedRecognizer,
    talking: Arc<AtomicBool>,
    frames: Option<usize>,
    scripted: Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<Audio>>>,
    taken: Arc<AtomicUsize>,
    pieces: bool,
    into: DictationInto,
}

#[async_trait]
impl super::Host for Host {
    // The daemon's rule (`DaemonHost`): not listening refuses a command, not the key.
    fn refusal(&self, origin: Origin) -> Option<DictationReason> {
        (self.off.load(Ordering::SeqCst) && origin != Origin::Key)
            .then_some(DictationReason::NotListening)
    }
    fn still_allowed(&self, origin: Origin) -> Option<DictationReason> {
        self.refusal(origin)
    }
    async fn take_mic(&self) -> Result<MicHold, DictationReason> {
        Ok(MicHold::free())
    }
    async fn open(&self) -> Result<Box<dyn MediaIn>, DictationReason> {
        Ok(Box::new(Mic {
            talking: self.talking.clone(),
            frames: self.frames,
            scripted: self.scripted.lock().unwrap().take(),
            taken: self.taken.clone(),
        }))
    }
    fn recognizer(&self) -> Option<SharedRecognizer> {
        Some(self.model.clone())
    }
    fn pauses(&self) -> Option<Box<dyn Pauses>> {
        self.pieces
            .then(|| Box::new(Loud { quiet: 0 }) as Box<dyn Pauses>)
    }
    fn ready_chime(&self) -> Option<super::Chime> {
        Some(Box::new(|| {}))
    }
    fn done_chime(&self) -> Option<super::Chime> {
        Some(Box::new(|| {}))
    }
    fn dictate_into(&self) -> DictationInto {
        self.into
    }
}

struct Typed {
    typed: Mutex<Vec<String>>,
    fail: bool,
    fail_before_keys: bool,
    ready: AtomicBool,
    /// Every typing tried, failed or not.
    tries: AtomicUsize,
}

impl Default for Typed {
    fn default() -> Self {
        Self {
            typed: Mutex::new(Vec::new()),
            fail: false,
            fail_before_keys: false,
            ready: AtomicBool::new(true),
            tries: AtomicUsize::new(0),
        }
    }
}

#[async_trait]
impl Typer for Typed {
    async fn type_text(&self, text: &str) -> Result<(), DictationReason> {
        self.tries.fetch_add(1, Ordering::SeqCst);
        if self.fail || self.fail_before_keys {
            return Err(DictationReason::TypingFailed);
        }
        self.typed.lock().unwrap().push(text.to_string());
        Ok(())
    }
    fn ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }
    async fn type_once(&self, text: &str, still_there: Check<'_>) -> TypeOnce {
        if !still_there().await {
            return TypeOnce::Moved;
        }
        self.tries.fetch_add(1, Ordering::SeqCst);
        if self.fail_before_keys {
            return TypeOnce::Failed { partial: false };
        }
        if self.fail {
            return TypeOnce::Failed { partial: true };
        }
        self.typed.lock().unwrap().push(text.to_string());
        TypeOnce::Typed
    }
}

/// Which field has the keyboard each time it is asked: the answers in order, the last one
/// from then on.
#[derive(Default)]
struct Keyboard {
    answers: Mutex<Vec<Option<focus::Target>>>,
    asked: AtomicUsize,
}

#[async_trait]
impl focus::Focus for Keyboard {
    async fn editable(&self) -> Option<focus::Target> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let mut a = self.answers.lock().unwrap();
        if a.len() > 1 {
            a.remove(0)
        } else {
            a.first().cloned().flatten()
        }
    }
}

struct Tidy {
    answer: Option<&'static str>,
    asked: AtomicUsize,
    level: u8,
    warmed: AtomicUsize,
}

#[async_trait]
impl Reviewer for Tidy {
    fn level(&self) -> u8 {
        self.level
    }
    async fn warm(&self, _level: u8) -> Option<super::review::Warmed> {
        self.warmed.fetch_add(1, Ordering::SeqCst);
        None
    }
    async fn review(
        &self,
        _text: &str,
        _level: u8,
        _warm: Option<super::review::Warmed>,
    ) -> Option<Zeroizing<String>> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.answer.map(|a| Zeroizing::new(a.to_string()))
    }
}

#[derive(Default)]
struct Views(Mutex<Vec<DictationLiveView>>);

impl Live for Views {
    fn show(&self, view: DictationLiveView) {
        self.0.lock().unwrap().push(view);
    }
}

#[derive(Default)]
struct Sound {
    muted: AtomicUsize,
    restored: AtomicUsize,
    /// What happened, in order: "chime", "mute", "restore".
    order: Mutex<Vec<&'static str>>,
}

impl Muter for Sound {
    fn mute(&self) {
        self.muted.fetch_add(1, Ordering::SeqCst);
        self.order.lock().unwrap().push("mute");
    }
    fn restore(&self) {
        self.restored.fetch_add(1, Ordering::SeqCst);
        self.order.lock().unwrap().push("restore");
    }
    fn chime_then_mute(&self, chime: super::Chime) {
        chime();
        self.order.lock().unwrap().push("chime");
        self.mute();
    }
    fn chime(&self, chime: super::Chime) {
        chime();
        self.order.lock().unwrap().push("done");
    }
}

#[derive(Default)]
struct Notes(Mutex<Vec<Note>>);

impl Notifier for Notes {
    fn show(&self, note: Note) {
        self.0.lock().unwrap().push(note);
    }
}

struct World {
    d: Arc<Dictation>,
    escape: Arc<Esc>,
    host: Arc<Host>,
    talking: Arc<AtomicBool>,
    feed: Option<tokio::sync::mpsc::UnboundedSender<Audio>>,
    taken: Arc<AtomicUsize>,
    reads: Arc<AtomicUsize>,
    typed: Arc<Typed>,
    tidy: Arc<Tidy>,
    views: Arc<Views>,
    sound: Arc<Sound>,
    notes: Arc<Notes>,
    keyboard: Arc<Keyboard>,
}

impl World {
    fn push_frames(&self, loud: bool, count: usize) {
        let tx = self.feed.as_ref().expect("scripted mic enabled");
        let v = if loud { 4000 } else { 0 };
        for _ in 0..count {
            tx.send(Audio::new(vec![v; 320], RATE)).unwrap();
        }
    }
}

struct Setup {
    texts: Vec<&'static str>,
    pieces: bool,
    scripted: bool,
    fail_typing: bool,
    fail_before_keys: bool,
    tidy: Option<&'static str>,
    level: u8,
    into: DictationInto,
    keyboard: Vec<Option<focus::Target>>,
    not_ready: bool,
    frames: Option<usize>,
    limit: Duration,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            texts: vec!["Hello there."],
            pieces: false,
            scripted: false,
            fail_typing: false,
            fail_before_keys: false,
            tidy: None,
            level: super::review::DEFAULT_LEVEL,
            into: DictationInto::Cursor,
            keyboard: vec![field("editor")],
            not_ready: false,
            frames: None,
            limit: LIMIT,
        }
    }
}

/// Escape as the coordinator holds it: every arm and disarm, in order.
#[derive(Default)]
struct Esc(Mutex<Vec<(&'static str, u64)>>);

impl Escape for Esc {
    fn arm(&self, generation: u64) {
        self.0.lock().unwrap().push(("arm", generation));
    }
    fn disarm(&self, generation: u64) {
        self.0.lock().unwrap().push(("disarm", generation));
    }
}

impl Esc {
    /// Whether Escape is held for `generation` after everything so far.
    fn held(&self, generation: u64) -> bool {
        self.0
            .lock()
            .unwrap()
            .iter()
            .rfind(|(_, g)| *g == generation)
            .is_some_and(|(what, _)| *what == "arm")
    }
}

fn world(s: Setup) -> World {
    let talking = Arc::new(AtomicBool::new(true));
    let taken = Arc::new(AtomicUsize::new(0));
    let (feed, scripted) = if s.scripted {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        (Some(tx), Some(rx))
    } else {
        (None, None)
    };
    let reads = Arc::new(AtomicUsize::new(0));
    let model: SharedRecognizer = Arc::new(Mutex::new(Reader {
        texts: Mutex::new(s.texts),
        reads: reads.clone(),
    }));
    let host = Arc::new(Host {
        off: AtomicBool::new(false),
        model,
        talking: talking.clone(),
        frames: s.frames,
        scripted: Mutex::new(scripted),
        taken: taken.clone(),
        pieces: s.pieces,
        into: s.into,
    });
    let typed = Arc::new(Typed {
        fail: s.fail_typing,
        fail_before_keys: s.fail_before_keys,
        ready: AtomicBool::new(!s.not_ready),
        ..Typed::default()
    });
    let keyboard = Arc::new(Keyboard {
        answers: Mutex::new(s.keyboard),
        ..Keyboard::default()
    });
    let tidy = Arc::new(Tidy {
        answer: s.tidy,
        asked: AtomicUsize::new(0),
        level: s.level,
        warmed: AtomicUsize::new(0),
    });
    let views = Arc::new(Views::default());
    let sound = Arc::new(Sound::default());
    let notes = Arc::new(Notes::default());
    let escape = Arc::new(Esc::default());
    let d = Dictation::with_parts(
        host.clone(),
        notes.clone(),
        Parts {
            typer: typed.clone(),
            reviewer: tidy.clone(),
            live: views.clone(),
            muter: sound.clone(),
            escape: escape.clone(),
            focus: keyboard.clone(),
            ..Parts::default()
        },
        s.limit,
    );
    World {
        d,
        escape,
        host,
        talking,
        feed,
        taken,
        reads,
        typed,
        tidy,
        views,
        sound,
        notes,
        keyboard,
    }
}

fn outcome(v: &DictationView) -> (DictationOutcome, Option<DictationReason>) {
    let r = v.result.expect("a result");
    (r.outcome, r.reason)
}

fn scenes(w: &World) -> Vec<DictationScene> {
    let mut out: Vec<DictationScene> = Vec::new();
    for v in w.views.0.lock().unwrap().iter() {
        if out.last() != Some(&v.scene) {
            out.push(v.scene);
        }
    }
    out
}

/// The drafts the composer was handed, each the final view's text.
fn drafts(w: &World) -> Vec<String> {
    w.views
        .0
        .lock()
        .unwrap()
        .iter()
        .filter(|v| v.scene == DictationScene::Draft)
        .filter_map(|v| v.text.clone())
        .collect()
}

async fn settle(what: impl Fn() -> bool) {
    // Ten seconds: a loaded CI runner has taken more than two.
    for _ in 0..2000 {
        if what() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("never settled");
}

#[tokio::test]
async fn the_key_types_without_replacing_a_screenshot() {
    let w = world(Setup::default());
    assert_eq!(w.d.start_key().await.state, DictationState::Recording);
    assert_eq!(
        w.sound.muted.load(Ordering::SeqCst),
        1,
        "muted while recording"
    );
    tokio::time::sleep(Duration::from_millis(80)).await;
    let v = w.d.stop().await;
    assert_eq!(outcome(&v), (DictationOutcome::Typed, None));
    assert_eq!(*w.typed.typed.lock().unwrap(), ["Hello there."]);
    assert_eq!(w.typed.tries.load(Ordering::SeqCst), 1);
    // At the start, before the keys, and after them.
    assert_eq!(w.keyboard.asked.load(Ordering::SeqCst), 3);
    assert!(drafts(&w).is_empty(), "typed, so no draft");
    assert!(!v.result.unwrap().clipboard);
    // The scene says it all: no notification at the start or for the typed text.
    assert!(w.notes.0.lock().unwrap().is_empty());
    assert_eq!(
        scenes(&w),
        [
            DictationScene::Starting,
            DictationScene::Listening,
            DictationScene::Writing,
            DictationScene::Typed
        ]
    );
    {
        let views = w.views.0.lock().unwrap();
        assert!(views.iter().all(|v| v.into == DictationInto::Cursor));
        assert!(views.last().unwrap().key);
        assert!(
            views
                .iter()
                .all(|v| v.scene != DictationScene::Writing || v.text.is_none())
        );
        assert_eq!(
            views.last().unwrap().sentence.as_deref(),
            Some("Typed 12 characters.")
        );
    }
    // The ready chime before the mute, the sound put back last, and no falling chime.
    settle(|| w.sound.restored.load(Ordering::SeqCst) == 1).await;
    assert_eq!(*w.sound.order.lock().unwrap(), ["chime", "mute", "restore"]);
    // A late stop does nothing and never types twice.
    assert_eq!(
        outcome(&w.d.stop().await),
        (
            DictationOutcome::Refused,
            Some(DictationReason::NotDictating)
        )
    );
    assert_eq!(w.typed.tries.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_command_types_to_cursor_when_configured_and_keeps_draft_in_ghost_mode() {
    // Phase 2: Origin::Command obeys `dictate_into` — when targeting Cursor it tidies and
    // types just like F9; when targeting Ghost it lands in the composer draft without typing.
    let w = world(Setup {
        tidy: Some("Hello, there!"),
        into: DictationInto::Cursor,
        ..Setup::default()
    });
    assert_eq!(w.d.start().await.state, DictationState::Recording);
    tokio::time::sleep(Duration::from_millis(80)).await;
    let v = w.d.stop().await;
    assert_eq!(outcome(&v), (DictationOutcome::Typed, None));
    assert!(!v.result.unwrap().clipboard);
    assert_eq!(*w.typed.typed.lock().unwrap(), ["Hello, there!"]);
    assert_eq!(w.tidy.asked.load(Ordering::SeqCst), 1);

    // When `into` is Ghost, a command stays a private draft without typing.
    let w = world(Setup {
        tidy: Some("Hello, there!"),
        into: DictationInto::Ghost,
        ..Setup::default()
    });
    assert_eq!(w.d.start().await.state, DictationState::Recording);
    tokio::time::sleep(Duration::from_millis(80)).await;
    let v = w.d.stop().await;
    assert_eq!(outcome(&v), (DictationOutcome::Draft, None));
    assert!(!v.result.unwrap().clipboard);
    assert_eq!(w.typed.tries.load(Ordering::SeqCst), 0);
    assert_eq!(drafts(&w), ["Hello, there!"]);
    assert_eq!(
        scenes(&w),
        [
            DictationScene::Starting,
            DictationScene::Listening,
            DictationScene::Writing,
            DictationScene::Draft
        ]
    );
    let notes = w.notes.0.lock().unwrap();
    assert_eq!(
        *notes,
        [Note::Recording, Note::Ended(v.result.unwrap())],
        "{notes:?}"
    );
}

#[tokio::test]
async fn a_command_with_no_composer_is_refused_when_no_cursor_delivery_is_ready() {
    struct Closed;
    impl Live for Closed {
        fn available(&self) -> bool {
            false
        }
        fn show(&self, _view: DictationLiveView) {}
    }
    // Without typing readiness or Shell helper (or in Ghost mode), a command with no desktop
    // composer is refused before opening the microphone.
    let w = world(Setup {
        not_ready: true,
        ..Setup::default()
    });
    let d = Dictation::with_parts(
        w.host.clone(),
        w.notes.clone(),
        Parts {
            typer: w.typed.clone(),
            reviewer: w.tidy.clone(),
            live: Arc::new(Closed),
            muter: w.sound.clone(),
            escape: w.escape.clone(),
            ..Parts::default()
        },
        LIMIT,
    );
    for v in [d.start().await, d.toggle().await] {
        assert_eq!(v.state, DictationState::Idle);
        assert_eq!(
            outcome(&v),
            (DictationOutcome::Refused, Some(DictationReason::NoDesktop))
        );
    }
    assert_eq!(w.reads.load(Ordering::SeqCst), 0, "nothing was recorded");
    assert_eq!(w.sound.muted.load(Ordering::SeqCst), 0);
    assert!(w.escape.0.lock().unwrap().is_empty(), "Escape never taken");
    assert_eq!(w.typed.tries.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn the_key_types_a_small_fix_from_the_tidy_and_otherwise_the_words_as_read() {
    // (read, the model's answer, level, typed, times the model was asked)
    for (read, tidy, level, typed, asked) in [
        // English only: an accent comes off.
        (
            "Meet me at the caf\u{e9}.",
            None,
            super::review::DEFAULT_LEVEL,
            "Meet me at the cafe.",
            None,
        ),
        // Pure dictation types every filler and asks no model.
        (
            "um so I I I think uh we ship",
            Some("I think we ship."),
            0,
            "um so I I I think uh we ship",
            Some(0),
        ),
        (
            "so um I think we we should ship it friday",
            Some("I think we should ship it Friday."),
            super::review::DEFAULT_LEVEL,
            "I think we should ship it Friday.",
            Some(1),
        ),
        (
            "send it to the hole team",
            Some("Send it to the whole team."),
            super::review::DEFAULT_LEVEL,
            "Send it to the whole team.",
            Some(1),
        ),
        // A rewrite is not taken.
        (
            "can you check the build",
            Some("Sure! I checked: the build passed on main, all green."),
            super::review::DEFAULT_LEVEL,
            "can you check the build",
            Some(1),
        ),
    ] {
        let w = world(Setup {
            texts: vec![read],
            tidy,
            level,
            ..Setup::default()
        });
        w.d.start_key().await;
        if level > 0 {
            // The tidy's model starts with the recording; nothing is asked while recording.
            settle(|| w.tidy.warmed.load(Ordering::SeqCst) == 1).await;
            assert_eq!(w.tidy.asked.load(Ordering::SeqCst), 0, "{read}");
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
        let v = w.d.stop().await;
        assert_eq!(outcome(&v), (DictationOutcome::Typed, None), "{read}");
        assert_eq!(*w.typed.typed.lock().unwrap(), [typed]);
        assert!(drafts(&w).is_empty());
        if let Some(asked) = asked {
            assert_eq!(w.tidy.asked.load(Ordering::SeqCst), asked, "{read}");
        }
        if level == 0 {
            assert_eq!(w.tidy.warmed.load(Ordering::SeqCst), 0);
        }
    }
}

#[test]
fn a_note_stop_and_cancel_are_standalone_utterances() {
    assert!(note_done("Hey, Ghost, stop dictating."));
    assert!(!note_done("He said Ghost, stop dictating."));
    assert!(note_cancel("Ghost, cancel dictation."));
    assert!(note_cancel("hey ghost cancel dictation"));
    assert!(!note_cancel("Don't cancel dictation."));
    assert!(!note_cancel("Ghost, cancel dictation and the meeting."));
}

#[tokio::test]
async fn a_voice_note_is_local_unsent_and_stops_at_a_separate_command() {
    let w = world(Setup {
        texts: vec!["Remember the tickets.", "Ghost, stop dictating."],
        pieces: true,
        ..Setup::default()
    });
    let release = w.d.start_note(Zeroizing::new("Trip Friday.".into())).await;
    settle(|| w.d.recording_note().is_some()).await;
    speak_pieces(&w, 2).await;
    settle(|| w.d.state() == DictationState::Idle).await;
    release.await.unwrap();
    assert_eq!(outcome(&w.d.view()), (DictationOutcome::Draft, None));
    let views = w.views.0.lock().unwrap();
    assert!(
        views
            .iter()
            .all(|v| !v.key && v.into == DictationInto::Ghost)
    );
    assert_eq!(
        views.iter().filter_map(|v| v.text.as_deref()).next_back(),
        Some("Trip Friday. Remember the tickets.")
    );
    assert_eq!(w.tidy.asked.load(Ordering::SeqCst), 0);
    assert!(w.typed.typed.lock().unwrap().is_empty());
}

// --- "Hey Ghost, dictate this for me" ------------------------------------------------------

fn field(name: &str) -> Option<focus::Target> {
    Some(focus::Target::named(name))
}

/// Say each of the reader's texts as a piece of its own, a pause after each.
async fn speak_pieces(w: &World, n: usize) {
    for i in 1..=n {
        w.talking.store(true, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(700)).await;
        w.talking.store(false, Ordering::SeqCst);
        settle(|| w.reads.load(Ordering::SeqCst) >= i).await;
    }
}

fn last_view(w: &World) -> DictationLiveView {
    w.views.0.lock().unwrap().last().cloned().unwrap()
}

async fn dictate(w: &World, first: &str) -> oneshot::Receiver<()> {
    let release =
        w.d.start_spoken(Spoken::Dictate, Zeroizing::new(first.into()))
            .await;
    settle(|| w.d.recording_note().is_some()).await;
    release
}

/// A field dictation by voice (its first sentence already said) or from the key, which take
/// the same typing: a spoken one's release, and the text its draft should hold.
async fn begin(w: &World, voice: bool) -> (Option<oneshot::Receiver<()>>, &'static str) {
    if voice {
        (Some(dictate(w, "Before.").await), "Before. Hello there.")
    } else {
        assert_eq!(w.d.start_key().await.state, DictationState::Recording);
        (None, "Hello there.")
    }
}

fn listening(w: &World) -> DictationLiveView {
    w.views
        .0
        .lock()
        .unwrap()
        .iter()
        .find(|v| v.scene == DictationScene::Listening)
        .cloned()
        .unwrap()
}

#[tokio::test]
async fn dictating_by_voice_types_once_into_the_field_that_had_the_keyboard() {
    let w = world(Setup {
        texts: vec!["Remember the tickets.", "Ghost, stop dictating."],
        pieces: true,
        keyboard: vec![field("editor")],
        ..Setup::default()
    });
    let release = dictate(&w, "The meeting is Thursday.").await;
    // The first sentence is the preview from the start, for the field, not a note.
    let first = listening(&w);
    assert_eq!(first.into, DictationInto::Cursor);
    assert_eq!(first.text.as_deref(), Some("The meeting is Thursday."));
    assert!(
        w.typed.typed.lock().unwrap().is_empty(),
        "nothing typed yet"
    );
    speak_pieces(&w, 2).await;
    settle(|| w.d.state() == DictationState::Idle).await;
    release.await.unwrap();
    assert_eq!(outcome(&w.d.view()), (DictationOutcome::Typed, None));
    assert_eq!(
        *w.typed.typed.lock().unwrap(),
        ["The meeting is Thursday. Remember the tickets."]
    );
    assert!(drafts(&w).is_empty(), "typed, so no draft");
    assert_eq!(w.tidy.asked.load(Ordering::SeqCst), 0, "nor a model");
    assert_eq!(w.tidy.warmed.load(Ordering::SeqCst), 0);
    assert_eq!(w.keyboard.asked.load(Ordering::SeqCst), 3);
    assert!(!last_view(&w).key);
}

#[tokio::test]
async fn a_spoken_command_inside_the_text_is_only_text() {
    // Finished by the tray (`stop` is what its Finish and the key's press call), and typed
    // from the key: the words of a command are words.
    for (voice, read) in [
        (true, "Then run the tests, Ghost, stop dictating."),
        (false, "Ghost, cancel dictation."),
    ] {
        let w = world(Setup {
            texts: vec![read],
            keyboard: vec![field("editor")],
            ..Setup::default()
        });
        let _release = if voice {
            Some(dictate(&w, "").await)
        } else {
            w.d.start_key().await;
            None
        };
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(outcome(&w.d.stop().await), (DictationOutcome::Typed, None));
        assert_eq!(*w.typed.typed.lock().unwrap(), [read]);
    }
}

#[tokio::test]
async fn a_field_that_changed_before_typing_keeps_a_draft_and_types_nothing() {
    for voice in [true, false] {
        let w = world(Setup {
            keyboard: vec![field("editor"), field("chat")],
            ..Setup::default()
        });
        let (_release, text) = begin(&w, voice).await;
        tokio::time::sleep(Duration::from_millis(60)).await;
        let v = w.d.stop().await;
        assert_eq!(
            outcome(&v),
            (DictationOutcome::Draft, Some(DictationReason::TypingFailed))
        );
        assert!(
            v.result.unwrap().clipboard,
            "default OnFallback copies to clipboard when cursor typing couldn't run"
        );
        assert_eq!(w.typed.tries.load(Ordering::SeqCst), 0);
        assert_eq!(w.keyboard.asked.load(Ordering::SeqCst), 2);
        let last = last_view(&w);
        assert_eq!(last.key, !voice);
        assert_eq!(last.into, DictationInto::Ghost);
        assert_eq!(last.text.as_deref(), Some(text));
        assert_eq!(last.sentence.as_deref(), Kept::Moved.sentence());
        assert!(matches!(
            w.notes.0.lock().unwrap().last(),
            Some(Note::Said(_, said)) if Some(*said) == Kept::Moved.sentence()
        ));
    }
}

#[tokio::test]
async fn no_field_with_the_keyboard_is_a_draft_from_the_start_with_no_dialog() {
    // Phase 2: when AT-SPI exposes no node (Electron, terminals, many Wayland apps),
    // typing still proceeds via RemoteDesktop when typing is ready.
    for voice in [true, false] {
        let w = world(Setup {
            keyboard: vec![None],
            not_ready: false,
            ..Setup::default()
        });
        let (_release, text) = begin(&w, voice).await;
        assert_eq!(listening(&w).into, DictationInto::Cursor);
        tokio::time::sleep(Duration::from_millis(60)).await;
        let v = w.d.stop().await;
        assert_eq!(outcome(&v), (DictationOutcome::Typed, None));
        assert_eq!(*w.typed.typed.lock().unwrap(), vec![text]);
    }

    // When typing is not ready (and no Shell helper), keep a draft from the start with no dialog
    // and auto-copy to clipboard under default OnFallback policy.
    for voice in [true, false] {
        let w = world(Setup {
            keyboard: vec![field("editor")],
            not_ready: true,
            ..Setup::default()
        });
        let (_release, text) = begin(&w, voice).await;
        let first = listening(&w);
        assert_eq!(first.into, DictationInto::Ghost);
        assert_eq!(first.key, !voice);
        tokio::time::sleep(Duration::from_millis(60)).await;
        let v = w.d.stop().await;
        assert_eq!(
            outcome(&v),
            (DictationOutcome::Draft, Some(DictationReason::TypingFailed))
        );
        assert!(v.result.unwrap().clipboard);
        assert_eq!(w.typed.tries.load(Ordering::SeqCst), 0);
        let last = last_view(&w);
        assert_eq!(last.into, DictationInto::Ghost);
        assert_eq!(last.text.as_deref(), Some(text));
        assert!(last.copy_to_clipboard);
        assert_eq!(last.sentence.as_deref(), Kept::NotReady.sentence());
    }

    // Allowed at the start, not by the finish: still a draft, and no dialog opened.
    let w = world(Setup {
        keyboard: vec![field("editor")],
        ..Setup::default()
    });
    assert_eq!(w.d.start_key().await.state, DictationState::Recording);
    w.typed.ready.store(false, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(60)).await;
    let v = w.d.stop().await;
    assert_eq!(
        outcome(&v),
        (DictationOutcome::Draft, Some(DictationReason::TypingFailed))
    );
    assert_eq!(w.typed.tries.load(Ordering::SeqCst), 0);
    assert_eq!(last_view(&w).text.as_deref(), Some("Hello there."));
    assert_eq!(last_view(&w).sentence.as_deref(), Kept::NotReady.sentence());
}

#[tokio::test]
async fn a_typing_that_fails_or_whose_field_moves_is_never_sent_again() {
    let general = Some("Ghost couldn't type it. Copied to your clipboard; press Ctrl+V.");
    for voice in [true, false] {
        // (the keyboard's answers, fails partway, fails before any key, the sentence)
        for (keyboard, fail_typing, fail_before_keys, sentence) in [
            (vec![field("editor")], true, false, Kept::Partial.sentence()),
            // Typed, but the keyboard was somewhere else after: it may have gone there in part.
            (
                vec![field("editor"), field("editor"), field("chat")],
                false,
                false,
                Kept::Partial.sentence(),
            ),
            (vec![field("editor")], false, true, general),
        ] {
            let w = world(Setup {
                keyboard,
                fail_typing,
                fail_before_keys,
                ..Setup::default()
            });
            let (_release, text) = begin(&w, voice).await;
            tokio::time::sleep(Duration::from_millis(60)).await;
            let v = w.d.stop().await;
            assert_eq!(
                outcome(&v),
                (DictationOutcome::Draft, Some(DictationReason::TypingFailed))
            );
            assert_eq!(w.typed.tries.load(Ordering::SeqCst), 1, "tried once only");
            assert_eq!(last_view(&w).sentence.as_deref(), sentence);
            assert_eq!(last_view(&w).text.as_deref(), Some(text));
            if fail_typing {
                // The notification says the same, not the general "couldn't type it".
                assert!(matches!(
                    w.notes.0.lock().unwrap().last(),
                    Some(Note::Said(_, said)) if Some(*said) == sentence
                ));
            }
        }
    }

    // Words with no keys keep a draft instead of overwriting the clipboard.
    let w = world(Setup {
        texts: vec!["東京"],
        fail_typing: true,
        ..Setup::default()
    });
    w.d.start_key().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    let v = w.d.stop().await;
    assert_eq!(
        outcome(&v),
        (DictationOutcome::Draft, Some(DictationReason::NoKeys))
    );
    assert!(w.typed.typed.lock().unwrap().is_empty());
    assert_eq!(last_view(&w).into, DictationInto::Ghost);
    assert_eq!(last_view(&w).text.as_deref(), Some("東京"));
    assert_eq!(w.notes.0.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_dictation_that_stops_by_itself_keeps_a_draft_and_types_nothing() {
    for voice in [true, false] {
        let w = world(Setup {
            keyboard: vec![field("editor")],
            limit: Duration::from_millis(200),
            ..Setup::default()
        });
        let (_release, text) = begin(&w, voice).await;
        settle(|| w.d.state() == DictationState::Idle).await;
        assert_eq!(
            outcome(&w.d.view()),
            (DictationOutcome::Draft, Some(DictationReason::Limit))
        );
        assert!(
            w.d.view().result.unwrap().clipboard,
            "default OnFallback copies to clipboard on cursor limit fallback"
        );
        assert_eq!(w.typed.tries.load(Ordering::SeqCst), 0);
        let last = last_view(&w);
        assert_eq!(last.into, DictationInto::Ghost);
        assert_eq!(last.sentence.as_deref(), Kept::Limit.sentence());
        assert_eq!(last.text.as_deref(), Some(text));
    }

    // The microphone ending on its own is no finish either.
    let w = world(Setup {
        texts: vec!["cut off"],
        keyboard: vec![field("editor")],
        frames: Some(3),
        ..Setup::default()
    });
    assert_eq!(w.d.start_key().await.state, DictationState::Recording);
    settle(|| w.d.state() == DictationState::Idle).await;
    assert_eq!(
        outcome(&w.d.view()),
        (
            DictationOutcome::Draft,
            Some(DictationReason::MicrophoneEnded)
        )
    );
    assert_eq!(w.typed.tries.load(Ordering::SeqCst), 0);
    let last = last_view(&w);
    assert_eq!(last.into, DictationInto::Ghost);
    assert_eq!(last.sentence.as_deref(), Kept::MicrophoneEnded.sentence());
    assert_eq!(last.text.as_deref(), Some("cut off"));
}

#[tokio::test]
async fn ghost_cancel_dictation_on_its_own_drops_the_preview() {
    let w = world(Setup {
        texts: vec!["Remember the tickets.", "Ghost, cancel dictation."],
        pieces: true,
        keyboard: vec![field("editor")],
        ..Setup::default()
    });
    let release = dictate(&w, "Private words.").await;
    speak_pieces(&w, 2).await;
    settle(|| w.d.state() == DictationState::Idle).await;
    release.await.unwrap();
    assert_eq!(
        outcome(&w.d.view()),
        (DictationOutcome::Cancelled, Some(DictationReason::Operator))
    );
    assert_eq!(w.typed.tries.load(Ordering::SeqCst), 0);
    let last = last_view(&w);
    assert_eq!(last.scene, DictationScene::Stopped);
    assert_eq!(last.text, None);
    assert!(drafts(&w).is_empty());
}

#[tokio::test]
async fn not_listening_refuses_a_command_or_voice_before_escape_and_the_key_still_opens_the_microphone()
 {
    let w = world(Setup::default());
    w.host.off.store(true, Ordering::SeqCst);
    assert_eq!(
        outcome(&w.d.start().await),
        (
            DictationOutcome::Refused,
            Some(DictationReason::NotListening)
        )
    );
    drop(
        w.d.start_spoken(Spoken::Dictate, Zeroizing::new(String::new()))
            .await,
    );
    assert_eq!(w.d.state(), DictationState::Idle);
    assert_eq!(
        last_view(&w).sentence.as_deref(),
        Some(
            DictationResult::refused(DictationReason::NotListening)
                .sentence()
                .as_str()
        )
    );
    assert!(w.escape.0.lock().unwrap().is_empty(), "Escape never taken");
    assert_eq!(w.d.start_key().await.state, DictationState::Recording);
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(outcome(&w.d.stop().await).0, DictationOutcome::Typed);
}

#[tokio::test]
async fn into_ghosts_window_nothing_is_typed_and_the_tidied_text_is_ready_to_copy() {
    let w = world(Setup {
        texts: vec!["so um I think we we should ship it friday"],
        tidy: Some("I think we should ship it Friday."),
        into: DictationInto::Ghost,
        ..Setup::default()
    });
    w.d.start_key().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    let v = w.d.stop().await;
    assert_eq!(outcome(&v), (DictationOutcome::Draft, None));
    assert!(w.typed.typed.lock().unwrap().is_empty(), "nothing is typed");
    assert_eq!(
        w.keyboard.asked.load(Ordering::SeqCst),
        0,
        "Ghost target never snapshots focus"
    );
    assert!(!v.result.unwrap().clipboard);
    let views = w.views.0.lock().unwrap().clone();
    assert!(views.iter().all(|v| v.into == DictationInto::Ghost));
    assert_eq!(views[0].scene, DictationScene::Starting);
    assert_eq!(drafts(&w), ["I think we should ship it Friday."]);
    assert_eq!(views.last().unwrap().scene, DictationScene::Draft);
    // The window says it: no notification. The falling chime comes after the sound is back.
    assert!(w.notes.0.lock().unwrap().is_empty());
    settle(|| w.sound.order.lock().unwrap().len() == 4).await;
    assert_eq!(
        *w.sound.order.lock().unwrap(),
        ["chime", "mute", "restore", "done"]
    );
}

#[tokio::test]
async fn pieces_are_read_at_pauses_while_speaking_and_shown_live() {
    // Deterministic frame feeder: each frame is 20 ms (320 samples at 16 kHz).
    // PIECE_MIN is 600 ms (30 frames) and DICTATION_PARTIALS.first_secs is 800 ms
    // (40 frames), so pushing 32 loud + 3 quiet frames (35 frames = 700 ms) cuts
    // each piece cleanly without partials ever consuming a reader text and without
    // wall-clock sleep pacing races on a loaded machine.
    let w = world(Setup {
        texts: vec!["First part.", "Second part.", "The end."],
        pieces: true,
        scripted: true,
        ..Setup::default()
    });
    // `acquire()` reads one initial frame before entering `record()`.
    w.push_frames(true, 1);
    w.d.start_key().await;

    // Piece 1: 31 more loud frames (32 total with initial frame) + 3 quiet frames.
    w.push_frames(true, 31);
    w.push_frames(false, 3);
    settle(|| w.reads.load(Ordering::SeqCst) == 1).await;

    // Piece 2: 32 loud frames + 3 quiet frames.
    w.push_frames(true, 32);
    w.push_frames(false, 3);
    settle(|| w.reads.load(Ordering::SeqCst) == 2).await;
    assert_eq!(
        w.d.state(),
        DictationState::Recording,
        "read while recording"
    );
    settle(|| {
        w.views
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|v| v.text.as_deref() == Some("First part. Second part."))
    })
    .await;

    // Let LEVEL_EVERY elapse before the trailing speech frames so a non-zero live
    // level is emitted regardless of how fast the first two pieces ran.
    tokio::time::sleep(LEVEL_EVERY + Duration::from_millis(10)).await;
    let before_tail = w.taken.load(Ordering::SeqCst);
    w.push_frames(true, 10);
    settle(|| w.taken.load(Ordering::SeqCst) >= before_tail + 10).await;

    let v = w.d.stop().await;
    assert_eq!(outcome(&v).0, DictationOutcome::Typed);
    assert_eq!(
        *w.typed.typed.lock().unwrap(),
        ["First part. Second part. The end."]
    );
    assert_eq!(w.reads.load(Ordering::SeqCst), 3);
    // Levels were shown while listening, and no view after the end carries words.
    let views = w.views.0.lock().unwrap().clone();
    assert!(views.iter().any(|v| v.level.is_some_and(|l| l > 0.0)));
    assert!(views.last().unwrap().text.is_none());
}

#[tokio::test]
async fn a_cancel_or_escape_while_the_model_tidies_types_nothing() {
    #[derive(Default)]
    struct Slow {
        started: tokio::sync::Notify,
        finish: tokio::sync::Notify,
    }
    #[async_trait]
    impl Reviewer for Slow {
        fn level(&self) -> u8 {
            super::review::DEFAULT_LEVEL
        }
        async fn review(
            &self,
            text: &str,
            _level: u8,
            _warm: Option<super::review::Warmed>,
        ) -> Option<Zeroizing<String>> {
            self.started.notify_one();
            self.finish.notified().await;
            Some(Zeroizing::new(text.to_string()))
        }
    }
    for escape in [false, true] {
        let w = world(Setup::default());
        let reviewer = Arc::new(Slow::default());
        let d = Dictation::with_parts(
            w.host.clone(),
            w.notes.clone(),
            Parts {
                typer: w.typed.clone(),
                reviewer: reviewer.clone(),
                live: w.views.clone(),
                muter: w.sound.clone(),
                escape: w.escape.clone(),
                focus: w.keyboard.clone(),
                ..Parts::default()
            },
            LIMIT,
        );
        d.start_key().await;
        tokio::time::sleep(Duration::from_millis(60)).await;
        let stopping = {
            let d = d.clone();
            tokio::spawn(async move { d.stop().await })
        };
        tokio::time::timeout(Duration::from_secs(5), reviewer.started.notified())
            .await
            .expect("the reviewer started");
        assert_eq!(d.state(), DictationState::Reading, "the model is tidying");
        assert!(w.escape.held(1), "still held while it can be dropped");
        if escape {
            d.escape(1).await;
        } else {
            d.cancel(DictationReason::Operator).await;
        }
        reviewer.finish.notify_one();
        stopping.await.unwrap();
        assert!(w.typed.typed.lock().unwrap().is_empty());
        assert!(drafts(&w).is_empty(), "a cancel keeps no draft");
        assert!(!w.escape.held(1));
        assert_eq!(
            w.keyboard.asked.load(Ordering::SeqCst),
            1,
            "no pre-key focus recheck after a cancel"
        );
    }
}

#[tokio::test]
async fn escape_drops_a_dictation_and_nothing_is_typed_or_copied() {
    // 2026-12-09: "never mind". Escape is held from the start; a press drops the recording,
    // nothing is read into a window or kept as a draft, and Escape is let go.
    let w = world(Setup::default());
    assert_eq!(w.d.start_key().await.state, DictationState::Recording);
    assert!(w.escape.held(1), "held while recording");
    tokio::time::sleep(Duration::from_millis(60)).await;
    let v = w.d.escape(1).await;
    assert_eq!(
        outcome(&v),
        (DictationOutcome::Cancelled, Some(DictationReason::Operator))
    );
    assert_eq!(w.d.state(), DictationState::Idle);
    assert!(!w.escape.held(1), "let go once it is over");
    assert!(w.typed.typed.lock().unwrap().is_empty());
    assert!(drafts(&w).is_empty(), "a cancel keeps no draft");
    assert_eq!(
        w.tidy.asked.load(Ordering::SeqCst),
        0,
        "nor sent to the model"
    );
    // The scene says it; no notification for a cancel the operator asked for.
    assert_eq!(scenes(&w).last(), Some(&DictationScene::Stopped));
    assert!(w.notes.0.lock().unwrap().is_empty());
    // The sound is put back however it ends.
    settle(|| w.sound.restored.load(Ordering::SeqCst) == 1).await;
    assert_eq!(w.sound.muted.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn escape_is_let_go_once_the_text_is_written_and_a_late_press_changes_nothing() {
    let w = world(Setup::default());
    w.d.start_key().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    let v = w.d.stop().await;
    assert_eq!(outcome(&v).0, DictationOutcome::Typed);
    assert!(!w.escape.held(1), "Escape is the apps' own again");
    // A press for a dictation that is over, or for an earlier one, is nothing.
    let late = w.d.escape(1).await;
    assert_eq!(
        late.result.map(|r| r.outcome),
        Some(DictationOutcome::Typed)
    );
    assert_eq!(*w.typed.typed.lock().unwrap(), ["Hello there."]);
    w.d.start_key().await;
    assert!(w.escape.held(2));
    w.d.escape(1).await;
    assert_eq!(
        w.d.state(),
        DictationState::Recording,
        "not this one's press"
    );
    w.d.cancel(DictationReason::Operator).await;
    assert!(!w.escape.held(2));
}

#[tokio::test]
async fn f9_cancel_during_slow_focus_snapshot_types_nothing() {
    struct HangingFocus;
    #[async_trait]
    impl focus::Focus for HangingFocus {
        async fn editable(&self) -> Option<focus::Target> {
            std::future::pending().await
        }
    }
    let w = world(Setup::default());
    let d = Dictation::with_parts(
        w.host.clone(),
        w.notes.clone(),
        Parts {
            typer: w.typed.clone(),
            reviewer: w.tidy.clone(),
            live: w.views.clone(),
            muter: w.sound.clone(),
            escape: w.escape.clone(),
            focus: Arc::new(HangingFocus),
            ..Parts::default()
        },
        LIMIT,
    );
    let starting = {
        let d = d.clone();
        tokio::spawn(async move { d.start_key().await })
    };
    settle(|| d.state() == DictationState::Starting).await;
    let cancelled = d.cancel(DictationReason::Operator).await;
    assert_eq!(
        outcome(&cancelled),
        (DictationOutcome::Cancelled, Some(DictationReason::Operator))
    );
    tokio::time::timeout(Duration::from_secs(1), starting)
        .await
        .expect("start_key exits promptly on cancel even with hung focus")
        .unwrap();
    assert_eq!(d.state(), DictationState::Idle);
    assert_eq!(w.typed.tries.load(Ordering::SeqCst), 0);
    assert_eq!(w.sound.muted.load(Ordering::SeqCst), 0);
    assert!(drafts(&w).is_empty());
}

#[tokio::test]
async fn f9_finishes_spoken_field_dictation_explicitly_without_restarting() {
    use super::key::{Action, KeyEvent, KeyMachine};

    let w = world(Setup {
        texts: vec!["Second sentence."],
        keyboard: vec![field("editor")],
        ..Setup::default()
    });
    let release = dictate(&w, "First sentence.").await;
    tokio::time::sleep(Duration::from_millis(60)).await;

    // Mirrors `desk::key_loop`: pressing F9 while spoken dictation is recording finishes it
    // explicitly and consumes repeats/release without starting a new key dictation.
    let mut m = KeyMachine::new();
    assert_eq!(
        m.on(KeyEvent::Down(Duration::from_millis(100))),
        Some(Action::Start)
    );
    let generation =
        w.d.recording_note()
            .expect("spoken field dictation is active");
    m.ended(Duration::from_millis(100));
    let v = w.d.clone().finish(Some(generation)).await;
    release.await.unwrap();

    assert_eq!(outcome(&v), (DictationOutcome::Typed, None));
    assert!(!v.result.unwrap().clipboard);
    assert_eq!(
        *w.typed.typed.lock().unwrap(),
        ["First sentence. Second sentence."]
    );
    assert_eq!(w.typed.tries.load(Ordering::SeqCst), 1);
    assert_eq!(w.keyboard.asked.load(Ordering::SeqCst), 3);
    assert_eq!(m.on(KeyEvent::Down(Duration::from_millis(600))), None);
    assert_eq!(m.on(KeyEvent::Up(Duration::from_millis(700))), None);
    assert!(!m.active());
}

#[test]
fn the_level_is_dbfs_mapped_to_zero_to_one() {
    assert_eq!(level_of(&[]), 0.0);
    assert_eq!(level_of(&[0; 320]), 0.0);
    assert!((level_of(&[32767; 320]) - 1.0).abs() < 0.01);
    let quiet = level_of(&[100; 320]); // about -50 dBFS
    assert!(quiet < 0.05, "{quiet}");
}
