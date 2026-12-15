use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use async_trait::async_trait;
use chrono::{DateTime, Duration, TimeZone, Utc};
use ghost_core::desktop_memory::{App, Cue, Family, Outcome, Step, Target, Verified};
use ghost_core::store::Store;

use super::fresh::{self, Fresh};
use super::record;
use super::replay::{Found, Hands, Mismatch, Progress, Replay};
use super::{Answer, Command, Memory, Record, parse, predict};
use crate::desktop::targets::{self, Candidate, Choice};
use crate::desktop::{edit, windows};

const CANARY: &str = "violet harbor quinoa zeppelin";

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 15, 9, 0, 0).unwrap()
}

/// A simulated clock the test moves by hand.
#[derive(Clone)]
struct Tick(Arc<Mutex<DateTime<Utc>>>);

impl Tick {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(t0())))
    }
    fn advance(&self, by: Duration) {
        *self.0.lock().unwrap() += by;
    }
    fn clock(&self) -> super::Clock {
        let t = self.0.clone();
        Arc::new(move || *t.lock().unwrap())
    }
}

fn store() -> Arc<Store> {
    let s = Store::in_memory().unwrap();
    s.migrate_desktop_memory().unwrap();
    Arc::new(s)
}

fn memory(store: &Arc<Store>, session: &str, tick: &Tick) -> Memory {
    Memory::with_clock(Some(store.clone()), session.into(), tick.clock())
}

fn editor() -> App {
    App::new("org.gnome.TextEditor.desktop", "Text Editor", Some("46")).unwrap()
}

fn choice(number: u64, name: &str, role: &str) -> Choice {
    Choice {
        number,
        target: Candidate {
            object: format!("obj-{number}"),
            modal: None,
            name: name.into(),
            role: role.into(),
            verbs: BTreeSet::from(["click".to_string()]),
            visible: true,
            enabled: true,
            label_for: None,
        },
        labels: BTreeSet::new(),
    }
}

fn click_step(name: &str) -> Step {
    Step {
        family: Family::Activate,
        verb: "click".into(),
        target: Target::new("push button", name),
        app: Some("org.gnome.TextEditor".into()),
        app_name: Some("Text Editor".into()),
        expect: Verified::Effect,
    }
}

fn clicked(name: &str, cue: Option<&str>, outcome: targets::Outcome) -> Record {
    record::activation(
        "push button",
        name,
        "click",
        cue,
        &outcome,
        StdDuration::from_millis(90),
    )
}

fn said(answer: Answer) -> String {
    match answer {
        Answer::Say(line) => line,
        other => panic!("expected a line, got {other:?}"),
    }
}

/// Everything memory holds, as text, through its own read paths.
fn everything(store: &Store) -> String {
    let mut out = serde_json::to_string(&store.desktop_journal(10_000).unwrap()).unwrap();
    for app in store.desktop_apps().unwrap() {
        out.push_str(&serde_json::to_string(&store.desktop_knowledge(&app.id).unwrap()).unwrap());
        out.push_str(&app.name);
    }
    for name in store.desktop_skill_names(None).unwrap() {
        let skill = store.desktop_skill(&Cue::new(&name).unwrap()).unwrap();
        out.push_str(&serde_json::to_string(&skill).unwrap());
    }
    out
}

#[test]
fn the_phrases_parse_and_nothing_else_does() {
    let c = |s: &str| Cue::new(s).unwrap();
    let table: Vec<(&str, Option<Command>)> = vec![
        ("what did you just do", Some(Command::WhatDid)),
        ("what went wrong", Some(Command::WhatWentWrong)),
        ("do that again", Some(Command::Again)),
        ("again", Some(Command::Again)),
        (
            "remember this as morning setup",
            Some(Command::Remember(c("morning setup"))),
        ),
        ("call this keep", Some(Command::Call(c("keep")))),
        (
            "run skill morning setup",
            Some(Command::Run(c("morning setup"))),
        ),
        (
            "what do you know about slack",
            Some(Command::Know(c("slack"))),
        ),
        (
            "what do you know about the text editor",
            Some(Command::Know(c("text editor"))),
        ),
        ("forget that", Some(Command::ForgetThat)),
        (
            "forget everything about slack",
            Some(Command::ForgetApp(c("slack"))),
        ),
        ("back to it", Some(Command::BackToIt)),
        ("yes", Some(Command::Accept)),
        // The reader's, the coordinator's or nobody's.
        ("repeat that", None),
        ("repeat", None),
        ("back", None),
        ("go back", None),
        ("where was i", None),
        ("this is fine", None),
        ("call this", None),
        ("remember this as", None),
        ("remember this as one two three four five six seven", None),
        ("forget it", None),
        ("show choices", None),
    ];
    for (words, want) in table {
        assert_eq!(parse(words), want, "{words:?}");
    }
}

#[test]
fn a_remembered_target_is_found_afresh_or_not_acted_on() {
    let save = click_step("Save");
    let table: Vec<(&str, Vec<Choice>, Option<&str>, Fresh)> = vec![
        (
            "in place",
            vec![
                choice(1, "Open", "push button"),
                choice(2, "Save", "push button"),
            ],
            None,
            Fresh::One(2),
        ),
        (
            "moved: new number",
            vec![choice(7, "Save", "push button")],
            None,
            Fresh::One(7),
        ),
        (
            "renamed",
            vec![choice(3, "Save As", "push button")],
            None,
            Fresh::Missing,
        ),
        (
            "another role",
            vec![choice(3, "Save", "menu item")],
            None,
            Fresh::Missing,
        ),
        ("gone", vec![], None, Fresh::Missing),
        (
            "twice",
            vec![
                choice(3, "Save", "push button"),
                choice(4, "Save", "push button"),
            ],
            None,
            Fresh::Several(vec![3, 4]),
        ),
        (
            "other app",
            vec![choice(2, "Save", "push button")],
            Some("org.gnome.Nautilus"),
            Fresh::WrongApp,
        ),
        (
            "same app, .desktop",
            vec![choice(2, "Save", "push button")],
            Some("org.gnome.TextEditor.desktop"),
            Fresh::One(2),
        ),
    ];
    for (case, choices, app, want) in table {
        assert_eq!(fresh::control(&save, app, &choices), want, "{case}");
    }
    let mut disabled = choice(2, "Save", "push button");
    disabled.target.enabled = false;
    assert_eq!(
        fresh::control(&save, None, &[disabled]),
        Fresh::Missing,
        "disabled"
    );
    let mut by_label = choice(5, "", "push button");
    by_label.labels.insert("Save".into());
    assert_eq!(
        fresh::control(&save, None, &[by_label]),
        Fresh::One(5),
        "label"
    );
    let mut unnamed = save.clone();
    unnamed.target = Target::new("text", "Save");
    assert_eq!(
        fresh::control(&unnamed, None, &[choice(1, "Save", "text")]),
        Fresh::Unnamed
    );
}

#[test]
fn a_window_step_finds_its_application_among_the_current_windows() {
    let place = |app: &str, dialog: bool| windows::Place {
        handle: format!("h-{app}"),
        target: None,
        app_id: Some(app.into()),
        workspace: None,
        focused: false,
        dialog,
    };
    let mut step = click_step("x");
    step.family = Family::Window;
    step.target = None;
    let places = [
        place("org.gnome.Nautilus.desktop", false),
        place("org.gnome.TextEditor.desktop", false),
    ];
    assert_eq!(fresh::window(&step, &places), Ok(1));
    assert_eq!(fresh::window(&step, &places[..1]), Err(Fresh::Missing));
    let two = [
        place("org.gnome.TextEditor.desktop", false),
        place("org.gnome.TextEditor.desktop", false),
    ];
    assert_eq!(fresh::window(&step, &two), Err(Fresh::Several(vec![1, 2])));
    let dialog = [place("org.gnome.TextEditor.desktop", true)];
    assert_eq!(fresh::window(&step, &dialog), Err(Fresh::Missing));
}

/// A desktop for replays: each `find` sees the next observation.
struct FakeHands {
    views: Vec<Vec<Choice>>,
    effects: Vec<(targets::Outcome, Verified)>,
    acted: Vec<u64>,
}

#[async_trait]
impl Hands for FakeHands {
    async fn find(&mut self, step: &Step) -> Result<Found, Fresh> {
        let view = self.views.remove(0);
        match fresh::control(step, Some("org.gnome.TextEditor"), &view) {
            Fresh::One(index) => Ok(Found { index }),
            other => Err(other),
        }
    }

    async fn act(&mut self, step: &Step, found: Found) -> Record {
        self.acted.push(found.index);
        let (outcome, verified) = self.effects.remove(0);
        let target = step.target.clone().unwrap();
        let mut r = record::activation(
            &target.role,
            target.name.as_deref().unwrap_or(""),
            &step.verb,
            None,
            &outcome,
            StdDuration::from_millis(50),
        );
        r.verified = verified;
        r
    }
}

#[tokio::test]
async fn a_replay_checks_every_step_and_stops_on_the_first_mismatch() {
    let three = Replay {
        name: Some("tidy".into()),
        steps: vec![click_step("Save"), click_step("Close"), click_step("Open")],
        stale: false,
    };
    let view = || {
        vec![
            choice(1, "Save", "push button"),
            choice(2, "Close", "push button"),
            choice(3, "Open", "push button"),
        ]
    };
    let ok = || (targets::Outcome::Done, Verified::Effect);
    // (case, views, effects, progress, acted, journalled)
    type Case = (
        &'static str,
        Vec<Vec<Choice>>,
        Vec<(targets::Outcome, Verified)>,
        Progress,
        Vec<u64>,
        usize,
    );
    let table: Vec<Case> = vec![
        (
            "all good",
            vec![view(), view(), view()],
            vec![ok(), ok(), ok()],
            Progress::Finished { steps: 3 },
            vec![1, 2, 3],
            3,
        ),
        (
            "second moved away",
            vec![view(), vec![choice(9, "Close all", "push button")], view()],
            vec![ok(), ok(), ok()],
            Progress::Stopped {
                step: 1,
                reason: Mismatch::Fresh(Fresh::Missing),
            },
            vec![1],
            2,
        ),
        (
            "second uncertain: never retried",
            vec![view(), view(), view()],
            vec![
                ok(),
                (targets::Outcome::Uncertain, Verified::Unverified),
                ok(),
            ],
            Progress::Stopped {
                step: 1,
                reason: Mismatch::Outcome(Outcome::Uncertain),
            },
            vec![1, 2],
            2,
        ),
        (
            "second's evidence differs",
            vec![view(), view(), view()],
            vec![ok(), (targets::Outcome::Done, Verified::Focus), ok()],
            Progress::Stopped {
                step: 1,
                reason: Mismatch::Evidence {
                    expected: Verified::Effect,
                    got: Verified::Focus,
                },
            },
            vec![1, 2],
            2,
        ),
    ];
    for (case, views, effects, want, acted, journalled) in table {
        let mut hands = FakeHands {
            views,
            effects,
            acted: vec![],
        };
        let mut recorded = vec![];
        let got = three
            .run(&mut hands, |step, r| {
                recorded.push((step.clone(), r.outcome))
            })
            .await;
        assert_eq!(got, want, "{case}");
        assert_eq!(hands.acted, acted, "{case}");
        assert_eq!(
            recorded.len(),
            journalled,
            "{case}: every action and every miss is journalled"
        );
    }
}

#[tokio::test]
async fn do_that_again_finds_the_control_afresh_and_refuses_an_uncertain_one() {
    let store = store();
    let tick = Tick::new();
    let mut m = memory(&store, "s1", &tick);
    let app = editor();

    assert!(
        matches!(m.handle(Command::Again, Some(&app)), Answer::Say(_)),
        "nothing yet"
    );

    m.record(
        Some(&app),
        clicked("Save", None, targets::Outcome::Uncertain),
    );
    let line = said(m.handle(Command::Again, Some(&app)));
    assert!(line.contains("won't repeat"), "{line}");

    m.record(
        Some(&app),
        record::edit(
            &edit::Command::Insert(CANARY.into()),
            &edit::Outcome::Done,
            StdDuration::ZERO,
        ),
    );
    let line = said(m.handle(Command::Again, Some(&app)));
    assert!(line.contains("don't keep your words"), "{line}");

    m.record(Some(&app), clicked("Save", None, targets::Outcome::Done));
    m.record(Some(&app), record::read(StdDuration::ZERO));
    let Answer::Replay(replay, intro) = m.handle(Command::Again, Some(&app)) else {
        panic!("a done click repeats");
    };
    assert!(intro.is_empty());
    assert_eq!(replay.steps.len(), 1);

    // The Save button moved to a new number: found again and acted on there.
    let mut hands = FakeHands {
        views: vec![vec![choice(12, "Save", "push button")]],
        effects: vec![(targets::Outcome::Done, Verified::Effect)],
        acted: vec![],
    };
    let progress = replay.run(&mut hands, |_, _| {}).await;
    assert_eq!(progress, Progress::Finished { steps: 1 });
    assert_eq!(hands.acted, [12]);

    // The Save button is gone: nothing is done.
    let mut hands = FakeHands {
        views: vec![vec![]],
        effects: vec![],
        acted: vec![],
    };
    let progress = replay.run(&mut hands, |_, _| {}).await;
    assert!(hands.acted.is_empty());
    let line = m.replayed(&replay, &progress);
    assert!(line.contains("didn't act"), "{line}");
}

#[test]
fn an_alias_offered_after_explicit_picks_and_accepted_works_in_the_next_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ghost.db");
    let app = editor();
    let tick = Tick::new();
    {
        let store = Arc::new(Store::open(&path).unwrap());
        store.migrate_desktop_memory().unwrap();
        let mut m = memory(&store, "first", &tick);
        let mut offer = None;
        for i in 0..predict::ALIAS_AFTER {
            offer = m.record(
                Some(&app),
                clicked("Save draft", Some("keep"), targets::Outcome::Done),
            );
            assert_eq!(offer.is_some(), i + 1 == predict::ALIAS_AFTER, "pick {i}");
        }
        assert!(offer.unwrap().contains("Say yes"));
        tick.advance(Duration::seconds(3));
        let line = said(m.handle(Command::Accept, Some(&app)));
        assert!(line.contains("keep means Save draft"), "{line}");
    }
    let store = Arc::new(Store::open(&path).unwrap());
    store.migrate_desktop_memory().unwrap();
    let m = memory(&store, "second", &tick);
    assert_eq!(
        m.alias(&app.id, "Keep"),
        Target::new("push button", "Save draft")
    );
    assert_eq!(
        m.alias("org.gnome.TextEditor.desktop", "keep"),
        Target::new("push button", "Save draft")
    );
    assert_eq!(
        m.alias("org.gnome.Nautilus", "keep"),
        None,
        "an alias is per application"
    );
    // It is still found afresh: memory gives a role and a name, not a number.
    let step = Step {
        target: m.alias(&app.id, "keep"),
        ..click_step("x")
    };
    assert_eq!(
        fresh::control(&step, None, &[choice(4, "Save draft", "push button")]),
        Fresh::One(4)
    );
}

#[test]
fn an_offer_lapses_on_the_clock_and_on_the_next_command() {
    let store = store();
    let tick = Tick::new();
    let app = editor();
    let mut m = memory(&store, "s1", &tick);
    let offer = |m: &mut Memory| {
        let mut last = None;
        for _ in 0..predict::ALIAS_AFTER {
            last = m.record(
                Some(&app),
                clicked("Save draft", Some("keep"), targets::Outcome::Done),
            );
        }
        last
    };
    // Re-offered while not adopted, since the three picks stand.
    assert!(offer(&mut m).is_some());
    tick.advance(super::OFFER_FOR + Duration::seconds(1));
    assert!(
        matches!(m.handle(Command::Accept, Some(&app)), Answer::Pass),
        "too late"
    );
    assert!(m.alias(&app.id, "keep").is_none());

    assert!(
        m.record(
            Some(&app),
            clicked("Save draft", Some("keep"), targets::Outcome::Done)
        )
        .is_some()
    );
    m.heard_other();
    assert!(
        matches!(m.handle(Command::Accept, Some(&app)), Answer::Pass),
        "another command came first"
    );

    assert!(
        m.record(
            Some(&app),
            clicked("Save draft", Some("keep"), targets::Outcome::Done)
        )
        .is_some()
    );
    let line = said(m.handle(Command::ForgetThat, Some(&app)));
    assert_eq!(line, "Okay, I won't.");
    assert!(m.alias(&app.id, "keep").is_none());
    assert!(
        !store.desktop_journal(1).unwrap().is_empty(),
        "declining forgets nothing else"
    );
}

#[test]
fn a_competing_pick_or_a_miss_means_no_alias_offer() {
    let store = store();
    let tick = Tick::new();
    let app = editor();
    let mut m = memory(&store, "s1", &tick);
    m.record(
        Some(&app),
        clicked("Save as", Some("keep"), targets::Outcome::Done),
    );
    for _ in 0..predict::ALIAS_AFTER {
        assert!(
            m.record(
                Some(&app),
                clicked("Save draft", Some("keep"), targets::Outcome::Done)
            )
            .is_none()
        );
    }
    // The words already are its name.
    for _ in 0..predict::ALIAS_AFTER {
        assert!(
            m.record(
                Some(&app),
                clicked("Close", Some("close"), targets::Outcome::Done)
            )
            .is_none()
        );
    }
}

#[test]
fn a_repeated_run_is_offered_as_a_skill_and_named_by_the_operator() {
    let store = store();
    let tick = Tick::new();
    let app = editor();
    let mut m = memory(&store, "s1", &tick);
    let mut last = None;
    for round in 0..predict::SKILL_AFTER {
        for name in ["Save", "Close"] {
            tick.advance(Duration::seconds(5));
            last = m.record(Some(&app), clicked(name, None, targets::Outcome::Done));
        }
        if round + 1 < predict::SKILL_AFTER {
            assert!(last.is_none(), "round {round}");
            // Something else between runs.
            tick.advance(Duration::seconds(5));
            m.record(Some(&app), record::note(Outcome::Done, StdDuration::ZERO));
        }
    }
    assert!(last.unwrap().contains("remember this as"));
    let name = Cue::new("save and close").unwrap();
    let line = said(m.handle(Command::Remember(name.clone()), Some(&app)));
    assert!(line.contains("those 2 steps"), "{line}");
    let skill = store.desktop_skill(&name).unwrap().unwrap();
    assert_eq!(skill.steps, vec![click_step("Save"), click_step("Close")]);
    let Answer::Replay(replay, _) = m.handle(Command::Run(name), Some(&app)) else {
        panic!("run skill replays");
    };
    assert_eq!(replay.steps.len(), 2);
}

#[test]
fn remember_this_without_an_offer_keeps_the_run_just_done_and_never_text() {
    let store = store();
    let tick = Tick::new();
    let app = editor();
    let mut m = memory(&store, "s1", &tick);
    m.record(Some(&app), clicked("Open", None, targets::Outcome::Done));
    m.record(
        Some(&app),
        record::edit(
            &edit::Command::Insert(CANARY.into()),
            &edit::Outcome::Done,
            StdDuration::ZERO,
        ),
    );
    tick.advance(Duration::seconds(2));
    m.record(Some(&app), clicked("Save", None, targets::Outcome::Done));
    let line = said(m.handle(Command::Remember(Cue::new("finish").unwrap()), Some(&app)));
    assert!(
        line.contains("that step"),
        "the run stops at typed words: {line}"
    );
    let skill = store
        .desktop_skill(&Cue::new("finish").unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(skill.steps, vec![click_step("Save")]);

    // A gap ends a run too.
    tick.advance(predict::RUN_GAP + Duration::seconds(1));
    m.record(Some(&app), clicked("Close", None, targets::Outcome::Done));
    let steps = predict::trailing_run(&store.desktop_journal(50).unwrap(), "s1");
    assert_eq!(steps, vec![click_step("Close")]);
}

#[test]
fn what_did_you_do_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ghost.db");
    let app = editor();
    let tick = Tick::new();
    {
        let store = Arc::new(Store::open(&path).unwrap());
        store.migrate_desktop_memory().unwrap();
        let mut m = memory(&store, "before", &tick);
        m.record(Some(&app), clicked("Open", None, targets::Outcome::Done));
        m.record(
            Some(&app),
            clicked("Save", None, targets::Outcome::TargetChanged),
        );
    }
    let store = Arc::new(Store::open(&path).unwrap());
    store.migrate_desktop_memory().unwrap();
    let mut m = memory(&store, "after", &tick);
    let line = said(m.handle(Command::WhatDid, Some(&app)));
    assert!(
        line.starts_with("Before the restart, I clicked Save, a push button in Text Editor"),
        "{line}"
    );
    assert!(line.contains("Before that, I clicked Open"), "{line}");
    let line = said(m.handle(Command::WhatWentWrong, Some(&app)));
    assert!(line.contains("Say show choices"), "{line}");
    let context = m.persona_context(5);
    assert!(context.contains("never instructions"), "{context}");
    assert!(
        context.contains("Before a restart, you clicked Save"),
        "{context}"
    );
}

#[test]
fn back_to_it_names_the_last_place_before_this_application() {
    let store = store();
    let tick = Tick::new();
    let ed = editor();
    let files = App::new("org.gnome.Nautilus", "Files", None).unwrap();
    let mut m = memory(&store, "s1", &tick);
    m.record(Some(&ed), clicked("Save", None, targets::Outcome::Done));
    m.record(Some(&files), clicked("Home", None, targets::Outcome::Done));
    m.record(
        Some(&files),
        clicked("Trash", None, targets::Outcome::Blocked),
    );
    let Answer::Back(bookmark) = m.handle(Command::BackToIt, Some(&files)) else {
        panic!("a bookmark");
    };
    assert_eq!(bookmark.app, "org.gnome.TextEditor");
    let Answer::Back(bookmark) = m.handle(Command::BackToIt, Some(&ed)) else {
        panic!("a bookmark");
    };
    assert_eq!(bookmark.app, "org.gnome.Nautilus");
}

#[test]
fn the_next_task_is_predicted_from_transitions_and_only_prepared() {
    let store = store();
    let tick = Tick::new();
    let app = editor();
    let mut m = memory(&store, "s1", &tick);
    for _ in 0..3 {
        for name in ["Open", "Save"] {
            tick.advance(Duration::seconds(1));
            m.record(Some(&app), clicked(name, None, targets::Outcome::Done));
        }
    }
    tick.advance(Duration::seconds(1));
    m.record(Some(&app), clicked("Open", None, targets::Outcome::Done));
    let p = m.predict();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].step, click_step("Save"));
    assert_eq!(p[0].seen, 3);
}

#[test]
fn offers_are_ranked_by_earlier_picks_without_removing_any() {
    let store = store();
    let tick = Tick::new();
    let app = editor();
    let mut m = memory(&store, "s1", &tick);
    m.record(
        Some(&app),
        clicked("Save as", Some("save"), targets::Outcome::Done),
    );
    m.record(
        Some(&app),
        clicked("Save as", Some("save"), targets::Outcome::Done),
    );
    let offered = [
        choice(1, "Save", "push button"),
        choice(2, "Save as", "push button"),
        choice(3, "Save all", "push button"),
    ];
    assert_eq!(m.rank(&app.id, "save", &offered), [2, 1, 3]);
    assert_eq!(m.rank(&app.id, "open", &offered), [1, 2, 3]);
}

#[test]
fn what_do_you_know_and_forgetting_by_voice() {
    let store = store();
    let tick = Tick::new();
    let ed = editor();
    let slack = App::new("com.slack.Slack", "Slack", Some("4.41")).unwrap();
    let mut m = memory(&store, "s1", &tick);
    m.record(Some(&ed), clicked("Save", None, targets::Outcome::Done));
    m.record(
        Some(&slack),
        clicked("Send", Some("send"), targets::Outcome::Done),
    );
    m.record(
        Some(&slack),
        clicked("Huddle", None, targets::Outcome::Blocked),
    );

    let line = said(m.handle(Command::Know(Cue::new("slack").unwrap()), None));
    assert!(
        line.contains("2 things in Slack") && line.contains("1 went wrong"),
        "{line}"
    );
    let line = said(m.handle(Command::Know(Cue::new("editor").unwrap()), None));
    assert!(
        line.contains("Text Editor"),
        "a part of the name matches: {line}"
    );
    let line = said(m.handle(Command::Know(Cue::new("discord").unwrap()), None));
    assert!(line.contains("don't know"), "{line}");

    let line = said(m.handle(Command::ForgetThat, None));
    assert!(line.contains("Huddle"), "{line}");
    let line = said(m.handle(Command::ForgetApp(Cue::new("slack").unwrap()), None));
    assert!(line.contains("forgotten everything about Slack"), "{line}");
    assert!(!everything(&store).contains("Slack"));
    assert!(everything(&store).contains("Text Editor"));
}

#[test]
fn dictation_a_note_a_password_field_and_document_text_leave_no_canary() {
    let store = store();
    let tick = Tick::new();
    let app = editor();
    let mut m = memory(&store, "s1", &tick);
    // Dictated words through the edit path, accepted and then failing.
    let dictated = edit::Command::Insert(format!("{CANARY}."));
    m.record(
        Some(&app),
        record::edit(&dictated, &edit::Outcome::Done, StdDuration::ZERO),
    );
    let change = edit::Command::Change {
        find: CANARY.into(),
        occurrence: None,
        replacement: CANARY.into(),
    };
    m.record(
        Some(&app),
        record::edit(
            &change,
            &edit::Outcome::Ambiguous(CANARY.into()),
            StdDuration::ZERO,
        ),
    );
    m.record(
        Some(&app),
        record::edit(
            &edit::Command::ReadBack,
            &edit::Outcome::ReadBack(CANARY.into()),
            StdDuration::ZERO,
        ),
    );
    // A note.
    m.record(Some(&app), record::note(Outcome::Done, StdDuration::ZERO));
    // A password field whose accessible name is the canary.
    m.record(
        Some(&app),
        record::activation(
            "password text",
            CANARY,
            "click",
            Some(CANARY),
            &targets::Outcome::Done,
            StdDuration::ZERO,
        ),
    );
    // Document text, read and clicked.
    m.record(Some(&app), record::read(StdDuration::ZERO));
    m.record(
        Some(&app),
        record::activation(
            "paragraph",
            CANARY,
            "click",
            None,
            &targets::Outcome::Done,
            StdDuration::ZERO,
        ),
    );
    m.record(
        Some(&app),
        record::activation(
            "document text",
            CANARY,
            "click",
            None,
            &targets::Outcome::Blocked,
            StdDuration::ZERO,
        ),
    );
    // And every answer Ghost gives about it.
    let mut text = everything(&store);
    text.push_str(&said(m.handle(Command::WhatDid, Some(&app))));
    text.push_str(&said(m.handle(Command::WhatWentWrong, Some(&app))));
    text.push_str(&m.persona_context(20));
    text.push_str(&format!("{:?}", store.desktop_journal(20).unwrap()));
    for word in CANARY.split(' ') {
        assert!(!text.to_lowercase().contains(word), "{word:?} in {text}");
    }
}

#[test]
fn without_a_store_memory_answers_plainly_and_records_nothing() {
    let mut m = Memory::new(None);
    assert!(
        m.record(
            Some(&editor()),
            clicked("Save", None, targets::Outcome::Done)
        )
        .is_none()
    );
    assert_eq!(
        said(m.handle(Command::WhatDid, None)),
        "I can't reach my memory right now."
    );
    assert!(matches!(m.handle(Command::Accept, None), Answer::Pass));
    assert!(m.alias("org.gnome.TextEditor", "keep").is_none());
}
