use std::io;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;

use rustix::process::{Signal, getppid, set_parent_process_death_signal};

use super::super::atspi::Atspi;
use super::super::targets::{Candidate, Context, Evidence, Outcome, View};
use super::super::{overlay, windows};
use super::wire::{Reply, Request, receive, send};
use super::{OWNER, Observation, ObservationError, ObservationId, socket};

/// A complete observation in reading order, then evidence of the requested
/// effect. These futures run on the worker's own current-thread runtime.
pub trait Backend {
    fn accessibility(&mut self) -> Option<&mut Atspi> {
        None
    }

    fn windows(&mut self) -> impl Future<Output = Result<windows::Menu, windows::Failure>> {
        std::future::ready(Err(windows::Failure::Unavailable))
    }
    fn navigate(
        &mut self,
        _command: windows::Command,
    ) -> impl Future<Output = Result<(), windows::Failure>> {
        std::future::ready(Err(windows::Failure::Unavailable))
    }
    fn observe(
        &mut self,
    ) -> impl Future<Output = Result<(Context, Vec<Candidate>), ObservationError>>;
    fn perform(&mut self, target: &Candidate, verb: &str) -> impl Future<Output = Evidence>;
}

/// Connect only after the private handshake and a request to observe. A
/// failed observation retires every outstanding choice, including on reconnect.
#[derive(Default)]
pub struct Native {
    controls: Option<Atspi>,
    navigator: Option<windows::Navigator>,
}

impl Backend for Native {
    fn accessibility(&mut self) -> Option<&mut Atspi> {
        self.controls.as_mut()
    }

    async fn windows(&mut self) -> Result<windows::Menu, windows::Failure> {
        let mut navigator = match self.navigator.take() {
            Some(existing) => existing,
            None => windows::Navigator::new(
                zbus::Connection::session()
                    .await
                    .map_err(|_| windows::Failure::Unavailable)?,
            ),
        };
        let places = navigator.observe().await?.windows.clone();
        let previous = navigator.previous().map(|p| p.handle.clone());
        self.navigator = Some(navigator);
        Ok(windows::Menu { places, previous })
    }

    async fn navigate(&mut self, command: windows::Command) -> Result<(), windows::Failure> {
        let navigator = self
            .navigator
            .as_mut()
            .ok_or(windows::Failure::Unavailable)?;
        navigator.perform(command).await.map(|_| ())
    }

    async fn observe(&mut self) -> Result<(Context, Vec<Candidate>), ObservationError> {
        let mut backend = match self.controls.take() {
            Some(existing) => existing,
            None => Atspi::connect().await?,
        };
        let result = backend.observe().await;
        if !matches!(result, Err(ObservationError::Unavailable)) {
            self.controls = Some(backend);
        }
        result
    }

    async fn perform(&mut self, target: &Candidate, verb: &str) -> Evidence {
        match &mut self.controls {
            Some(backend) => backend.perform(target, verb).await,
            None => Evidence::Refused,
        }
    }
}

/// Entry point for an explicitly launched child. The kernel also stops a
/// blocked backend on owner death. Check for death before the signal was armed.
pub fn serve(backend: impl Backend) -> io::Result<()> {
    let owner = std::env::var(OWNER)
        .ok()
        .and_then(|v| v.parse::<i32>().ok());
    set_parent_process_death_signal(Some(Signal::KILL))?;
    if owner.is_none() || getppid().map(|pid| pid.as_raw_nonzero().get()) != owner {
        return Err(io::ErrorKind::BrokenPipe.into());
    }
    let stream = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(run(stream, backend))
}

// Shell incarnation and worker lifetime both scope a choice. An absent
// session must stay empty so View refuses to issue choices.
async fn refresh(
    backend: &mut impl Backend,
    generation: u128,
    view: &mut View,
) -> Result<Context, ObservationError> {
    let (mut context, candidates) = backend.observe().await.inspect_err(|_| {
        view.refresh(Context::default(), Vec::new());
    })?;
    if !context.session.is_empty() {
        context.session = format!("{generation:032x}/{}", context.session);
    }
    view.refresh(context.clone(), candidates);
    Ok(context)
}

async fn run(stream: UnixStream, mut backend: impl Backend) -> io::Result<()> {
    let mut stream = socket(stream)?;
    let generation = uuid::Uuid::new_v4().as_u128();
    if std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--portal")) {
        let channel = socket(UnixStream::from(io::stdout().as_fd().try_clone_to_owned()?))?;
        tokio::spawn(crate::desktop::portal::channel::worker(channel));
    }
    send(&mut stream, &Reply::Ready(generation)).await?;
    let mut marks = overlay::Overlay::default();
    let mut view = View::new(Context::default());
    let mut revision = 0;
    #[derive(PartialEq)]
    enum Current {
        Controls(ObservationId),
        Windows(ObservationId),
    }
    let mut current = None;
    loop {
        let reply = match receive(&mut stream).await? {
            Request::Present { id, command } => {
                if current != Some(Current::Controls(id)) {
                    Reply::Presented(Err(overlay::Failure::Changed))
                } else {
                    let page = marks.present(&view, command, backend.accessibility()).await;
                    if matches!(page, Err(overlay::Failure::Changed))
                        || matches!(command, overlay::Command::Hide)
                    {
                        marks.stop();
                        current = None;
                    }
                    Reply::Presented(page)
                }
            }
            Request::Windows => {
                marks.stop();
                current = None;
                view.refresh(Context::default(), Vec::new());
                Reply::Windows(backend.windows().await.map(|menu| {
                    revision += 1;
                    let id = ObservationId {
                        generation,
                        revision,
                    };
                    current = Some(Current::Windows(id));
                    (id, menu)
                }))
            }
            Request::Navigate { id, command } => {
                Reply::Navigated(if current == Some(Current::Windows(id)) {
                    current = None;
                    backend.navigate(command).await
                } else {
                    Err(windows::Failure::Changed)
                })
            }
            Request::Observe => {
                marks.stop();
                let context = match refresh(&mut backend, generation, &mut view).await {
                    Ok(context) => context,
                    Err(reason) => {
                        current = None;
                        send(&mut stream, &Reply::Unavailable(reason)).await?;
                        continue;
                    }
                };
                revision += 1;
                let id = ObservationId {
                    generation,
                    revision,
                };
                current = Some(Current::Controls(id));
                Reply::Observed(Observation {
                    id,
                    context,
                    choices: view.choices().to_vec(),
                })
            }
            Request::Perform { id, number, verb } => {
                // Even an uncertain dispatch consumes the observation. A
                // second instruction must start by inspecting the desktop.
                let result = if current == Some(Current::Controls(id)) {
                    current = None;
                    marks.stop();
                    match view.ticket(number, &verb) {
                        Err(outcome) => outcome,
                        Ok(ticket) => {
                            if refresh(&mut backend, generation, &mut view).await.is_err() {
                                Outcome::Blocked
                            } else {
                                ticket
                                    .dispatch(&view, async |target, verb| {
                                        backend.perform(target, verb).await
                                    })
                                    .await
                            }
                        }
                    }
                } else {
                    Outcome::TargetChanged
                };
                Reply::Performed(result)
            }
        };
        send(&mut stream, &reply).await?;
    }
}
