//! Phase 2 dictation coordinator tests:
//! - Native GNOME Shell UTF-8 `CommitText` delivery (Primary)
//! - RemoteDesktop fallback when AT-SPI returns `None` (Electron/terminal) + app-change guard
//! - `Origin::Command` cursor delivery (including headless without composer)
//! - Protected password/PIN field refusal via BOTH AT-SPI password role AND Shell sensitive flag
//!   (never typed, never saved to history, never copied to clipboard)
//! - `ClipboardMode` policy (`OnFallback`, `Always`, `Never`)
//! - Voice Snippets expansion in the dictation pipeline + History recording
//! - Per-App Style Buckets classification, effective tidy level, overrides, and live view pill

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use ghost_api::dictation::{
    AppStyleOverride, ClipboardMode, DeliveryKind, DictationInto, DictationOutcome,
    DictationReason, DictationScene, DictationSnippet, HistoryRetention, PerAppStyles, StyleBucket,
    TidySource,
};

use super::focus::{Focus, FocusKind, Target};
use super::history::HistoryStore;
use super::shell::{ShellBegin, ShellInput, ShellTextInput, ShellWhere};
use super::stt::{Audio, MediaIn, Recognizer};
use super::*;

struct FakeMic;

#[async_trait]
impl MediaIn for FakeMic {
    async fn next_frame(&mut self) -> Option<Audio> {
        tokio::time::sleep(Duration::from_millis(15)).await;
        Some(Audio::new(vec![2_000; 320], RATE))
    }
}

struct FixedReader(String);

impl Recognizer for FixedReader {
    fn transcribe(&mut self, _audio: &[f32]) -> ghost_infer::Result<String> {
        Ok(self.0.clone())
    }
}

struct P2Host {
    model: SharedRecognizer,
    into: DictationInto,
    clipboard_mode: ClipboardMode,
    snippets: Vec<DictationSnippet>,
    styles: PerAppStyles,
    tidy_source: TidySource,
}

#[async_trait]
impl Host for P2Host {
    fn refusal(&self, _origin: Origin) -> Option<DictationReason> {
        None
    }
    fn still_allowed(&self, _origin: Origin) -> Option<DictationReason> {
        None
    }
    async fn take_mic(&self) -> Result<MicHold, DictationReason> {
        Ok(MicHold::free())
    }
    async fn open(&self) -> Result<Box<dyn MediaIn>, DictationReason> {
        Ok(Box::new(FakeMic))
    }
    fn recognizer(&self) -> Option<SharedRecognizer> {
        Some(self.model.clone())
    }
    fn dictate_into(&self) -> DictationInto {
        self.into
    }
    fn clipboard_mode(&self) -> ClipboardMode {
        self.clipboard_mode
    }
    fn snippets(&self) -> Vec<DictationSnippet> {
        self.snippets.clone()
    }
    fn styles(&self) -> PerAppStyles {
        self.styles.clone()
    }
    fn tidy_source(&self) -> TidySource {
        self.tidy_source
    }
}

#[derive(Default)]
struct MockShell {
    avail: AtomicBool,
    begin_res: Mutex<Option<ShellBegin>>,
    commit_ok: AtomicBool,
    committed: Mutex<Vec<(u64, String)>>,
    cancelled: Mutex<Vec<u64>>,
    where_res: Mutex<Option<ShellWhere>>,
}

#[async_trait]
impl ShellInput for MockShell {
    async fn available(&self) -> bool {
        self.avail.load(Ordering::SeqCst)
    }
    async fn begin(&self) -> Option<ShellBegin> {
        self.begin_res.lock().unwrap().clone()
    }
    async fn commit(&self, generation: u64, text: &str) -> bool {
        self.committed
            .lock()
            .unwrap()
            .push((generation, text.to_string()));
        self.commit_ok.load(Ordering::SeqCst)
    }
    async fn cancel(&self, generation: u64) {
        self.cancelled.lock().unwrap().push(generation);
    }
    async fn current_app(&self) -> Option<ShellWhere> {
        self.where_res.lock().unwrap().clone()
    }
}

struct MockFocus {
    responses: Mutex<Vec<FocusKind>>,
}

impl MockFocus {
    fn of(list: Vec<FocusKind>) -> Arc<Self> {
        Arc::new(Self {
            responses: Mutex::new(list),
        })
    }
}

#[async_trait]
impl Focus for MockFocus {
    async fn editable(&self) -> Option<Target> {
        match self.probe().await {
            FocusKind::Editable(t) => Some(t),
            _ => None,
        }
    }
    async fn probe(&self) -> FocusKind {
        let mut r = self.responses.lock().unwrap();
        if r.len() > 1 {
            r.remove(0)
        } else {
            r.first().cloned().unwrap_or(FocusKind::None)
        }
    }
}

struct MockTyper {
    ready: bool,
    typed: Mutex<Vec<String>>,
    tries: AtomicUsize,
}

impl MockTyper {
    fn new(ready: bool) -> Arc<Self> {
        Arc::new(Self {
            ready,
            typed: Mutex::new(Vec::new()),
            tries: AtomicUsize::new(0),
        })
    }
}

#[async_trait]
impl Typer for MockTyper {
    async fn type_text(&self, text: &str) -> Result<(), DictationReason> {
        self.tries.fetch_add(1, Ordering::SeqCst);
        self.typed.lock().unwrap().push(text.to_string());
        Ok(())
    }
    fn ready(&self) -> bool {
        self.ready
    }
    async fn type_once(&self, text: &str, still_there: Check<'_>) -> TypeOnce {
        if !still_there().await {
            return TypeOnce::Moved;
        }
        self.tries.fetch_add(1, Ordering::SeqCst);
        self.typed.lock().unwrap().push(text.to_string());
        TypeOnce::Typed
    }
}

struct RecordingReviewer {
    global_level: u8,
    seen_levels: Mutex<Vec<u8>>,
    reply: Option<String>,
}

#[async_trait]
impl Reviewer for RecordingReviewer {
    fn level(&self) -> u8 {
        self.global_level
    }
    async fn review(
        &self,
        _text: &str,
        level: u8,
        _warm: Option<review::Warmed>,
    ) -> Option<Zeroizing<String>> {
        self.seen_levels.lock().unwrap().push(level);
        self.reply.clone().map(Zeroizing::new)
    }
}

struct MockLive {
    open: bool,
    views: Mutex<Vec<DictationLiveView>>,
}

impl MockLive {
    fn new(open: bool) -> Arc<Self> {
        Arc::new(Self {
            open,
            views: Mutex::new(Vec::new()),
        })
    }
}

impl Live for MockLive {
    fn available(&self) -> bool {
        self.open
    }
    fn show(&self, view: DictationLiveView) {
        self.views.lock().unwrap().push(view);
    }
}

async fn run_one(d: &Dictation, command: bool) -> DictationView {
    let started = if command {
        d.start().await
    } else {
        d.start_key().await
    };
    if started.state != DictationState::Recording {
        return started;
    }
    tokio::time::sleep(Duration::from_millis(45)).await;
    d.stop().await
}

#[tokio::test]
async fn primary_shell_commit_inserts_utf8_and_records_input_method_history() {
    let shell = Arc::new(MockShell {
        avail: AtomicBool::new(true),
        begin_res: Mutex::new(Some(ShellBegin {
            generation: 42,
            app_id: Some("obsidian.desktop".into()),
            wm_class: Some("obsidian".into()),
            has_text_input: true,
            sensitive: false,
            caret: Some([10, 20, 18]),
        })),
        commit_ok: AtomicBool::new(true),
        ..Default::default()
    });
    let typer = MockTyper::new(true);
    let live = MockLive::new(true);
    let history = HistoryStore::in_memory(HistoryRetention::Days7);
    let host = Arc::new(P2Host {
        model: Arc::new(Mutex::new(FixedReader("Café — naïve 🚀 sign off".into()))),
        into: DictationInto::Cursor,
        clipboard_mode: ClipboardMode::OnFallback,
        snippets: vec![DictationSnippet {
            id: "s1".into(),
            trigger: "sign off".into(),
            expansion: "Best,\nEric".into(),
            enabled: true,
        }],
        styles: PerAppStyles::default(),
        tidy_source: TidySource::Off,
    });
    let d = Dictation::with_parts(
        host,
        Arc::new(NoNotes),
        Parts {
            typer: typer.clone(),
            live: live.clone(),
            focus: MockFocus::of(vec![FocusKind::None]),
            shell: shell.clone(),
            history: history.clone(),
            ..Parts::default()
        },
        LIMIT,
    );

    let v = run_one(&d, false).await;
    let r = v.result.unwrap();
    assert_eq!(r.outcome, DictationOutcome::Typed);
    assert!(
        !r.clipboard,
        "OnFallback does not copy when typing succeeded"
    );

    // Full UTF-8 + multi-line snippet committed natively via Shell without RemoteDesktop typing.
    let commits = shell.committed.lock().unwrap().clone();
    assert_eq!(commits, vec![(42, "Café — naïve 🚀 Best,\nEric".into())]);
    assert_eq!(typer.tries.load(Ordering::SeqCst), 0);

    // Live view surfaced app_id and StyleBucket::Writing for the floating pill.
    let views = live.views.lock().unwrap();
    let listening = views
        .iter()
        .find(|v| v.scene == DictationScene::Listening)
        .unwrap();
    assert_eq!(listening.app_id.as_deref(), Some("obsidian.desktop"));
    assert_eq!(listening.style_bucket, Some(StyleBucket::Writing));

    // History entry recorded with InputMethod and snippets_applied.
    let hist = history.list(None, None);
    assert_eq!(hist.entries.len(), 1);
    let e = &hist.entries[0];
    assert_eq!(e.delivered_via, DeliveryKind::InputMethod);
    assert_eq!(e.app_id.as_deref(), Some("obsidian.desktop"));
    assert_eq!(e.style_bucket, StyleBucket::Writing);
    assert_eq!(e.snippets_applied, vec!["sign off"]);
    assert_eq!(e.text, "Café — naïve 🚀 Best,\nEric");
}

#[tokio::test]
async fn electron_terminal_without_atspi_types_via_remotedesktop_and_guards_app_switch() {
    // 1. Electron / terminal: AT-SPI returns None, Shell has no text_input, app_id stays "code.desktop".
    let shell = Arc::new(MockShell {
        avail: AtomicBool::new(true),
        begin_res: Mutex::new(Some(ShellBegin {
            generation: 7,
            app_id: Some("code.desktop".into()),
            wm_class: Some("Code".into()),
            has_text_input: false,
            sensitive: false,
            caret: None,
        })),
        where_res: Mutex::new(Some(ShellWhere {
            app_id: Some("code.desktop".into()),
            wm_class: Some("Code".into()),
            overview: false,
            text_input: None,
        })),
        ..Default::default()
    });
    let typer = MockTyper::new(true);
    let history = HistoryStore::in_memory(HistoryRetention::Days7);
    let host = Arc::new(P2Host {
        model: Arc::new(Mutex::new(FixedReader("cargo test".into()))),
        into: DictationInto::Cursor,
        clipboard_mode: ClipboardMode::OnFallback,
        snippets: Vec::new(),
        styles: PerAppStyles::default(),
        tidy_source: TidySource::Off,
    });
    let d = Dictation::with_parts(
        host.clone(),
        Arc::new(NoNotes),
        Parts {
            typer: typer.clone(),
            live: MockLive::new(true),
            focus: MockFocus::of(vec![FocusKind::None]),
            shell: shell.clone(),
            history: history.clone(),
            ..Parts::default()
        },
        LIMIT,
    );
    let v = run_one(&d, false).await;
    assert_eq!(v.result.unwrap().outcome, DictationOutcome::Typed);
    assert_eq!(*typer.typed.lock().unwrap(), vec!["cargo test"]);
    assert_eq!(
        history.list(None, None).entries[0].delivered_via,
        DeliveryKind::Typed
    );

    // 2. If focused app changes mid-dictation ("code.desktop" -> "slack.desktop"), refuse typing
    //    and fall back to Draft + Clipboard!
    *shell.where_res.lock().unwrap() = Some(ShellWhere {
        app_id: Some("slack.desktop".into()),
        wm_class: Some("Slack".into()),
        overview: false,
        text_input: None,
    });
    let typer2 = MockTyper::new(true);
    let live2 = MockLive::new(true);
    let d2 = Dictation::with_parts(
        host,
        Arc::new(NoNotes),
        Parts {
            typer: typer2.clone(),
            live: live2.clone(),
            focus: MockFocus::of(vec![FocusKind::None]),
            shell,
            history: history.clone(),
            ..Parts::default()
        },
        LIMIT,
    );
    let v2 = run_one(&d2, false).await;
    let r2 = v2.result.unwrap();
    assert_eq!(r2.outcome, DictationOutcome::Draft);
    assert_eq!(r2.reason, Some(DictationReason::TypingFailed));
    assert!(r2.clipboard, "OnFallback copies to clipboard when moved");
    assert_eq!(typer2.tries.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn command_origin_delivers_to_cursor_even_headless() {
    let shell = Arc::new(MockShell {
        avail: AtomicBool::new(true),
        begin_res: Mutex::new(Some(ShellBegin {
            generation: 99,
            app_id: Some("t3-code".into()),
            wm_class: None,
            has_text_input: true,
            sensitive: false,
            caret: None,
        })),
        commit_ok: AtomicBool::new(true),
        ..Default::default()
    });
    let host = Arc::new(P2Host {
        model: Arc::new(Mutex::new(FixedReader("ship phase two".into()))),
        into: DictationInto::Cursor,
        clipboard_mode: ClipboardMode::OnFallback,
        snippets: Vec::new(),
        styles: PerAppStyles::default(),
        tidy_source: TidySource::Off,
    });
    let d = Dictation::with_parts(
        host,
        Arc::new(NoNotes),
        Parts {
            typer: MockTyper::new(false),
            live: MockLive::new(false), // No desktop window open!
            focus: MockFocus::of(vec![FocusKind::None]),
            shell: shell.clone(),
            ..Parts::default()
        },
        LIMIT,
    );

    let v = run_one(&d, true).await; // Origin::Command!
    assert_eq!(v.result.unwrap().outcome, DictationOutcome::Typed);
    assert_eq!(
        *shell.committed.lock().unwrap(),
        vec![(99, "ship phase two".into())]
    );
}

#[tokio::test]
async fn protected_password_and_pin_fields_never_type_copy_or_save_history() {
    // Case A: Shell reports sensitive=true at start (e.g. PIN/password/locked/overview).
    let shell_sens = Arc::new(MockShell {
        avail: AtomicBool::new(true),
        begin_res: Mutex::new(Some(ShellBegin {
            generation: 10,
            app_id: Some("firefox.desktop".into()),
            wm_class: None,
            has_text_input: true,
            sensitive: true,
            caret: None,
        })),
        commit_ok: AtomicBool::new(true),
        ..Default::default()
    });
    let typer = MockTyper::new(true);
    let live = MockLive::new(true);
    let history = HistoryStore::in_memory(HistoryRetention::Days7);
    let host = Arc::new(P2Host {
        model: Arc::new(Mutex::new(FixedReader("my-secret-password".into()))),
        into: DictationInto::Cursor,
        clipboard_mode: ClipboardMode::Always, // Even with Always, MUST NOT copy!
        snippets: Vec::new(),
        styles: PerAppStyles::default(),
        tidy_source: TidySource::Off,
    });
    let d = Dictation::with_parts(
        host.clone(),
        Arc::new(NoNotes),
        Parts {
            typer: typer.clone(),
            live: live.clone(),
            focus: MockFocus::of(vec![FocusKind::None]),
            shell: shell_sens.clone(),
            history: history.clone(),
            ..Parts::default()
        },
        LIMIT,
    );
    let v = run_one(&d, false).await;
    let r = v.result.unwrap();
    assert_eq!(r.outcome, DictationOutcome::Refused);
    assert_eq!(r.reason, Some(DictationReason::ProtectedField));
    assert!(!r.clipboard);
    assert_eq!(typer.tries.load(Ordering::SeqCst), 0);
    assert!(shell_sens.committed.lock().unwrap().is_empty());
    assert!(history.list(None, None).entries.is_empty());
    assert!(
        live.views
            .lock()
            .unwrap()
            .iter()
            .all(|v| !v.copy_to_clipboard)
    );

    // Case B: AT-SPI reports FocusKind::Protected at start.
    let d_atspi = Dictation::with_parts(
        host.clone(),
        Arc::new(NoNotes),
        Parts {
            typer: typer.clone(),
            live: live.clone(),
            focus: MockFocus::of(vec![FocusKind::Protected]),
            history: history.clone(),
            ..Parts::default()
        },
        LIMIT,
    );
    let v = run_one(&d_atspi, false).await;
    assert_eq!(v.result.unwrap().outcome, DictationOutcome::Refused);
    assert_eq!(
        v.result.unwrap().reason,
        Some(DictationReason::ProtectedField)
    );
    assert!(history.list(None, None).entries.is_empty());

    // Case C: Normal field at start, then user clicks into a password/PIN field mid-dictation!
    let shell_mid = Arc::new(MockShell {
        avail: AtomicBool::new(true),
        begin_res: Mutex::new(Some(ShellBegin {
            generation: 11,
            app_id: Some("firefox.desktop".into()),
            wm_class: None,
            has_text_input: true,
            sensitive: false,
            caret: None,
        })),
        where_res: Mutex::new(Some(ShellWhere {
            app_id: Some("firefox.desktop".into()),
            wm_class: None,
            overview: false,
            text_input: Some(ShellTextInput {
                purpose: Some(9), // PIN
                hints: Some(0),
                sensitive: true,
            }),
        })),
        commit_ok: AtomicBool::new(true),
        ..Default::default()
    });
    let live_mid = MockLive::new(true);
    let d_mid = Dictation::with_parts(
        host,
        Arc::new(NoNotes),
        Parts {
            typer: typer.clone(),
            live: live_mid.clone(),
            focus: MockFocus::of(vec![FocusKind::None]),
            shell: shell_mid.clone(),
            history: history.clone(),
            ..Parts::default()
        },
        LIMIT,
    );
    let v = run_one(&d_mid, false).await;
    let r = v.result.unwrap();
    assert_eq!(r.outcome, DictationOutcome::Refused);
    assert_eq!(r.reason, Some(DictationReason::ProtectedField));
    assert!(!r.clipboard);
    assert_eq!(typer.tries.load(Ordering::SeqCst), 0);
    assert!(shell_mid.committed.lock().unwrap().is_empty());
    assert!(history.list(None, None).entries.is_empty());
    assert!(
        live_mid
            .views
            .lock()
            .unwrap()
            .iter()
            .all(|v| !v.copy_to_clipboard)
    );
}

#[tokio::test]
async fn clipboard_modes_on_fallback_always_and_never() {
    for (mode, typer_ready, expect_outcome, expect_clip, expect_via) in [
        // OnFallback: Typed -> no clipboard; Fallback -> copies to clipboard
        (
            ClipboardMode::OnFallback,
            true,
            DictationOutcome::Typed,
            false,
            DeliveryKind::Typed,
        ),
        (
            ClipboardMode::OnFallback,
            false,
            DictationOutcome::Draft,
            true,
            DeliveryKind::Clipboard,
        ),
        // Always: Typed -> also copies to clipboard; Fallback -> copies to clipboard
        (
            ClipboardMode::Always,
            true,
            DictationOutcome::Typed,
            true,
            DeliveryKind::Typed,
        ),
        (
            ClipboardMode::Always,
            false,
            DictationOutcome::Draft,
            true,
            DeliveryKind::Clipboard,
        ),
        // Never: Typed -> no clipboard; Fallback -> draft only, no clipboard
        (
            ClipboardMode::Never,
            true,
            DictationOutcome::Typed,
            false,
            DeliveryKind::Typed,
        ),
        (
            ClipboardMode::Never,
            false,
            DictationOutcome::Draft,
            false,
            DeliveryKind::Draft,
        ),
    ] {
        let live = MockLive::new(true);
        let history = HistoryStore::in_memory(HistoryRetention::Days7);
        let host = Arc::new(P2Host {
            model: Arc::new(Mutex::new(FixedReader("hello world".into()))),
            into: DictationInto::Cursor,
            clipboard_mode: mode,
            snippets: Vec::new(),
            styles: PerAppStyles::default(),
            tidy_source: TidySource::Off,
        });
        let d = Dictation::with_parts(
            host,
            Arc::new(NoNotes),
            Parts {
                typer: MockTyper::new(typer_ready),
                live: live.clone(),
                focus: MockFocus::of(vec![FocusKind::None]),
                history: history.clone(),
                ..Parts::default()
            },
            LIMIT,
        );
        let v = run_one(&d, false).await;
        let r = v.result.unwrap();
        assert_eq!(r.outcome, expect_outcome, "{mode:?} ready={typer_ready}");
        assert_eq!(r.clipboard, expect_clip, "{mode:?} ready={typer_ready}");
        let last = live.views.lock().unwrap().last().cloned().unwrap();
        assert_eq!(
            last.copy_to_clipboard, expect_clip,
            "{mode:?} ready={typer_ready}"
        );
        if expect_clip {
            assert_eq!(last.text.as_deref(), Some("hello world"));
        }
        assert_eq!(
            history.list(None, None).entries[0].delivered_via,
            expect_via,
            "{mode:?} ready={typer_ready}"
        );
    }
}

#[tokio::test]
async fn per_app_styles_resolve_bucket_tidy_level_and_overrides() {
    let cases = [
        ("alacritty.desktop", StyleBucket::Code, 15u8),
        ("com.slack.Slack.desktop", StyleBucket::Chat, 45u8),
        ("firefox.desktop", StyleBucket::Writing, 75u8),
        ("custom-code.desktop", StyleBucket::Code, 15u8),
        ("unknown-app", StyleBucket::Default, 80u8),
    ];
    let styles = PerAppStyles {
        enabled: true,
        code_level: 15,
        chat_level: 45,
        writing_level: 75,
        overrides: vec![AppStyleOverride {
            app_id: "custom-code".into(),
            bucket: StyleBucket::Code,
        }],
    };

    for (app, expected_bucket, expected_level) in cases {
        let reviewer = Arc::new(RecordingReviewer {
            global_level: 80,
            seen_levels: Mutex::new(Vec::new()),
            reply: Some("Hello world.".into()),
        });
        let shell = Arc::new(MockShell {
            avail: AtomicBool::new(true),
            begin_res: Mutex::new(Some(ShellBegin {
                generation: 1,
                app_id: Some(app.into()),
                wm_class: None,
                has_text_input: true,
                sensitive: false,
                caret: None,
            })),
            commit_ok: AtomicBool::new(true),
            ..Default::default()
        });
        let history = HistoryStore::in_memory(HistoryRetention::Days7);
        let host = Arc::new(P2Host {
            model: Arc::new(Mutex::new(FixedReader("hello world".into()))),
            into: DictationInto::Cursor,
            clipboard_mode: ClipboardMode::OnFallback,
            snippets: Vec::new(),
            styles: styles.clone(),
            tidy_source: TidySource::Subscription,
        });
        let d = Dictation::with_parts(
            host,
            Arc::new(NoNotes),
            Parts {
                reviewer: reviewer.clone(),
                live: MockLive::new(true),
                shell,
                history: history.clone(),
                ..Parts::default()
            },
            LIMIT,
        );
        let v = run_one(&d, false).await;
        assert_eq!(v.result.unwrap().outcome, DictationOutcome::Typed, "{app}");
        assert_eq!(
            *reviewer.seen_levels.lock().unwrap(),
            vec![expected_level],
            "{app}"
        );
        let entry = &history.list(None, None).entries[0];
        assert_eq!(entry.style_bucket, expected_bucket, "{app}");
        assert_eq!(entry.tidy_level, expected_level, "{app}");
    }
}
