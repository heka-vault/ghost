use std::{cell::RefCell, rc::Rc};

use super::*;
use ghost_desktop_platform::focus::Node;
use zeroize::Zeroizing;

struct Field {
    image: Snapshot,
    keys: Vec<String>,
    fault: &'static str,
    released: usize,
}

#[derive(Clone)]
struct Fake(Rc<RefCell<Field>>);

impl Fake {
    fn new(fault: &'static str) -> Self {
        Self(Rc::new(RefCell::new(Field {
            image: Snapshot {
                target: Target {
                    session: "session".into(),
                    window: "window".into(),
                    modal: None,
                    object: Node {
                        bus: "screen".into(),
                        path: "/field".into(),
                    },
                    role: 79,
                    multiline: false,
                },
                epoch: 1,
                text: Zeroizing::new("one day.".into()),
                caret: 8,
                selection: None,
            },
            keys: vec![],
            fault,
            released: 0,
        })))
    }

    async fn edit(&self, history: &mut History, command: Command) -> Outcome {
        let target = self.0.borrow().image.target.clone();
        run(
            history,
            &mut self.clone(),
            &mut self.clone(),
            &target,
            true,
            command,
            &CancellationToken::new(),
        )
        .await
    }

    fn send(&self, key: Option<Key>, text: &str) -> bool {
        let mut f = self.0.borrow_mut();
        f.keys.push(format!("{key:?}{text}"));
        let fault = f.fault;
        let s = &mut f.image;
        s.epoch += 1;
        let mut chars: Vec<_> = s.text.chars().collect();
        match key {
            Some(Key::Left) => s.caret -= 1,
            Some(Key::Right) => s.caret += 1,
            Some(Key::Backspace) => {
                s.caret -= 1;
                chars.remove(s.caret);
            }
            None => {
                for c in text.chars() {
                    chars.insert(s.caret, c);
                    s.caret += 1;
                }
            }
        }
        if fault == "mismatch" {
            chars.push('!');
        }
        if fault == "blur" {
            s.target.window = "other".into();
        }
        *s.text = chars.into_iter().collect();
        fault != "lost"
    }
}

impl Keyboard for Fake {
    async fn type_text(&mut self, text: &str) -> bool {
        assert!(text.chars().all(simple), "{text:?}");
        let ok = self.send(None, text);
        if self.0.borrow().fault == "stall" {
            std::future::pending().await
        } else {
            ok
        }
    }
    async fn press(&mut self, key: Key) -> bool {
        self.send(Some(key), "")
    }
    fn release_all(&mut self) {
        self.0.borrow_mut().released += 1;
    }
}

impl Evidence for Fake {
    async fn read(&mut self, _: &Target) -> Result<Snapshot, Outcome> {
        let f = self.0.borrow();
        match f.fault {
            "protected" => Err(Outcome::Blocked),
            "ocr" if !f.keys.is_empty() => Err(Outcome::Blocked),
            _ => Ok(f.image.clone()),
        }
    }
}

#[tokio::test]
async fn replacement_then_verified_inverse_preserves_original_caret() {
    for replacement in ["night", "東京🙂", "a café"] {
        let fake = Fake::new("");
        let mut history = History::default();
        let command = Command::Change {
            find: "day".into(),
            occurrence: None,
            replacement: replacement.into(),
        };
        assert_eq!(
            fake.edit(&mut history, command).await,
            Outcome::Done,
            "{replacement}"
        );
        assert_eq!(&*fake.0.borrow().image.text, &format!("one {replacement}."));
        assert_eq!(
            fake.edit(&mut history, Command::ReadBack).await,
            Outcome::ReadBack(replacement.into()),
            "{replacement}"
        );
        assert_eq!(
            fake.edit(&mut history, Command::Undo).await,
            Outcome::Undone,
            "{replacement}"
        );
        let f = fake.0.borrow();
        assert_eq!(
            (&**f.image.text, f.image.caret),
            ("one day.", 8),
            "{replacement}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn no_replay_after_uncertainty_and_no_input_without_evidence() {
    for (fault, text, expected, count) in [
        ("lost", "abc", Outcome::Uncertain, 1),
        ("stall", "abc", Outcome::Uncertain, 1),
        ("blur", "abc", Outcome::Uncertain, 1),
        ("mismatch", "abc東", Outcome::Uncertain, 1),
        ("ocr", "東a", Outcome::Uncertain, 1),
        ("protected", "abc", Outcome::Blocked, 0),
        ("lost", "東", Outcome::Uncertain, 1),
        ("", "a\n", Outcome::Blocked, 0),
        ("", "a\r", Outcome::Blocked, 0),
        ("", "a\t", Outcome::Blocked, 0),
        ("", "e\u{301}", Outcome::Blocked, 0),
    ] {
        let fake = Fake::new(fault);
        let outcome = fake
            .edit(&mut History::default(), Command::Insert(text.into()))
            .await;
        assert_eq!(outcome, expected, "{fault} {text:?}");
        let f = fake.0.borrow();
        assert_eq!((f.keys.len(), f.released), (count, 1), "{fault} {text:?}");
    }
}

#[tokio::test]
async fn stop_drops_a_pending_write_and_releases_the_seat() {
    let fake = Fake::new("stall");
    let mut keys = fake.clone();
    let mut evidence = fake.clone();
    let target = fake.0.borrow().image.target.clone();
    let mut history = History::default();
    let cancel = CancellationToken::new();
    let write = run(
        &mut history,
        &mut keys,
        &mut evidence,
        &target,
        false,
        Command::Insert("hi".into()),
        &cancel,
    );
    let stop = async {
        tokio::task::yield_now().await;
        cancel.cancel();
    };
    assert_eq!(tokio::join!(write, stop).0, Outcome::Uncertain);
    let f = fake.0.borrow();
    assert_eq!((f.keys.len(), f.released), (1, 1));
}
