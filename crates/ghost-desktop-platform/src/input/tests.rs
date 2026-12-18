use super::*;
use pointer::Seat;
use reis::{
    PendingRequestResult, eis,
    handshake::EisHandshaker,
    request::{DeviceCapability as Cap, EisRequest, EisRequestConverter},
};
use std::collections::HashMap;
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use tokio::io::unix::AsyncFd;
use tokio::time::{sleep, timeout};
use zbus::{
    Proxy,
    zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Value},
};

const KEYMAP: &[u8] = include_bytes!("../../../../tools/desktop-access/input/keymap.xkb");
const STAGE: pointer::Rect = pointer::Rect([-800, 0, 800, 600]);

fn source(mapping: &str, stage: pointer::Rect) -> portal::Source {
    let [x, y, w, h] = stage.0;
    portal::Source {
        node: 1,
        source_type: Some(1),
        id: None,
        mapping_id: Some(mapping.to_owned()),
        position: Some((x, y)),
        size: Some((w, h)),
    }
}

async fn fake_peer(
    socket: UnixStream,
    mut commands: tokio::sync::mpsc::Receiver<&'static str>,
    observed: tokio::sync::mpsc::UnboundedSender<(u32, bool)>,
) {
    // SAFETY: the context owns the socket, and the AsyncFd owns the context
    // until it is dropped; nothing else closes or reuses the descriptor.
    let context = unsafe { AsyncFd::register(eis::Context::new(socket).unwrap()) }
        .map_err(std::io::Error::from)
        .unwrap();
    let mut handshake = EisHandshaker::new(context.get_ref(), 1);
    context.get_ref().flush().unwrap();
    let mut converter: Option<EisRequestConverter> = None;
    let mut device: Option<reis::request::Device> = None;
    loop {
        let mut readable = tokio::select! {
            fd = context.readable() => fd.unwrap(),
            command = commands.recv() => {
                match command {
                    Some("device pause") => device.as_ref().unwrap().paused(),
                    Some("device removed") => device.as_ref().unwrap().remove(),
                    _ => return,
                }
                let _ = context.get_ref().flush();
                continue;
            }
        };
        if context.get_ref().read().is_err() {
            return;
        }
        readable.clear_ready();
        while let Some(event) = context.get_ref().pending_request() {
            let PendingRequestResult::Request(event) = event else {
                panic!("invalid fake EIS request");
            };
            if let Some(converter) = converter.as_mut() {
                converter.handle_request(event).unwrap();
                while let Some(request) = converter.next_request() {
                    match request {
                        EisRequest::Bind(bind) => {
                            assert_eq!(
                                bind.capabilities,
                                Cap::PointerAbsolute
                                    | Cap::Pointer
                                    | Cap::Button
                                    | Cap::Keyboard
                                    | Cap::Scroll
                            );
                            let mut file = tempfile::tempfile().unwrap();
                            file.write_all(KEYMAP).unwrap();
                            let keyboard = bind.seat.add_device(
                                Some("fixture keyboard"),
                                eis::device::DeviceType::Virtual,
                                Cap::Keyboard.into(),
                                |device| {
                                    device.interface::<eis::Keyboard>().unwrap().keymap(
                                        eis::keyboard::KeymapType::Xkb,
                                        KEYMAP.len() as u32,
                                        file.as_fd(),
                                    );
                                },
                            );
                            keyboard.resumed();
                            converter.handle().with_next_serial(|serial| {
                                keyboard
                                    .interface::<eis::Keyboard>()
                                    .unwrap()
                                    .modifiers(serial, 0, 0, 0, 0);
                            });
                            let relative = bind.seat.add_device(
                                Some("fixture relative"),
                                eis::device::DeviceType::Virtual,
                                Cap::Pointer | Cap::Button | Cap::Scroll,
                                |_| {},
                            );
                            relative.resumed();
                            let bound = bind.seat.add_device(
                                Some("fixture"),
                                eis::device::DeviceType::Virtual,
                                Cap::PointerAbsolute | Cap::Button | Cap::Scroll,
                                |device| {
                                    device.device().region_mapping_id("monitor");
                                    device.device().region(0, 0, 800, 600, 2.0);
                                },
                            );
                            bound.resumed();
                            device = Some(bound);
                        }
                        EisRequest::PointerMotionAbsolute(motion) => {
                            assert_eq!([motion.dx_absolute, motion.dy_absolute], [400.0, 300.0]);
                            observed.send((0, true)).unwrap();
                        }
                        EisRequest::PointerMotion(motion) => {
                            assert_eq!([motion.dx, motion.dy], [5.0, -3.0]);
                            observed.send((2, true)).unwrap();
                        }
                        EisRequest::ScrollDiscrete(scroll) => {
                            assert_eq!([scroll.discrete_dx, scroll.discrete_dy], [0, -120]);
                            observed.send((3, true)).unwrap();
                        }
                        EisRequest::Button(button) => {
                            observed
                                .send((
                                    button.button,
                                    button.state == eis::button::ButtonState::Press,
                                ))
                                .unwrap();
                        }
                        EisRequest::KeyboardKey(key) => observed
                            .send((key.key, key.state == eis::keyboard::KeyState::Press))
                            .unwrap(),
                        _ => {}
                    }
                }
            } else if let Some(response) = handshake.handle_request(event).unwrap() {
                let converted = EisRequestConverter::new(context.get_ref(), response, 1);
                let _ = converted.handle().add_seat(
                    Some("fixture"),
                    Cap::PointerAbsolute | Cap::Pointer | Cap::Button | Cap::Keyboard | Cap::Scroll,
                );
                converter = Some(converted);
            }
        }
        if context.get_ref().flush().is_err() {
            return;
        }
    }
}

async fn until<T>(mut observe: impl FnMut() -> Option<T>) -> T {
    timeout(Duration::from_secs(3), async {
        loop {
            if let Some(value) = observe() {
                return value;
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("fixture did not reach requested state")
}

async fn next_event(
    events: &mut tokio::sync::mpsc::UnboundedReceiver<(u32, bool)>,
) -> Option<(u32, bool)> {
    timeout(Duration::from_secs(2), events.recv())
        .await
        .expect("fake EIS event timed out")
}

#[tokio::test]
async fn fake_eis_maps_monitor_and_releases_on_stop_worker_loss_pause_and_timeout() {
    for reason in [
        "Stop",
        "worker EOF",
        "device pause",
        "device removed",
        "server EOF",
        "hold timeout",
        "uncertain send",
    ] {
        let (client, peer) = UnixStream::pair().unwrap();
        let cut_wire = client.try_clone().unwrap();
        let (pause, commands) = tokio::sync::mpsc::channel(1);
        let (observed, mut events) = tokio::sync::mpsc::unbounded_channel();
        let peer = tokio::spawn(fake_peer(peer, commands, observed));
        let lost = CancellationToken::new();
        let input = native::launch::<NoSession>(
            client,
            portal::Capabilities {
                pointer: true,
                screen: true,
                keyboard: true,
                sources: 1,
            },
            vec![source("monitor", STAGE)],
            None,
            lost.clone(),
        )
        .await
        .unwrap();
        let region = until(|| input.region(1, STAGE)).await;
        assert!(
            input
                .region(1, pointer::Rect([-800, 0, 1600, 1200]))
                .is_none()
        );
        assert!(input.region(2, STAGE).is_none());
        for (key, code) in [
            (ExplicitKey::Enter, 28),
            (ExplicitKey::Tab, 15),
            (ExplicitKey::Escape, 1),
            (ExplicitKey::Left, 105),
            (ExplicitKey::Right, 106),
            (ExplicitKey::Backspace, 14),
        ] {
            input.press(key, || true).unwrap();
            assert_eq!(next_event(&mut events).await, Some((code, true)), "{key:?}");
            assert_eq!(
                next_event(&mut events).await,
                Some((code, false)),
                "{key:?}"
            );
        }
        input
            .type_text("aA", TextMode::Direct, || true)
            .await
            .unwrap();
        for edge in [
            (30, true),
            (30, false),
            (42, true),
            (30, true),
            (30, false),
            (42, false),
        ] {
            assert_eq!(next_event(&mut events).await, Some(edge), "{reason}");
        }
        assert_eq!(
            input.keycode(4096, true, || true),
            Err(Failure::Unavailable)
        );
        input.keycode(30, true, || true).unwrap();
        assert_eq!(next_event(&mut events).await, Some((30, true)), "{reason}");

        assert_eq!(region.eis_origin, [0, 0], "{reason}");
        let target = pointer::Target {
            revision: 3,
            region,
            stage: [-400.0, 300.0],
        };
        let mut seat = input.pointer_seat(Arc::new(|target, _| target.revision == 3));
        let wrong = pointer::Target {
            revision: 2,
            ..target
        };
        assert_eq!(
            seat.send(
                wrong,
                true,
                &[pointer::Input::Button(pointer::Button::Left, true)]
            ),
            Err(Failure::Changed),
            "{reason}"
        );
        assert!(seat.capabilities(target).scroll, "{reason}");
        assert!(
            input
                .relative(target, [f64::NAN, 0.0], &|_, _| true)
                .is_err(),
            "{reason}"
        );
        input.relative(target, [5.0, -3.0], &|_, _| true).unwrap();
        assert_eq!(next_event(&mut events).await, Some((2, true)), "{reason}");
        seat.send(target, true, &[pointer::Input::Scroll([0, -1])])
            .unwrap();
        assert_eq!(next_event(&mut events).await, Some((3, true)), "{reason}");
        seat.send(
            target,
            false,
            &[pointer::Input::Absolute {
                position: target.eis(),
                device: region.device,
            }],
        )
        .unwrap();
        assert_eq!(next_event(&mut events).await, Some((0, true)), "{reason}");
        seat.send(
            target,
            true,
            &[pointer::Input::Button(pointer::Button::Left, true)],
        )
        .unwrap();
        assert_eq!(next_event(&mut events).await, Some((272, true)), "{reason}");
        match reason {
            "Stop" => input.stop(),
            "worker EOF" => lost.cancel(),
            "device pause" | "device removed" | "server EOF" => pause.send(reason).await.unwrap(),
            "hold timeout" => input
                .shared
                .lock()
                .unwrap()
                .advance_fixture_clock(Duration::from_millis(500)),
            "uncertain send" => {
                let mut failing = input.pointer_seat(Arc::new(move |_, _| {
                    cut_wire.shutdown(std::net::Shutdown::Write).unwrap();
                    true
                }));
                assert_eq!(
                    failing.send(
                        target,
                        true,
                        &[pointer::Input::Button(pointer::Button::Right, true)]
                    ),
                    Err(Failure::Uncertain)
                );
            }
            _ => unreachable!(),
        }
        timeout(Duration::from_secs(2), input.ended())
            .await
            .unwrap();
        let cleanup = next_event(&mut events).await;
        match reason {
            "Stop" | "worker EOF" | "hold timeout" => {
                assert_eq!(cleanup, Some((272, false)), "{reason}");
                assert_eq!(next_event(&mut events).await, Some((30, false)), "{reason}");
            }
            _ => assert_eq!(cleanup, None, "{reason}"),
        }
        assert_eq!(
            seat.send(
                target,
                true,
                &[pointer::Input::Button(pointer::Button::Left, true)]
            ),
            Err(Failure::Unavailable),
            "{reason}"
        );
        drop(pause);
        peer.await.unwrap();
    }
}

fn monotonic_us() -> u64 {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1_000
}

#[tokio::test]
#[ignore = "Run tools/desktop-access/input/run.sh with the prebuilt ghostd library test binary"]
async fn native_mutter() {
    let scratch = std::env::var("GHOST_EIS_PROBE").expect("run the isolated Mutter probe script");
    let runtime = format!("{scratch}/runtime");
    assert!(scratch.starts_with("/tmp/ghost-eis-probe."));
    assert_eq!(std::env::var("XDG_RUNTIME_DIR").unwrap(), runtime);
    assert_eq!(std::env::var("WAYLAND_DISPLAY").unwrap(), "ghost-eis-probe");
    let bus = zbus::Connection::session().await.unwrap();
    let remote = "org.gnome.Mutter.RemoteDesktop";
    let service = zbus::fdo::DBusProxy::new(&bus).await.unwrap();
    let pid = service
        .get_connection_unix_process_id(remote.try_into().unwrap())
        .await
        .unwrap();
    assert_eq!(
        pid.to_string(),
        std::env::var("GHOST_EIS_MUTTER_PID").unwrap()
    );
    let environ = std::fs::read(format!("/proc/{pid}/environ")).unwrap();
    assert!(
        environ
            .split(|&byte| byte == 0)
            .any(|part| part == format!("XDG_RUNTIME_DIR={runtime}").as_bytes())
    );

    let root = Proxy::new(&bus, remote, "/org/gnome/Mutter/RemoteDesktop", remote)
        .await
        .unwrap();
    let path: OwnedObjectPath = root.call("CreateSession", &()).await.unwrap();
    let remote = Proxy::new(
        &bus,
        remote,
        path.as_str(),
        "org.gnome.Mutter.RemoteDesktop.Session",
    )
    .await
    .unwrap();
    let session: String = remote.get_property("SessionId").await.unwrap();
    let cast = "org.gnome.Mutter.ScreenCast";
    let root = Proxy::new(&bus, cast, "/org/gnome/Mutter/ScreenCast", cast)
        .await
        .unwrap();
    let options = HashMap::from([("remote-desktop-session-id", Value::from(session.as_str()))]);
    let path: OwnedObjectPath = root.call("CreateSession", &(options,)).await.unwrap();
    let cast_session = Proxy::new(
        &bus,
        cast,
        path.as_str(),
        "org.gnome.Mutter.ScreenCast.Session",
    )
    .await
    .unwrap();
    let path: OwnedObjectPath = cast_session
        .call("RecordMonitor", &("", HashMap::<&str, Value<'_>>::new()))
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
    remote.call::<_, _, ()>("Start", &()).await.unwrap();
    let parameters: HashMap<String, OwnedValue> = stream.get_property("Parameters").await.unwrap();
    let id = <&str>::try_from(&parameters["mapping-id"]).unwrap();
    let grant = portal::Capabilities {
        screen: true,
        keyboard: true,
        pointer: true,
        sources: 1,
    };
    let options = HashMap::from([("device-types", Value::from(3u32))]);
    let fd: OwnedFd = remote.call("ConnectToEIS", &(options,)).await.unwrap();
    let stage = pointer::Rect([0, 0, 800, 600]);
    let input = native::launch::<NoSession>(
        UnixStream::from(std::os::fd::OwnedFd::from(fd)),
        grant,
        vec![source(id, stage)],
        None,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let region = until(|| input.region(1, stage)).await;
    let target = pointer::Target {
        revision: 1,
        region,
        stage: [400.0, 300.0],
    };
    let mut seat = input.pointer_seat(Arc::new(|_, _| true));
    let fixture_events = || {
        std::fs::read_to_string(format!("{scratch}/events.jsonl"))
            .unwrap()
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .collect::<Vec<_>>()
    };
    let start_motion = monotonic_us();
    seat.send(
        target,
        false,
        &[pointer::Input::Absolute {
            device: region.device,
            position: target.eis(),
        }],
    )
    .unwrap();
    sleep(Duration::from_millis(80)).await;
    let start_relative = monotonic_us();
    input.relative(target, [20.0, 0.0], &|_, _| true).unwrap();
    sleep(Duration::from_millis(80)).await;
    let position = until(|| {
        fixture_events().iter().find_map(|event| {
            let x = event["x"].as_f64()?;
            (event["kind"] == "motion" && event["us"].as_u64()? >= start_relative && x > 400.0)
                .then_some([x, event["y"].as_f64()?])
        })
    })
    .await;
    let target = pointer::Target {
        stage: position,
        ..target
    };
    let start_click = monotonic_us();
    seat.send(
        target,
        true,
        &[
            pointer::Input::Button(pointer::Button::Left, true),
            pointer::Input::Button(pointer::Button::Left, false),
        ],
    )
    .unwrap();
    sleep(Duration::from_millis(80)).await;
    let start_scroll = monotonic_us();
    seat.send(target, true, &[pointer::Input::Scroll([0, 1])])
        .unwrap();
    sleep(Duration::from_millis(80)).await;
    let start_text = monotonic_us();
    input
        .type_text("aé🙂中文", TextMode::GtkUnicode, || true)
        .await
        .unwrap();

    let events = until(|| {
        let events = fixture_events();
        events
            .iter()
            .any(|e| e["kind"] == "text" && e["value"] == "aé🙂中文")
            .then_some(events)
    })
    .await;
    for (kind, start) in [
        ("motion", start_motion),
        ("motion", start_relative),
        ("pressed", start_click),
        ("released", start_click),
        ("scroll", start_scroll),
        ("text", start_text),
    ] {
        let event = events
            .iter()
            .find(|e| e["kind"] == kind && e["us"].as_u64().unwrap() >= start)
            .unwrap_or_else(|| panic!("missing {kind}: {events:?}"));
        println!(
            "{kind} arrived after {} µs",
            event["us"].as_u64().unwrap() - start
        );
    }
    input.stop();
    remote.call::<_, _, ()>("Stop", &()).await.unwrap();
}
