//! No bus, desktop, keyring, input or capture. Exercise the request sequence
//! with synthetic variant dictionaries and an inert file descriptor.
use std::future::pending;
use std::os::unix::net::UnixStream;
use std::sync::Arc;

use ghost_core::passwords::MemoryKeyring;
use tokio::sync::Notify;

use super::*;
use crate::dictation::desk::TYPING_TOKEN;

#[derive(Default)]
struct Trace {
    steps: Mutex<Vec<Step>>,
    chooser: Notify,
    closed: Notify,
}

async fn expect_signal(signal: &Notify) {
    timeout(QUIET, signal.notified())
        .await
        .expect("missing fake portal event");
}

struct Fake {
    trace: Arc<Trace>,
    response: Option<(u32, Results)>,
    restore: Option<&'static str>,
    pipewire: bool,
}

impl Fake {
    fn new(response: Option<(u32, Results)>) -> Self {
        Self {
            trace: Arc::default(),
            response,
            restore: None,
            pipewire: true,
        }
    }
}

impl Portal for Fake {
    fn available(&self) -> (u32, u32) {
        (7, 7)
    }

    async fn request(
        &mut self,
        step: Step,
        options: Options<'_>,
    ) -> Result<(u32, Results), Failure> {
        self.trace.steps.lock().unwrap().push(step);
        match step {
            Step::CreateSession => assert!(options.is_empty()),
            Step::SelectDevices => {
                assert_eq!(options["types"], Value::from(KEYBOARD | POINTER));
                assert_eq!(options["persist_mode"], Value::from(2u32));
                assert_eq!(
                    options.get("restore_token"),
                    self.restore.map(Value::from).as_ref()
                );
            }
            Step::SelectSources => {
                assert_eq!(
                    options.len(),
                    2,
                    "persistence belongs only to RemoteDesktop"
                );
                assert_eq!(options["types"], Value::from(MONITOR | WINDOW));
                assert_eq!(options["multiple"], Value::from(true));
            }
            Step::Start => {
                assert!(options.is_empty());
                self.trace.chooser.notify_one();
                return match self.response.take() {
                    Some(reply) => Ok(reply),
                    None => pending().await,
                };
            }
        }
        Ok((0, Results::new()))
    }

    async fn pipewire(&mut self) -> Result<OwnedFd, Failure> {
        if !self.pipewire {
            return Err(Failure::PipeWire);
        }
        Ok(UnixStream::pair().unwrap().0.into())
    }

    fn input(&self) -> Option<RemoteDesktop> {
        None
    }

    async fn close(self) {
        self.trace.closed.notify_one();
    }
}

fn started(devices: u32, screen: bool) -> Results {
    let mut r = Results::from([("devices".into(), OwnedValue::from(devices))]);
    if screen {
        let monitor = Options::from([
            ("source_type", Value::from(MONITOR)),
            ("id", Value::from("A")),
            ("mapping_id", Value::from("region")),
            ("position", Value::from((-2560, 0))),
            ("size", Value::from((2560, 1440))),
        ]);
        let streams = Value::from(vec![(123u32, monitor), (456, Options::new())]);
        r.insert("streams".into(), OwnedValue::try_from(streams).unwrap());
    }
    r
}

#[tokio::test]
async fn actual_grants_and_remote_determine_capabilities() {
    for (devices, screen, remote, expected) in [
        (1, false, true, (true, false, false)),
        (2, true, false, (false, true, false)),
        (0, true, true, (false, false, true)),
        (7, true, true, (true, true, true)),
    ] {
        let mut bus = Fake::new(Some((0, started(devices, screen))));
        bus.pipewire = remote;
        let trace = bus.trace.clone();
        let (session, next) = open(bus, pending(), Start(None), CancellationToken::new())
            .await
            .unwrap();
        let caps = session.capabilities();
        assert_eq!(
            (caps.keyboard, caps.pointer, caps.screen),
            expected,
            "devices={devices} screen={screen} remote={remote}"
        );
        assert_eq!(caps.sources, if screen { 2 } else { 0 });
        assert_eq!(session.take_pipewire().is_some(), caps.screen);
        assert!(session.take_pipewire().is_none());
        assert!(next.is_none());
        if screen {
            let streams = session.sources();
            assert_eq!(streams[0].node, 123);
            assert_eq!(streams[0].mapping_id.as_deref(), Some("region"));
            assert_eq!(streams[0].position, Some((-2560, 0)));
            assert_eq!(streams[0].size, Some((2560, 1440)));
            assert_eq!(streams[1].node, 456);
            assert!(streams[1].size.is_none());
        }
        drop(session);
        expect_signal(&trace.closed).await;
        assert_eq!(
            *trace.steps.lock().unwrap(),
            [
                Step::CreateSession,
                Step::SelectDevices,
                Step::SelectSources,
                Step::Start
            ]
        );
    }
}

#[tokio::test]
async fn stale_token_denial_or_closed_chooser_never_retries() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = Passwords::new(
        tmp.path().join("test.vault"),
        Arc::new(MemoryKeyring::new()),
    );
    assert!(vault.open());
    vault.set(TYPING_TOKEN, "synthetic-keyboard").unwrap();
    for (code, reason) in [
        (1, Failure::Refused),
        (2, Failure::Closed),
        (0, Failure::NoGrant),
    ] {
        vault.set(VAULT_KEY, "synthetic-stale").unwrap();
        let start = Start::take(&vault, Mode::Startup).unwrap();
        assert!(!vault.contains(VAULT_KEY));
        let mut bus = Fake::new(Some((code, Results::new())));
        bus.restore = Some("synthetic-stale");
        let trace = bus.trace.clone();
        let result = open(bus, pending(), start, CancellationToken::new()).await;
        assert_eq!(result.err(), Some(reason), "response {code}");
        expect_signal(&trace.closed).await;
        assert_eq!(trace.steps.lock().unwrap().len(), 4);
        assert_eq!(
            Start::take(&vault, Mode::Startup).err(),
            Some(Failure::NeedsSetup)
        );
        assert!(vault.holds(TYPING_TOKEN, "synthetic-keyboard"));
    }
}

#[tokio::test]
async fn explicit_repair_then_reconnect_uses_only_the_rotated_token() {
    let tmp = tempfile::tempdir().unwrap();
    let ring = Arc::new(MemoryKeyring::new());
    let path = tmp.path().join("test.vault");
    let vault = Passwords::new(&path, ring.clone());
    assert!(vault.open());
    vault.set(VAULT_KEY, "synthetic-revoked").unwrap();
    for (mode, previous, replacement) in [
        (Mode::Setup, None, "synthetic-first"),
        (Mode::Startup, Some("synthetic-first"), "synthetic-second"),
    ] {
        let start = Start::take(&vault, mode).unwrap();
        let mut response = started(POINTER, true);
        response.insert(
            "restore_token".into(),
            OwnedValue::try_from(Value::from(replacement)).unwrap(),
        );
        let mut bus = Fake::new(Some((0, response)));
        bus.restore = previous;
        let stop = CancellationToken::new();
        let (session, next) = open(bus, pending(), start, stop.clone()).await.unwrap();
        next.unwrap().save(&vault).unwrap();
        assert!(vault.holds(VAULT_KEY, replacement));
        assert!(
            !serde_json::to_string(&session.capabilities())
                .unwrap()
                .contains(replacement)
        );
        stop.cancel();
        assert_eq!(session.ended().await, Failure::Cancelled);
    }
    // A grant can still work when persistence is withdrawn. Never keep
    // using the token that opened that session.
    let start = Start::take(&vault, Mode::Startup).unwrap();
    let mut bus = Fake::new(Some((0, started(KEYBOARD, false))));
    bus.restore = Some("synthetic-second");
    let (session, next) = open(bus, pending(), start, CancellationToken::new())
        .await
        .unwrap();
    assert!(session.capabilities().keyboard);
    assert!(next.is_none());
    assert!(!vault.contains(VAULT_KEY));
    drop(session);

    vault.set(VAULT_KEY, "synthetic-locked").unwrap();
    ring.set_locked(true);
    let locked = Passwords::new(path, ring);
    assert!(!locked.open());
    assert_eq!(
        Start::take(&locked, Mode::Startup).err(),
        Some(Failure::Vault)
    );
}

#[tokio::test]
async fn lock_revocation_and_service_loss_retire_live_grants() {
    for reason in [Failure::Locked, Failure::Closed, Failure::ServiceLost] {
        let (signal, lost) = oneshot::channel();
        let bus = Fake::new(Some((0, started(POINTER, true))));
        let trace = bus.trace.clone();
        let (session, _) = open(
            bus,
            async { lost.await.unwrap() },
            Start(None),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        signal.send(reason).unwrap();
        expect_signal(&trace.closed).await;
        assert_eq!(
            session.capabilities(),
            Capabilities::default(),
            "{reason:?}"
        );
        assert!(session.sources().is_empty());
        assert!(session.take_pipewire().is_none());
        assert_eq!(session.ended().await, reason);
    }
}

#[tokio::test(start_paused = true)]
async fn pending_chooser_is_bounded_and_cancelled_even_on_owner_death() {
    for reason in [
        Failure::TimedOut,
        Failure::Cancelled,
        Failure::Locked,
        Failure::ServiceLost,
        Failure::Closed,
    ] {
        let (signal, lost) = oneshot::channel();
        let bus = Fake::new(None);
        let trace = bus.trace.clone();
        let stop = CancellationToken::new();
        let opening = tokio::spawn(open(
            bus,
            async { lost.await.unwrap() },
            Start(None),
            stop.clone(),
        ));
        expect_signal(&trace.chooser).await;
        match reason {
            Failure::TimedOut => tokio::time::advance(CHOOSER).await,
            Failure::Cancelled => stop.cancel(),
            Failure::Closed => opening.abort(), // owner vanished
            _ => signal.send(reason).unwrap(),
        }
        expect_signal(&trace.closed).await;
        if reason == Failure::Closed {
            assert!(opening.await.is_err());
        } else {
            assert_eq!(opening.await.unwrap().err(), Some(reason));
        }
        assert_eq!(trace.steps.lock().unwrap().len(), 4, "{reason:?}");
    }
}

#[tokio::test]
async fn private_channel_rotates_once_and_retires_status_on_lock_or_cancel() {
    use crate::desktop::worker::wire::receive;
    use tokio::net::UnixStream as Socket;

    let tmp = tempfile::tempdir().unwrap();
    let vault = Arc::new(Passwords::new(
        tmp.path().join("test.vault"),
        Arc::new(MemoryKeyring::new()),
    ));
    assert!(vault.open());
    for mode in [Mode::Setup, Mode::Startup] {
        let (client, mut server) = Socket::pair().unwrap();
        let (status, mut state) = watch::channel(Status::Opening);
        let stop = CancellationToken::new();
        let owner = tokio::spawn(channel::owner(
            client,
            vault.clone(),
            mode,
            status,
            stop.clone(),
        ));
        let (signal, lost) = oneshot::channel();
        let mut response = started(POINTER, false);
        response.insert(
            "restore_token".into(),
            OwnedValue::try_from(Value::from("rotated")).unwrap(),
        );
        let mut bus = Fake::new((mode == Mode::Setup).then_some((0, response)));
        if mode == Mode::Startup {
            bus.restore = Some("rotated");
        }
        let trace = bus.trace.clone();
        let worker = tokio::spawn(async move {
            receive::<()>(&mut server).await.unwrap();
            channel::serve(
                &mut server,
                bus,
                async { lost.await.unwrap() },
                crate::desktop::screen::channel().0,
                crate::desktop::hands::slot().0,
            )
            .await;
        });
        expect_signal(&trace.chooser).await;
        let reason = if mode == Mode::Setup {
            timeout(QUIET, state.changed()).await.unwrap().unwrap();
            assert!(
                matches!(*state.borrow(), Status::Active { granted, saved: true } if granted.pointer)
            );
            assert!(vault.holds(VAULT_KEY, "rotated"));
            signal.send(Failure::Locked).unwrap();
            Failure::Locked
        } else {
            assert!(!vault.contains(VAULT_KEY));
            stop.cancel();
            Failure::Cancelled
        };
        timeout(QUIET, owner).await.unwrap().unwrap();
        timeout(QUIET, worker).await.unwrap().unwrap();
        expect_signal(&trace.closed).await;
        assert_eq!(*state.borrow(), Status::Ended(reason));
    }
}
