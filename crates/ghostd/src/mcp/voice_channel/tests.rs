//! The voice channel over real sockets in private temporary folders, with fake voices and an
//! in-memory stdio pipe. Nothing here opens a microphone or a speaker.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::wire::{AskReply, Refusal, SayOutcome};
use super::*;

const SOON: Duration = Duration::from_secs(5);

/// A private folder, like Ghost's runtime folder.
fn private_dir() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("ghost");
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    (tmp, dir)
}

struct Served {
    _tmp: tempfile::TempDir,
    path: PathBuf,
    stop: CancellationToken,
    requests: mpsc::Receiver<VoiceRequest>,
    task: tokio::task::JoinHandle<()>,
}

impl Served {
    async fn next(&mut self) -> VoiceRequest {
        tokio::time::timeout(SOON, self.requests.recv())
            .await
            .expect("a request in time")
            .expect("the queue is open")
    }
}

fn serve_with(limits: Limits, depth: usize) -> Served {
    let (tmp, dir) = private_dir();
    let path = socket_path_in(&dir);
    let (voice, requests) = queue(depth);
    let socket = VoiceSocket::bind(&path, Arc::new(voice))
        .unwrap()
        .with_limits(limits);
    let stop = CancellationToken::new();
    let task = tokio::spawn(socket.serve(stop.clone()));
    Served {
        _tmp: tmp,
        path,
        stop,
        requests,
        task,
    }
}

fn serve() -> Served {
    serve_with(Limits::default(), 16)
}

fn never() -> CancellationToken {
    CancellationToken::new()
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

// ---- the socket's place ----

#[tokio::test]
async fn the_socket_is_0600_in_a_0700_folder_it_makes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("ghost");
    let path = socket_path_in(&dir);
    let socket = VoiceSocket::bind(&path, Arc::new(Unwired)).unwrap();
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&path), 0o600);
    drop(socket);
    assert!(!path.exists(), "its own socket is removed");
}

#[tokio::test]
async fn a_folder_others_can_open_is_refused_and_left_alone() {
    let (_tmp, dir) = private_dir();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = socket_path_in(&dir);
    assert!(matches!(
        VoiceSocket::bind(&path, Arc::new(Unwired)),
        Err(PathError::FolderShared(0o755))
    ));
    assert_eq!(mode(&dir), 0o755);
    assert!(!path.exists());
    // And a client will not talk through one either.
    std::os::unix::net::UnixListener::bind(&path).unwrap();
    assert!(matches!(
        VoiceLink::connect(&path).await,
        Err(LinkError::Unsafe(PathError::FolderShared(_)))
    ));
}

#[tokio::test]
async fn a_linked_folder_is_refused() {
    let (tmp, dir) = private_dir();
    let link = tmp.path().join("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    let path = socket_path_in(&link);
    assert!(matches!(
        VoiceSocket::bind(&path, Arc::new(Unwired)),
        Err(PathError::NotAFolder)
    ));
    assert!(matches!(
        VoiceLink::connect(&path).await,
        Err(LinkError::Unsafe(PathError::NotAFolder))
    ));
}

#[tokio::test]
async fn a_relative_or_dotted_path_is_refused() {
    for p in ["voice.sock", "/tmp/../tmp/voice.sock", "/tmp/./voice.sock"] {
        assert!(
            matches!(
                VoiceSocket::bind(Path::new(p), Arc::new(Unwired)),
                Err(PathError::NotPlain)
            ),
            "{p}"
        );
    }
}

#[tokio::test]
async fn neither_end_uses_or_replaces_a_file_or_symlink_at_the_socket_path() {
    let (tmp, dir) = private_dir();
    let file = tmp.path().join("elsewhere");
    std::fs::write(&file, b"kept").unwrap();
    for linked in [false, true] {
        let path = socket_path_in(&dir);
        if linked {
            std::os::unix::fs::symlink(&file, &path).unwrap();
        } else {
            std::fs::write(&path, b"not a socket").unwrap();
        }
        assert!(
            matches!(
                VoiceSocket::bind(&path, Arc::new(Unwired)),
                Err(PathError::NotASocket)
            ),
            "linked={linked}"
        );
        assert!(
            matches!(
                VoiceLink::connect(&path).await,
                Err(LinkError::Unsafe(PathError::NotASocket))
            ),
            "linked={linked}"
        );
        if linked {
            assert_eq!(std::fs::read_link(&path).unwrap(), file);
            assert_eq!(std::fs::read(&file).unwrap(), b"kept");
        } else {
            assert_eq!(std::fs::read(&path).unwrap(), b"not a socket");
        }
        std::fs::remove_file(path).unwrap();
    }
}

#[tokio::test]
async fn socket_ownership_changes_only_when_the_listener_is_gone() {
    let (_tmp, dir) = private_dir();
    let path = socket_path_in(&dir);
    let other = std::os::unix::net::UnixListener::bind(&path).unwrap();
    assert!(matches!(
        VoiceSocket::bind(&path, Arc::new(Unwired)),
        Err(PathError::InUse)
    ));
    // Still the other's: it accepts.
    let _c = std::os::unix::net::UnixStream::connect(&path).unwrap();
    other.accept().unwrap();

    drop(other);
    assert!(path.exists(), "a stale socket is left behind");
    let socket = VoiceSocket::bind(&path, Arc::new(Unwired)).unwrap();
    assert_eq!(mode(&path), 0o600);

    // A new listener now owns the path. Closing Ghost must leave it alone.
    std::fs::remove_file(&path).unwrap();
    let _other = std::os::unix::net::UnixListener::bind(&path).unwrap();
    drop(socket);
    assert!(path.exists(), "the other process's socket is not removed");
}

#[tokio::test]
async fn no_daemon_is_not_running() {
    let (_tmp, dir) = private_dir();
    assert!(matches!(
        VoiceLink::connect(&socket_path_in(&dir)).await,
        Err(LinkError::NotRunning)
    ));
    let gone = dir.join("missing").join(SOCKET_NAME);
    assert!(matches!(
        VoiceLink::connect(&gone).await,
        Err(LinkError::NotRunning)
    ));
}

// ---- who may connect ----

#[tokio::test]
async fn a_peer_of_another_uid_is_refused_unread() {
    let (_tmp, dir) = private_dir();
    let path = socket_path_in(&dir);
    let (voice, mut requests) = queue(4);
    let socket = VoiceSocket::bind(&path, Arc::new(voice))
        .unwrap()
        .expecting_uid(own_uid().wrapping_add(1));
    let stop = CancellationToken::new();
    tokio::spawn(socket.serve(stop.clone()));
    assert!(matches!(
        VoiceLink::connect(&path).await,
        Err(LinkError::Disconnected)
    ));
    // Nor does anything it writes reach the voice.
    let mut raw = UnixStream::connect(&path).await.unwrap();
    let _ = raw
        .write_all(b"{\"type\":\"say\",\"id\":1,\"text\":\"hello\"}\n")
        .await;
    // Once the server closes the peer, the request can no longer arrive.
    match tokio::time::timeout(SOON, raw.read_u8())
        .await
        .expect("peer closed")
    {
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset
            ) => {}
        other => panic!("expected refusal before welcome, got {other:?}"),
    }
    assert!(matches!(
        requests.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
    stop.cancel();
}

#[tokio::test]
async fn channels_past_the_most_are_refused_busy() {
    let s = serve_with(
        Limits {
            channels_most: 2,
            ..Limits::default()
        },
        4,
    );
    let a = VoiceLink::connect(&s.path).await.unwrap();
    let _b = VoiceLink::connect(&s.path).await.unwrap();
    assert!(matches!(
        VoiceLink::connect(&s.path).await,
        Err(LinkError::Refused(Refusal::Busy))
    ));
    drop(a);
    // Its slot comes back once the connection is gone.
    let mut again = None;
    for _ in 0..50 {
        if let Ok(l) = VoiceLink::connect(&s.path).await {
            again = Some(l);
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(again.is_some());
    s.stop.cancel();
}

// ---- say and ask ----

#[tokio::test]
async fn say_reaches_the_voice_and_its_outcome_comes_back() {
    let mut s = serve();
    let link = Arc::new(VoiceLink::connect(&s.path).await.unwrap());
    let said = tokio::spawn({
        let link = Arc::clone(&link);
        async move { link.say("The build passed.", &never()).await }
    });
    let VoiceRequest::Say { say, reply, .. } = s.next().await else {
        panic!("a say")
    };
    assert_eq!(say.text.as_str(), "The build passed.");
    assert_eq!(say.channel.as_str(), link.channel());
    reply.send(Ok(SayOutcome::Deferred)).unwrap();
    assert_eq!(said.await.unwrap().unwrap(), SayOutcome::Deferred);
    s.stop.cancel();
}

#[tokio::test]
async fn an_answer_and_a_choice_come_back_to_the_request_that_asked() {
    let mut s = serve();
    let link = Arc::new(VoiceLink::connect(&s.path).await.unwrap());
    let asked = tokio::spawn({
        let link = Arc::clone(&link);
        async move { link.ask("Ship it?", &[], &never()).await }
    });
    let VoiceRequest::Ask { ask, reply, .. } = s.next().await else {
        panic!("an ask")
    };
    assert_eq!(ask.question.as_str(), "Ship it?");
    assert_eq!(ask.channel.asker(), format!("harness:{}", link.channel()));
    reply
        .send(Ok(AskOutcome::Answer(Zeroizing::new("after lunch".into()))))
        .unwrap();
    assert_eq!(
        asked.await.unwrap().unwrap(),
        AskReply::Answer {
            answer: "after lunch".into()
        }
    );

    let choices = vec!["main".to_string(), "staging".to_string()];
    let asked = tokio::spawn({
        let link = Arc::clone(&link);
        async move { link.ask("Which branch?", &choices, &never()).await }
    });
    let VoiceRequest::Ask { ask, reply, .. } = s.next().await else {
        panic!("an ask")
    };
    assert_eq!(ask.choices.len(), 2);
    reply.send(Ok(AskOutcome::Choice(1))).unwrap();
    assert_eq!(
        asked.await.unwrap().unwrap(),
        AskReply::Choice {
            choice: "staging".into(),
            index: 1
        }
    );
    s.stop.cancel();
}

#[tokio::test]
async fn a_choice_not_offered_is_cancelled_and_a_long_answer_cut() {
    let mut s = serve();
    let link = Arc::new(VoiceLink::connect(&s.path).await.unwrap());
    let asked = tokio::spawn({
        let link = Arc::clone(&link);
        async move { link.ask("Which?", &["a".into()], &never()).await }
    });
    let VoiceRequest::Ask { reply, .. } = s.next().await else {
        panic!()
    };
    reply.send(Ok(AskOutcome::Choice(5))).unwrap();
    assert_eq!(asked.await.unwrap().unwrap(), AskReply::Cancelled);

    let asked = tokio::spawn({
        let link = Arc::clone(&link);
        async move { link.ask("Tell me", &[], &never()).await }
    });
    let VoiceRequest::Ask { reply, .. } = s.next().await else {
        panic!()
    };
    reply
        .send(Ok(AskOutcome::Answer(Zeroizing::new(
            "é".repeat(ANSWER_MOST + 50),
        ))))
        .unwrap();
    let AskReply::Answer { answer } = asked.await.unwrap().unwrap() else {
        panic!()
    };
    assert_eq!(answer.chars().count(), ANSWER_MOST);
    s.stop.cancel();
}

#[tokio::test]
async fn two_channels_never_get_each_others_answers() {
    let mut s = serve();
    let a = Arc::new(VoiceLink::connect(&s.path).await.unwrap());
    let b = Arc::new(VoiceLink::connect(&s.path).await.unwrap());
    assert_ne!(a.channel(), b.channel());
    // Both channels' first request has id 1.
    let from_a = tokio::spawn({
        let a = Arc::clone(&a);
        async move { a.ask("A?", &[], &never()).await }
    });
    let first = s.next().await;
    let from_b = tokio::spawn({
        let b = Arc::clone(&b);
        async move { b.ask("B?", &[], &never()).await }
    });
    let second = s.next().await;
    let mut answers = Vec::new();
    for req in [first, second] {
        let VoiceRequest::Ask { ask, reply, .. } = req else {
            panic!()
        };
        assert_eq!(ask.request, 1);
        let words = format!("for {}", ask.question.as_str());
        answers.push((ask.channel.clone(), words.clone()));
        // Answered in the opposite order to the asking.
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(if ask.question.as_str() == "A?" {
                80
            } else {
                10
            }))
            .await;
            let _ = reply.send(Ok(AskOutcome::Answer(Zeroizing::new(words))));
        });
    }
    assert_eq!(
        from_a.await.unwrap().unwrap(),
        AskReply::Answer {
            answer: "for A?".into()
        }
    );
    assert_eq!(
        from_b.await.unwrap().unwrap(),
        AskReply::Answer {
            answer: "for B?".into()
        }
    );
    assert_eq!(answers[0].0.as_str(), a.channel());
    assert_eq!(answers[1].0.as_str(), b.channel());
    s.stop.cancel();
}

// ---- cancelling ----

#[tokio::test]
async fn closing_the_connection_cancels_its_question() {
    let mut s = serve();
    let link = Arc::new(VoiceLink::connect(&s.path).await.unwrap());
    let asked = tokio::spawn({
        let link = Arc::clone(&link);
        async move { link.ask("Still there?", &[], &never()).await }
    });
    let VoiceRequest::Ask { cancel, reply, .. } = s.next().await else {
        panic!()
    };
    asked.abort();
    drop(link);
    tokio::time::timeout(SOON, cancel.cancelled())
        .await
        .expect("the voice is told");
    // An answer given anyway goes nowhere and harms nothing.
    let _ = reply.send(Ok(AskOutcome::Answer(Zeroizing::new("late".into()))));
    s.stop.cancel();
}

#[tokio::test]
async fn the_harness_cancelling_withdraws_the_question() {
    let mut s = serve();
    let link = Arc::new(VoiceLink::connect(&s.path).await.unwrap());
    let withdraw = CancellationToken::new();
    let asked = tokio::spawn({
        let link = Arc::clone(&link);
        let withdraw = withdraw.clone();
        async move { link.ask("Ready?", &[], &withdraw).await }
    });
    let VoiceRequest::Ask {
        cancel,
        reply: _held,
        ..
    } = s.next().await
    else {
        panic!()
    };
    withdraw.cancel();
    assert!(matches!(asked.await.unwrap(), Err(LinkError::Cancelled)));
    tokio::time::timeout(SOON, cancel.cancelled())
        .await
        .expect("the voice is told");
    // The channel still works after.
    let said = tokio::spawn({
        let link = Arc::clone(&link);
        async move { link.say("ok", &never()).await }
    });
    let VoiceRequest::Say { reply, .. } = s.next().await else {
        panic!()
    };
    reply.send(Ok(SayOutcome::Spoken)).unwrap();
    assert_eq!(said.await.unwrap().unwrap(), SayOutcome::Spoken);
    s.stop.cancel();
}

#[tokio::test]
async fn a_question_nobody_answers_times_out_and_is_withdrawn() {
    let mut s = serve_with(
        Limits {
            ask_for: Duration::from_millis(150),
            ..Limits::default()
        },
        4,
    );
    let link = VoiceLink::connect(&s.path).await.unwrap();
    let cancel = never();
    let asked = link.ask("Anyone?", &[], &cancel);
    let request = s.next();
    let (asked, request) = tokio::join!(asked, request);
    assert_eq!(asked.unwrap(), AskReply::TimedOut);
    let VoiceRequest::Ask { cancel, .. } = request else {
        panic!()
    };
    assert!(cancel.is_cancelled());
    s.stop.cancel();
}

#[tokio::test]
async fn the_daemon_stopping_cancels_and_disconnects() {
    let mut s = serve();
    let link = Arc::new(VoiceLink::connect(&s.path).await.unwrap());
    let asked = tokio::spawn({
        let link = Arc::clone(&link);
        async move { link.ask("Now?", &[], &never()).await }
    });
    let VoiceRequest::Ask {
        cancel,
        reply: _held,
        ..
    } = s.next().await
    else {
        panic!()
    };
    s.stop.cancel();
    tokio::time::timeout(SOON, cancel.cancelled())
        .await
        .unwrap();
    let ended = tokio::time::timeout(SOON, asked).await.unwrap().unwrap();
    assert!(
        matches!(
            ended,
            Ok(AskReply::Cancelled) | Err(LinkError::Disconnected)
        ),
        "{ended:?}"
    );
    tokio::time::timeout(SOON, s.task).await.unwrap().unwrap();
    assert!(!s.path.exists(), "the socket goes with the daemon");
}

// ---- bounded failure ----

#[tokio::test]
async fn unwired_speech_is_unavailable_not_spoken() {
    let (_tmp, dir) = private_dir();
    let path = socket_path_in(&dir);
    let socket = VoiceSocket::bind(&path, Arc::new(Unwired)).unwrap();
    let stop = CancellationToken::new();
    tokio::spawn(socket.serve(stop.clone()));
    let link = VoiceLink::connect(&path).await.unwrap();
    assert!(matches!(
        link.say("hello", &never()).await,
        Err(LinkError::Refused(Refusal::Unavailable))
    ));
    assert!(matches!(
        link.ask("hello?", &[], &never()).await,
        Err(LinkError::Refused(Refusal::Unavailable))
    ));
    stop.cancel();
}

#[tokio::test]
async fn a_dropped_request_is_unavailable_and_a_full_queue_busy() {
    let mut s = serve_with(Limits::default(), 1);
    let link = Arc::new(VoiceLink::connect(&s.path).await.unwrap());
    let first = tokio::spawn({
        let link = Arc::clone(&link);
        async move { link.say("one", &never()).await }
    });
    // Unread, the first fills the queue of one.
    tokio::time::timeout(SOON, async {
        while s.requests.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the first request fills the queue");
    assert!(matches!(
        link.say("two", &never()).await,
        Err(LinkError::Refused(Refusal::Busy))
    ));
    drop(s.next().await);
    assert!(matches!(
        first.await.unwrap(),
        Err(LinkError::Refused(Refusal::Unavailable))
    ));
    s.stop.cancel();
}

#[tokio::test]
async fn a_say_the_voice_never_takes_is_bounded() {
    let mut s = serve_with(
        Limits {
            say_for: Duration::from_millis(150),
            ..Limits::default()
        },
        4,
    );
    let link = VoiceLink::connect(&s.path).await.unwrap();
    let cancel = never();
    let (said, request) = tokio::join!(link.say("hi", &cancel), s.next());
    assert!(matches!(
        said,
        Err(LinkError::Refused(Refusal::Unavailable))
    ));
    let VoiceRequest::Say { cancel, .. } = request else {
        panic!()
    };
    assert!(cancel.is_cancelled());
    s.stop.cancel();
}

/// A raw connection: lines in, lines out.
struct Raw {
    read: BufReader<tokio::net::unix::OwnedReadHalf>,
    write: tokio::net::unix::OwnedWriteHalf,
}

impl Raw {
    async fn open(path: &Path) -> Self {
        let (read, write) = UnixStream::connect(path).await.unwrap().into_split();
        let mut raw = Self {
            read: BufReader::new(read),
            write,
        };
        assert_eq!(raw.line().await.unwrap()["type"], "welcome");
        raw
    }

    async fn send(&mut self, v: Value) {
        let mut line = serde_json::to_vec(&v).unwrap();
        line.push(b'\n');
        self.write.write_all(&line).await.unwrap();
    }

    async fn line(&mut self) -> Option<Value> {
        let mut s = String::new();
        let n = tokio::time::timeout(SOON, self.read.read_line(&mut s))
            .await
            .unwrap()
            .unwrap();
        (n > 0).then(|| serde_json::from_str(&s).unwrap())
    }
}

#[tokio::test]
async fn texts_past_their_bounds_are_refused_before_the_voice() {
    let mut s = serve();
    let mut raw = Raw::open(&s.path).await;
    let cases = [
        (
            json!({"type":"say","id":1,"text":"x".repeat(SAY_MOST + 1)}),
            "too_long",
        ),
        (json!({"type":"say","id":2,"text":"  "}), "invalid"),
        (json!({"type":"say","id":3,"text":"bell\u{7}"}), "invalid"),
        (
            json!({"type":"ask","id":4,"question":"q".repeat(QUESTION_MOST + 1)}),
            "too_long",
        ),
        (
            json!({"type":"ask","id":5,"question":"q?","choices":(0..=CHOICES_MOST).map(|i| format!("c{i}")).collect::<Vec<_>>()}),
            "too_long",
        ),
        (
            json!({"type":"ask","id":6,"question":"q?","choices":["Yes","yes"]}),
            "invalid",
        ),
        (
            json!({"type":"ask","id":7,"question":"q?","choices":["two\nlines"]}),
            "invalid",
        ),
        (
            json!({"type":"ask","id":8,"question":"q?","choices":["c".repeat(CHOICE_MOST + 1)]}),
            "too_long",
        ),
    ];
    for (msg, reason) in cases {
        let id = msg["id"].clone();
        raw.send(msg).await;
        let got = raw.line().await.unwrap();
        assert_eq!(got["type"], "refused");
        assert_eq!(got["id"], id);
        assert_eq!(got["reason"], reason, "{id}");
    }
    raw.send(json!({"type":"listen"})).await;
    assert_eq!(raw.line().await.unwrap()["reason"], "invalid");
    assert!(
        tokio::time::timeout(Duration::from_millis(100), s.requests.recv())
            .await
            .is_err(),
        "nothing reached the voice"
    );
    s.stop.cancel();
}

#[tokio::test]
async fn a_line_too_long_closes_the_connection() {
    let s = serve();
    let mut raw = Raw::open(&s.path).await;
    let long = vec![b'a'; LINE_MOST + 10];
    raw.write.write_all(&long).await.unwrap();
    let got = raw.line().await.unwrap();
    assert_eq!(got["reason"], "too_long");
    assert!(raw.line().await.is_none(), "closed");
    s.stop.cancel();
}

#[tokio::test]
async fn open_requests_are_bounded_and_ids_unique() {
    let mut s = serve();
    let mut raw = Raw::open(&s.path).await;
    raw.send(json!({"type":"ask","id":1,"question":"one?"}))
        .await;
    let _held = s.next().await;
    raw.send(json!({"type":"ask","id":1,"question":"again?"}))
        .await;
    assert_eq!(raw.line().await.unwrap()["reason"], "duplicate");
    let mut held = Vec::new();
    for id in 2..=IN_FLIGHT_MOST as u64 {
        raw.send(json!({"type":"ask","id":id,"question":"more?"}))
            .await;
        held.push(s.next().await);
    }
    raw.send(json!({"type":"ask","id":99,"question":"too many?"}))
        .await;
    let got = raw.line().await.unwrap();
    assert_eq!(
        (got["id"].clone(), got["reason"].clone()),
        (json!(99), json!("busy"))
    );
    s.stop.cancel();
}

#[tokio::test]
async fn a_cancel_for_another_channels_id_touches_nothing() {
    let mut s = serve();
    let link = Arc::new(VoiceLink::connect(&s.path).await.unwrap());
    let asked = tokio::spawn({
        let link = Arc::clone(&link);
        async move { link.ask("Mine?", &[], &never()).await }
    });
    let VoiceRequest::Ask { ask, cancel, reply } = s.next().await else {
        panic!()
    };
    let mut other = Raw::open(&s.path).await;
    other.send(json!({"type":"cancel","id": ask.request})).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!cancel.is_cancelled());
    reply
        .send(Ok(AskOutcome::Answer(Zeroizing::new("yes".into()))))
        .unwrap();
    assert_eq!(
        asked.await.unwrap().unwrap(),
        AskReply::Answer {
            answer: "yes".into()
        }
    );
    s.stop.cancel();
}

// ---- what is printed ----

#[test]
fn debug_prints_carry_no_words() {
    let ch = ChannelId("abc".into());
    let say = Say {
        channel: ch.clone(),
        request: 1,
        text: Zeroizing::new("secret plan".into()),
    };
    let ask = Ask {
        channel: ch,
        request: 2,
        question: Zeroizing::new("secret question".into()),
        choices: vec![Zeroizing::new("secret choice".into())],
    };
    let printed = format!(
        "{say:?} {ask:?} {:?} {:?}",
        AskOutcome::Answer(Zeroizing::new("secret answer".into())),
        AskReply::Answer {
            answer: "secret answer".into()
        }
    );
    assert!(!printed.contains("secret"), "{printed}");
    for e in [
        LinkError::NotRunning,
        LinkError::Refused(Refusal::TooLong),
        LinkError::Disconnected,
    ] {
        assert!(!e.to_string().contains("secret"));
    }
}

// ---- the stdio server ----

/// A harness: an MCP client over an in-memory pipe to `ghostd voice serve`'s server.
async fn harness(
    socket: PathBuf,
) -> (
    rmcp::service::RunningService<rmcp::RoleClient, ()>,
    tokio::task::JoinHandle<Result<(), String>>,
) {
    let (theirs, ours) = tokio::io::duplex(1 << 16);
    let (read, write) = tokio::io::split(ours);
    let server = tokio::spawn(stdio::serve(read, write, socket));
    let client = ().serve(theirs).await.unwrap();
    (client, server)
}

fn call(name: &str, args: Value) -> CallToolRequestParams {
    let Value::Object(map) = args else { panic!() };
    CallToolRequestParams::new(name.to_string()).with_arguments(map)
}

fn structured(r: &rmcp::model::CallToolResult) -> Value {
    assert_ne!(r.is_error, Some(true), "{r:?}");
    r.structured_content.clone().unwrap()
}

fn sentence(r: &rmcp::model::CallToolResult) -> String {
    assert_eq!(r.is_error, Some(true), "{r:?}");
    r.content[0].as_text().unwrap().text.clone()
}

#[tokio::test]
async fn offline_stdio_offers_only_say_and_ask_and_explains_why_it_cannot_speak() {
    let (_tmp, dir) = private_dir();
    let (client, _server) = harness(socket_path_in(&dir)).await;
    let tools = client.list_all_tools().await.unwrap();
    let mut names: Vec<_> = tools.iter().map(|t| t.name.to_string()).collect();
    names.sort();
    assert_eq!(names, ["ask", "say"]);
    let r = client
        .call_tool(call("say", json!({"text": "hello"})))
        .await
        .unwrap();
    assert_eq!(
        sentence(&r),
        "Ghost isn't running on this computer, so nothing was said."
    );
    let r = client
        .call_tool(call("say", json!({"text": "x".repeat(SAY_MOST + 1)})))
        .await
        .unwrap();
    assert!(sentence(&r).contains("longer"));
    let r = client
        .call_tool(call("say", json!({"words": "hello"})))
        .await
        .unwrap();
    assert!(sentence(&r).contains("text"));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_stdio_server_says_and_asks_through_the_daemon() {
    let mut s = serve();
    let (client, _server) = harness(s.path.clone()).await;
    let client = Arc::new(client);
    let said = tokio::spawn({
        let client = Arc::clone(&client);
        async move {
            client
                .call_tool(call("say", json!({"text": "Done."})))
                .await
        }
    });
    let VoiceRequest::Say { say, reply, .. } = s.next().await else {
        panic!()
    };
    assert_eq!(say.text.as_str(), "Done.");
    reply.send(Ok(SayOutcome::Spoken)).unwrap();
    assert_eq!(
        structured(&said.await.unwrap().unwrap()),
        json!({"outcome": "spoken"})
    );

    let asked = tokio::spawn({
        let client = Arc::clone(&client);
        async move {
            client
                .call_tool(call(
                    "ask",
                    json!({"question": "Merge now?", "choices": ["yes", "later"]}),
                ))
                .await
        }
    });
    let VoiceRequest::Ask { ask, reply, .. } = s.next().await else {
        panic!()
    };
    assert_eq!(ask.question.as_str(), "Merge now?");
    // Both calls came from one process: one channel.
    assert_eq!(ask.channel, say.channel);
    reply.send(Ok(AskOutcome::Choice(1))).unwrap();
    assert_eq!(
        structured(&asked.await.unwrap().unwrap()),
        json!({"choice": "later", "index": 1})
    );
    s.stop.cancel();
}

#[tokio::test]
async fn the_harness_going_away_cancels_its_question() {
    let mut s = serve();
    let (client, server) = harness(s.path.clone()).await;
    let peer = client.peer().clone();
    let _asked = tokio::spawn(async move {
        peer.call_tool(call("ask", json!({"question": "Still there?"})))
            .await
    });
    let VoiceRequest::Ask {
        cancel,
        reply: _held,
        ..
    } = s.next().await
    else {
        panic!()
    };
    // The harness ends: its stdin and stdout close.
    client.cancel().await.unwrap();
    tokio::time::timeout(SOON, cancel.cancelled())
        .await
        .expect("the question is withdrawn");
    tokio::time::timeout(SOON, server)
        .await
        .expect("ghostd voice serve ends")
        .unwrap()
        .unwrap();
    s.stop.cancel();
}

#[tokio::test]
async fn a_daemon_that_restarts_is_reached_again() {
    let mut s = serve();
    let (client, _server) = harness(s.path.clone()).await;
    let client = Arc::new(client);
    let said = tokio::spawn({
        let client = Arc::clone(&client);
        async move { client.call_tool(call("say", json!({"text": "one"}))).await }
    });
    let VoiceRequest::Say { reply, .. } = s.next().await else {
        panic!()
    };
    reply.send(Ok(SayOutcome::Spoken)).unwrap();
    structured(&said.await.unwrap().unwrap());

    // The daemon stops and starts again at the same place.
    s.stop.cancel();
    tokio::time::timeout(SOON, s.task).await.unwrap().unwrap();
    // The stdio side hears the close on its own time.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let (voice, mut requests) = queue(4);
    let socket = VoiceSocket::bind(&s.path, Arc::new(voice)).unwrap();
    let stop = CancellationToken::new();
    tokio::spawn(socket.serve(stop.clone()));

    let said = tokio::spawn({
        let client = Arc::clone(&client);
        async move { client.call_tool(call("say", json!({"text": "two"}))).await }
    });
    let VoiceRequest::Say { say, reply, .. } = tokio::time::timeout(SOON, requests.recv())
        .await
        .unwrap()
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(say.text.as_str(), "two");
    reply.send(Ok(SayOutcome::Silenced)).unwrap();
    assert_eq!(
        structured(&said.await.unwrap().unwrap()),
        json!({"outcome": "silenced"})
    );
    stop.cancel();
}
