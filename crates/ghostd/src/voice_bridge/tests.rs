//! The bridge over fakes: a mouth that records what it would say, a desk whose floor the test
//! sets, and either a scripted router or the real one over a `t3` that must never run. Every
//! word here is synthetic; no audio, microphone, clipboard or T3 Code is touched.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::*;
use crate::commands::{AskAnswer, AskError, Kind, Outcome, Router, RouterConfig, Speech};
use crate::mcp::voice_channel::{Ask, AskOutcome, ChannelId, SayOutcome, VoiceError};
use crate::t3::{CliConfig, CliOutput, CliRequest, LinkStore, T3Cli, T3Error, T3Transport};

// --- fakes -----------------------------------------------------------------------------------

/// Records each line once it has played whole; a line takes `per_line` and stops on cancel.
struct FakeMouth {
    per_line: Duration,
    started: Mutex<Vec<String>>,
    said: Mutex<Vec<String>>,
    unavailable: bool,
}

impl FakeMouth {
    fn new(per_line: Duration) -> Arc<Self> {
        Arc::new(Self {
            per_line,
            started: Mutex::default(),
            said: Mutex::default(),
            unavailable: false,
        })
    }

    fn said(&self) -> Vec<String> {
        self.said.lock().unwrap().clone()
    }

    fn started(&self) -> Vec<String> {
        self.started.lock().unwrap().clone()
    }
}

#[async_trait]
impl Mouth for FakeMouth {
    async fn speak(&self, block: &Block, cancel: &CancellationToken) -> Result<Spoke, MouthError> {
        if self.unavailable {
            return Err(MouthError::Unavailable);
        }
        for line in &block.lines {
            if cancel.is_cancelled() {
                return Ok(Spoke::Cut);
            }
            self.started.lock().unwrap().push(line.text.clone());
            tokio::select! {
                _ = tokio::time::sleep(self.per_line) => {}
                _ = cancel.cancelled() => return Ok(Spoke::Cut),
            }
            self.said.lock().unwrap().push(line.text.clone());
        }
        Ok(Spoke::Whole)
    }
}

struct FakeDesk {
    floor: Mutex<Floor>,
    stopped_listening: AtomicUsize,
}

impl FakeDesk {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            floor: Mutex::new(Floor::Free),
            stopped_listening: AtomicUsize::new(0),
        })
    }

    fn set(&self, floor: Floor) {
        *self.floor.lock().unwrap() = floor;
    }
}

impl Desk for FakeDesk {
    fn floor(&self) -> Floor {
        *self.floor.lock().unwrap()
    }

    fn stop_listening(&self) -> bool {
        self.stopped_listening.fetch_add(1, Ordering::SeqCst);
        true
    }
}

/// A router that answers every command with the next scripted outcome and records the words.
#[derive(Default)]
struct Scripted {
    heard: Mutex<Vec<String>>,
    replies: Mutex<std::collections::VecDeque<Outcome>>,
    /// How long each `hear` takes (a slow thread).
    takes: Duration,
}

impl Scripted {
    fn with(replies: Vec<Outcome>) -> Arc<Self> {
        Arc::new(Self {
            replies: Mutex::new(replies.into()),
            ..Self::default()
        })
    }

    fn heard(&self) -> Vec<String> {
        self.heard.lock().unwrap().clone()
    }
}

#[async_trait]
impl Commands for Scripted {
    async fn hear(&self, words: &str, _cancel: &CancellationToken) -> Outcome {
        self.heard.lock().unwrap().push(words.to_string());
        tokio::time::sleep(self.takes).await;
        self.replies.lock().unwrap().pop_front().unwrap_or(Outcome {
            kind: Kind::Info,
            say: vec![],
        })
    }

    fn ask(
        &self,
        _: &str,
        _: &[String],
    ) -> Result<(Outcome, oneshot::Receiver<AskAnswer>), AskError> {
        Err(AskError::Busy)
    }

    fn withdraw_closed(&self) -> Option<Outcome> {
        None
    }
}

/// The `t3` program, which a harness question and its answer must never run.
#[derive(Default)]
struct NoT3(AtomicUsize);

#[async_trait]
impl T3Cli for NoT3 {
    async fn run(&self, _: &CliConfig, _: CliRequest) -> Result<CliOutput, T3Error> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(CliOutput {
            exit_code: Some(1),
            stdout: Vec::new(),
            stderr: b"not in this test".to_vec(),
        })
    }
}

fn real_router(dir: &tempfile::TempDir) -> (Arc<Router>, Arc<NoT3>) {
    let cli = Arc::new(NoT3::default());
    let transport = T3Transport::with_cli(
        CliConfig::default(),
        LinkStore::in_dir(dir.path()),
        cli.clone(),
    );
    (
        Arc::new(Router::new(transport, RouterConfig::default())),
        cli,
    )
}

fn config() -> BridgeConfig {
    BridgeConfig {
        echo_grace: Duration::from_millis(500),
        dedup_for: Duration::from_secs(60),
        defer_for: Duration::from_secs(600),
        poll: Duration::from_millis(10),
    }
}

fn bridge(commands: Arc<dyn Commands>, mouth: Arc<FakeMouth>, desk: Arc<FakeDesk>) -> Arc<Bridge> {
    Bridge::new(commands, mouth, desk, config(), CancellationToken::new())
}

fn reply(text: &str) -> Outcome {
    Outcome {
        kind: Kind::Replied,
        say: vec![Speech::thread(text)],
    }
}

fn ask_of(channel: &str, request: u64, question: &str, choices: &[&str]) -> Ask {
    Ask {
        channel: ChannelId(channel.into()),
        request,
        question: Zeroizing::new(question.into()),
        choices: choices
            .iter()
            .map(|c| Zeroizing::new(c.to_string()))
            .collect(),
    }
}

/// Lets spawned tasks run and paused time move on.
async fn settle(for_: Duration) {
    tokio::time::sleep(for_).await;
}

async fn until(what: impl Fn() -> bool) {
    for _ in 0..10_000 {
        if what() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("never happened");
}

// --- spoken commands ----------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_spoken_command_reaches_the_router_once_and_its_reply_is_spoken() {
    let (mouth, desk) = (FakeMouth::new(Duration::from_millis(100)), FakeDesk::new());
    let cmds = Scripted::with(vec![reply("The tests passed.")]);
    let b = bridge(cmds.clone(), mouth.clone(), desk);
    assert_eq!(b.heard("run the tests"), Heard::Sent);
    until(|| mouth.said().len() == 1).await;
    assert_eq!(cmds.heard(), ["run the tests"]);
    assert_eq!(mouth.said(), ["The tests passed."]);
    settle(Duration::from_secs(5)).await;
    assert_eq!(cmds.heard().len(), 1, "never sent again");
}

#[tokio::test(start_paused = true)]
async fn a_slow_thread_does_not_hold_the_caller() {
    let (mouth, desk) = (FakeMouth::new(Duration::from_millis(10)), FakeDesk::new());
    let cmds = Arc::new(Scripted {
        replies: Mutex::new(vec![reply("Done.")].into()),
        takes: Duration::from_secs(300),
        ..Scripted::default()
    });
    let b = bridge(cmds.clone(), mouth.clone(), desk);
    // `heard` returns at once while the thread works.
    assert_eq!(b.heard("refactor the parser"), Heard::Sent);
    assert!(mouth.said().is_empty());
    settle(Duration::from_secs(300)).await;
    until(|| mouth.said() == ["Done."]).await;
}

#[tokio::test(start_paused = true)]
async fn ghosts_own_controls_are_never_sent() {
    let (mouth, desk) = (FakeMouth::new(Duration::from_millis(10)), FakeDesk::new());
    let cmds = Scripted::with(vec![]);
    let b = bridge(cmds.clone(), mouth.clone(), desk.clone());
    assert_eq!(b.heard("stop talking"), Heard::Control(Local::StopSpeaking));
    assert_eq!(
        b.heard("stop listening"),
        Heard::Control(Local::StopListening)
    );
    until(|| mouth.said() == [STOPPED_LINE]).await;
    assert_eq!(desk.stopped_listening.load(Ordering::SeqCst), 1);
    assert!(cmds.heard().is_empty());
}

#[tokio::test(start_paused = true)]
async fn only_the_name_is_answered_and_not_sent() {
    let (mouth, desk) = (FakeMouth::new(Duration::from_millis(10)), FakeDesk::new());
    let cmds = Scripted::with(vec![]);
    let b = bridge(cmds.clone(), mouth.clone(), desk);
    assert_eq!(b.heard("  "), Heard::Bare);
    until(|| mouth.said() == [BARE_LINE]).await;
    assert!(cmds.heard().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_wake_while_ghost_speaks_or_just_after_is_its_own_echo() {
    let (mouth, desk) = (FakeMouth::new(Duration::from_secs(2)), FakeDesk::new());
    let cmds = Scripted::with(vec![reply("Ghost, run the tests is done.")]);
    let b = bridge(cmds.clone(), mouth.clone(), desk);
    b.heard("run the tests");
    until(|| b.speaking()).await;
    assert_eq!(b.heard("run the tests is done"), Heard::Echo);
    until(|| !b.speaking()).await;
    assert_eq!(
        b.heard("run the tests is done"),
        Heard::Echo,
        "within the grace"
    );
    settle(Duration::from_millis(600)).await;
    assert_eq!(cmds.heard().len(), 1);
    // Once the grace is over the operator is heard again.
    assert_eq!(b.heard("something new"), Heard::Sent);
}

#[tokio::test(start_paused = true)]
async fn stop_speaking_cuts_the_voice_and_drops_what_waits() {
    let (mouth, desk) = (FakeMouth::new(Duration::from_secs(5)), FakeDesk::new());
    let cmds = Scripted::with(vec![Outcome {
        kind: Kind::Replied,
        say: vec![
            Speech::thread("First part."),
            Speech::thread("Second part."),
        ],
    }]);
    let b = bridge(cmds.clone(), mouth.clone(), desk);
    b.heard("summarize the change");
    until(|| b.speaking()).await;
    let waiting = {
        let b = b.clone();
        tokio::spawn(async move {
            b.say(
                Zeroizing::new("Queued behind.".into()),
                CancellationToken::new(),
            )
            .await
        })
    };
    settle(Duration::from_millis(50)).await;
    assert_eq!(b.heard("stop talking"), Heard::Control(Local::StopSpeaking));
    assert_eq!(waiting.await.unwrap(), Ok(SayOutcome::Silenced));
    settle(Duration::from_secs(30)).await;
    assert!(mouth.said().is_empty(), "nothing played to its end");
    assert_eq!(mouth.started(), ["First part."]);
}

// --- dictation ---------------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_say_during_a_dictation_is_deferred_and_said_after() {
    let (mouth, desk) = (FakeMouth::new(Duration::from_millis(10)), FakeDesk::new());
    let b = bridge(Scripted::with(vec![]), mouth.clone(), desk.clone());
    desk.set(Floor::Dictating);
    let channel = CancellationToken::new();
    for (text, cancel) in [
        ("Never heard.", channel.child_token()),
        ("Build finished.", CancellationToken::new()),
    ] {
        let out = b.say(Zeroizing::new(text.into()), cancel).await;
        assert_eq!(out, Ok(SayOutcome::Deferred), "{text}");
    }
    channel.cancel(); // Only the other channel should play when dictation ends.
    settle(Duration::from_secs(30)).await;
    assert!(mouth.started().is_empty(), "nothing said while dictating");
    desk.set(Floor::Free);
    until(|| mouth.said() == ["Build finished."]).await;
    settle(Duration::from_secs(30)).await;
    assert_eq!(mouth.started(), ["Build finished."]);
}

#[tokio::test(start_paused = true)]
async fn a_reply_waits_for_the_dictation_and_one_starting_cuts_the_voice() {
    let (mouth, desk) = (FakeMouth::new(Duration::from_secs(3)), FakeDesk::new());
    let cmds = Scripted::with(vec![reply("Long reply."), reply("Later reply.")]);
    let b = bridge(cmds.clone(), mouth.clone(), desk.clone());
    b.heard("explain the plan");
    until(|| b.speaking()).await;
    desk.set(Floor::Dictating);
    until(|| !b.speaking()).await;
    assert!(mouth.said().is_empty(), "cut before its end");
    settle(Duration::from_secs(1)).await;
    b.heard("and the next step");
    settle(Duration::from_secs(20)).await;
    assert_eq!(
        mouth.started(),
        ["Long reply."],
        "nothing new during the dictation"
    );
    desk.set(Floor::Free);
    until(|| mouth.said() == ["Later reply."]).await;
}

// --- cancellation --------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_cancelled_say_is_not_spoken() {
    let (mouth, desk) = (FakeMouth::new(Duration::from_millis(10)), FakeDesk::new());
    let b = bridge(Scripted::with(vec![]), mouth.clone(), desk);
    let cancel = CancellationToken::new();
    cancel.cancel();
    let out = b.say(Zeroizing::new("Not this.".into()), cancel).await;
    assert_eq!(out, Ok(SayOutcome::Silenced));
    settle(Duration::from_secs(5)).await;
    assert!(mouth.started().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_say_cancelled_while_it_plays_stops_and_is_silenced() {
    let (mouth, desk) = (FakeMouth::new(Duration::from_secs(5)), FakeDesk::new());
    let b = bridge(Scripted::with(vec![]), mouth.clone(), desk);
    let cancel = CancellationToken::new();
    let run = {
        let (b, cancel) = (b.clone(), cancel.clone());
        tokio::spawn(async move { b.say(Zeroizing::new("Cut me.".into()), cancel).await })
    };
    until(|| b.speaking()).await;
    cancel.cancel();
    assert_eq!(run.await.unwrap(), Ok(SayOutcome::Silenced));
    assert!(mouth.said().is_empty());
}

#[tokio::test(start_paused = true)]
async fn no_voice_is_unavailable_not_spoken() {
    let mouth = Arc::new(FakeMouth {
        unavailable: true,
        ..Arc::into_inner(FakeMouth::new(Duration::ZERO)).unwrap()
    });
    let b = bridge(Scripted::with(vec![]), mouth, FakeDesk::new());
    let out = b
        .say(Zeroizing::new("Hello.".into()), CancellationToken::new())
        .await;
    assert_eq!(out, Err(VoiceError::Unavailable));
}

// --- deduplication --------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_say_and_the_same_reply_are_said_once_in_a_minute() {
    let (mouth, desk) = (FakeMouth::new(Duration::from_millis(10)), FakeDesk::new());
    let cmds = Scripted::with(vec![
        reply("The build passed."),
        reply("The build passed. Two tests were skipped."),
        reply("Deployed to staging."),
    ]);
    let b = bridge(cmds, mouth.clone(), desk);
    let say = |t: &str| b.say(Zeroizing::new(t.into()), CancellationToken::new());
    assert_eq!(say("The build passed.").await, Ok(SayOutcome::Spoken));
    assert_eq!(say("the build passed").await, Ok(SayOutcome::Spoken));
    settle(Duration::from_secs(1)).await;
    assert_eq!(b.heard("how did the build go"), Heard::Sent);
    settle(Duration::from_secs(2)).await;
    b.heard("and the tests");
    until(|| mouth.said().len() == 2).await;
    settle(Duration::from_secs(2)).await;
    assert_eq!(
        mouth.said(),
        ["The build passed.", "Two tests were skipped."],
        "the repeat is not said, the new words are"
    );
    // In the reverse order, a say that repeats the reply is also suppressed.
    assert_eq!(b.heard("deploy it"), Heard::Sent);
    until(|| mouth.said().len() == 3).await;
    assert_eq!(say("Deployed to staging.").await, Ok(SayOutcome::Spoken));
    assert_eq!(mouth.said().len(), 3);
    // After the window the same words are said again.
    settle(Duration::from_secs(61)).await;
    assert_eq!(say("The build passed.").await, Ok(SayOutcome::Spoken));
    assert_eq!(mouth.said().len(), 4);
}

// --- questions -----------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn an_answer_counts_only_after_the_question_was_heard() {
    let dir = tempfile::tempdir().unwrap();
    let (router, t3) = real_router(&dir);
    let (mouth, desk) = (FakeMouth::new(Duration::from_secs(2)), FakeDesk::new());
    let b = bridge(router.clone(), mouth.clone(), desk);
    let asking = {
        let b = b.clone();
        tokio::spawn(async move {
            b.ask(
                ask_of("aaa", 1, "Which branch?", &["main", "release"]),
                CancellationToken::new(),
            )
            .await
        })
    };
    until(|| b.speaking()).await;
    // Said over the question: neither an answer nor a command.
    assert_eq!(b.heard("the second one"), Heard::Echo);
    until(|| !b.speaking()).await;
    settle(Duration::from_millis(600)).await;
    assert_eq!(b.heard("release"), Heard::Sent);
    let got = asking.await.unwrap().unwrap();
    assert!(matches!(got, AskOutcome::Choice(1)), "{got:?}");
    assert_eq!(t3.0.load(Ordering::SeqCst), 0, "T3 Code was never run");
    assert!(
        mouth.said().iter().any(|l| l.contains("Which branch?")),
        "the question was said"
    );
}

#[tokio::test(start_paused = true)]
async fn an_answer_never_reaches_another_channel() {
    let dir = tempfile::tempdir().unwrap();
    let (router, t3) = real_router(&dir);
    let (mouth, desk) = (FakeMouth::new(Duration::from_millis(100)), FakeDesk::new());
    let b = bridge(router.clone(), mouth.clone(), desk);
    let ask = |ch: &'static str, q: &'static str| {
        let b = b.clone();
        tokio::spawn(async move { b.ask(ask_of(ch, 7, q, &[]), CancellationToken::new()).await })
    };
    let first = ask("aaa", "First question?");
    let second = ask("bbb", "Second question?");
    until(|| mouth.said().iter().any(|l| l.contains("First question?"))).await;
    settle(Duration::from_secs(1)).await;
    assert!(
        !mouth
            .started()
            .iter()
            .any(|l| l.contains("Second question?")),
        "one question at a time"
    );
    assert_eq!(b.heard("answer for the first"), Heard::Sent);
    let one = first.await.unwrap().unwrap();
    until(|| mouth.said().iter().any(|l| l.contains("Second question?"))).await;
    settle(Duration::from_secs(1)).await;
    assert_eq!(b.heard("answer for the second"), Heard::Sent);
    let two = second.await.unwrap().unwrap();
    let words = |o: AskOutcome| match o {
        AskOutcome::Answer(w) => w.to_string(),
        other => panic!("{other:?}"),
    };
    assert_eq!(words(one), "answer for the first");
    assert_eq!(words(two), "answer for the second");
    assert_eq!(t3.0.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn a_closed_channel_withdraws_its_question_and_its_answer_goes_nowhere() {
    let dir = tempfile::tempdir().unwrap();
    let (router, t3) = real_router(&dir);
    let (mouth, desk) = (FakeMouth::new(Duration::from_millis(100)), FakeDesk::new());
    let b = bridge(router.clone(), mouth.clone(), desk);
    let channel = CancellationToken::new();
    let asking = {
        let (b, c) = (b.clone(), channel.child_token());
        tokio::spawn(async move { b.ask(ask_of("aaa", 1, "Proceed?", &[]), c).await })
    };
    until(|| mouth.said().iter().any(|l| l.contains("Proceed?"))).await;
    // Wait for the invitation to answer, too. A cut mid-prompt is silent.
    until(|| b.lock().asking == Asking::Listening).await;
    channel.cancel();
    assert!(matches!(asking.await.unwrap(), Ok(AskOutcome::Cancelled)));
    assert_eq!(router.status().mode, crate::commands::Mode::Idle);
    until(|| mouth.said().iter().any(|l| l.contains("withdrew"))).await;
    // Words said afterwards are an ordinary command, never a late answer.
    settle(Duration::from_secs(2)).await;
    assert_eq!(b.heard("yes go ahead"), Heard::Sent);
    // There is no destination in this fixture. A fresh instruction is held locally.
    until(|| router.status().holding).await;
    assert_eq!(t3.0.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn a_dictation_starting_withdraws_the_question_without_a_word() {
    let dir = tempfile::tempdir().unwrap();
    let (router, _t3) = real_router(&dir);
    let (mouth, desk) = (FakeMouth::new(Duration::from_millis(100)), FakeDesk::new());
    let b = bridge(router.clone(), mouth.clone(), desk.clone());
    let asking = {
        let b = b.clone();
        tokio::spawn(async move {
            b.ask(ask_of("aaa", 1, "Proceed?", &[]), CancellationToken::new())
                .await
        })
    };
    until(|| mouth.said().iter().any(|l| l.contains("Proceed?"))).await;
    let before = mouth.started().len();
    desk.set(Floor::Dictating);
    assert!(matches!(asking.await.unwrap(), Ok(AskOutcome::Cancelled)));
    assert_eq!(router.status().mode, crate::commands::Mode::Idle);
    settle(Duration::from_secs(5)).await;
    assert_eq!(mouth.started().len(), before, "nothing said for it");
}

#[tokio::test(start_paused = true)]
async fn a_question_waits_for_a_dictation_and_an_open_microphone() {
    let dir = tempfile::tempdir().unwrap();
    let (router, _t3) = real_router(&dir);
    let (mouth, desk) = (FakeMouth::new(Duration::from_millis(100)), FakeDesk::new());
    let b = bridge(router, mouth.clone(), desk.clone());
    desk.set(Floor::Dictating);
    let cancel = CancellationToken::new();
    let asking = {
        let (b, c) = (b.clone(), cancel.clone());
        tokio::spawn(async move { b.ask(ask_of("aaa", 1, "Ready?", &[]), c).await })
    };
    settle(Duration::from_secs(10)).await;
    desk.set(Floor::NotListening);
    settle(Duration::from_secs(10)).await;
    assert!(
        mouth.started().is_empty(),
        "not said while it can't be answered"
    );
    cancel.cancel();
    assert!(matches!(asking.await.unwrap(), Ok(AskOutcome::Cancelled)));
    settle(Duration::from_secs(5)).await;
    assert!(mouth.started().is_empty(), "nothing said after its cancel");
}

#[tokio::test(start_paused = true)]
async fn desktop_owns_the_next_number_and_an_old_question_cannot_resume_on_exit() {
    let dir = tempfile::tempdir().unwrap();
    let (router, cli) = real_router(&dir);
    let mouth = FakeMouth::new(Duration::from_millis(10));
    let b = bridge(router.clone(), mouth.clone(), FakeDesk::new());
    let asking = {
        let b = b.clone();
        tokio::spawn(async move {
            b.ask(
                ask_of("old", 1, "Which?", &["A", "B"]),
                CancellationToken::new(),
            )
            .await
        })
    };
    until(|| b.lock().asking == Asking::Listening).await;
    settle(Duration::from_secs(1)).await;
    b.desktop(true);
    assert_eq!(b.heard("two"), Heard::NotAddressed);
    assert!(matches!(asking.await.unwrap(), Ok(AskOutcome::Cancelled)));
    assert_eq!(router.status().mode, crate::commands::Mode::Idle);
    let before = mouth.started().len();
    assert_eq!(
        b.say(Zeroizing::new("Later.".into()), CancellationToken::new())
            .await,
        Ok(SayOutcome::Deferred)
    );
    settle(Duration::from_secs(2)).await;
    assert_eq!(mouth.started().len(), before);
    b.desktop(false);
    until(|| mouth.said().iter().any(|s| s == "Later.")).await;
    assert_eq!(cli.0.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn a_router_menu_that_outlives_desktop_entry_cannot_take_a_late_answer() {
    let dir = tempfile::tempdir().unwrap();
    let (router, cli) = real_router(&dir);
    let mouth = FakeMouth::new(Duration::from_millis(10));
    let b = bridge(router.clone(), mouth.clone(), FakeDesk::new());
    // Install directly in the router to simulate a binding that survives
    // cancellation of the voice channel.
    let (_, mut answer) = router.ask("Which?", &["A".into(), "B".into()]).unwrap();
    b.desktop(true);
    b.desktop(false);
    for words in ["two", "B"] {
        assert_eq!(b.heard(words), Heard::Sent);
        settle(Duration::from_secs(2)).await;
        assert!(
            matches!(answer.try_recv(), Err(oneshot::error::TryRecvError::Empty)),
            "{words}"
        );
    }
    assert_eq!(cli.0.load(Ordering::SeqCst), 0);
}
