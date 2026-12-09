//! Dictation from the key (ADR 0077 as amended 2026-11-25): typed instead of the clipboard,
//! the model's tidy, the pieces read at pauses and shown live, the sound muted and put back,
//! and the key's exception to Not listening. A fake host whose microphone the test speaks
//! into and goes quiet on, a recognizer that reads one text per piece, and fakes for the
//! typing, the model, the live view and the sound.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use ghost_voice::frames::Audio;
use ghost_voice::stt::Recognizer;

use super::*;

/// 20 ms frames, loud while `talking` is set and silent otherwise.
struct Mic {
    talking: Arc<AtomicBool>,
}

#[async_trait]
impl MediaIn for Mic {
    async fn next_frame(&mut self) -> Option<Audio> {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let v = if self.talking.load(Ordering::SeqCst) {
            4000
        } else {
            0
        };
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
    pieces: bool,
    into: DictationInto,
}

#[async_trait]
impl super::Host for Host {
    // The daemon's rule (`DaemonHost`): not listening refuses a command, not the key.
    fn refusal(&self, origin: Origin) -> Option<DictationReason> {
        (self.off.load(Ordering::SeqCst) && origin == Origin::Command)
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

#[derive(Default)]
struct Typed {
    typed: Mutex<Vec<String>>,
    fail: bool,
}

#[async_trait]
impl Typer for Typed {
    async fn type_text(&self, text: &str) -> Result<(), DictationReason> {
        if self.fail {
            return Err(DictationReason::TypingFailed);
        }
        self.typed.lock().unwrap().push(text.to_string());
        Ok(())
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
struct Board(Mutex<Vec<String>>);

impl Clipboard for Board {
    fn set(&self, text: Zeroizing<String>) -> Result<(), DictationReason> {
        self.0.lock().unwrap().push(text.to_string());
        Ok(())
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
    reads: Arc<AtomicUsize>,
    typed: Arc<Typed>,
    tidy: Arc<Tidy>,
    views: Arc<Views>,
    sound: Arc<Sound>,
    board: Arc<Board>,
    notes: Arc<Notes>,
}

struct Setup {
    texts: Vec<&'static str>,
    pieces: bool,
    fail_typing: bool,
    tidy: Option<&'static str>,
    level: u8,
    into: DictationInto,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            texts: vec!["Hello there."],
            pieces: false,
            fail_typing: false,
            tidy: None,
            level: super::review::DEFAULT_LEVEL,
            into: DictationInto::Cursor,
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
    let reads = Arc::new(AtomicUsize::new(0));
    let model: SharedRecognizer = Arc::new(Mutex::new(Reader {
        texts: Mutex::new(s.texts),
        reads: reads.clone(),
    }));
    let host = Arc::new(Host {
        off: AtomicBool::new(false),
        model,
        talking: talking.clone(),
        pieces: s.pieces,
        into: s.into,
    });
    let typed = Arc::new(Typed {
        fail: s.fail_typing,
        ..Typed::default()
    });
    let tidy = Arc::new(Tidy {
        answer: s.tidy,
        asked: AtomicUsize::new(0),
        level: s.level,
        warmed: AtomicUsize::new(0),
    });
    let views = Arc::new(Views::default());
    let sound = Arc::new(Sound::default());
    let board = Arc::new(Board::default());
    let notes = Arc::new(Notes::default());
    let escape = Arc::new(Esc::default());
    let d = Dictation::with_parts(
        host.clone(),
        board.clone(),
        notes.clone(),
        Parts {
            typer: typed.clone(),
            reviewer: tidy.clone(),
            live: views.clone(),
            muter: sound.clone(),
            escape: escape.clone(),
        },
        LIMIT,
    );
    World {
        d,
        escape,
        host,
        talking,
        reads,
        typed,
        tidy,
        views,
        sound,
        board,
        notes,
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

async fn settle(what: impl Fn() -> bool) {
    for _ in 0..400 {
        if what() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("never settled");
}

#[tokio::test]
async fn the_key_types_what_was_said_and_puts_it_on_the_clipboard_too() {
    let w = world(Setup::default());
    assert_eq!(w.d.start_key().await.state, DictationState::Recording);
    tokio::time::sleep(Duration::from_millis(80)).await;
    let v = w.d.stop().await;
    assert_eq!(outcome(&v), (DictationOutcome::Typed, None));
    assert_eq!(*w.typed.typed.lock().unwrap(), ["Hello there."]);
    // Typing can't tell whether a window took it, so it is on the clipboard too (2026-12-09).
    assert_eq!(*w.board.0.lock().unwrap(), ["Hello there."]);
    assert!(v.result.unwrap().clipboard);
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
    let last = w.views.0.lock().unwrap().last().cloned().unwrap();
    assert!(last.key);
    assert_eq!(
        last.sentence.as_deref(),
        Some("Typed 12 characters, and they're on your clipboard.")
    );
}

#[tokio::test]
async fn a_command_still_ends_on_the_clipboard_and_is_notified() {
    let w = world(Setup::default());
    w.d.start().await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    let v = w.d.stop().await;
    assert_eq!(outcome(&v), (DictationOutcome::OnClipboard, None));
    assert!(
        w.typed.typed.lock().unwrap().is_empty(),
        "a command never types"
    );
    assert_eq!(*w.board.0.lock().unwrap(), ["Hello there."]);
    assert_eq!(
        w.tidy.asked.load(Ordering::SeqCst),
        0,
        "nor goes to the model"
    );
    let notes = w.notes.0.lock().unwrap();
    assert_eq!(notes.len(), 2, "Dictating, then how it ended: {notes:?}");
}

#[tokio::test]
async fn english_only_an_accent_comes_off_and_the_text_is_typed() {
    let w = world(Setup {
        texts: vec!["Meet me at the caf\u{e9}."],
        ..Setup::default()
    });
    w.d.start_key().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    let v = w.d.stop().await;
    assert_eq!(outcome(&v), (DictationOutcome::Typed, None));
    assert_eq!(*w.typed.typed.lock().unwrap(), ["Meet me at the cafe."]);
    // The clipboard has it as said, accent and all: only typing is held to the keyboard's keys.
    assert_eq!(*w.board.0.lock().unwrap(), ["Meet me at the caf\u{e9}."]);
}

#[tokio::test]
async fn nothing_typable_goes_to_the_clipboard_and_is_notified() {
    let w = world(Setup {
        texts: vec!["\u{6771}\u{4eac}"],
        ..Setup::default()
    });
    w.d.start_key().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    let v = w.d.stop().await;
    assert_eq!(
        outcome(&v),
        (DictationOutcome::OnClipboard, Some(DictationReason::NoKeys))
    );
    assert!(w.typed.typed.lock().unwrap().is_empty());
    // The clipboard is notified even from the key: "Press Ctrl+V".
    assert_eq!(w.notes.0.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn typing_that_fails_falls_back_to_the_clipboard() {
    let w = world(Setup {
        fail_typing: true,
        ..Setup::default()
    });
    w.d.start_key().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    let v = w.d.stop().await;
    assert_eq!(
        outcome(&v),
        (
            DictationOutcome::OnClipboard,
            Some(DictationReason::TypingFailed)
        )
    );
    assert_eq!(*w.board.0.lock().unwrap(), ["Hello there."]);
}

#[tokio::test]
async fn pure_dictation_types_every_filler_and_asks_no_model() {
    let w = world(Setup {
        texts: vec!["um so I I I think uh we ship"],
        tidy: Some("I think we ship."),
        level: 0,
        ..Setup::default()
    });
    w.d.start_key().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    w.d.stop().await;
    assert_eq!(
        *w.typed.typed.lock().unwrap(),
        ["um so I I I think uh we ship"]
    );
    assert_eq!(w.tidy.asked.load(Ordering::SeqCst), 0);
    assert_eq!(w.tidy.warmed.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn the_tidys_model_starts_with_the_recording_and_is_asked_once() {
    let w = world(Setup {
        texts: vec!["so um I think we we should ship it friday"],
        tidy: Some("I think we should ship it Friday."),
        ..Setup::default()
    });
    w.d.start_key().await;
    settle(|| w.tidy.warmed.load(Ordering::SeqCst) == 1).await;
    assert_eq!(
        w.tidy.asked.load(Ordering::SeqCst),
        0,
        "nothing is asked while recording"
    );
    w.d.stop().await;
    assert_eq!(w.tidy.asked.load(Ordering::SeqCst), 1);
    assert_eq!(
        *w.typed.typed.lock().unwrap(),
        ["I think we should ship it Friday."]
    );
}

#[tokio::test]
async fn the_ready_chime_plays_before_the_mute_and_the_sound_is_put_back_last() {
    let w = world(Setup::default());
    w.d.start_key().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    w.d.stop().await;
    settle(|| w.sound.restored.load(Ordering::SeqCst) == 1).await;
    assert_eq!(*w.sound.order.lock().unwrap(), ["chime", "mute", "restore"]);
}

#[tokio::test]
async fn into_ghosts_window_nothing_is_typed_and_the_tidied_text_is_shown_and_copied() {
    let w = world(Setup {
        texts: vec!["so um I think we we should ship it friday"],
        tidy: Some("I think we should ship it Friday."),
        into: DictationInto::Ghost,
        ..Setup::default()
    });
    w.d.start_key().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    let v = w.d.stop().await;
    assert_eq!(outcome(&v), (DictationOutcome::OnClipboard, None));
    assert!(w.typed.typed.lock().unwrap().is_empty(), "nothing is typed");
    assert_eq!(
        *w.board.0.lock().unwrap(),
        ["I think we should ship it Friday."]
    );
    // The window is told from the first view on, and given the text as it was copied.
    let views = w.views.0.lock().unwrap().clone();
    assert!(views.iter().all(|v| v.into == DictationInto::Ghost));
    assert_eq!(views[0].scene, DictationScene::Starting);
    let written: Vec<_> = views
        .iter()
        .filter(|v| v.scene == DictationScene::Writing)
        .filter_map(|v| v.text.as_deref())
        .collect();
    assert_eq!(written, ["I think we should ship it Friday."]);
    let last = views.last().unwrap();
    assert_eq!(last.scene, DictationScene::Clipboard);
    assert!(last.text.is_none());
    // The window says it: no notification. The falling chime comes after the sound is back.
    assert!(w.notes.0.lock().unwrap().is_empty());
    settle(|| w.sound.order.lock().unwrap().len() == 4).await;
    assert_eq!(
        *w.sound.order.lock().unwrap(),
        ["chime", "mute", "restore", "done"]
    );
}

#[tokio::test]
async fn where_the_cursor_is_stays_typed_and_floating_and_plays_no_done_chime() {
    let w = world(Setup::default());
    w.d.start_key().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(outcome(&w.d.stop().await).0, DictationOutcome::Typed);
    let views = w.views.0.lock().unwrap().clone();
    assert!(views.iter().all(|v| v.into == DictationInto::Cursor));
    assert!(
        views
            .iter()
            .all(|v| v.scene != DictationScene::Writing || v.text.is_none())
    );
    settle(|| w.sound.restored.load(Ordering::SeqCst) == 1).await;
    assert!(!w.sound.order.lock().unwrap().contains(&"done"));
}

#[tokio::test]
async fn the_models_small_fix_is_typed_and_a_rewrite_is_not() {
    let w = world(Setup {
        texts: vec!["send it to the hole team"],
        tidy: Some("Send it to the whole team."),
        ..Setup::default()
    });
    w.d.start_key().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    w.d.stop().await;
    assert_eq!(
        *w.typed.typed.lock().unwrap(),
        ["Send it to the whole team."]
    );

    let w = world(Setup {
        texts: vec!["can you check the build"],
        tidy: Some("Sure! I checked: the build passed on main, all green."),
        ..Setup::default()
    });
    w.d.start_key().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    w.d.stop().await;
    assert_eq!(w.tidy.asked.load(Ordering::SeqCst), 1);
    assert_eq!(*w.typed.typed.lock().unwrap(), ["can you check the build"]);
}

#[tokio::test]
async fn pieces_are_read_at_pauses_while_speaking_and_shown_live() {
    let w = world(Setup {
        texts: vec!["First part.", "Second part.", "The end."],
        pieces: true,
        ..Setup::default()
    });
    w.d.start_key().await;
    // Speak, pause, speak, pause: two pieces read while recording goes on.
    tokio::time::sleep(Duration::from_millis(700)).await;
    w.talking.store(false, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(150)).await;
    w.talking.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(700)).await;
    w.talking.store(false, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(150)).await;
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
    // The rest is read at the end.
    w.talking.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(200)).await;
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
async fn the_sound_is_muted_while_recording_and_put_back_however_it_ends() {
    let w = world(Setup::default());
    w.d.start_key().await;
    assert_eq!(w.sound.muted.load(Ordering::SeqCst), 1);
    tokio::time::sleep(Duration::from_millis(60)).await;
    w.d.stop().await;
    settle(|| w.sound.restored.load(Ordering::SeqCst) == 1).await;

    let w = world(Setup::default());
    w.d.start_key().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    w.d.cancel(DictationReason::Operator).await;
    settle(|| w.sound.restored.load(Ordering::SeqCst) == 1).await;
    assert_eq!(w.sound.muted.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn the_key_opens_the_microphone_while_not_listening_and_a_command_does_not() {
    let w = world(Setup::default());
    w.host.off.store(true, Ordering::SeqCst);
    assert_eq!(
        outcome(&w.d.start().await),
        (
            DictationOutcome::Refused,
            Some(DictationReason::NotListening)
        )
    );
    assert_eq!(w.d.start_key().await.state, DictationState::Recording);
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(outcome(&w.d.stop().await).0, DictationOutcome::Typed);
}

#[tokio::test]
async fn a_cancel_while_the_model_tidies_types_nothing() {
    struct Slow;
    #[async_trait]
    impl Reviewer for Slow {
        async fn review(
            &self,
            text: &str,
            _level: u8,
            _warm: Option<super::review::Warmed>,
        ) -> Option<Zeroizing<String>> {
            tokio::time::sleep(Duration::from_millis(400)).await;
            Some(Zeroizing::new(text.to_string()))
        }
    }
    let w = world(Setup::default());
    let d = Dictation::with_parts(
        w.host.clone(),
        w.board.clone(),
        w.notes.clone(),
        Parts {
            typer: w.typed.clone(),
            reviewer: Arc::new(Slow),
            live: w.views.clone(),
            muter: w.sound.clone(),
            escape: w.escape.clone(),
        },
        LIMIT,
    );
    d.start_key().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    let stopping = {
        let d = d.clone();
        tokio::spawn(async move { d.stop().await })
    };
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(d.state(), DictationState::Reading, "the model is tidying");
    d.cancel(DictationReason::Operator).await;
    stopping.await.unwrap();
    assert!(w.typed.typed.lock().unwrap().is_empty());
    assert!(w.board.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn escape_drops_a_dictation_and_nothing_is_typed_or_copied() {
    // 2026-12-09: "never mind". Escape is held from the start; a press drops the recording,
    // nothing is read into a window or onto the clipboard, and Escape is let go.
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
    assert!(w.board.0.lock().unwrap().is_empty());
    assert_eq!(
        w.tidy.asked.load(Ordering::SeqCst),
        0,
        "nor sent to the model"
    );
    // The scene says it; no notification for a cancel the operator asked for.
    assert_eq!(scenes(&w).last(), Some(&DictationScene::Stopped));
    assert!(w.notes.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn escape_while_the_model_tidies_drops_it_too() {
    struct Slow;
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
            tokio::time::sleep(Duration::from_millis(400)).await;
            Some(Zeroizing::new(text.to_string()))
        }
    }
    let w = world(Setup::default());
    let d = Dictation::with_parts(
        w.host.clone(),
        w.board.clone(),
        w.notes.clone(),
        Parts {
            typer: w.typed.clone(),
            reviewer: Arc::new(Slow),
            live: w.views.clone(),
            muter: w.sound.clone(),
            escape: w.escape.clone(),
        },
        LIMIT,
    );
    d.start_key().await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    let stopping = {
        let d = d.clone();
        tokio::spawn(async move { d.stop().await })
    };
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(d.state(), DictationState::Reading, "the model is tidying");
    assert!(w.escape.held(1), "still held while it can be dropped");
    d.escape(1).await;
    stopping.await.unwrap();
    assert!(w.typed.typed.lock().unwrap().is_empty());
    assert!(w.board.0.lock().unwrap().is_empty());
    assert!(!w.escape.held(1));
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
async fn a_refused_start_never_holds_escape() {
    let w = world(Setup::default());
    // A command while not listening is refused before anything opens.
    w.host.off.store(true, Ordering::SeqCst);
    let v = w.d.start().await;
    assert_ne!(v.state, DictationState::Recording);
    assert!(w.escape.0.lock().unwrap().is_empty());
}

#[test]
fn the_level_is_dbfs_mapped_to_zero_to_one() {
    assert_eq!(level_of(&[]), 0.0);
    assert_eq!(level_of(&[0; 320]), 0.0);
    assert!((level_of(&[32767; 320]) - 1.0).abs() < 0.01);
    let quiet = level_of(&[100; 320]); // about -50 dBFS
    assert!(quiet < 0.05, "{quiet}");
}
