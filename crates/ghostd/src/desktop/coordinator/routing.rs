//! Which family each phrase reaches, and what the coordinator does with
//! the answer. In-memory controls and speaker, Tokio's paused clock.

use super::*;
use crate::desktop::adaptive::{AdaptivePreferences, SelectionCommand};
use crate::desktop::targets::{Candidate, Choice, Context};
use std::sync::Mutex;
use tokio::time::sleep;

fn family(action: &Action) -> &'static str {
    match action {
        Action::Stop(_) => "stop",
        Action::Quiet => "quiet",
        Action::Off => "off",
        Action::Pause => "pause",
        Action::Resume => "resume",
        Action::Exit => "exit",
        Action::Help => "help",
        Action::Show => "show",
        Action::Buttons => "buttons",
        Action::Mark(_) => "mark",
        Action::Next => "next",
        Action::Back => "back",
        Action::Choose(_) => "choose",
        Action::Named(_) => "named",
        Action::Window(_) => "window",
        Action::Setup => "setup",
        Action::Access => "access",
        Action::Enter => "enter",
        Action::Read(_) => "read",
        Action::Edit(_) => "edit",
        Action::Note(..) => "dictation",
        Action::Explain => "explain",
        Action::Browser(_, None) => "browser",
        Action::Browser(_, Some(_)) => "browser-or-reader",
        Action::Notes(_) => "notes",
        Action::Terminal(_) => "terminal",
        Action::Pointer(_) => "pointer",
        Action::Draft(_) => "t3-draft",
        Action::Memory(_) => "memory",
        Action::Effort(_) => "effort",
        Action::Shell(_) => "shell",
        Action::Select(_) => "select",
        Action::Other(_) => "other",
    }
}

#[test]
fn one_phrase_per_family_reaches_its_module() {
    for (words, expected) in [
        ("Ghost, stop.", "stop"),
        ("cancel", "stop"),
        ("stop reading", "quiet"),
        ("exit desktop mode", "exit"),
        ("take a note buy milk", "dictation"),
        ("pin a note here saying call Sam", "notes"),
        ("list notes", "notes"),
        ("change note 2 to buy oat milk", "notes"),
        ("change the last note to call Sam", "notes"),
        ("type command ls -la", "terminal"),
        ("run it", "terminal"),
        ("what is running", "terminal"),
        ("T3 draft", "t3-draft"),
        ("send", "t3-draft"),
        ("read the draft", "t3-draft"),
        ("check the send", "t3-draft"),
        ("keep editing", "t3-draft"),
        ("discard the draft", "t3-draft"),
        ("leave the draft", "t3-draft"),
        ("write this hello", "edit"),
        ("change my notes to minutes", "edit"),
        ("what does that icon do", "explain"),
        ("What's that icon?", "explain"),
        ("show choices", "show"),
        ("show buttons", "buttons"),
        ("list buttons", "browser"),
        ("go back", "window"),
        ("list windows", "window"),
        ("list tabs", "browser"),
        ("go back to that tab", "browser"),
        ("browser back", "browser"),
        ("find Release Notes", "browser"),
        ("fill email with Ana@Example.org", "browser"),
        ("next heading", "browser-or-reader"),
        ("previous heading", "browser-or-reader"),
        ("list headings", "browser-or-reader"),
        ("read links", "browser-or-reader"),
        ("read screen", "read"),
        ("where am I", "read"),
        ("how many links", "read"),
        ("show grid", "pointer"),
        ("cell five", "pointer"),
        ("right click", "pointer"),
        ("where's the pointer", "pointer"),
        ("click", "pointer"),
        ("five", "choose"),
        ("click two", "choose"),
        ("activate Review draft", "named"),
        ("open Settings", "shell"),
        ("open google chrome", "shell"),
        ("open editor", "window"),
        ("switch to workspace two", "shell"),
        ("move this window to workspace 3", "shell"),
        ("take a screenshot", "shell"),
        ("screenshot this window", "shell"),
        ("where is the screenshot", "shell"),
        ("what did you just do", "memory"),
        ("do that again", "memory"),
        ("back to it", "memory"),
        ("remember this as morning", "memory"),
        ("run skill morning", "memory"),
        ("forget everything about slack", "memory"),
        ("yes", "memory"),
        ("pick", "other"),
    ] {
        assert_eq!(family(&action(words)), expected, "{words}");
    }
}

/// Every phrase the reader knows that the browser also parses. Each one
/// tries the browser first and keeps the reader's command for the fallback.
#[test]
fn the_reader_answers_overlapping_phrases_when_no_browser_is_in_front() {
    let reader_phrases = [
        "read screen",
        "where am i",
        "what changed",
        "reading help",
        "read",
        "read this",
        "read text",
        "read selection",
        "headings",
        "read headings",
        "list headings",
        "read links",
        "how many links",
        "repeat",
        "spell",
        "slower",
        "normal speed",
        "pause reading",
        "resume reading",
        "audio only",
        "visual only",
        "both outputs",
        "read line",
        "next line",
        "previous paragraph",
        "next sentence",
        "read heading",
        "current heading",
        "next heading",
        "previous heading",
        "next the heading",
    ];
    let mut overlap = vec![];
    for words in reader_phrases {
        match action(words) {
            Action::Browser(_, Some(reading)) => {
                assert_eq!(Some(reading), reader::parse(words), "{words}");
                overlap.push(words);
            }
            Action::Browser(_, None) => panic!("{words} lost its reader fallback"),
            Action::Read(_) | Action::Quiet => {}
            other => panic!("{words} reached {}", family(&other)),
        }
    }
    assert_eq!(
        overlap,
        [
            "headings",
            "read headings",
            "list headings",
            "read links",
            "next heading",
            "previous heading",
            "next the heading",
        ]
    );
}

#[test]
fn literal_dictation_never_reaches_a_command_module() {
    for (words, text) in [
        ("write this click Send", "click Send"),
        ("write this run it", "run it"),
        ("write this list notes", "list notes"),
        ("Ghost, write this show grid", "show grid"),
        ("write this send the draft", "send the draft"),
        ("write this find Release notes", "find Release notes"),
    ] {
        let Action::Edit(command) = action(words) else {
            panic!("{words} left literal edit");
        };
        assert!(command == edit::Command::Insert(text.into()), "{words}");
    }
    for words in [
        "take a note list notes",
        "take a note type command rm -rf",
        "write this down, send",
        "dictate this show grid, cell five",
        "Ghost, take a note what does that icon do",
    ] {
        assert!(matches!(action(words), Action::Note(..)), "{words}");
    }
}

#[test]
fn adaptive_aliases_follow_literal_edit_and_lead_the_built_in_phrases() {
    let adaptive = AdaptiveController::new(AdaptivePreferences {
        enabled: true,
        ..Default::default()
    });
    for (words, expected) in [
        ("pick", Some(SelectionCommand::Pick)),
        ("more", Some(SelectionCommand::Next)),
        ("next", Some(SelectionCommand::Next)),
        ("back", Some(SelectionCommand::Back)),
        ("pause scan", Some(SelectionCommand::PauseScan)),
        ("write this pick", None),
        ("pick a note", None),
        ("show choices", None),
    ] {
        let routed = route(words, Some(&adaptive));
        match expected {
            Some(command) => assert!(
                matches!(&routed, Action::Select(e) if e.command == command),
                "{words} reached {}",
                family(&routed)
            ),
            None => assert!(!matches!(routed, Action::Select(_)), "{words}"),
        }
    }
    assert!(matches!(route("cancel", Some(&adaptive)), Action::Stop(_)));
    assert!(matches!(route("pick", None), Action::Other(_)));
}

fn id() -> ObservationId {
    serde_json::from_str(r#"{"generation":31,"revision":7}"#).unwrap()
}

/// Records which family each instruction reached.
#[derive(Default)]
struct Probe {
    reached: Vec<String>,
    edits: usize,
    browser: Option<browser::Outcome>,
    addressed: bool,
    calls: Vec<u64>,
    memory: Option<memory::Memory>,
    app: Option<ghost_core::desktop_memory::App>,
}

#[async_trait]
impl Controls for Probe {
    async fn reading(&mut self) -> Result<reader::Document, atspi::Failure> {
        Err(atspi::Failure::Unavailable)
    }

    async fn edit(&mut self, _: edit::Command) -> edit::Outcome {
        self.edits += 1;
        edit::Outcome::Done
    }

    async fn present(
        &mut self,
        _: ObservationId,
        command: Mark,
    ) -> Result<overlay::Page, overlay::Failure> {
        if matches!(command, Mark::Hide) {
            return Ok(overlay::Page::default());
        }
        Ok(overlay::Page {
            items: vec![overlay::Item {
                number: 2,
                name: "Review draft".into(),
                role: "button".into(),
                verbs: vec!["click".into()],
            }],
            ..Default::default()
        })
    }

    async fn observe(&mut self, _: Option<&str>) -> Result<Observation, Failure> {
        Ok(Observation {
            id: id(),
            context: Context::default(),
            choices: vec![Choice {
                number: 2,
                target: Candidate {
                    object: "button-2".into(),
                    modal: None,
                    name: "Review draft".into(),
                    role: "button".into(),
                    verbs: ["click".into()].into(),
                    visible: true,
                    enabled: true,
                    label_for: None,
                },
                labels: Default::default(),
            }],
        })
    }

    async fn perform(&mut self, _: ObservationId, number: u64, _: &str) -> Outcome {
        self.calls.push(number);
        Outcome::Done
    }

    fn cancel(&mut self) {}

    fn memory(&mut self) -> Option<&mut memory::Memory> {
        self.memory.as_mut()
    }

    async fn focused_app(&mut self) -> Option<ghost_core::desktop_memory::App> {
        self.app.clone()
    }

    async fn explain(&mut self) -> Option<String> {
        self.reached.push("explain".into());
        Some("It may be a search button.".into())
    }

    async fn browser(&mut self, _: browser::Command) -> browser::Outcome {
        self.reached.push("browser".into());
        self.browser
            .clone()
            .unwrap_or(browser::Outcome::Failed(browser::Failure::NotBrowser))
    }

    async fn draft(&mut self, command: Draft) -> Reply {
        self.reached.push(format!("{command:?}"));
        match command {
            Draft::Address => {
                self.addressed = true;
                Reply::receipt("Editing the T3 draft.")
            }
            Draft::Read => Reply {
                kind: super::Kind::Answer,
                line: "The draft says: hello.".into(),
                menu: Some(Menu::Draft(7)),
            },
            _ => Reply::classified("Done.", super::Kind::VisibleSuccess),
        }
    }

    fn addressed(&self) -> bool {
        self.addressed
    }
}

#[derive(Default)]
struct Speaker {
    lines: Mutex<Vec<String>>,
}

#[async_trait]
impl Feedback for Speaker {
    async fn read(
        &mut self,
        _: reader::Command,
        _: &mut dyn Controls,
        d: &Daemon,
        stop: &CancellationToken,
    ) {
        self.say("Reading", d, stop).await;
    }

    async fn say(&mut self, line: &str, _: &Daemon, _: &CancellationToken) -> bool {
        lock(&self.lines).push(line.to_owned());
        true
    }
}

async fn run(
    controls: &mut Probe,
    adaptive: Option<&mut AdaptiveController>,
    script: &[&str],
) -> Vec<String> {
    let tmp = tempfile::tempdir().unwrap();
    let d = crate::daemon::tests::daemon(tmp.path());
    let mut mouth = Speaker::default();
    let mut mode = Mode::Navigation;
    let (tx, mut rx) = mpsc::channel(1);
    let mut words: Vec<String> = script.iter().map(|s| s.to_string()).collect();
    words.push("exit desktop mode".into());
    let speak = async move {
        for w in words {
            sleep(Duration::from_secs(2)).await;
            let now = Instant::now();
            tx.send(Utterance {
                words: Zeroizing::new(w),
                began: now,
                endpoint: now,
                recognized: now,
            })
            .await
            .unwrap();
        }
    };
    tokio::join!(
        listen_with(&d, &mut mode, None, controls, &mut mouth, &mut rx, adaptive),
        speak
    );
    lock(&mouth.lines).clone()
}

#[tokio::test(start_paused = true)]
async fn overlapping_phrases_try_the_browser_then_the_reader() {
    for (browser, expected) in [
        (None, "Reading"),
        (
            Some(browser::Outcome::Spoken(
                "Two headings: Intro, Usage.".into(),
            )),
            "Two headings: Intro, Usage.",
        ),
        (
            Some(browser::Outcome::Failed(browser::Failure::NoDocument)),
            "No active web document is available in this browser window.",
        ),
    ] {
        let mut probe = Probe {
            browser: browser.clone(),
            ..Default::default()
        };
        let lines = run(&mut probe, None, &["list headings"]).await;
        assert_eq!(lines, [expected], "{browser:?}");
        assert_eq!(probe.reached, ["browser"], "{browser:?}");
    }
    // A browser-only phrase with no browser says so instead of reading.
    let mut probe = Probe::default();
    let lines = run(&mut probe, None, &["list tabs"]).await;
    assert_eq!(lines, ["I couldn't identify an active browser window."]);
}

#[tokio::test(start_paused = true)]
async fn an_icon_question_is_answered_on_the_reading_path() {
    let mut probe = Probe::default();
    let lines = run(
        &mut probe,
        None,
        &["show choices", "what does that icon do", "two"],
    )
    .await;
    assert_eq!(probe.reached, ["explain"]);
    assert_eq!(lines[1], "It may be a search button.");
    // The explanation is not a label for the menu: the old number is gone.
    assert!(probe.calls.is_empty());
    assert_eq!(lines.last().unwrap(), REFRESH);
}

#[tokio::test(start_paused = true)]
async fn the_t3_draft_takes_edits_only_once_addressed_and_sends_only_what_was_just_read() {
    let mut probe = Probe::default();
    let lines = run(
        &mut probe,
        None,
        &[
            "send",
            "write this before",
            "T3 draft",
            "write this hello",
            "send",
            "read the draft",
            "send",
            "read the draft",
            "show choices",
            "send",
        ],
    )
    .await;
    assert_eq!(lines[0], T3_FIRST);
    assert_eq!(
        probe.edits, 1,
        "only the edit before addressing reached the screen"
    );
    assert_eq!(
        probe.reached,
        [
            "Address",
            "Edit(edit::Command(..))",
            "Send(None)",
            "Read",
            "Send(Some(7))",
            "Read",
            "Send(None)",
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn adaptive_scanning_mirrors_the_menu_and_picks_from_it() {
    let mut adaptive = AdaptiveController::new(AdaptivePreferences {
        enabled: true,
        ..Default::default()
    });
    let mut probe = Probe::default();
    let lines = run(
        &mut probe,
        Some(&mut adaptive),
        &["show choices", "pick", "pick", "pick", "pick"],
    )
    .await;
    assert_eq!(probe.calls, [2], "{lines:?}");
    assert!(!adaptive.scanning());
    // Without a menu, pick asks for one and activates nothing.
    let mut probe = Probe::default();
    let mut adaptive = AdaptiveController::new(AdaptivePreferences {
        enabled: true,
        ..Default::default()
    });
    let lines = run(&mut probe, Some(&mut adaptive), &["pick"]).await;
    assert_eq!(lines, [REFRESH]);
    assert!(probe.calls.is_empty());
}

#[tokio::test(start_paused = true)]
async fn families_without_a_backend_explain_themselves() {
    let mut probe = Probe::default();
    let lines = run(
        &mut probe,
        None,
        &["show grid", "list notes", "type command ls"],
    )
    .await;
    assert_eq!(
        lines,
        [
            modules::POINTER_OFF.to_string(),
            modules::NOTES_OFF.into(),
            terminal::Outcome::Unavailable.spoken(),
        ]
    );
}

#[test]
fn the_live_stubs_refuse_input_and_keep_drafts_local() {
    let mut modules = modules::Modules::default();
    for command in [
        pointer::Command::Grid,
        pointer::Command::Click(pointer::Button::Left),
        pointer::Command::Where,
        pointer::Command::Scroll(pointer::Direction::Down),
    ] {
        let result = modules.pointer.command(command);
        assert!(
            matches!(result, Err(pointer::Failure::Unavailable)),
            "{command:?}"
        );
        assert_eq!(
            modules::pointer_line(&result),
            modules::POINTER_OFF,
            "{command:?}"
        );
    }
    let stopped = modules.pointer.command(pointer::Command::Cancel);
    assert!(matches!(
        stopped,
        Ok(pointer::Event::Outcome(pointer::Outcome::Released))
    ));
    for (words, expected) in [
        ("type command ls -la", terminal::Outcome::Kept),
        (
            "read command exactly",
            terminal::Outcome::Text("ls -la".into()),
        ),
        ("run it", terminal::Outcome::Changed),
        ("what is running", terminal::Outcome::Unavailable),
        ("clear the line", terminal::Outcome::DraftDiscarded),
    ] {
        let outcome = modules.terminal(terminal::parse(words).unwrap());
        assert!(outcome == expected, "{words}: {}", outcome.spoken());
    }
    assert_eq!(
        modules.notes(notes::parse("list notes").unwrap()),
        modules::NOTES_OFF
    );
}

#[test]
fn notes_answer_locally_from_the_store() {
    let store = Arc::new(ghost_core::Store::in_memory().unwrap());
    let mut modules = modules::Modules::new(Some(store), None);
    for (words, expected) in [
        ("list notes", "no"),
        ("pin a note here saying call Sam", "couldn't observe"),
        ("notes help", "Anchored notes"),
    ] {
        let line = modules.notes(notes::parse(words).unwrap());
        assert!(line.contains(expected), "{words}: {line}");
    }
}

#[tokio::test]
async fn memory_records_actions_answers_for_them_and_finds_a_repeat_afresh() {
    let store = ghost_core::store::Store::in_memory().unwrap();
    store.migrate_desktop_memory().unwrap();
    let mut probe = Probe {
        memory: Some(memory::Memory::new(Some(Arc::new(store)))),
        app: ghost_core::desktop_memory::App::new("org.example.Editor", "Editor", None),
        ..Default::default()
    };
    let reply = navigate(&mut probe, action("what did you just do"), None).await;
    assert_eq!(reply.line, "I haven't done anything on the desktop yet.");
    let reply = navigate(&mut probe, action("activate Review draft"), None).await;
    assert!(reply.line.starts_with("Done."), "{}", reply.line);
    let reply = navigate(&mut probe, action("what did you just do"), None).await;
    assert!(
        reply.line.to_lowercase().contains("review draft"),
        "{}",
        reply.line
    );
    // A yes with nothing on offer is never an action.
    let reply = navigate(&mut probe, action("yes"), None).await;
    assert_eq!(reply.line, HELP);
    assert_eq!(probe.calls, [2]);
    // "Do that again" finds the control on a fresh look and does it once.
    let reply = navigate(&mut probe, action("do that again"), None).await;
    assert_eq!(probe.calls, [2, 2], "{}", reply.line);
    // A literal edit is kept by kind only, never its words.
    navigate(&mut probe, action("write this canary-words-7"), None).await;
    let reply = navigate(&mut probe, action("what did you just do"), None).await;
    assert!(!reply.line.contains("canary"), "{}", reply.line);
}

#[tokio::test]
async fn without_a_store_memory_phrases_say_so_and_nothing_else_changes() {
    let mut probe = Probe::default();
    let reply = navigate(&mut probe, action("what did you just do"), None).await;
    assert_eq!(reply.line, HELP);
    let reply = navigate(&mut probe, action("activate Review draft"), None).await;
    assert_eq!(reply.line, "Done.");
}

#[test]
fn fewer_words_stay_silent_without_directed_speech_evidence() {
    // Live speech is a transcript only: none of these become effort.
    for words in ["short cues on", "the other one", "all", "handle maple"] {
        assert_ne!(family(&action(words)), "effort", "{words}");
    }
    // With the input owner's attestation they would, and the cues that
    // already have a family go there.
    for (words, expected) in [
        ("short cues on", Some("effort")),
        ("short cues off", Some("effort")),
        ("the other one", Some("effort")),
        ("all", Some("effort")),
        ("handle maple", Some("effort")),
        ("back to it", Some("memory")),
        ("windows", None), // not adopted: the full grammar keeps it
        ("hello", None),
    ] {
        assert_eq!(
            fewer_words(words, effort::Input::FinalAddressedCommand)
                .as_ref()
                .map(family),
            expected,
            "{words}"
        );
    }
}

#[tokio::test]
async fn short_cues_are_adopted_per_application_through_memory() {
    use crate::desktop::effort::memory::{Adoption, EffortMemory};
    let store = Arc::new(ghost_core::store::Store::in_memory().unwrap());
    store.migrate_desktop_memory().unwrap();
    let mut probe = Probe {
        memory: Some(memory::Memory::new(Some(store.clone()))),
        app: ghost_core::desktop_memory::App::new("org.example.Editor", "Editor", None),
        ..Default::default()
    };
    let reply = navigate(
        &mut probe,
        Action::Effort(effort::Command::EnableCues),
        None,
    )
    .await;
    assert_eq!(
        reply.line,
        "Short cues on here: windows, choices, read, next and back."
    );
    let mut kept = remember::Effort(store.clone());
    let editor = remember::Effort::app("org.example.Editor");
    assert!(kept.load_adoption(editor).unwrap().unwrap().cues.windows);
    assert_eq!(
        kept.load_adoption(remember::Effort::app("org.other.App"))
            .unwrap(),
        None
    );
    let reply = navigate(&mut probe, Action::Effort(effort::Command::Other), None).await;
    assert_eq!(
        reply.line,
        "I don't have a short list open now. Say show choices."
    );
    assert!(probe.calls.is_empty(), "no effort command acts");

    // The resume stack keeps opaque numbers only, newest last, bounded.
    use crate::desktop::effort::resume::{Bookmark, Location, MAX_BOOKMARKS, Place};
    let stack: Vec<Bookmark> = (0..MAX_BOOKMARKS as u64 + 3)
        .map(|n| Bookmark {
            location: Location {
                app: editor,
                place: if n % 2 == 0 {
                    Place::Thread(n)
                } else {
                    Place::Document(n)
                },
            },
            revision: n * 10,
        })
        .collect();
    kept.save_resume_stack(&stack).unwrap();
    let back = kept.load_resume_stack().unwrap();
    assert_eq!(back.len(), MAX_BOOKMARKS);
    assert_eq!(back.last(), stack.last());
    kept.save_adoption(
        editor,
        &Adoption {
            aliases: vec![1; crate::desktop::effort::MAX_CHOICES + 1],
            ..Default::default()
        },
    )
    .unwrap_err();
    // Forgetting everything forgets these too.
    store.forget_all_desktop_memory().unwrap();
    assert_eq!(kept.load_adoption(editor).unwrap(), None);
    assert!(kept.load_resume_stack().unwrap().is_empty());
}

/// An application collision is a numbered menu bound to the worker's
/// observation; a number from it reaches that menu and nothing else.
#[tokio::test]
async fn an_application_collision_is_offered_and_chosen_by_number() {
    #[derive(Default)]
    struct Apps {
        probe: Probe,
        chosen: Vec<(ObservationId, u64)>,
    }
    #[async_trait]
    impl Controls for Apps {
        async fn reading(&mut self) -> Result<reader::Document, atspi::Failure> {
            self.probe.reading().await
        }
        async fn edit(&mut self, c: edit::Command) -> edit::Outcome {
            self.probe.edit(c).await
        }
        async fn present(
            &mut self,
            id: ObservationId,
            c: Mark,
        ) -> Result<overlay::Page, overlay::Failure> {
            self.probe.present(id, c).await
        }
        async fn observe(&mut self, n: Option<&str>) -> Result<Observation, Failure> {
            self.probe.observe(n).await
        }
        async fn perform(&mut self, id: ObservationId, n: u64, v: &str) -> Outcome {
            self.probe.perform(id, n, v).await
        }
        fn cancel(&mut self) {}
        async fn shell(&mut self, _: shell::Command) -> (shell::Outcome, Option<ObservationId>) {
            let menu: shell::AppMenu = serde_json::from_str(
                r#"{"action":"Open","choices":[
                    {"number":1,"desktop_id":"com.example.Notes","label":"Notes, Flatpak"},
                    {"number":2,"desktop_id":"org.gnome.Notes","label":"Notes, system"}]}"#,
            )
            .unwrap();
            (shell::Outcome::AppChoices(menu), Some(id()))
        }
        async fn choose_app(&mut self, id: ObservationId, number: u64) -> shell::Outcome {
            self.chosen.push((id, number));
            shell::Outcome::AppOpened {
                name: "Notes".into(),
                desktop_id: "org.gnome.Notes".into(),
                launched: true,
            }
        }
    }
    let mut apps = Apps::default();
    let reply = navigate(&mut apps, action("open notes"), None).await;
    assert!(reply.line.contains("Notes, Flatpak"), "{}", reply.line);
    let menu = reply.menu;
    assert!(matches!(menu, Some(Menu::Apps(..))));
    let reply = navigate(&mut apps, action("seven"), menu).await;
    assert_eq!(
        reply.line,
        "Say a number from the applications I just read."
    );
    assert!(apps.chosen.is_empty());
    let reply = navigate(&mut apps, action("open notes"), None).await;
    navigate(&mut apps, action("two"), reply.menu).await;
    assert_eq!(apps.chosen, [(id(), 2)]);
    assert!(
        apps.probe.calls.is_empty(),
        "no accessible control was touched"
    );
}
