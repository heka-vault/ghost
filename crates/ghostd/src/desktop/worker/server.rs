use std::io;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;

use rustix::process::{Signal, getppid, set_parent_process_death_signal};

use super::super::atspi::Atspi;
use super::super::atspi::browser::BrowserAdapter;
use super::super::decision::Selection;
use super::super::targets::{Candidate, Context, Evidence, Outcome, View};
use super::super::{browser, edit, hands, overlay, reader, shell, windows};
use super::wire::{Reply, Request, receive, send};
use super::{OWNER, Observation, ObservationError, ObservationId, socket};

/// A complete observation in reading order, then evidence of the requested
/// effect. These futures run on the worker's own current-thread runtime.
pub trait Backend {
    fn reading(&mut self) -> impl Future<Output = Result<reader::Document, ObservationError>> {
        std::future::ready(Err(ObservationError::Unavailable))
    }

    fn edit(&mut self, _command: edit::Command) -> impl Future<Output = edit::Outcome> {
        std::future::ready(edit::Outcome::Blocked)
    }

    /// Browser navigation over the same accessibility connection. A backend
    /// without one says no browser is in front, so the reader can answer.
    fn browser(&mut self, _command: browser::Command) -> impl Future<Output = browser::Outcome> {
        std::future::ready(browser::Outcome::Failed(browser::Failure::NotBrowser))
    }

    fn accessibility(&mut self) -> Option<&mut Atspi> {
        None
    }

    /// Whether the keyboard focus is an accessible editable text field.
    /// None when there is no accessibility tree to ask.
    fn editable(&mut self) -> impl Future<Output = Option<bool>> {
        std::future::ready(None)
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
    history: edit::History,
    navigator: Option<windows::Navigator>,
    /// Tab history and per-tab anchors. They outlive a reconnect because
    /// every anchor is re-resolved against a fresh snapshot before use.
    browser: browser::Navigator,
}

impl Native {
    async fn connect(&mut self) -> Result<&mut Atspi, ObservationError> {
        if self.controls.is_none() {
            self.history = edit::History::default();
            self.controls = Some(Atspi::connect().await?);
        }
        Ok(self.controls.as_mut().unwrap())
    }

    fn check_connection<T>(
        &mut self,
        result: Result<T, ObservationError>,
    ) -> Result<T, ObservationError> {
        if matches!(result, Err(ObservationError::Unavailable)) {
            self.controls = None;
            self.history = edit::History::default();
        }
        result
    }
}

impl Backend for Native {
    async fn reading(&mut self) -> Result<reader::Document, ObservationError> {
        let result = self.connect().await?.reading().await;
        self.check_connection(result)
    }

    async fn edit(&mut self, command: edit::Command) -> edit::Outcome {
        if self.connect().await.is_err() {
            return edit::Outcome::Blocked;
        }
        self.controls
            .as_mut()
            .unwrap()
            .edit(&mut self.history, command)
            .await
    }

    async fn browser(&mut self, command: browser::Command) -> browser::Outcome {
        if self.connect().await.is_err() {
            return browser::Outcome::Failed(browser::Failure::Unavailable);
        }
        let Self {
            controls,
            history,
            browser,
            ..
        } = self;
        let mut adapter = BrowserAdapter::new(controls.as_mut().unwrap(), history);
        // Stop retires the whole worker generation, so no token of its own.
        let outcome = browser
            .run(
                &mut adapter,
                command,
                &tokio_util::sync::CancellationToken::new(),
            )
            .await;
        if matches!(
            outcome,
            browser::Outcome::Failed(browser::Failure::Unavailable)
        ) {
            self.controls = None;
            self.history = edit::History::default();
        }
        outcome
    }

    fn accessibility(&mut self) -> Option<&mut Atspi> {
        self.controls.as_mut()
    }

    async fn editable(&mut self) -> Option<bool> {
        let result = match self.connect().await {
            Ok(atspi) => atspi.has_editable_focus().await,
            Err(_) => return None,
        };
        if result.is_none() {
            self.controls = None;
            self.history = edit::History::default();
        }
        result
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
        let result = self.connect().await?.observe().await;
        self.check_connection(result)
    }

    async fn perform(&mut self, target: &Candidate, verb: &str) -> Evidence {
        match &mut self.controls {
            Some(backend) => backend.perform(target, verb).await,
            None => Evidence::Refused,
        }
    }
}

/// The seat worker's backend: Ghost's own session has no accessibility bus
/// and no Shell. Everything it does goes through `Request::Seat`.
#[derive(Default)]
pub struct Pixels;

impl Backend for Pixels {
    async fn observe(&mut self) -> Result<(Context, Vec<Candidate>), ObservationError> {
        Err(ObservationError::Unavailable)
    }

    async fn perform(&mut self, _target: &Candidate, _verb: &str) -> Evidence {
        Evidence::Refused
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

/// One controller per worker over the session bus, the installed entries
/// and the operator's Screenshots folder, made on first use.
async fn shell_controller(
    slot: &mut Option<shell::ShellController>,
) -> Option<&mut shell::ShellController> {
    if slot.is_none() {
        let bus = zbus::Connection::session().await.ok()?;
        *slot = Some(shell::ShellController::native(bus)?);
    }
    slot.as_mut()
}

/// The focused place's desktop id from the Shell helper, never a title.
async fn focused_app() -> Option<String> {
    const NAME: &str = "dev.heka.Ghost.Desktop";
    let bus = zbus::Connection::session().await.ok()?;
    let reply = tokio::time::timeout(
        std::time::Duration::from_millis(400),
        bus.call_method(
            Some(NAME),
            "/dev/heka/Ghost/Desktop",
            Some(NAME),
            "Windows",
            &(),
        ),
    )
    .await
    .ok()?
    .ok()?;
    let body = reply.body();
    if body.len() > 128 * 1024 {
        return None;
    }
    let view: windows::Snapshot = serde_json::from_str(body.deserialize::<&str>().ok()?).ok()?;
    view.current()?.app_id.clone()
}

/// One writer per edit, chosen before anything is sent and never changed
/// after: the accessible editor when the focus is an editable accessible
/// field, otherwise keys and the screen. Undo and read back go to the
/// writer that holds the last confirmed edit.
async fn edit_on_screen(
    backend: &mut impl Backend,
    hands: &hands::Hands,
    command: &edit::Command,
) -> bool {
    if !hands.ready() {
        return false;
    }
    if matches!(command, edit::Command::Undo | edit::Command::ReadBack) {
        return hands.holds_edit();
    }
    if matches!(command, edit::Command::Instructions) {
        return false;
    }
    backend.editable().await != Some(true)
}

async fn run(stream: UnixStream, mut backend: impl Backend) -> io::Result<()> {
    let mut stream = socket(stream)?;
    let generation = uuid::Uuid::new_v4().as_u128();
    let (pictures, screen) = crate::desktop::screen::channel();
    let (seat, live) = hands::slot();
    let mut hands = hands::Hands::new(live);
    if std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--portal")) {
        let channel = socket(UnixStream::from(io::stdout().as_fd().try_clone_to_owned()?))?;
        tokio::spawn(crate::desktop::portal::channel::worker(
            channel, pictures, seat,
        ));
    } else {
        drop((pictures, seat));
    }
    // Ghost's own session: attach on the descriptors the owner placed at
    // 80–83. A worker that cannot attach still answers, with no seat.
    let mut desk = if std::env::args_os().any(|a| a == "--seat") {
        use crate::desktop::compositor;
        let renewed = std::env::var(compositor::ENV).is_ok_and(|v| v == compositor::RENEWED);
        match compositor::inherited() {
            Some(fds) if renewed => super::desk::Desk::resume(fds).await.ok(),
            Some(fds) => super::desk::Desk::start(fds).ok(),
            None => None,
        }
    } else {
        None
    };
    send(&mut stream, &Reply::Ready(generation)).await?;
    let mut marks = overlay::Overlay::default();
    let mut view = View::new(Context::default());
    let mut revision = 0;
    enum Current {
        Controls(ObservationId, Option<Selection>),
        Windows(ObservationId),
        Apps(ObservationId, shell::AppMenu),
    }
    let mut shell: Option<shell::ShellController> = None;
    let mut current = None;
    loop {
        let request = receive(&mut stream).await?;
        // Reading or editing establishes a new focus context, even if the
        // operation fails. Never let an earlier menu authorize a later action.
        if matches!(
            request,
            Request::Screen { .. }
                | Request::Read
                | Request::Edit(_)
                | Request::Browser(_)
                | Request::Windows
                | Request::Shell(_)
        ) {
            marks.stop();
            current = None;
            view.refresh(Context::default(), Vec::new());
        }
        let reply = match request {
            Request::Screen { changes } => Reply::Screen(screen.read(changes).await),
            Request::Read => Reply::Read(backend.reading().await.map(Box::new)),
            Request::Explain => Reply::Explained(
                screen
                    .explain(&tokio_util::sync::CancellationToken::new())
                    .await,
            ),
            Request::Edit(command) => {
                Reply::Edited(if edit_on_screen(&mut backend, &hands, &command).await {
                    hands.edit(command).await
                } else {
                    backend.edit(command).await
                })
            }
            Request::Pointer { id, command } => {
                marks.stop();
                current = None;
                Reply::Pointer(hands.pointer(id, command).await)
            }
            // Read-only and bounded: no menu or focus context changes.
            Request::Focused => Reply::Focused(focused_app().await),
            Request::Shell(command) => {
                revision += 1;
                let id = ObservationId {
                    generation,
                    revision,
                };
                let outcome = match shell_controller(&mut shell).await {
                    // Stop retires the whole worker, so no token of its own.
                    Some(controller) => {
                        controller
                            .handle(command, &tokio_util::sync::CancellationToken::new())
                            .await
                    }
                    None => shell::Outcome::Unavailable,
                };
                if let shell::Outcome::AppChoices(menu) = &outcome {
                    current = Some(Current::Apps(id, menu.clone()));
                }
                Reply::Shelled(outcome, id)
            }
            Request::ChooseApp { id, number } => {
                let outcome = match current.take() {
                    Some(Current::Apps(observed, menu)) if observed == id => {
                        match shell_controller(&mut shell).await {
                            Some(controller) => {
                                controller
                                    .choose_app(
                                        &menu,
                                        number,
                                        &tokio_util::sync::CancellationToken::new(),
                                    )
                                    .await
                            }
                            None => shell::Outcome::Unavailable,
                        }
                    }
                    _ => shell::Outcome::Refused,
                };
                Reply::Shelled(outcome, id)
            }
            Request::Point { id, label } => {
                marks.stop();
                current = None;
                Reply::Pointed(hands.click_text(id, &label, &screen).await)
            }
            Request::Browser(command) => Reply::Browsed(backend.browser(command).await),
            Request::Seat(request) => Reply::Seat(match desk.as_mut() {
                Some(desk) => desk.handle(request).await,
                None if matches!(
                    request,
                    crate::desktop::seat::Request::Look
                        | crate::desktop::seat::Request::LookFocused
                        | crate::desktop::seat::Request::LookWindow(_)
                ) =>
                {
                    crate::desktop::seat::Reply::Look(None)
                }
                None => crate::desktop::seat::Reply::Done(crate::desktop::seat::Done::refused(
                    crate::desktop::seat::Outcome::Unavailable,
                )),
            }),
            Request::Present { id, command } => {
                if let Some(Current::Controls(observed, selection)) = &current
                    && *observed == id
                {
                    let choices = selection
                        .as_ref()
                        .map_or(view.choices(), |s| s.choices.as_slice());
                    let page = marks
                        .present(choices, command, backend.accessibility())
                        .await;
                    if matches!(page, Err(overlay::Failure::Changed))
                        || matches!(command, overlay::Command::Hide)
                    {
                        marks.stop();
                        current = None;
                    }
                    Reply::Presented(page)
                } else {
                    Reply::Presented(Err(overlay::Failure::Changed))
                }
            }
            Request::Windows => Reply::Windows(backend.windows().await.map(|menu| {
                revision += 1;
                let id = ObservationId {
                    generation,
                    revision,
                };
                current = Some(Current::Windows(id));
                (id, menu)
            })),
            Request::Navigate { id, command } => Reply::Navigated(
                if matches!(current, Some(Current::Windows(observed)) if observed == id) {
                    current = None;
                    backend.navigate(command).await
                } else {
                    Err(windows::Failure::Changed)
                },
            ),
            Request::Observe(name) => {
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
                let selection = name.map(|label| Selection::new(view.choices(), &label));
                let choices = selection
                    .as_ref()
                    .map_or(view.choices(), |s| s.choices.as_slice())
                    .to_vec();
                current = Some(Current::Controls(id, selection));
                Reply::Observed(Observation {
                    id,
                    context,
                    choices,
                })
            }
            Request::Perform { id, number, verb } => {
                // Even an uncertain dispatch consumes the observation. A
                // second instruction must start by inspecting the desktop.
                let result = if let Some(Current::Controls(observed, selection)) = &current
                    && *observed == id
                {
                    let selection = selection.as_ref();
                    marks.stop();
                    let result = match view.ticket(number, &verb) {
                        Err(outcome) => outcome,
                        Ok(ticket) => {
                            if refresh(&mut backend, generation, &mut view).await.is_err() {
                                Outcome::Blocked
                            } else if selection
                                .is_some_and(|s| !s.allows(number, &verb, view.choices()))
                            {
                                Outcome::TargetChanged
                            } else {
                                ticket
                                    .dispatch(&view, async |target, verb| {
                                        backend.perform(target, verb).await
                                    })
                                    .await
                            }
                        }
                    };
                    current = None;
                    result
                } else {
                    Outcome::TargetChanged
                };
                Reply::Performed(result)
            }
        };
        send(&mut stream, &reply).await?;
        // A seat connection that closed under this request cannot carry
        // another: end this worker, so the owner starts the next one on new
        // endpoints (`compositor::renew`) instead of answering the next
        // request "unavailable".
        if desk.as_ref().is_some_and(|d| d.closed()) {
            return Ok(());
        }
        // The trial trace's work for that request, after its reply was sent,
        // while no next request is waiting: one that arrives goes first.
        if let Some(desk) = desk.as_mut() {
            tokio::select! {
                biased;
                _ = stream.readable() => {}
                _ = desk.after_reply() => {}
            }
        }
    }
}
