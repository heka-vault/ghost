//! No spoken request ends in silence: the listen loop with a fixture Jev and
//! seat, from the words heard to what is drawn.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::tests::{Judge, Seat, heard};
use super::{Desk, Mode, listen};
use crate::daemon::Daemon;
use crate::desktop::coordinator::{Controls, Feedback};
use crate::desktop::world::{self, DrawnKind};

#[derive(Default)]
struct Voice;
#[async_trait]
impl Feedback for Voice {
    async fn say(&mut self, _: &str, _: &Daemon, _: &CancellationToken) -> bool {
        true
    }
    async fn read(
        &mut self,
        _: crate::desktop::reader::Command,
        _: &mut dyn Controls,
        _: &Daemon,
        _: &CancellationToken,
    ) {
    }
}

/// One desk session over `said`, two seconds apart. Returns the seat: what
/// it drew and pressed.
async fn session(said: &[&str], desktop: world::Desktop) -> (Seat, tempfile::TempDir) {
    let (seat, _, tmp) = with_mark(said, desktop).await;
    (seat, tmp)
}

/// [`session`], with the drawn state's history.
async fn with_mark(
    said: &[&str],
    desktop: world::Desktop,
) -> (Seat, Arc<crate::desktop::state::Mark>, tempfile::TempDir) {
    let timed: Vec<(u64, &str)> = said.iter().map(|w| (2000, *w)).collect();
    with_gaps(&timed, desktop).await
}

/// [`with_mark`], each utterance after its own gap in milliseconds.
async fn with_gaps(
    said: &[(u64, &str)],
    desktop: world::Desktop,
) -> (Seat, Arc<crate::desktop::state::Mark>, tempfile::TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    let d = crate::daemon::tests::daemon(&tmp.path().join("ghost"));
    let mut seat = Seat::default();
    seat.label = "Review".into();
    seat.desktop = Some(Arc::new(desktop));
    let mut desk = Desk::new(Some(Arc::new(Judge(Some(("ordinary", 0.99))))));
    desk.warmed = true;
    let mark = Arc::new(crate::desktop::state::Mark::at(Some(
        tmp.path().join("run").join("ghost-desktop").join("state"),
    )));
    desk.state = mark.clone();
    let records = super::tests::record_requests(&mut desk, tmp.path());
    let (tx, mut rx) = mpsc::channel(1);
    let mut mode = Mode::Navigation;
    let mut voice = Voice;
    let words: Vec<(u64, String)> = said.iter().map(|(g, s)| (*g, (*s).to_owned())).collect();
    let script = async move {
        for (gap, w) in words {
            tokio::time::sleep(Duration::from_millis(gap)).await;
            tx.send(heard(&w)).await.unwrap();
        }
    };
    tokio::join!(
        listen(
            &d, &mut mode, &mut seat, &mut voice, &mut rx, None, &mut desk
        ),
        script
    );
    RECORDS.with(|r| *r.borrow_mut() = records());
    (seat, mark, tmp)
}

thread_local! {
    /// The trial trace's records of the last session on this thread.
    static RECORDS: std::cell::RefCell<Vec<serde_json::Value>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn records() -> Vec<serde_json::Value> {
    RECORDS.with(|r| r.borrow().clone())
}

const ELEPHANT: &str = "Ghost, make the purple elephant dance on the ceiling.";
const NOTE: &str = "Heard: \u{201c}make the purple elephant dance on the ceiling\u{201d}. I don't know how to do that.";

/// The held-out gap: a request no reading of which leads anywhere draws the
/// words heard and says so, then the next request is taken at once.
#[tokio::test(start_paused = true)]
async fn a_request_ghost_did_not_understand_draws_the_words_it_heard() {
    let (seat, _tmp) = session(
        &[ELEPHANT, "Click Review.", "Exit desktop mode."],
        world::Desktop::default(),
    )
    .await;
    let notes: Vec<&str> = seat
        .drawn
        .iter()
        .filter(|(k, _)| *k == DrawnKind::Note)
        .map(|(_, t)| t.as_str())
        .collect();
    assert_eq!(notes, [NOTE], "{:?}", seat.drawn);
    assert_eq!(
        seat.presses.lock().unwrap().len(),
        1,
        "the next request ran: {:?}",
        seat.drawn
    );
    // The trial trace tells the drawn note apart: not silence, not a
    // refusal, and `show --failed` lists it (its stage is not "none").
    let records = records();
    assert_eq!(
        super::tests::verdict(&records[0]),
        ("understood", "did not understand"),
        "{}",
        records[0]
    );
    assert_eq!(records[0]["shown"]["line"], NOTE, "{}", records[0]);
    assert_eq!(
        super::tests::verdict(&records[1]).1,
        "worked",
        "{}",
        records[1]
    );
}

/// The name on its own gets an answer that Ghost is listening.
#[tokio::test(start_paused = true)]
async fn the_name_on_its_own_is_answered() {
    let (seat, _tmp) = session(&["Ghost?", "Exit desktop mode."], world::Desktop::default()).await;
    let texts: Vec<&str> = seat.drawn.iter().map(|(_, t)| t.as_str()).collect();
    assert!(texts.contains(&super::queue::LISTENING), "{texts:?}");
}

/// While a protected field has the keyboard the note says Ghost did not
/// understand, without the words.
#[tokio::test(start_paused = true)]
async fn the_heard_words_are_not_drawn_over_a_protected_field() {
    let desktop = world::Desktop {
        field: Some(world::FocusedField {
            surface: 9,
            window: Some(1),
            protected: true,
            nonempty: None,
        }),
        ..Default::default()
    };
    let (seat, _tmp) = session(&[ELEPHANT, "Exit desktop mode."], desktop).await;
    let texts: Vec<&str> = seat
        .drawn
        .iter()
        .filter(|(k, _)| *k == DrawnKind::Note)
        .map(|(_, t)| t.as_str())
        .collect();
    assert_eq!(
        texts,
        ["I didn't understand that. I don't know how to do that."],
        "{texts:?}"
    );
    assert!(!texts.iter().any(|t| t.contains("elephant")));
}

const CANARY: &str = "zebracanary9K31";

fn holding(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            holding(&p, out);
        } else if std::fs::read(&p)
            .is_ok_and(|b| b.windows(CANARY.len()).any(|w| w == CANARY.as_bytes()))
        {
            out.push(p);
        }
    }
}

/// The pause that voice can undo: "stop listening" holds; talk while paused,
/// the name inside it included, is dropped and kept nowhere; "Ghost, I'm back"
/// resumes and is itself dropped; the next request runs. The mark follows.
#[tokio::test(start_paused = true)]
async fn a_pause_holds_until_the_person_comes_back_and_keeps_nothing_heard() {
    use crate::desktop::state::State;
    let talk = format!("Tell {CANARY} I'm back in five minutes.");
    let name = format!("Ghost, read me the {CANARY} letter.");
    let story = format!("Ghost stories about {CANARY} are the best.");
    let (seat, mark, tmp) = with_mark(
        &[
            "Stop listening.",
            &talk,
            &name,
            &story,
            "Ghost, I'm back.",
            "Click Review.",
            "Exit desktop mode.",
        ],
        world::Desktop::default(),
    )
    .await;
    let mut found = Vec::new();
    holding(tmp.path(), &mut found);
    assert!(
        found.is_empty(),
        "words heard while paused were kept: {found:?}"
    );
    let drawn: Vec<&str> = seat.drawn.iter().map(|(_, t)| t.as_str()).collect();
    assert!(drawn.contains(&super::PAUSED), "{drawn:?}");
    assert!(drawn.contains(&super::RESUMED), "{drawn:?}");
    assert!(!drawn.iter().any(|t| t.contains(CANARY)), "{drawn:?}");
    // The trial trace kept the pause and the request after it, nothing heard
    // while paused (the canary scan above covers its folder too).
    let heard: Vec<String> = records()
        .iter()
        .map(|r| r["heard"]["words"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(heard, ["Stop listening.", "Click Review."]);
    assert_eq!(
        seat.presses.lock().unwrap().len(),
        1,
        "the request after resume ran"
    );
    assert_eq!(
        seat.cancels, 0,
        "nothing was in flight: the compositor's Stop would wipe the receipt"
    );
    let shown = mark.shown.lock().unwrap().clone();
    assert_eq!(
        shown,
        [
            State::Starting,
            State::Listening,
            State::Working,
            State::Paused,
            State::Listening,
            State::Working,
            State::Listening,
            State::Working,
            State::Away,
        ],
        "{shown:?}"
    );
}

/// Turning the microphone off is its own request: capture is released and
/// the mark says so.
#[tokio::test(start_paused = true)]
async fn turning_the_microphone_off_is_not_the_pause() {
    use crate::desktop::state::State;
    let (seat, mark, _tmp) =
        with_mark(&["Turn the microphone off."], world::Desktop::default()).await;
    assert_eq!(mark.current(), Some(State::MicOff));
    let notes: Vec<&str> = seat
        .drawn
        .iter()
        .filter(|(k, _)| *k == DrawnKind::Note)
        .map(|(_, t)| t.as_str())
        .collect();
    assert_eq!(notes, [super::MIC_OFF], "{notes:?}");
}

/// The recogniser splits "Ghost, read me the letter" after the name. A bare
/// name followed at once by more speech is not a resume; the name followed by
/// silence is.
#[tokio::test(start_paused = true)]
async fn a_bare_name_resumes_only_when_silence_follows_it() {
    use crate::desktop::state::State;
    let (seat, mark, _tmp) = with_gaps(
        &[
            (2000, "Stop listening."),
            (2000, "Ghost,"),
            (300, "read me the letter about the budget."),
            (2000, "Click Review."),
            (2000, "Ghost."),
            (2000, "Click Review."),
            (2000, "Exit desktop mode."),
        ],
        world::Desktop::default(),
    )
    .await;
    assert_eq!(
        seat.presses.lock().unwrap().len(),
        1,
        "only the click after the deliberate name ran"
    );
    let shown = mark.shown.lock().unwrap().clone();
    let paused = shown.iter().position(|s| *s == State::Paused).unwrap();
    let back = shown.iter().rposition(|s| *s == State::Paused).unwrap();
    assert_eq!(paused, back, "one pause: {shown:?}");
    assert_eq!(shown[paused + 1], State::Listening, "{shown:?}");
}
