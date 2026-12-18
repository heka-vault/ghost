//! Sender-mode EIS input for a single, already granted GNOME portal session.

mod keymap;
mod native;
mod state;
#[cfg(test)]
mod tests;
mod text;

use super::{pointer, portal};
use native::{Action, Native};
use state::Code;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub use pointer::Failure;
pub use text::TextMode;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExplicitKey {
    Enter,
    Tab,
    Escape,
    /// Text entry's caret motion and correction (textinput::Key).
    Left,
    Right,
    Backspace,
}

impl ExplicitKey {
    fn keysym(self) -> u32 {
        match self {
            Self::Enter => 0xff0d,
            Self::Tab => 0xff09,
            Self::Escape => 0xff1b,
            Self::Left => 0xff51,
            Self::Right => 0xff53,
            Self::Backspace => 0xff08,
        }
    }
}

pub type PointerGuard = dyn Fn(pointer::Target, bool) -> bool + Send + Sync;

pub struct EisInput {
    shared: Arc<Mutex<Native>>,
    stop: CancellationToken,
    terminated: CancellationToken,
}

impl fmt::Debug for EisInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EisInput").finish_non_exhaustive()
    }
}

impl EisInput {
    /// Consumes this portal generation, including on handshake failure.
    /// Cancel the token on Stop, command cancellation, or worker loss.
    pub async fn connect<S: portal::SessionHandle>(
        session: S,
        stop: CancellationToken,
    ) -> Result<Self, Failure> {
        native::connect(session, stop).await
    }

    /// A connection from an EIS socket the caller already holds, for the
    /// disposable native checks that use Mutter's RemoteDesktop directly.
    #[cfg(any(test, feature = "test-helpers"))]
    pub async fn from_socket(
        socket: std::os::unix::net::UnixStream,
        grant: portal::Capabilities,
        sources: Vec<portal::Source>,
        stop: CancellationToken,
    ) -> Result<Self, Failure> {
        native::launch::<NoSession>(socket, grant, sources, None, stop).await
    }

    /// Install one adapter in the pointer owner. The guard must read fresh,
    /// trusted Shell state synchronously, including pointer position when
    /// require_here is true. It must be bounded and must not call EisInput.
    pub fn pointer_seat(&self, guard: Arc<PointerGuard>) -> EisSeat {
        EisSeat {
            shared: self.shared.clone(),
            guard,
        }
    }

    /// Join verified Shell logical geometry to the portal stream and EIS region.
    /// The pointer owner's landmark helper then uses Capture::project.
    pub fn region(&self, node: u32, shell_stage: pointer::Rect) -> Option<pointer::Region> {
        self.shared.lock().unwrap().region(node, shell_stage)
    }

    /// Relative motion in logical units. Revalidate the scene and resulting
    /// action scope separately from the compositor's asynchronous placement.
    pub fn relative(
        &self,
        target: pointer::Target,
        delta: [f64; 2],
        guard: &PointerGuard,
    ) -> Result<(), Failure> {
        let mut native = self.shared.lock().unwrap();
        native.guard(target, true, guard)?;
        native.submit(Some(target), &[Action::Relative(delta)], false)
    }

    /// Linux evdev keycode from the compositor-provided keymap.
    pub fn keycode(
        &self,
        code: u32,
        down: bool,
        focused: impl FnOnce() -> bool,
    ) -> Result<(), Failure> {
        let mut native = self.shared.lock().unwrap();
        if down && !focused() {
            return Err(Failure::Changed);
        }
        native.submit(None, &[Action::Edge(Code::Key(code), down)], false)
    }

    pub fn press(&self, key: ExplicitKey, focused: impl FnOnce() -> bool) -> Result<(), Failure> {
        let mut native = self.shared.lock().unwrap();
        if !focused() {
            return Err(Failure::Changed);
        }
        let (_, keys, group) = native.clean_keyboard()?;
        let code = keys
            .symbol(group, key.keysym(), false)
            .ok_or(Failure::Unavailable)?;
        native.submit(None, &text::tap(code), false)
    }

    /// Preflight the entire string before the first key. Recheck focus, keymap
    /// and modifiers between scalars. A partially sent string is uncertain.
    /// Dropping an in-flight future retires the connection.
    pub async fn type_text(
        &self,
        value: &str,
        mode: TextMode,
        focused: impl Fn() -> bool,
    ) -> Result<(), Failure> {
        let (device, group, plan) = {
            let mut native = self.shared.lock().unwrap();
            let (device, keys, group) = native.clean_keyboard()?;
            let plan = text::plan(value, mode, |sym, shifted| keys.symbol(group, sym, shifted))?;
            native.begin_text()?;
            (device, group, plan)
        };
        let mut lease = TextLease {
            input: self,
            sent: false,
        };
        for (index, scalar) in plan.iter().enumerate() {
            if index != 0 {
                tokio::select! {
                    biased;
                    _ = self.stop.cancelled() => return Err(Failure::Uncertain),
                    _ = tokio::time::sleep(Duration::from_millis(80)) => {}
                }
            }
            let result = {
                let mut native = self.shared.lock().unwrap();
                let checked = native
                    .clean_keyboard()
                    .map(|(current, _, layout)| (current, layout));
                checked.and_then(|(current, layout)| {
                    if current != device || layout != group || !focused() {
                        return Err(Failure::Changed);
                    }
                    native.submit(None, scalar, true)
                })
            };
            if let Err(error) = result {
                return Err(if lease.sent {
                    Failure::Uncertain
                } else {
                    error
                });
            }
            lease.sent = true;
        }
        lease.sent = false;
        Ok(())
    }

    /// Priority local Stop. Releases without focus or pointer evidence and
    /// retires the session. Opening another session requires a new grant attempt.
    pub fn stop(&self) {
        self.shared.lock().unwrap().retire(true);
    }

    /// Resolves after release or socket shutdown, including external cancellation.
    pub async fn ended(&self) {
        self.terminated.cancelled().await;
    }
}

impl Drop for EisInput {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(any(test, feature = "test-helpers"))]
struct NoSession;

#[cfg(any(test, feature = "test-helpers"))]
impl portal::SessionHandle for NoSession {
    fn remote_desktop(&self) -> Option<portal::RemoteDesktop> {
        None
    }

    fn capabilities(&self) -> portal::Capabilities {
        portal::Capabilities::default()
    }

    fn sources(&self) -> Vec<portal::Source> {
        Vec::new()
    }

    async fn wait_ended(&self) {
        std::future::pending::<()>().await;
    }
}

struct TextLease<'a> {
    input: &'a EisInput,
    sent: bool,
}

impl Drop for TextLease<'_> {
    fn drop(&mut self) {
        let mut native = self.input.shared.lock().unwrap();
        if self.sent {
            native.retire(true);
        }
        native.end_text();
    }
}

pub struct EisSeat {
    shared: Arc<Mutex<Native>>,
    guard: Arc<PointerGuard>,
}

impl pointer::Seat for EisSeat {
    fn capabilities(&self, target: pointer::Target) -> pointer::Capabilities {
        self.shared.lock().unwrap().pointer_capabilities(target)
    }

    fn send(
        &mut self,
        target: pointer::Target,
        require_here: bool,
        inputs: &[pointer::Input],
    ) -> Result<(), Failure> {
        let mut native = self.shared.lock().unwrap();
        native.guard(target, require_here, self.guard.as_ref())?;
        native.pointer_send(target, inputs)
    }

    fn release(&mut self, inputs: &[pointer::Input]) -> Result<(), Failure> {
        self.shared.lock().unwrap().pointer_release(inputs)
    }

    fn close(&mut self) {
        self.shared.lock().unwrap().retire(true);
    }
}
