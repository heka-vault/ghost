use std::collections::VecDeque;

use super::*;
use ghost_desktop_platform::focus::Node;

fn document(text: &str, caret: usize) -> Snapshot {
    Snapshot {
        target: Target {
            session: "session".into(),
            window: "/window".into(),
            modal: None,
            object: Node {
                bus: ":1.2".into(),
                path: "/editor".into(),
            },
            role: 61,
            multiline: false,
        },
        epoch: 1,
        text: Zeroizing::new(text.into()),
        caret,
        selection: None,
    }
}

#[derive(Default)]
struct Script {
    reads: VecDeque<Result<Snapshot, Outcome>>,
    writes: Vec<String>,
    lose_reply: bool,
    stall: bool,
}

impl Script {
    fn returning(states: &[Snapshot]) -> Self {
        Self {
            reads: states.iter().cloned().map(Ok).collect(),
            ..Self::default()
        }
    }
}

impl Editor for Script {
    async fn snapshot(&mut self, _: Option<&Target>) -> Result<Snapshot, Outcome> {
        if self.stall && self.reads.is_empty() {
            std::future::pending().await
        } else {
            self.reads.pop_front().unwrap_or(Err(Outcome::Blocked))
        }
    }

    async fn apply(&mut self, _: &Snapshot, step: &Step<'_>) -> bool {
        self.writes.push(match step {
            Step::Insert(at, text) => format!("insert {at} {text}"),
            Step::Delete(range) => format!("delete {range:?}"),
            Step::Caret(at) => format!("caret {at}"),
        });
        !self.lose_reply
    }
}

#[test]
fn literal_input_preserves_marks_and_command_words() {
    for (words, text) in [
        ("Write this, café 東京!", "café 東京!"),
        (
            "write Stop, send and press Enter",
            "Stop, send and press Enter",
        ),
        ("write comma", "comma"),
        ("insert comma", ","),
        ("Indent.", "    "),
        ("spell A b ç underscore 日", "Abç_日"),
    ] {
        assert_eq!(parse(words), Some(Command::Insert(text.into())), "{words}");
    }
    for words in [
        "enter",
        "press enter",
        "send",
        "stop",
        "run this",
        "read this",
    ] {
        assert_eq!(parse(words), None, "{words}");
    }
    assert_eq!(parse("write this"), Some(Command::Instructions));
    assert_eq!(parse("scratch that"), Some(Command::Undo));
    assert_eq!(parse("read it back"), Some(Command::ReadBack));
    let private = "synthetic-secret";
    assert!(!format!("{:?}", Command::Insert(private.into())).contains(private));
    assert!(!format!("{:?}", Outcome::ReadBack(private.into())).contains(private));
}

#[tokio::test]
async fn repeated_words_are_never_guessed_and_undo_uses_exact_observed_range() {
    let before = document("👋 Tuesday on TUESDAY.", 0);
    let inserted = document("👋 Tuesday on TUESDAY東京.", 0);
    let deleted = document("👋 Tuesday on 東京.", 0);
    let after = document("👋 Tuesday on 東京.", 15);
    let mut history = History::default();
    for words in [
        "change Tuesday to 東京",
        "change the third Tuesday to 東京",
        "change Tue to 東京",
    ] {
        let mut editor = Script::returning(std::slice::from_ref(&before));
        let result = history.run(&mut editor, parse(words).unwrap()).await;
        if words == "change Tuesday to 東京" {
            assert!(matches!(result, Outcome::Ambiguous(_)));
        } else {
            assert_eq!(result, Outcome::Missing, "{words}");
        }
        assert!(editor.writes.is_empty(), "{words}");
    }
    let mut editor = Script::returning(&[
        before.clone(),
        before.clone(),
        inserted,
        deleted,
        after.clone(),
        after.clone(),
        after.clone(),
        after.clone(),
        document("👋 Tuesday on 東京TUESDAY.", 15),
        document("👋 Tuesday on TUESDAY.", 13),
        before.clone(),
        before,
    ]);
    let change = parse("change the second Tuesday to 東京").unwrap();
    assert_eq!(history.run(&mut editor, change).await, Outcome::Done);
    assert_eq!(
        history.run(&mut editor, Command::ReadBack).await,
        Outcome::ReadBack("東京".into())
    );
    assert_eq!(
        history.run(&mut editor, Command::Undo).await,
        Outcome::Undone
    );
    assert_eq!(
        history.run(&mut editor, Command::Undo).await,
        Outcome::NoEdit
    );
    assert_eq!(
        editor.writes,
        [
            "insert 20 東京",
            "delete 13..20",
            "caret 15",
            "insert 15 TUESDAY",
            "delete 13..15",
            "caret 0",
        ]
    );
}

#[tokio::test]
async fn preflight_binds_window_field_generation_content_selection_and_caret() {
    let before = document("aβ", 1);
    for change in [
        "session",
        "window",
        "modal",
        "focus",
        "epoch",
        "selection",
        "caret",
        "offset",
        "suffix",
        "ime",
    ] {
        let mut next = before.clone();
        match change {
            "session" => next.target.session.push('2'),
            "window" => next.target.window.push('2'),
            "modal" => next.target.modal = Some("dialog".into()),
            "focus" => next.target.object.path.push('2'),
            "epoch" => next.epoch += 1,
            "selection" => next.selection = Some(0..1),
            "caret" => next.caret = 0,
            "offset" => next.text.insert(0, 'é'),
            "suffix" => next.text.push('!'),
            "ime" => {}
            _ => unreachable!(),
        }
        let mut editor = Script::returning(&[before.clone(), next]);
        let expected = if change == "ime" {
            editor.reads[1] = Err(Outcome::Composing);
            Outcome::Composing
        } else {
            Outcome::Changed
        };
        let mut history = History::default();
        assert_eq!(
            history.run(&mut editor, Command::Insert("xy".into())).await,
            expected,
            "{change}"
        );
        assert!(editor.writes.is_empty(), "{change}");
    }
}

#[tokio::test]
async fn uncertain_insert_never_deletes_or_retries() {
    let mut selected = document("aβc", 2);
    selected.selection = Some(1..2);
    for failure in [
        "lost reply",
        "no readback",
        "unchanged",
        "partial",
        "focus",
        "selection",
        "delete",
    ] {
        let mut editor = Script::returning(&[selected.clone(), selected.clone()]);
        let mut next = selected.clone();
        next.text = Zeroizing::new("aβ日本c".into());
        match failure {
            "lost reply" => editor.lose_reply = true,
            "no readback" | "delete" => {}
            "unchanged" => next = selected.clone(),
            "partial" => next.text = Zeroizing::new("aβ日c".into()),
            "focus" => next.target.object.path.push('2'),
            "selection" => next.selection = Some(0..2),
            _ => unreachable!(),
        }
        if failure != "no readback" {
            editor.reads.push_back(Ok(next));
        }
        let mut history = History::default();
        assert_eq!(
            history
                .run(&mut editor, Command::Insert("日本".into()))
                .await,
            Outcome::Uncertain,
            "{failure}"
        );
        assert!(history.0.is_none(), "{failure}");
        assert_eq!(
            editor.writes.len(),
            if failure == "delete" { 2 } else { 1 },
            "{failure}"
        );
        assert_eq!(editor.writes[0], "insert 2 日本", "{failure}");
    }
}

#[tokio::test]
async fn cancellation_while_verifying_insertion_stops_before_delete() {
    let mut before = document("ab", 1);
    before.selection = Some(0..1);
    let mut script = Script::returning(&[before.clone(), before]);
    script.stall = true;
    let mut history = History::default();
    let mut job = Box::pin(history.run(&mut script, Command::Insert("x".into())));
    assert!(futures::poll!(&mut job).is_pending());
    drop(job);
    assert_eq!(script.writes, ["insert 1 x"]);
    assert!(history.0.is_none());
}

#[tokio::test]
async fn undo_and_readback_reject_foreign_edits() {
    for command in [Command::Undo, Command::ReadBack] {
        let old = document("abc", 1);
        let new = document("a東京bc", 3);
        let mut script = Script::returning(&[old.clone(), old, new, document("a東京bX", 3)]);
        let mut history = History::default();
        assert_eq!(
            history
                .run(&mut script, Command::Insert("東京".into()))
                .await,
            Outcome::Done
        );
        assert_eq!(history.run(&mut script, command).await, Outcome::Changed);
        assert_eq!(script.writes, ["insert 1 東京"]);
        assert!(history.0.is_none());
    }
}

#[tokio::test]
async fn no_whole_document_replacement_or_control_characters_in_an_entry() {
    for (selection, text) in [
        (Some(0..5), "overwrite"),
        (None, "line\nbreak"),
        (None, "line\rbreak"),
        (None, "null\0"),
        (None, ""),
    ] {
        let mut field = document("draft", 5);
        field.selection = selection;
        let mut editor = Script::returning(&[field]);
        let result = History::default()
            .run(&mut editor, Command::Insert(text.into()))
            .await;
        assert_eq!(result, Outcome::Blocked, "{text:?}");
        assert!(editor.writes.is_empty(), "{text:?}");
    }
}

#[tokio::test]
async fn scratch_first_insertion_deletes_only_the_confirmed_range() {
    let blank = document("", 0);
    let inserted = document("a\u{301}🌱", 3);
    let mut script = Script::returning(&[
        blank.clone(),
        blank.clone(),
        inserted.clone(),
        inserted.clone(),
        inserted,
        blank,
    ]);
    let mut history = History::default();
    assert_eq!(
        history
            .run(&mut script, Command::Insert("a\u{301}🌱".into()))
            .await,
        Outcome::Done
    );
    assert_eq!(
        history.run(&mut script, Command::Undo).await,
        Outcome::Undone
    );
    assert_eq!(script.writes, ["insert 0 a\u{301}🌱", "delete 0..3"]);
}
