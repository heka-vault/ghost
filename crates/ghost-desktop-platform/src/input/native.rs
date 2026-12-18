use super::keymap::Keys;
use super::state::{Code, State};
use super::{EisInput, Failure, PointerGuard, pointer, portal};
use futures::Stream;
use reis::{
    ei,
    event::{self, DeviceCapability as Cap, EiEvent},
};
use rustix::time::{ClockId, clock_gettime};
use std::collections::{BTreeMap, HashMap};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use zbus::{Proxy, zvariant};

const OPEN: Duration = Duration::from_secs(5);
const MAX_FRAMES: usize = 24;
const MAX_DEVICES: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Action {
    Absolute([f64; 2]),
    Relative([f64; 2]),
    Scroll([i32; 2]),
    Edge(Code, bool),
}

struct Device {
    protocol: event::Device,
    resumed: bool,
    keys: Option<Keys>,
    modifiers: Option<(u32, u32)>,
}

pub(super) struct Native {
    socket: UnixStream,
    connection: event::Connection,
    stop: CancellationToken,
    terminated: CancellationToken,
    grant: portal::Capabilities,
    sources: Vec<portal::Source>,
    seat: Option<event::Seat>,
    devices: BTreeMap<u64, Device>,
    sequence: u32,
    clock: Instant,
    state: State,
    used: bool,
    text: bool,
    closed: bool,
}

pub(super) async fn connect<S: portal::SessionHandle>(
    session: S,
    stop: CancellationToken,
) -> Result<EisInput, Failure> {
    let remote = session.remote_desktop().ok_or(Failure::Unavailable)?;
    let grant = session.capabilities();
    let sources = session.sources();
    let options = HashMap::<&str, zvariant::Value<'_>>::new();
    let open = async {
        let proxy = Proxy::new(
            &remote.connection,
            remote.destination.as_str(),
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.RemoteDesktop",
        )
        .await?;
        proxy
            .call::<_, _, zvariant::OwnedFd>("ConnectToEIS", &(&remote.handle, options))
            .await
    };
    let fd = tokio::select! {
        biased;
        _ = stop.cancelled() => return Err(Failure::Unavailable),
        _ = session.wait_ended() => return Err(Failure::Unavailable),
        result = tokio::time::timeout(OPEN, open) => result.map_err(|_| Failure::Unavailable)?
            .map_err(|_| Failure::Unavailable)?,
    };
    launch(
        UnixStream::from(std::os::fd::OwnedFd::from(fd)),
        grant,
        sources,
        Some(session),
        stop,
    )
    .await
}

pub(super) async fn launch<S: portal::SessionHandle>(
    socket: UnixStream,
    grant: portal::Capabilities,
    sources: Vec<portal::Source>,
    session: Option<S>,
    stop: CancellationToken,
) -> Result<EisInput, Failure> {
    // reis' tracing includes raw keycodes, which can disclose typed text.
    if std::env::var_os("REIS_DEBUG").is_some_and(|value| !value.is_empty()) {
        return Err(Failure::Unavailable);
    }
    let stop = stop.child_token();
    let terminated = CancellationToken::new();
    let thread_terminated = terminated.clone();
    let pending = stop.clone().drop_guard();
    let thread_stop = stop.clone();
    let (ready, result) = oneshot::channel();
    // reis' high-level converter is !Send. This thread also keeps emergency
    // release and the hold watchdog independent of the request worker/runtime.
    std::thread::Builder::new()
        .name("ghost-eis".into())
        .spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            runtime.block_on(run(
                socket,
                grant,
                sources,
                session,
                thread_stop,
                thread_terminated,
                ready,
            ));
        })
        .map_err(|_| Failure::Unavailable)?;
    let shared = result.await.map_err(|_| Failure::Unavailable)?;
    pending.disarm();
    Ok(EisInput {
        shared,
        stop,
        terminated,
    })
}

async fn run<S: portal::SessionHandle>(
    socket: UnixStream,
    grant: portal::Capabilities,
    sources: Vec<portal::Source>,
    session: Option<S>,
    stop: CancellationToken,
    terminated: CancellationToken,
    ready: oneshot::Sender<Arc<Mutex<Native>>>,
) {
    let ended = async {
        match session.as_ref() {
            Some(session) => {
                session.wait_ended().await;
            }
            None => std::future::pending::<()>().await,
        }
    };
    tokio::pin!(ended);
    let Ok(transport) = socket.try_clone() else {
        return;
    };
    let Ok(context) = ei::Context::new(transport) else {
        return;
    };
    let handshake = context.handshake_tokio("Ghost", ei::handshake::ContextType::Sender);
    let (connection, mut events) = tokio::select! {
        biased;
        _ = stop.cancelled() => return,
        () = &mut ended => return,
        result = tokio::time::timeout(OPEN, handshake) => match result {
            Ok(Ok(value)) => value,
            _ => return,
        },
    };
    let shared = Arc::new(Mutex::new(Native {
        socket,
        connection,
        stop: stop.clone(),
        terminated,
        grant,
        sources,
        seat: None,
        devices: BTreeMap::new(),
        sequence: 0,
        clock: Instant::now(),
        state: State::default(),
        used: false,
        text: false,
        closed: false,
    }));
    let _disconnect_on_unwind = DisconnectOnDrop(shared.clone());
    if ready.send(shared.clone()).is_err() {
        return;
    }
    let mut watchdog = tokio::time::interval(Duration::from_millis(10));
    watchdog.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let release = loop {
        tokio::select! {
            biased;
            _ = stop.cancelled() => break true,
            () = &mut ended => break false,
            _ = watchdog.tick() => {
                let native = shared.lock().unwrap();
                if native.state.expired(native.clock.elapsed()) { break true; }
            }
            keep = std::future::poll_fn(|cx| {
                let mut native = shared.lock().unwrap();
                match Pin::new(&mut events).poll_next(cx) {
                    Poll::Ready(Some(Ok(event))) => Poll::Ready(native.event(event)),
                    Poll::Ready(_) => Poll::Ready(false),
                    Poll::Pending => Poll::Pending,
                }
            }) => if !keep { break false; },
        }
    };
    shared.lock().unwrap().retire(release);
}

struct DisconnectOnDrop(Arc<Mutex<Native>>);

impl Drop for DisconnectOnDrop {
    fn drop(&mut self) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retire(false);
    }
}

fn button_code(button: pointer::Button) -> Code {
    Code::Button(match button {
        pointer::Button::Left => 0x110,
        pointer::Button::Right => 0x111,
    })
}

impl Native {
    fn event(&mut self, event: EiEvent) -> bool {
        match event {
            EiEvent::SeatAdded(evt) if self.seat.is_none() => {
                let mut caps = Default::default();
                if self.grant.pointer {
                    caps |= Cap::Pointer | Cap::Button | Cap::Scroll;
                    if self.grant.screen {
                        caps |= Cap::PointerAbsolute;
                    }
                }
                if self.grant.keyboard {
                    caps |= Cap::Keyboard;
                }
                evt.seat.bind_capabilities(caps);
                self.seat = Some(evt.seat);
            }
            EiEvent::SeatAdded(_)
            | EiEvent::SeatRemoved(_)
            | EiEvent::Disconnected(_)
            | EiEvent::DeviceRemoved(_) => return false,
            EiEvent::DeviceAdded(evt) => {
                if self.used
                    || self.seat.as_ref() != Some(evt.device.seat())
                    || self.devices.len() >= MAX_DEVICES
                    || evt.device.regions().len() > 16
                {
                    return false;
                }
                self.sequence += 1;
                self.devices.insert(
                    u64::from(self.sequence),
                    Device {
                        keys: evt.device.keymap().and_then(Keys::read),
                        protocol: evt.device,
                        resumed: false,
                        modifiers: None,
                    },
                );
            }
            EiEvent::DeviceResumed(evt) => {
                let Some((&sequence, device)) = self
                    .devices
                    .iter_mut()
                    .find(|(_, device)| device.protocol == evt.device)
                else {
                    return false;
                };
                if self.used && !device.resumed {
                    return false;
                }
                if !device.resumed {
                    device
                        .protocol
                        .device()
                        .start_emulating(self.connection.serial(), sequence as u32);
                    device.resumed = true;
                }
            }
            EiEvent::DevicePaused(evt) => {
                if self
                    .devices
                    .values()
                    .any(|device| device.resumed && device.protocol == evt.device)
                {
                    return false;
                }
            }
            EiEvent::KeyboardModifiers(evt) => {
                let Some(device) = self
                    .devices
                    .values_mut()
                    .find(|device| device.protocol == evt.device)
                else {
                    return false;
                };
                device.modifiers = Some((evt.group, evt.depressed | evt.latched | evt.locked));
            }
            _ => {}
        }
        self.connection.flush().is_ok()
    }

    #[cfg(test)]
    pub(super) fn advance_fixture_clock(&mut self, elapsed: Duration) {
        self.clock -= elapsed;
    }

    fn ready(&self) -> Result<(), Failure> {
        if self.closed || self.stop.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        if self.state.expired(self.clock.elapsed()) {
            return Err(Failure::Unavailable);
        }
        Ok(())
    }

    fn unique(&self, cap: Cap) -> Option<u64> {
        let mut ids = self
            .devices
            .iter()
            .filter(|(_, device)| device.protocol.has_capability(cap));
        let (&id, device) = ids.next()?;
        (device.resumed && ids.next().is_none()).then_some(id)
    }

    fn has(&self, id: u64, cap: Cap) -> bool {
        self.devices
            .get(&id)
            .is_some_and(|device| device.resumed && device.protocol.has_capability(cap))
    }

    fn target_device(&self, target: Option<pointer::Target>, cap: Cap) -> Option<u64> {
        // Mutter advertises button/scroll on both the absolute and relative
        // pointer. A verified absolute target selects its owning device.
        target
            .map(|t| t.region.device)
            .filter(|&id| self.has(id, cap))
            .or_else(|| self.unique(cap))
    }

    pub(super) fn clean_keyboard(&self) -> Result<(u64, &Keys, u32), Failure> {
        self.ready()?;
        let id = self.unique(Cap::Keyboard).ok_or(Failure::Unavailable)?;
        let device = &self.devices[&id];
        let (group, mods) = device.modifiers.ok_or(Failure::Unavailable)?;
        if mods != 0 || self.state.held().next().is_some() {
            return Err(Failure::Busy);
        }
        Ok((id, device.keys.as_ref().ok_or(Failure::Unavailable)?, group))
    }

    pub(super) fn begin_text(&mut self) -> Result<(), Failure> {
        if self.text {
            return Err(Failure::Busy);
        }
        self.text = true;
        Ok(())
    }

    pub(super) fn end_text(&mut self) {
        self.text = false;
    }

    pub(super) fn region(&self, node: u32, shell_stage: pointer::Rect) -> Option<pointer::Region> {
        self.ready().ok()?;
        if !self.grant.screen || !self.grant.pointer {
            return None;
        }
        let source = self.sources.iter().find(|source| source.node == node)?;
        let id = source.mapping_id.as_deref()?;
        if self
            .sources
            .iter()
            .filter(|source| source.node == node || source.mapping_id.as_deref() == Some(id))
            .count()
            != 1
        {
            return None;
        }
        let regions = self
            .devices
            .iter()
            .filter(|(_, d)| d.protocol.has_capability(Cap::PointerAbsolute))
            .flat_map(|(&device, d)| {
                d.protocol
                    .regions()
                    .iter()
                    .map(move |region| (device, region))
            });
        let mut matching = regions
            .clone()
            .filter(|(_, r)| r.mapping_id.as_deref() == Some(id));
        let (device, region) = matching.next()?;
        if matching.next().is_some()
            || !self.has(device, Cap::PointerAbsolute)
            || regions.filter(|(_, other)| overlap(region, other)).count() != 1
        {
            return None;
        }
        pointer::map_region(
            source,
            shell_stage,
            id,
            [region.x, region.y],
            [region.width, region.height],
            device,
        )
    }

    pub(super) fn guard(
        &self,
        target: pointer::Target,
        require_here: bool,
        check: &PointerGuard,
    ) -> Result<(), Failure> {
        self.ready()?;
        if self.region(target.region.node, target.region.stage) != Some(target.region)
            || !target.region.stage.contains(target.stage)
            || !check(target, require_here)
        {
            return Err(Failure::Changed);
        }
        Ok(())
    }

    pub(super) fn pointer_capabilities(&self, target: pointer::Target) -> pointer::Capabilities {
        if self.region(target.region.node, target.region.stage) != Some(target.region) {
            return pointer::Capabilities::default();
        }
        pointer::Capabilities {
            absolute: true,
            button: self.target_device(Some(target), Cap::Button).is_some(),
            scroll: self.target_device(Some(target), Cap::Scroll).is_some(),
            keyboard: self.clean_keyboard().is_ok(),
            // Require native app-specific evidence before enabling Escape on Stop.
            escape_cancels_drag: false,
        }
    }

    pub(super) fn pointer_send(
        &mut self,
        target: pointer::Target,
        inputs: &[pointer::Input],
    ) -> Result<(), Failure> {
        if inputs.len() > MAX_FRAMES {
            return Err(Failure::Unavailable);
        }
        let actions = inputs
            .iter()
            .map(|input| match *input {
                pointer::Input::Absolute { device, position }
                    if device == target.region.device && position == target.eis() =>
                {
                    Ok(Action::Absolute(position))
                }
                pointer::Input::Button(button, down) => Ok(Action::Edge(button_code(button), down)),
                pointer::Input::Scroll(delta) => Ok(Action::Scroll(delta)),
                pointer::Input::Key(code, down) => Ok(Action::Edge(Code::Key(code), down)),
                _ => Err(Failure::Changed),
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.submit(Some(target), &actions, false)
    }

    pub(super) fn pointer_release(&mut self, inputs: &[pointer::Input]) -> Result<(), Failure> {
        for input in inputs {
            let code = match *input {
                pointer::Input::Button(button, false) => button_code(button),
                pointer::Input::Key(key, false) => Code::Key(key),
                _ => {
                    self.retire(true);
                    return Err(Failure::Uncertain);
                }
            };
            if self.state.held().any(|(held, _)| held == code) && !self.release_code(code) {
                self.retire(false);
                return Err(Failure::Uncertain);
            }
        }
        Ok(())
    }

    fn release_code(&mut self, code: Code) -> bool {
        self.state
            .edge(code, false, 0, self.clock.elapsed())
            .is_some_and(|id| {
                self.frame(id, Action::Edge(code, false)) && self.connection.flush().is_ok()
            })
    }

    pub(super) fn retire(&mut self, release: bool) {
        if self.closed {
            return;
        }
        if release {
            let codes = self.state.held().map(|(code, _)| code).collect::<Vec<_>>();
            for code in codes {
                if !self.release_code(code) {
                    break;
                }
            }
        }
        self.closed = true;
        self.state = State::default();
        let _ = self.socket.shutdown(Shutdown::Both);
        self.stop.cancel();
        self.terminated.cancel();
    }

    pub(super) fn submit(
        &mut self,
        target: Option<pointer::Target>,
        actions: &[Action],
        text: bool,
    ) -> Result<(), Failure> {
        self.ready()?;
        if self.text != text {
            return Err(Failure::Busy);
        }
        if actions.is_empty() || actions.len() > MAX_FRAMES {
            return Err(Failure::Unavailable);
        }
        let now = self.clock.elapsed();
        let mut state = self.state.clone();
        let mut planned = Vec::with_capacity(actions.len());
        let mut paced = 0;
        for &action in actions {
            let device = match action {
                Action::Absolute(position) => target
                    .filter(|t| in_wire_region(*t, position))
                    .map(|t| t.region.device)
                    .filter(|&id| self.has(id, Cap::PointerAbsolute)),
                Action::Relative([x, y])
                    if [x, y].iter().all(|n| n.abs() <= 128.0)
                        && target.is_some_and(|t| {
                            t.region.stage.contains([t.stage[0] + x, t.stage[1] + y])
                        }) =>
                {
                    self.unique(Cap::Pointer)
                }
                Action::Scroll([x, y]) if [x, y].iter().all(|n| (-8..=8).contains(n)) => {
                    self.target_device(target, Cap::Scroll)
                }
                Action::Edge(code, false) => state.edge(code, false, 0, now),
                Action::Edge(code, true) => {
                    let id = match code {
                        Code::Button(_) => self.target_device(target, Cap::Button),
                        Code::Key(key) => self.unique(Cap::Keyboard).filter(|id| {
                            self.devices[id]
                                .keys
                                .as_ref()
                                .is_some_and(|keys| keys.contains(key))
                        }),
                    }
                    .ok_or(Failure::Unavailable)?;
                    state.edge(code, true, id, now)
                }
                _ => None,
            }
            .ok_or(Failure::Unavailable)?;
            paced += u32::from(!matches!(action, Action::Edge(_, false)));
            planned.push((device, action));
        }
        if !state.charge(now, paced) && paced != 0 {
            return Err(Failure::Busy);
        }
        for (device, action) in planned {
            if !self.frame(device, action) {
                self.retire(false);
                return Err(Failure::Uncertain);
            }
        }
        if self.connection.flush().is_err() {
            self.retire(false);
            return Err(Failure::Uncertain);
        }
        self.state = state;
        self.used = true;
        Ok(())
    }

    fn frame(&self, id: u64, action: Action) -> bool {
        let Some(device) = self.devices.get(&id).filter(|device| device.resumed) else {
            return false;
        };
        let device = &device.protocol;
        let sent = match action {
            Action::Absolute([x, y]) => device
                .interface::<ei::PointerAbsolute>()
                .map(|p| p.motion_absolute(x as f32, y as f32)),
            Action::Relative([x, y]) => device
                .interface::<ei::Pointer>()
                .map(|p| p.motion_relative(x as f32, y as f32)),
            Action::Scroll([x, y]) => device
                .interface::<ei::Scroll>()
                .map(|s| s.scroll_discrete(x * 120, y * 120)),
            Action::Edge(Code::Button(code), down) => device.interface::<ei::Button>().map(|b| {
                use ei::button::ButtonState::{Press, Released};
                b.button(code, if down { Press } else { Released });
            }),
            Action::Edge(Code::Key(code), down) => device.interface::<ei::Keyboard>().map(|k| {
                use ei::keyboard::KeyState::{Press, Released};
                k.key(code, if down { Press } else { Released });
            }),
        };
        if sent.is_none() {
            return false;
        }
        let t = clock_gettime(ClockId::Monotonic);
        let micros = t.tv_sec as u64 * 1_000_000 + t.tv_nsec as u64 / 1_000;
        device.device().frame(self.connection.serial(), micros);
        true
    }
}

fn overlap(a: &event::Region, b: &event::Region) -> bool {
    fn axis(a: u32, aw: u32, b: u32, bw: u32) -> bool {
        u64::from(a) < u64::from(b) + u64::from(bw) && u64::from(b) < u64::from(a) + u64::from(aw)
    }
    axis(a.x, a.width, b.x, b.width) && axis(a.y, a.height, b.y, b.height)
}

fn in_wire_region(target: pointer::Target, [x, y]: [f64; 2]) -> bool {
    let [left, top, _, _] = target.region.stage.0;
    let [origin_x, origin_y] = target.region.eis_origin;
    target.region.stage.contains([
        f64::from(x as f32) - f64::from(origin_x) + f64::from(left),
        f64::from(y as f32) - f64::from(origin_y) + f64::from(top),
    ])
}
