//! Spoken words to real input in a disposable GNOME Shell, with no
//! accessibility. Run `tools/desktop-access/hands/run.sh` with the prebuilt
//! ghostd library test binary; never in the operator's session.
//!
//! The coordinator's own routing ([route], [navigate]) drives a [Controls]
//! that calls the worker's [Hands] in process, over a Mutter RemoteDesktop
//! session opened directly (no portal chooser in a headless session). The
//! socket between coordinator and worker is not in this path; its framing
//! and request matching are covered by the worker's unit tests.
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::StreamExt;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use zbus::Proxy;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::*;
use crate::desktop::capture::Capture;
use crate::desktop::hands::{Hands, Live, slot};
use crate::desktop::input::EisInput;
use crate::desktop::screen;
use crate::desktop::worker::{Backend, Native};

/// The worker's side, on a local task as in the worker's own
/// current-thread loop: the text writer's futures are not Send.
enum Job {
    Edit(edit::Command, oneshot::Sender<edit::Outcome>),
    Pointer(
        u64,
        pointer::Command,
        oneshot::Sender<Result<pointer::Event, pointer::Failure>>,
    ),
    Point(u64, String, oneshot::Sender<hands::Seen>),
    Stop,
}

async fn worker(mut hands: Hands, screen: screen::Screen, mut jobs: mpsc::UnboundedReceiver<Job>) {
    let mut backend = Native::default();
    while let Some(job) = jobs.recv().await {
        match job {
            Job::Edit(command, reply) => {
                // The worker's rule: the accessible writer only for an
                // accessible editable focus. Here there must be none.
                assert_ne!(backend.editable().await, Some(true));
                let _ = reply.send(hands.edit(command).await);
            }
            Job::Pointer(id, command, reply) => {
                let _ = reply.send(hands.pointer(id, command).await);
            }
            Job::Point(id, label, reply) => {
                let _ = reply.send(hands.click_text(id, &label, &screen).await);
            }
            Job::Stop => {
                hands.interrupt(pointer::Interrupt::Stop);
            }
        }
    }
}

struct InProcess {
    jobs: mpsc::UnboundedSender<Job>,
    backend: Native,
    requests: u64,
}

#[async_trait]
impl Controls for InProcess {
    async fn reading(&mut self) -> Result<reader::Document, atspi::Failure> {
        panic!("not used by this check")
    }

    async fn edit(&mut self, command: edit::Command) -> edit::Outcome {
        let (tx, rx) = oneshot::channel();
        self.jobs.send(Job::Edit(command, tx)).unwrap();
        rx.await.unwrap()
    }

    async fn present(
        &mut self,
        _id: ObservationId,
        _command: Mark,
    ) -> Result<overlay::Page, overlay::Failure> {
        Err(overlay::Failure::Changed)
    }

    async fn observe(&mut self, _name: Option<&str>) -> Result<Observation, Failure> {
        match self.backend.observe().await {
            Err(reason) => Err(Failure::Unavailable(reason)),
            Ok((_, candidates)) => {
                assert!(candidates.is_empty(), "the fixture must not be accessible");
                Err(Failure::Unavailable(atspi::Failure::Unavailable))
            }
        }
    }

    async fn perform(&mut self, _id: ObservationId, _number: u64, _verb: &str) -> Outcome {
        panic!("no accessible control can be offered")
    }

    fn cancel(&mut self) {
        let _ = self.jobs.send(Job::Stop);
    }

    async fn pointer(
        &mut self,
        command: pointer::Command,
    ) -> Result<pointer::Event, pointer::Failure> {
        self.requests += 1;
        let (tx, rx) = oneshot::channel();
        self.jobs
            .send(Job::Pointer(self.requests, command, tx))
            .unwrap();
        rx.await.unwrap()
    }

    async fn point(&mut self, label: &str) -> hands::Seen {
        self.requests += 1;
        let (tx, rx) = oneshot::channel();
        self.jobs
            .send(Job::Point(self.requests, label.into(), tx))
            .unwrap();
        rx.await.unwrap()
    }
}

fn events(scratch: &str) -> Vec<serde_json::Value> {
    std::fs::read_to_string(format!("{scratch}/events.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "Run tools/desktop-access/hands/run.sh with the prebuilt ghostd library test binary"]
async fn spoken_click_and_write_reach_the_app_without_accessibility() {
    let scratch = std::env::var("GHOST_HANDS_PROBE").expect("run the isolated probe script");
    let runtime = format!("{scratch}/runtime");
    assert!(scratch.starts_with("/tmp/ghost-hands-probe."));
    assert_eq!(std::env::var("XDG_RUNTIME_DIR").unwrap(), runtime);
    assert_eq!(
        std::env::var("WAYLAND_DISPLAY").unwrap(),
        "ghost-hands-probe"
    );
    let bus = zbus::Connection::session().await.unwrap();
    let remote = "org.gnome.Mutter.RemoteDesktop";
    let service = zbus::fdo::DBusProxy::new(&bus).await.unwrap();
    let pid = service
        .get_connection_unix_process_id(remote.try_into().unwrap())
        .await
        .unwrap();
    assert_eq!(
        pid.to_string(),
        std::env::var("GHOST_HANDS_SHELL_PID").unwrap(),
        "only the compositor this script started"
    );

    // A RemoteDesktop session with one recorded monitor, as the portal
    // would grant it, without a chooser.
    let root = Proxy::new(&bus, remote, "/org/gnome/Mutter/RemoteDesktop", remote)
        .await
        .unwrap();
    let path: OwnedObjectPath = root.call("CreateSession", &()).await.unwrap();
    let session = Proxy::new(
        &bus,
        remote,
        path.as_str(),
        "org.gnome.Mutter.RemoteDesktop.Session",
    )
    .await
    .unwrap();
    let id: String = session.get_property("SessionId").await.unwrap();
    let cast = "org.gnome.Mutter.ScreenCast";
    let root = Proxy::new(&bus, cast, "/org/gnome/Mutter/ScreenCast", cast)
        .await
        .unwrap();
    let options = HashMap::from([("remote-desktop-session-id", Value::from(id.as_str()))]);
    let path: OwnedObjectPath = root.call("CreateSession", &(options,)).await.unwrap();
    let cast_session = Proxy::new(
        &bus,
        cast,
        path.as_str(),
        "org.gnome.Mutter.ScreenCast.Session",
    )
    .await
    .unwrap();
    let options = HashMap::from([("cursor-mode", Value::from(0u32))]);
    let path: OwnedObjectPath = cast_session
        .call("RecordMonitor", &("", options))
        .await
        .unwrap();
    let stream = Proxy::new(
        &bus,
        cast,
        path.as_str(),
        "org.gnome.Mutter.ScreenCast.Stream",
    )
    .await
    .unwrap();
    let mut added = stream.receive_signal("PipeWireStreamAdded").await.unwrap();
    session.call::<_, _, ()>("Start", &()).await.unwrap();
    let node: u32 = tokio::time::timeout(Duration::from_secs(5), added.next())
        .await
        .unwrap()
        .unwrap()
        .body()
        .deserialize()
        .unwrap();
    let parameters: HashMap<String, OwnedValue> = stream.get_property("Parameters").await.unwrap();
    let mapping = <&str>::try_from(&parameters["mapping-id"])
        .unwrap()
        .to_owned();
    let source = portal::Source {
        node,
        source_type: Some(1),
        id: None,
        mapping_id: Some(mapping),
        position: Some((0, 0)),
        size: Some((800, 600)),
    };
    let grant = portal::Capabilities {
        screen: true,
        keyboard: true,
        pointer: true,
        sources: 1,
    };
    let options = HashMap::from([("device-types", Value::from(3u32))]);
    let fd: zbus::zvariant::OwnedFd = session.call("ConnectToEIS", &(options,)).await.unwrap();
    let input = EisInput::from_socket(
        UnixStream::from(OwnedFd::from(fd)),
        grant,
        vec![source.clone()],
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let pipewire = UnixStream::connect(format!("{runtime}/pipewire-0")).unwrap();
    let capture = Arc::new(
        Capture::from_parts(OwnedFd::from(pipewire), std::slice::from_ref(&source)).unwrap(),
    );
    let (seat, live) = slot();
    let shared = Arc::new(Live {
        input,
        capture: Some(capture.clone()),
        sources: vec![source.clone()],
    });
    seat.send_replace(Some(shared.clone()));
    let (pictures, screen) = screen::channel();
    let reading = tokio::spawn(screen::track_capture(capture, vec![source], pictures));
    // Sandbox setup only: a fresh Shell may open in the overview. Focusing
    // the fixture through Ghost's own helper, as "switch to" would, closes it.
    let helper = Proxy::new(
        &bus,
        "dev.heka.Ghost.Desktop",
        "/dev/heka/Ghost/Desktop",
        "dev.heka.Ghost.Desktop",
    )
    .await
    .unwrap();
    for _ in 0..50 {
        let at: String = helper.call("Where", &()).await.unwrap();
        if at.contains("\"overview\":false") {
            break;
        }
        let view: serde_json::Value =
            serde_json::from_str(&helper.call::<_, _, String>("Windows", &()).await.unwrap())
                .unwrap();
        let handle = view["windows"][0]["handle"].as_str().unwrap_or_default();
        let revision = view["revision"].as_str().unwrap_or_default();
        let _: bool = helper.call("Focus", &(revision, handle)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let at: String = helper.call("Where", &()).await.unwrap();
    assert!(at.contains("\"overview\":false"), "{at}");
    // Sandbox setup only: a headless Shell has no physical keyboard, and
    // GTK enables its text input (what the Shell reports as the focused
    // field) only after a typed character reaches it; a lone Shift or Right
    // doesn't. The fixture starts as "Note" and this types its "s", as if
    // the operator had just been typing there (a letter: Tesseract drops a
    // trailing colon, and then the caret can't be placed). Production never
    // does this.
    // Until the compositor sends the keymap, text is refused unsent.
    let mut tries = 0;
    while let Err(error) = shared
        .input
        .type_text("s", crate::desktop::input::TextMode::Direct, || true)
        .await
    {
        assert_eq!(error, pointer::Failure::Unavailable);
        tries += 1;
        assert!(tries < 60, "no EIS keyboard");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // The fixture's window has the focus and its text has been read once.
    let started = Instant::now();
    loop {
        if let Some(sight) = screen.sight().await
            && !crate::desktop::hands::find(&sight.lines, "Save draft").is_empty()
        {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "no reading with the fixture's buttons"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    println!("first reading after {} ms", started.elapsed().as_millis());
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (jobs, queue) = mpsc::unbounded_channel();
    let local = tokio::task::LocalSet::new();
    local.spawn_local(worker(Hands::new(live), screen, queue));
    let mut controls = InProcess {
        jobs,
        backend: Native::default(),
        requests: 0,
    };

    let said = local
        .run_until(async {
            let mut said = Vec::new();
            for words in [
                "write this hello world",
                "show grid",
                "cell five",
                "cell five",
                "click Save draft",
            ] {
                let start = Instant::now();
                let reply = navigate(&mut controls, route(words, None), None).await;
                println!(
                    "{words:?} -> {:?} in {} ms",
                    reply.line,
                    start.elapsed().as_millis()
                );
                said.push(reply.line);
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
            controls.cancel();
            tokio::task::yield_now().await;
            said
        })
        .await;

    let seen = events(&scratch);
    for event in &seen {
        println!("fixture: {event}");
    }
    let clicks: Vec<_> = seen.iter().filter(|e| e["kind"] == "clicked").collect();
    let text = seen
        .iter()
        .rev()
        .find(|e| e["kind"] == "text")
        .map(|e| e["value"].as_str().unwrap().to_owned());
    reading.abort();
    session.call::<_, _, ()>("Stop", &()).await.unwrap();
    assert_eq!(text.as_deref(), Some("Noteshello world"), "said {said:?}");
    assert_eq!(clicks.len(), 1, "one press for one request: {clicks:?}");
    assert_eq!(clicks[0]["widget"], "Save draft");
    assert_eq!(said[0], "Edited.", "{said:?}");
    let clicked = said.last().unwrap();
    assert!(
        clicked.starts_with("Clicked save draft") || clicked.starts_with("I clicked"),
        "{said:?}"
    );
}
