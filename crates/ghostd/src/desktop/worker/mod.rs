//! One explicitly started desktop worker per owner. Restart by shutting
//! down the old worker and starting a new one. No operation crosses that
//! boundary. After an uncertain action, inspect the effect before accepting
//! a new instruction.
mod desk;
#[cfg(test)]
pub(crate) use desk::{trial_encoder_sync, trial_hook_for_test};
mod server;
pub(crate) mod wire;

use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ghost_core::passwords::Passwords;
use serde::{Deserialize, Serialize};
use tokio::process::{Child, Command};
use tokio::sync::{Notify, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout, timeout_at};
use tokio_util::sync::CancellationToken;

pub use super::atspi::Failure as ObservationError;
use super::targets::{Choice, Context, Outcome};
use super::windows;
use super::{browser, compositor, edit, hands, overlay, pointer, portal, reader, seat, shell};
pub use server::{Backend, Native, Pixels, serve};
use wire::{Reply, Request, receive, send};

const OWNER: &str = "GHOST_DESKTOP_OWNER";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationId {
    generation: u128,
    revision: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Observation {
    pub id: ObservationId,
    pub context: Context,
    pub choices: Vec<Choice>,
}

#[derive(Clone, Copy)]
pub struct Deadlines {
    pub startup: Duration,
    pub observe: Duration,
    pub perform: Duration,
}

impl Default for Deadlines {
    fn default() -> Self {
        Self {
            startup: Duration::from_secs(5),
            observe: Duration::from_secs(2),
            perform: Duration::from_secs(3),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Unavailable(ObservationError),
    Busy,
    Superseded,
    Stopped,
    TimedOut,
    Lost,
}

struct Job {
    request: Request,
    deadline: Instant,
    result: oneshot::Sender<Result<Reply, Failure>>,
}

#[derive(Default)]
struct Mailbox {
    pending: Mutex<Option<Job>>,
    ready: Notify,
    stop: CancellationToken,
}

pub struct Worker {
    /// The seat worker's live desktop model, pushed on every change.
    world: watch::Receiver<Option<Arc<super::world::Desktop>>>,
    generation: u128,
    deadlines: Deadlines,
    mailbox: Arc<Mailbox>,
    task: JoinHandle<io::Result<()>>,
    grants: watch::Receiver<portal::Status>,
}

fn socket(stream: UnixStream) -> io::Result<tokio::net::UnixStream> {
    stream.set_nonblocking(true)?;
    tokio::net::UnixStream::from_std(stream)
}

impl Worker {
    /// Pass a command for the internal `ghostd --desktop-worker` entry
    /// point or a disposable harness using [serve]. No public listener.
    pub async fn start(command: Command, deadlines: Deadlines) -> io::Result<Self> {
        Self::launch(command, deadlines, None, None).await
    }

    /// A worker for Ghost's own session: one copy of the compositor's four
    /// descriptors at 80–83 of the child, nothing else inherited. The
    /// command must run `serve` with `--seat` (`ghostd --desktop-worker --seat`).
    pub async fn start_seat(
        command: Command,
        deadlines: Deadlines,
        seat: compositor::Descriptors,
    ) -> io::Result<Self> {
        Self::launch(command, deadlines, None, Some(seat)).await
    }

    /// `ghostd --desktop-worker --seat` beside this executable.
    pub async fn start_native_seat(
        seat: compositor::Descriptors,
        deadlines: Deadlines,
    ) -> io::Result<Self> {
        let mut command = Command::new(std::env::current_exe()?);
        command.args(["--desktop-worker", "--seat"]);
        Self::start_seat(command, deadlines, seat).await
    }

    /// Only the native desktop child receives a portal socket. Its stdout
    /// descriptor is reserved for this full-duplex channel, never console IO.
    pub async fn start_native(
        vault: Option<Arc<Passwords>>,
        mode: portal::Mode,
        deadlines: Deadlines,
    ) -> io::Result<Self> {
        let mut command = Command::new(std::env::current_exe()?);
        command.arg("--desktop-worker");
        Self::launch(command, deadlines, vault.map(|v| (v, mode)), None).await
    }

    /// The live desktop model, as of the compositor's last reported change:
    /// windows, focus, the focused text field, outputs, running and
    /// installed applications. No request, no Look: an `Arc` clone. None
    /// until the seat worker has read the compositor once, and for a worker
    /// without Ghost's session.
    pub fn world(&self) -> Option<Arc<super::world::Desktop>> {
        self.world.borrow().clone()
    }

    /// Changes to the model, for a caller that waits for one (a window
    /// that should appear after a launch).
    pub fn world_changes(&self) -> watch::Receiver<Option<Arc<super::world::Desktop>>> {
        self.world.clone()
    }

    pub fn grants(&self) -> watch::Receiver<portal::Status> {
        self.grants.clone()
    }

    async fn launch(
        mut command: Command,
        deadlines: Deadlines,
        grant: Option<(Arc<Passwords>, portal::Mode)>,
        seat: Option<compositor::Descriptors>,
    ) -> io::Result<Self> {
        let seated = seat.is_some();
        if let Some(seat) = seat {
            // SAFETY: only dup2 and fcntl run between fork and exec.
            unsafe {
                command.pre_exec(move || seat.place_in_child());
            }
        }
        let (world_tx, world) = watch::channel(None);
        let (stdout, portal_socket) = if grant.is_some() {
            let (owner, peer) = UnixStream::pair()?;
            command.arg("--portal");
            (Stdio::from(OwnedFd::from(peer)), Some(socket(owner)?))
        } else if seated {
            // The seat worker's stdout is its push line for the model.
            let (owner, peer) = UnixStream::pair()?;
            tokio::spawn(follow_world(socket(owner)?, world_tx));
            (Stdio::from(OwnedFd::from(peer)), None)
        } else {
            (Stdio::null(), None)
        };
        let (parent, child) = UnixStream::pair()?;
        let mut stream = socket(parent)?;
        let mut child = command
            .env_clear()
            .envs(crate::passwords::child_env())
            .env(OWNER, std::process::id().to_string())
            // A worker on renewed endpoints asks for the grant again.
            .envs(seated.then_some((super::world::LINE, "1")))
            .envs(seated.then_some((
                compositor::ENV,
                if compositor::renewed() > 0 {
                    compositor::RENEWED
                } else {
                    "1"
                },
            )))
            .stdin(Stdio::from(OwnedFd::from(child)))
            .stdout(stdout)
            // Diagnostics for a disposable session only (GHOST_SEAT_DEBUG):
            // kinds and numbers, never words or pixels.
            .stderr(if std::env::var_os("GHOST_SEAT_DEBUG").is_some() {
                Stdio::inherit()
            } else {
                Stdio::null()
            })
            .kill_on_drop(true)
            .spawn()?;
        let generation = match timeout(deadlines.startup, receive(&mut stream)).await {
            Ok(Ok(Reply::Ready(generation))) => generation,
            result => {
                child.kill().await?;
                return Err(match result {
                    Err(_) => io::ErrorKind::TimedOut.into(),
                    Ok(Err(error)) => error,
                    _ => io::ErrorKind::InvalidData.into(),
                });
            }
        };
        let mailbox = Arc::new(Mailbox::default());
        let (status, grants) = watch::channel(portal::Status::Off);
        let stop = mailbox.stop.clone();
        let control = supervise(child, stream, mailbox.clone(), generation);
        let task = if let (Some(socket), Some((vault, mode))) = (portal_socket, grant) {
            status.send_replace(portal::Status::Opening);
            tokio::spawn(async move {
                let owner = portal::channel::owner(socket, vault, mode, status, stop);
                let (result, ()) = tokio::join!(control, owner);
                result
            })
        } else {
            tokio::spawn(control)
        };
        Ok(Self {
            world,
            grants,
            generation,
            deadlines,
            mailbox,
            task,
        })
    }

    /// One request to Ghost's own session. A lost reply to an action can't
    /// say whether input landed, so this generation is retired.
    pub async fn seat(&self, request: seat::Request) -> seat::Reply {
        let look = matches!(
            request,
            seat::Request::Look | seat::Request::LookFocused | seat::Request::LookWindow(_)
        );
        // The outer bound for a hung worker only. It must exceed the
        // worker's own waits, which adapt to its measured frame and reply
        // delay (`Desk::patient`): a request cut
        // here kills the worker, and its replacement must renew endpoints.
        let budget = match request {
            seat::Request::Look | seat::Request::LookFocused | seat::Request::LookWindow(_) => {
                self.deadlines.observe.max(Duration::from_secs(20))
            }
            // An application may take seconds to map its first window.
            seat::Request::Launch(_) => self.deadlines.perform.max(Duration::from_secs(25)),
            _ => self.deadlines.perform.max(Duration::from_secs(20)),
        };
        match self.submit(Request::Seat(request), budget).await {
            Ok(Reply::Seat(reply)) => reply,
            Err(Failure::Busy | Failure::Stopped) if look => seat::Reply::Look(None),
            _ if look => seat::Reply::Look(None),
            Err(Failure::Busy | Failure::Stopped) => {
                seat::Reply::Done(seat::Done::refused(seat::Outcome::Unavailable))
            }
            _ => {
                self.cancel();
                seat::Reply::Done(seat::Done::refused(seat::Outcome::Uncertain))
            }
        }
    }

    pub(super) async fn screen(&self, changes: bool) -> Option<String> {
        match self
            .submit(Request::Screen { changes }, self.deadlines.observe)
            .await
        {
            Ok(Reply::Screen(text)) => text,
            _ => None,
        }
    }

    pub async fn reading(&self) -> Result<reader::Document, ObservationError> {
        match self.submit(Request::Read, self.deadlines.observe).await {
            Ok(Reply::Read(result)) => result.map(|doc| *doc),
            _ => Err(ObservationError::Unavailable),
        }
    }

    /// A lost reply cannot tell us whether the editor accepted the text.
    /// Retire this generation instead of attempting the edit again.
    pub async fn edit(&self, command: edit::Command) -> edit::Outcome {
        // A screen-only edit reads the field after every step: up to the
        // writer's own 20 s cap. Stop retires the worker regardless.
        let budget = self.deadlines.perform.max(Duration::from_secs(21));
        let result = match self.submit(Request::Edit(command), budget).await {
            Ok(Reply::Edited(outcome)) => outcome,
            Err(Failure::Busy | Failure::Stopped) => edit::Outcome::Blocked,
            _ => edit::Outcome::Uncertain,
        };
        if result == edit::Outcome::Uncertain {
            self.cancel();
        }
        result
    }

    /// Read-only. A lost reply means only that there is no explanation.
    pub(super) async fn explain(&self) -> Option<String> {
        match self.submit(Request::Explain, self.deadlines.observe).await {
            Ok(Reply::Explained(text)) => text,
            _ => None,
        }
    }

    /// A browser command may focus, follow a link or edit a field. A lost
    /// reply cannot tell whether it did, so this generation is retired.
    pub async fn browser(&self, command: browser::Command) -> browser::Outcome {
        match self
            .submit(Request::Browser(command), self.deadlines.perform)
            .await
        {
            Ok(Reply::Browsed(outcome)) => outcome,
            Err(Failure::Busy | Failure::Stopped) => {
                browser::Outcome::Blocked("The desktop is busy. Try again.".into())
            }
            _ => {
                self.cancel();
                browser::Outcome::Uncertain(
                    "I couldn't verify the browser result. Check the page before trying again."
                        .into(),
                )
            }
        }
    }

    /// Real pointer input. A lost reply can't say whether a press landed,
    /// so this generation is retired and its seat released by the kernel.
    pub async fn pointer(
        &self,
        id: u64,
        command: pointer::Command,
    ) -> Result<pointer::Event, pointer::Failure> {
        let result = match self
            .submit(Request::Pointer { id, command }, self.deadlines.perform)
            .await
        {
            Ok(Reply::Pointer(result)) => result,
            Err(Failure::Busy) => Err(pointer::Failure::Busy),
            Err(Failure::Stopped) => Err(pointer::Failure::Unavailable),
            _ => Err(pointer::Failure::Uncertain),
        };
        if result == Err(pointer::Failure::Uncertain) {
            self.cancel();
        }
        result
    }

    /// Click the one visible reading of a label. Same retirement rule.
    pub async fn point(&self, id: u64, label: &str) -> hands::Seen {
        if label.len() > 256 {
            return hands::Seen::NotFound;
        }
        let request = Request::Point {
            id,
            label: label.into(),
        };
        let seen = match self.submit(request, self.deadlines.perform).await {
            Ok(Reply::Pointed(seen)) => seen,
            Err(Failure::Busy | Failure::Stopped) => hands::Seen::Unavailable,
            _ => hands::Seen::Uncertain,
        };
        if seen == hands::Seen::Uncertain {
            self.cancel();
        }
        seen
    }

    /// The focused application's desktop id. Read-only; a lost reply only
    /// means memory doesn't learn which application this was.
    pub async fn focused_app(&self) -> Option<String> {
        match self.submit(Request::Focused, self.deadlines.observe).await {
            Ok(Reply::Focused(id)) => id,
            _ => None,
        }
    }

    /// An application, workspace or screenshot command, done once against
    /// the Shell revision the worker read. A lost reply can't say whether it
    /// happened, so this generation is retired.
    pub async fn shell(&self, command: shell::Command) -> (shell::Outcome, Option<ObservationId>) {
        // Starting an application waits up to five seconds for its window.
        let budget = self.deadlines.perform.max(Duration::from_secs(8));
        self.shelled(Request::Shell(command), budget).await
    }

    /// A number from the announced application menu, and only that menu.
    pub async fn choose_app(&self, id: ObservationId, number: u64) -> shell::Outcome {
        if id.generation != self.generation {
            return shell::Outcome::Refused;
        }
        let budget = self.deadlines.perform.max(Duration::from_secs(8));
        self.shelled(Request::ChooseApp { id, number }, budget)
            .await
            .0
    }

    async fn shelled(
        &self,
        request: Request,
        budget: Duration,
    ) -> (shell::Outcome, Option<ObservationId>) {
        match self.submit(request, budget).await {
            Ok(Reply::Shelled(outcome, id)) => {
                if outcome == shell::Outcome::Uncertain {
                    self.cancel();
                }
                (outcome, Some(id))
            }
            Err(Failure::Busy | Failure::Stopped) => (shell::Outcome::Refused, None),
            _ => {
                self.cancel();
                (shell::Outcome::Uncertain, None)
            }
        }
    }

    pub(super) fn stopped(&self) -> bool {
        self.mailbox.stop.is_cancelled()
    }

    /// A window observation supersedes any outstanding control choices.
    pub async fn windows(&self) -> Result<(ObservationId, windows::Menu), windows::Failure> {
        match self.submit(Request::Windows, self.deadlines.observe).await {
            Ok(Reply::Windows(result)) => result,
            _ => Err(windows::Failure::Unavailable),
        }
    }

    pub async fn navigate(
        &self,
        id: ObservationId,
        command: windows::Command,
    ) -> Result<(), windows::Failure> {
        if id.generation != self.generation {
            return Err(windows::Failure::Changed);
        }
        if let windows::Command::Focus(s) | windows::Command::Open(s) = &command
            && s.len() > 255
        {
            return Err(windows::Failure::Refused);
        }
        match self
            .submit(Request::Navigate { id, command }, self.deadlines.perform)
            .await
        {
            Ok(Reply::Navigated(result)) => result,
            Err(Failure::Busy | Failure::Stopped) => Err(windows::Failure::Refused),
            _ => Err(windows::Failure::Uncertain),
        }
    }

    pub async fn present(
        &self,
        id: ObservationId,
        command: overlay::Command,
    ) -> Result<overlay::Page, overlay::Failure> {
        if id.generation != self.generation {
            return Err(overlay::Failure::Changed);
        }
        match self
            .submit(Request::Present { id, command }, self.deadlines.observe)
            .await
        {
            Ok(Reply::Presented(page)) => page,
            _ => Err(overlay::Failure::Changed),
        }
    }

    pub async fn observe(&self) -> Result<Observation, Failure> {
        self.lookup(None).await
    }

    pub async fn lookup(&self, name: Option<&str>) -> Result<Observation, Failure> {
        if name.is_some_and(|s| s.len() > 4096) {
            return Err(Failure::Unavailable(ObservationError::Limit));
        }
        match self
            .submit(
                Request::Observe(name.map(str::to_owned)),
                self.deadlines.observe,
            )
            .await?
        {
            Reply::Observed(observation) => Ok(observation),
            Reply::Unavailable(reason) => Err(Failure::Unavailable(reason)),
            _ => Err(Failure::Lost),
        }
    }

    pub async fn perform(&self, id: ObservationId, number: u64, verb: &str) -> Outcome {
        if id.generation != self.generation {
            return Outcome::TargetChanged;
        }
        if verb.len() > 256 {
            return Outcome::Blocked;
        }
        let request = Request::Perform {
            id,
            number,
            verb: verb.into(),
        };
        match self.submit(request, self.deadlines.perform).await {
            Ok(Reply::Performed(outcome)) => outcome,
            Err(Failure::Busy | Failure::Stopped) => Outcome::Blocked,
            // A lost reply cannot distinguish a write from a broken pipe.
            _ => Outcome::Uncertain,
        }
    }

    // One operation in flight, one waiting slot. Only an observation may
    // replace another observation. Never wait for room to enqueue a write.
    async fn submit(&self, request: Request, budget: Duration) -> Result<Reply, Failure> {
        let (result, answer) = oneshot::channel();
        let deadline = Instant::now() + budget;
        {
            let mut slot = self.mailbox.pending.lock().unwrap();
            if self.mailbox.stop.is_cancelled() {
                return Err(Failure::Stopped);
            }
            if let Some(previous) = slot.as_ref()
                && !matches!(
                    (&previous.request, &request),
                    (Request::Observe(_), Request::Observe(_))
                )
            {
                return Err(Failure::Busy);
            }
            if let Some(old) = slot.replace(Job {
                request,
                deadline,
                result,
            }) {
                let _ = old.result.send(Err(Failure::Superseded));
            }
        }
        self.mailbox.ready.notify_one();
        timeout_at(deadline, answer)
            .await
            .map_err(|_| Failure::TimedOut)?
            .unwrap_or(Err(Failure::Lost))
    }

    /// Stop this generation even when the socket or the backend is blocked.
    pub fn cancel(&self) {
        self.mailbox.stop.cancel();
    }

    /// Wait for the child to be reaped before transferring ownership.
    pub async fn shutdown(mut self) -> io::Result<()> {
        self.cancel();
        (&mut self.task).await?
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Keep the last model the seat worker pushed. Ends with the worker.
async fn follow_world(
    mut line: tokio::net::UnixStream,
    world: watch::Sender<Option<Arc<super::world::Desktop>>>,
) {
    let mut apps = Arc::new(super::world::Apps::default());
    while let Ok(push) = receive::<wire::Push>(&mut line).await {
        match push {
            wire::Push::Apps(next) => {
                apps = Arc::new(*next);
                world.send_modify(|current| {
                    if let Some(desktop) = current {
                        let mut next = (**desktop).clone();
                        next.apps = apps.clone();
                        *desktop = Arc::new(next);
                    }
                });
            }
            wire::Push::Desktop(mut next) => {
                next.apps = apps.clone();
                world.send_replace(Some(Arc::new(*next)));
            }
        }
    }
    world.send_replace(None);
}

async fn supervise(
    mut child: Child,
    mut stream: tokio::net::UnixStream,
    mailbox: Arc<Mailbox>,
    generation: u128,
) -> io::Result<()> {
    loop {
        tokio::select! {
            biased;
            _ = mailbox.stop.cancelled() => break,
            _ = child.wait() => break,
            _ = mailbox.ready.notified() => {}
        }
        let Some(mut job) = mailbox.pending.lock().unwrap().take() else {
            continue;
        };
        if job.result.is_closed() || Instant::now() >= job.deadline {
            let _ = job.result.send(Err(Failure::TimedOut));
            continue;
        }
        let exchange = async {
            send(&mut stream, &job.request).await?;
            let reply = receive(&mut stream).await?;
            match (&job.request, &reply) {
                (Request::Observe(_), Reply::Observed(o)) if o.id.generation == generation => {
                    Ok(reply)
                }
                (Request::Windows, Reply::Windows(Ok((id, _)))) if id.generation == generation => {
                    Ok(reply)
                }
                (Request::Screen { .. }, Reply::Screen(_))
                | (Request::Read, Reply::Read(_))
                | (Request::Explain, Reply::Explained(_))
                | (Request::Edit(_), Reply::Edited(_))
                | (Request::Browser(_), Reply::Browsed(_))
                | (Request::Windows, Reply::Windows(Err(_)))
                | (Request::Navigate { .. }, Reply::Navigated(_))
                | (Request::Present { .. }, Reply::Presented(_))
                | (Request::Observe(_), Reply::Unavailable(_))
                | (Request::Perform { .. }, Reply::Performed(_))
                | (Request::Pointer { .. }, Reply::Pointer(_))
                | (Request::Point { .. }, Reply::Pointed(_))
                | (Request::Focused, Reply::Focused(_))
                | (Request::Seat(_), Reply::Seat(_)) => Ok(reply),
                (Request::Shell(_) | Request::ChooseApp { .. }, Reply::Shelled(_, id))
                    if id.generation == generation =>
                {
                    Ok(reply)
                }
                _ => Err(io::Error::from(io::ErrorKind::InvalidData)),
            }
        };
        // A caller may drop a speculative Look when speech supplies a
        // newer request. Drain its reply so the next request stays aligned.
        // If a dispatched write loses its caller, retire as before.
        let can_drain = matches!(
            job.request,
            Request::Seat(
                seat::Request::Look
                    | seat::Request::LookFocused
                    | seat::Request::LookWindow(_)
                    | seat::Request::ActionView(_)
                    | seat::Request::Bubble(_)
            )
        );
        let result = tokio::select! {
            biased;
            _ = mailbox.stop.cancelled() => Err(Failure::Lost),
            _ = job.result.closed(), if !can_drain => break,
            answer = timeout_at(job.deadline, exchange) => match answer {
                Ok(Ok(reply)) => Ok(reply),
                Ok(Err(_)) => Err(Failure::Lost),
                Err(_) => Err(Failure::TimedOut),
            }
        };
        let failed = result.is_err();
        if failed && std::env::var_os("GHOST_SEAT_DEBUG").is_some() {
            eprintln!("seat: worker exchange ended: {:?}", result.as_ref().err());
        }
        let _ = job.result.send(result);
        if failed {
            break;
        }
    }
    mailbox.stop.cancel();
    if let Some(job) = mailbox.pending.lock().unwrap().take() {
        let _ = job.result.send(Err(Failure::Stopped));
    }
    child.kill().await
}
