//! One local input owner (ADR 0082). A spoken "desktop mode" takes the
//! floor until "exit desktop mode". No unknown words fall through to T3.
//! Literal recording owns the microphone outright. Only its existing separate
//! "Ghost, cancel dictation" and "Ghost, stop dictating" interrupt the text.
//! F9, including words which sound like controls, keeps its own semantics.
//!
//! `desktop::anticipate` is deliberately not on this path: its endpoint and
//! target-preparation decisions run in the speech replay only
//! (tools/desktop-access/engines, `speech.py`), and the live endpoint stays
//! as it is until audio trials cover mid-phrase pauses
//! (docs/benchmarks/2026-12-15-decisions-during-speech.md).

mod desk;
#[cfg(test)]
mod e2e;
mod modules;
#[cfg(test)]
mod native;
mod navigation;
#[path = "output.rs"]
pub mod output;
mod remember;
#[cfg(test)]
mod routing;
#[path = "skills.rs"]
mod skills;
#[cfg(test)]
mod tests;
#[path = "understand.rs"]
mod understand;

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use super::adaptive::{AdaptiveController, ScanEffect, SelectionCommand, SelectionEvent};
use super::output::Kind;
use super::{
    atspi, browser, edit, effort, hands, memory, notes, overlay, pointer, portal, reader, shell,
    terminal, windows,
};
use async_trait::async_trait;
use ghost_core::passwords::Passwords;
use ghost_core::request::number_mentions;
use overlay::{Command as Mark, GROUP as PAGE};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use zeroize::Zeroizing;

use super::decision::{ACTIVATE, normalize};
use super::targets::Outcome;
use super::worker::{Failure, Observation, ObservationId, Worker};
use crate::commands::{Input, parse};
use crate::daemon::{Daemon, lock};
use crate::wake::{PassiveWake, Utterance};
use modules::{Draft, EXPLAIN_NONE, T3_FIRST};
use tokio_util::sync::CancellationToken;

const HELP: &str = "Desktop mode. Say show choices or list windows, then a number. Say reading help, write this followed by your words, stop, pause commands, or exit desktop mode.";
const REFRESH: &str = "Say show choices for the current controls.";

#[derive(PartialEq, Eq)]
enum Mode {
    Off,
    Navigation,
    Paused,
}

enum Action {
    Stop(Instant),
    Quiet,
    Off,
    Pause,
    Resume,
    Exit,
    Help,
    Show,
    Buttons,
    Mark(String),
    Next,
    Back,
    Choose(u64),
    Named(String),
    Window(navigation::Window),
    Setup,
    Access,
    Enter,
    Read(reader::Command),
    Edit(edit::Command),
    Note(ghost_voice::wakeword::Spoken, Zeroizing<String>),
    /// "What does that icon do": read-only, through the screen reading path.
    Explain,
    /// A browser command, and the reader's command for the same words when
    /// no browser is in front.
    Browser(browser::Command, Option<reader::Command>),
    Notes(notes::Command),
    Terminal(terminal::Command),
    Pointer(pointer::Command),
    Draft(Draft),
    /// A memory phrase: what did you just do, do that again, back to it, yes.
    Memory(memory::Command),
    /// A fewer-words command (short cues, the other one, all, a handle).
    Effort(effort::Command),
    /// Applications, workspaces and screenshots (issue #255).
    Shell(shell::Command),
    /// One of the operator's adaptive aliases (next, pick, back, scan pause).
    Select(SelectionEvent),
    Other(Zeroizing<String>),
}

/// [`route`] without adaptive aliases, as the tests speak.
#[cfg(test)]
fn action(words: &str) -> Action {
    route(words, None)
}

/// Routing order. The first family that claims the words takes them:
///
///  1. A leading "Ghost" is stripped, never one inside the text.
///  2. Global controls, whole utterances only, local and first: stop, cancel,
///     stop reading, the pause (`hold::pauses`: stop listening, hang on, give
///     me a minute), turning the microphone off, resume commands, exit.
///  3. Dictation openings ("take a note", "write this down", "dictate this").
///     The rest is literal text for dictation, whatever it says.
///  4. Anchored notes ("pin a note here saying ...", "list notes"). A
///     "change ..." goes to notes only when it names a note.
///  5. The terminal draft ("type command ...", "run it", "clear the line").
///  6. Ghost's T3 draft ("T3 draft", "read the draft", "send", "check the
///     send", "keep editing", "discard the draft", "leave the draft").
///  7. Literal edit ("write this ...", "change X to Y", "spell C A T"). While
///     the T3 draft is addressed these edit the draft, not the screen.
///     Then fewer words (`effort::parse`), only for a final command the
///     input path attests was addressed to Ghost. A transcript alone can't,
///     so the live path passes `Input::Unverified` and that family stays
///     silent until directed-speech evidence exists
///     (docs/benchmarks/2026-12-15-desktop-speech-effort.md).
///  8. The operator's adaptive aliases, only while adaptive input is on.
///     Then memory phrases ("what did you just do", "do that again", "back
///     to it", "remember this as", "call this", "run skill", "forget that",
///     a yes to an offer). A yes with nothing offered is answered with help.
///  9. The coordinator's own phrases: "what does that icon do", help, show
///     choices, show buttons, marks, setup, access, next and back.
/// 10. Window navigation, "go back" included. Then applications by name,
///     workspaces and screenshots ("open Settings", "switch to workspace
///     two", "screenshot this window"); the three fixed "open editor/files/
///     terminal" phrases stay window navigation's.
/// 11. Browser commands. Where the reader also claims the words ("list
///     headings", "next heading", "read links") the browser goes first and
///     the reader answers when no browser is in front.
/// 12. The reader.
/// 13. The pointer ("show grid", "cell five", "right click").
/// 14. Numbered and named activation, else nothing.
fn route(words: &str, adaptive: Option<&AdaptiveController>) -> Action {
    // Strip only a leading address. A wake phrase embedded in text must
    // never turn the remainder into a new command.
    static ADDRESS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?i)^\s*(?:(?:hey|okay|ok)\W+)?ghost\b\W*").unwrap());
    let words = ADDRESS.replace(words, "");
    let normalized = normalize(&words);
    let core = normalized.strip_prefix("please ").unwrap_or(&normalized);
    let core = core.strip_suffix(" please").unwrap_or(core);
    match core {
        "stop" | "cancel" => return Action::Stop(Instant::now()),
        "stop reading" | "stop speaking" | "stop talking" => return Action::Quiet,
        // "Stop listening", "hang on", "give me a minute": the pause, which
        // voice can undo (`hold`, ADR 0082 as amended 2026-12-17). Closing the
        // microphone stays its own request.
        phrase if super::hold::pauses(phrase) => return Action::Pause,
        phrase if ghost_voice::intents::STOP_LISTENING.contains(&phrase) => return Action::Off,
        "resume commands" => return Action::Resume,
        "exit desktop mode" | "leave desktop mode" => return Action::Exit,
        _ => {}
    }
    if let Some((kind, first)) = ghost_voice::wakeword::dictation_opening(&words) {
        return Action::Note(kind, Zeroizing::new(first.to_owned()));
    }
    if let Some(command) = notes::parse(&words)
        && (!core.starts_with("change ") || names_a_note(&core["change ".len()..]))
    {
        return Action::Notes(command);
    }
    if let Some(command) = terminal::parse(&words) {
        return Action::Terminal(command);
    }
    if let Some(draft) = Draft::parse(core) {
        return Action::Draft(draft);
    }
    // The literal payload retains case, punctuation and non-ASCII text.
    // "Write this down" still belongs to explicit voice notes above.
    if let Some(command) = edit::parse(&words) {
        return Action::Edit(command);
    }
    if let Some(action) = fewer_words(core, effort::Input::Unverified) {
        return action;
    }
    if let Some(event) = adaptive.and_then(|a| {
        a.match_spoken(
            &words,
            super::adaptive::UtteranceMeta::clean(Duration::ZERO),
        )
        .ok()
    }) {
        return match event.command {
            SelectionCommand::Stop => Action::Stop(Instant::now()),
            _ => Action::Select(event),
        };
    }
    if let Some(command) = memory::parse(core) {
        return Action::Memory(command);
    }
    match core {
        "what does that icon do"
        | "what does this icon do"
        | "what is that icon"
        | "what s that icon"
        | "what does that button do"
        | "what does this button do" => Action::Explain,
        "help" | "what can i say" | "desktop mode" | "start desktop mode" => Action::Help,
        "show choices" | "what s here" | "what is here" => Action::Show,
        "only buttons" | "show buttons" => Action::Buttons,
        "undo pin" | "unpin" | "larger labels" | "smaller labels" => Action::Mark(core.into()),
        text if ["describe ", "highlight ", "pin "]
            .iter()
            .any(|p| text.starts_with(p)) =>
        {
            Action::Mark(text.into())
        }
        "set up desktop access" | "repair desktop access" => Action::Setup,
        "desktop access status" | "check desktop access" => Action::Access,
        "next" | "next choices" => Action::Next,
        "back" | "previous choices" => Action::Back,
        _ => {
            if let Some(command) = navigation::window(core) {
                return Action::Window(command);
            }
            if let Some(command) = shell::parse(&words) {
                return Action::Shell(command);
            }
            if let Some(command) = browser::parse(&words) {
                let reading = reader::parse(core).filter(|c| *c != reader::Command::Pause);
                return Action::Browser(command, reading);
            }
            if let Some(command) = reader::parse(core) {
                return match command {
                    reader::Command::Pause => Action::Quiet,
                    other => Action::Read(other),
                };
            }
            if let Some(command) = pointer::parse(core) {
                return Action::Pointer(command);
            }
            let number = core
                .strip_prefix("click ")
                .or_else(|| core.strip_prefix("activate "))
                .unwrap_or(core);
            if let Input::Choose(n) = parse(number) {
                return Action::Choose(n as u64);
            }
            let named = number != core;
            let number = number.strip_prefix("number ").unwrap_or(number);
            match number.parse() {
                Ok(n) => Action::Choose(n),
                Err(_) if named => Action::Named(number.into()),
                Err(_) => Action::Other(Zeroizing::new(number.to_owned())),
            }
        }
    }
}

/// A fewer-words command, translated into the family that already owns it
/// where there is one. Short cues are off until adopted, and adopted cues
/// apply only where their target exists now.
fn fewer_words(core: &str, input: effort::Input) -> Option<Action> {
    let all = effort::Cues {
        windows: true,
        choices: true,
        read: true,
        next: true,
        back: true,
    };
    Some(match effort::parse(core, input, None, all)? {
        effort::Command::Cue(effort::Cue::Windows) => Action::Window(navigation::Window::List),
        effort::Command::Cue(effort::Cue::Choices) => Action::Show,
        effort::Command::Cue(effort::Cue::Read) => Action::Read(reader::Command::Text),
        effort::Command::Cue(effort::Cue::Next) => Action::Next,
        effort::Command::Cue(effort::Cue::Back) => Action::Back,
        effort::Command::Resume => Action::Memory(memory::Command::BackToIt),
        other => Action::Effort(other),
    })
}

/// "Change the last note to ..." edits a note. "Change my notes to minutes"
/// is a literal edit of the focused text, so a bare mention is not enough.
fn names_a_note(rest: &str) -> bool {
    [
        "note ",
        "the note ",
        "my note ",
        "this note",
        "that note",
        "last note",
        "the last note",
        "my last note",
    ]
    .iter()
    .any(|p| rest.starts_with(p))
}

#[async_trait]
trait Controls: Send {
    fn world(&self) -> Option<Arc<super::world::Desktop>> {
        None
    }
    async fn screen(&mut self, _changes: bool) -> Option<String> {
        None
    }
    async fn reading(&mut self) -> Result<reader::Document, atspi::Failure>;
    async fn edit(&mut self, command: edit::Command) -> edit::Outcome;
    async fn access(&mut self, _mode: portal::Mode) -> portal::Status {
        portal::Status::Off
    }
    async fn windows(&mut self) -> Result<(ObservationId, windows::Menu), windows::Failure> {
        Err(windows::Failure::Unavailable)
    }
    async fn navigate(
        &mut self,
        _id: ObservationId,
        _command: windows::Command,
    ) -> Result<(), windows::Failure> {
        Err(windows::Failure::Unavailable)
    }
    async fn present(
        &mut self,
        id: ObservationId,
        command: Mark,
    ) -> Result<overlay::Page, overlay::Failure>;
    async fn observe(&mut self, name: Option<&str>) -> Result<Observation, Failure>;
    async fn perform(&mut self, id: ObservationId, number: u64, verb: &str) -> Outcome;
    fn cancel(&mut self);
    fn spoken_stop(&mut self) {
        self.cancel();
    }

    // The batch 5 families. Each default is what a desktop without that
    // backend says: a fixed sentence, nothing attempted.
    async fn explain(&mut self) -> Option<String> {
        None
    }
    async fn browser(&mut self, _command: browser::Command) -> browser::Outcome {
        browser::Outcome::Failed(browser::Failure::NotBrowser)
    }
    async fn notes(&mut self, _command: notes::Command) -> String {
        modules::NOTES_OFF.into()
    }
    async fn terminal(&mut self, _command: terminal::Command) -> terminal::Outcome {
        terminal::Outcome::Unavailable
    }
    async fn pointer(
        &mut self,
        _command: pointer::Command,
    ) -> Result<pointer::Event, pointer::Failure> {
        Err(pointer::Failure::Unavailable)
    }
    /// "Click <label>" from the screen: no accessibility needed.
    async fn point(&mut self, _label: &str) -> hands::Seen {
        hands::Seen::Unavailable
    }
    async fn draft(&mut self, _command: Draft) -> Reply {
        Reply::note(modules::T3_OFF)
    }
    /// The operator said "T3 draft" and hasn't left it.
    fn addressed(&self) -> bool {
        false
    }
    /// The coordinator's desktop memory, when the store is there.
    fn memory(&mut self) -> Option<&mut memory::Memory> {
        None
    }
    /// Open an application, workspaces, screenshots. A collision comes back
    /// as a numbered menu bound to the worker's observation.
    async fn shell(&mut self, _command: shell::Command) -> (shell::Outcome, Option<ObservationId>) {
        (shell::Outcome::Unavailable, None)
    }
    async fn choose_app(&mut self, _id: ObservationId, _number: u64) -> shell::Outcome {
        shell::Outcome::Unavailable
    }
    /// The application in front, for memory. Never a window's title.
    async fn focused_app(&mut self) -> Option<ghost_core::desktop_memory::App> {
        None
    }
    /// Ghost's own session is attached: the seat path, by pixels.
    fn seat_mode(&self) -> bool {
        false
    }
    /// The desktop model, waiting at most `within` for the first one. In
    /// Ghost's session the seat worker is started for it, so the first
    /// request after login does not find the model missing. None when
    /// there is no session or it is not ready in time.
    async fn ready(&mut self, _within: Duration) -> Option<Arc<super::world::Desktop>> {
        self.world()
    }
    /// One request to the seat worker. None without Ghost's session.
    async fn seat(&mut self, _request: super::seat::Request) -> Option<super::seat::Reply> {
        None
    }
}

/// How the seat worker is started: `ghostd --desktop-worker --seat`, or a
/// test's own build of it.
type SeatCommand = Arc<dyn Fn() -> tokio::process::Command + Send + Sync>;

#[derive(Default)]
struct Local {
    /// Ghost's own session: Stop goes straight to the compositor's eventfd.
    seat_stop: Option<super::compositor::Stop>,
    seat_command: Option<SeatCommand>,
    vault: Option<Arc<Passwords>>,
    worker: Option<Worker>,
    /// The last input request id. Strictly increasing across workers, so
    /// a replacement never sees an id it could mistake for a new request.
    input: u64,
    /// One per coordinator (issue #256).
    memory: Option<memory::Memory>,
    retiring: Option<JoinHandle<std::io::Result<()>>>,
    modules: modules::Modules,
    /// A seat worker ran before: the next one starts on new endpoints.
    seat_started: bool,
}

impl Local {
    async fn reap(&mut self) -> Result<(), Failure> {
        if let Some(task) = &mut self.retiring {
            let result = task.await;
            self.retiring = None;
            result
                .map_err(|_| Failure::Lost)?
                .map_err(|_| Failure::Lost)?;
        }
        Ok(())
    }

    async fn seat_worker(&mut self) -> Result<&Worker, Failure> {
        if self.worker.as_ref().is_some_and(Worker::stopped) {
            self.worker = None;
        }
        if self.worker.is_none() {
            self.reap().await?;
            // A replacement never gets a copy of the last worker's
            // connection, which may be closed or still owe a reply: the
            // session supervisor hands over new endpoints. Only a session
            // without that line (an older supervisor) reuses the old ones.
            if std::mem::replace(&mut self.seat_started, true) {
                match tokio::task::spawn_blocking(super::compositor::renew).await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) if e.kind() == std::io::ErrorKind::Unsupported => {}
                    // Asked again on the next request.
                    _ => return Err(Failure::Lost),
                }
            }
            let fds = super::compositor::adopted().ok_or(Failure::Lost)?;
            let worker = match &self.seat_command {
                Some(command) => Worker::start_seat(command(), Default::default(), fds).await,
                None => Worker::start_native_seat(fds, Default::default()).await,
            };
            self.worker = Some(worker.map_err(|_| Failure::Lost)?);
        }
        Ok(self.worker.as_ref().unwrap())
    }

    async fn connect(&mut self, mode: portal::Mode) -> Result<&Worker, Failure> {
        if self.worker.as_ref().is_some_and(Worker::stopped) {
            self.cancel();
        }
        if self.worker.is_none() {
            self.reap().await?;
            self.worker = Some(
                Worker::start_native(self.vault.clone(), mode, Default::default())
                    .await
                    .map_err(|_| Failure::Lost)?,
            );
        }
        Ok(self.worker.as_ref().unwrap())
    }
}

#[async_trait]
impl Controls for Local {
    fn world(&self) -> Option<Arc<super::world::Desktop>> {
        self.worker.as_ref().and_then(Worker::world)
    }

    async fn screen(&mut self, changes: bool) -> Option<String> {
        self.connect(portal::Mode::Startup)
            .await
            .ok()?
            .screen(changes)
            .await
    }

    async fn reading(&mut self) -> Result<reader::Document, atspi::Failure> {
        self.connect(portal::Mode::Startup)
            .await
            .map_err(|_| atspi::Failure::Unavailable)?
            .reading()
            .await
    }

    async fn edit(&mut self, command: edit::Command) -> edit::Outcome {
        match self.connect(portal::Mode::Startup).await {
            Ok(worker) => worker.edit(command).await,
            Err(_) => edit::Outcome::Blocked,
        }
    }

    async fn access(&mut self, mode: portal::Mode) -> portal::Status {
        if self.vault.is_none() {
            return portal::Status::Off;
        }
        if mode == portal::Mode::Setup {
            self.cancel();
        }
        match self.connect(mode).await {
            Ok(worker) => *worker.grants().borrow(),
            Err(_) => portal::Status::Ended(portal::Failure::Unavailable),
        }
    }

    async fn windows(&mut self) -> Result<(ObservationId, windows::Menu), windows::Failure> {
        self.connect(portal::Mode::Startup)
            .await
            .map_err(|_| windows::Failure::Unavailable)?
            .windows()
            .await
    }

    async fn navigate(
        &mut self,
        id: ObservationId,
        command: windows::Command,
    ) -> Result<(), windows::Failure> {
        self.worker
            .as_ref()
            .ok_or(windows::Failure::Changed)?
            .navigate(id, command)
            .await
    }

    async fn present(
        &mut self,
        id: ObservationId,
        command: Mark,
    ) -> Result<overlay::Page, overlay::Failure> {
        self.worker
            .as_ref()
            .ok_or(overlay::Failure::Changed)?
            .present(id, command)
            .await
    }

    async fn observe(&mut self, name: Option<&str>) -> Result<Observation, Failure> {
        self.connect(portal::Mode::Startup)
            .await?
            .lookup(name)
            .await
    }

    async fn perform(&mut self, id: ObservationId, number: u64, verb: &str) -> Outcome {
        match &self.worker {
            Some(worker) => worker.perform(id, number, verb).await,
            None => Outcome::TargetChanged,
        }
    }

    fn cancel(&mut self) {
        // Ghost's own session: Stop is the compositor's eventfd, written here
        // before anything else. It releases held input and stops motion; the
        // worker keeps its connection, since its permit serial can't restart.
        if let Some(stop) = &self.seat_stop {
            let _ = stop.signal();
            return;
        }
        // The worker owns the seat. Cancelling it ends the child before
        // anything else is awaited, and its EIS socket closing makes the
        // compositor drop every held button and key.
        if let Some(worker) = self.worker.take() {
            worker.cancel();
            self.retiring = Some(tokio::spawn(worker.shutdown()));
        }
    }

    fn spoken_stop(&mut self) {
        if let Some(stop) = &self.seat_stop {
            let _ = stop.signal_spoken();
        } else {
            self.cancel();
        }
    }

    async fn explain(&mut self) -> Option<String> {
        self.connect(portal::Mode::Startup)
            .await
            .ok()?
            .explain()
            .await
    }

    async fn browser(&mut self, command: browser::Command) -> browser::Outcome {
        match self.connect(portal::Mode::Startup).await {
            Ok(worker) => worker.browser(command).await,
            Err(_) => browser::Outcome::Failed(browser::Failure::Unavailable),
        }
    }

    async fn notes(&mut self, command: notes::Command) -> String {
        self.modules.notes(command)
    }

    async fn terminal(&mut self, command: terminal::Command) -> terminal::Outcome {
        self.modules.terminal(command)
    }

    async fn pointer(
        &mut self,
        command: pointer::Command,
    ) -> Result<pointer::Event, pointer::Failure> {
        if command == pointer::Command::Cancel {
            self.cancel();
            return Ok(pointer::Event::Outcome(pointer::Outcome::Released));
        }
        self.input += 1;
        let id = self.input;
        let worker = self
            .connect(portal::Mode::Startup)
            .await
            .map_err(|_| pointer::Failure::Unavailable)?;
        worker.pointer(id, command).await
    }

    async fn point(&mut self, label: &str) -> hands::Seen {
        self.input += 1;
        let id = self.input;
        let Ok(worker) = self.connect(portal::Mode::Startup).await else {
            return hands::Seen::Unavailable;
        };
        worker.point(id, label).await
    }

    async fn draft(&mut self, command: Draft) -> Reply {
        match &mut self.modules.t3 {
            Some(t3) => t3.run(command).await,
            None => Reply::note(modules::T3_OFF),
        }
    }

    fn addressed(&self) -> bool {
        self.modules.t3.as_ref().is_some_and(|t3| t3.addressed)
    }

    fn memory(&mut self) -> Option<&mut memory::Memory> {
        self.memory.as_mut()
    }

    async fn shell(&mut self, command: shell::Command) -> (shell::Outcome, Option<ObservationId>) {
        match self.connect(portal::Mode::Startup).await {
            Ok(worker) => worker.shell(command).await,
            Err(_) => (shell::Outcome::Unavailable, None),
        }
    }

    async fn choose_app(&mut self, id: ObservationId, number: u64) -> shell::Outcome {
        match &self.worker {
            Some(worker) => worker.choose_app(id, number).await,
            None => shell::Outcome::Refused,
        }
    }

    fn seat_mode(&self) -> bool {
        self.seat_stop.is_some()
    }

    async fn ready(&mut self, within: Duration) -> Option<Arc<super::world::Desktop>> {
        if !self.seat_mode() {
            return self.world();
        }
        let started = Instant::now();
        // The worker's own start is bounded by its deadlines; never drop
        // it half started.
        let mut changes = self.seat_worker().await.ok()?.world_changes();
        let left = within.saturating_sub(started.elapsed());
        let ready = tokio::time::timeout(left, changes.wait_for(Option::is_some))
            .await
            .ok()
            .and_then(Result::ok)
            .and_then(|d| d.clone());
        if std::env::var_os("GHOST_SEAT_DEBUG").is_some() {
            // Numbers only.
            eprintln!(
                "seat: desktop model {} after {} ms",
                if ready.is_some() {
                    "ready"
                } else {
                    "not ready"
                },
                started.elapsed().as_millis()
            );
        }
        ready
    }

    async fn seat(&mut self, request: super::seat::Request) -> Option<super::seat::Reply> {
        self.seat_stop.as_ref()?;
        let worker = self.seat_worker().await.ok()?;
        // Unavailable can mean a frame or an output was temporarily absent.
        // The worker exits itself if its underlying connection has closed.
        Some(worker.seat(request).await)
    }

    async fn focused_app(&mut self) -> Option<ghost_core::desktop_memory::App> {
        let id = self.worker.as_ref()?.focused_app().await?;
        let app = remember::app(&id)?;
        if let Some(m) = &self.memory {
            m.see(&app);
        }
        Some(app)
    }
}

enum Menu {
    Controls(ObservationId, overlay::Page),
    Windows(ObservationId, windows::Menu, usize),
    /// Applications whose names collide, as the worker announced them.
    Apps(ObservationId, shell::AppMenu, usize),
    /// The T3 draft's revision as it was just read aloud. Only a send
    /// spoken next may name it.
    Draft(u64),
}

impl Menu {
    fn marks(&self) -> Option<ObservationId> {
        match self {
            Self::Controls(id, _) => Some(*id),
            Self::Windows(..) | Self::Apps(..) | Self::Draft(_) => None,
        }
    }

    fn id(&self) -> Option<ObservationId> {
        match self {
            Self::Controls(id, _) | Self::Windows(id, ..) | Self::Apps(id, ..) => Some(*id),
            Self::Draft(_) => None,
        }
    }

    fn spoken_number(&self, words: &str) -> Option<u64> {
        let matches = |n: &u64| i64::try_from(*n).is_ok_and(|n| number_mentions(n).contains(words));
        match self {
            Self::Controls(_, page) => page.items.iter().map(|item| item.number).find(matches),
            Self::Windows(_, menu, offset) => (1..=menu.places.len() as u64)
                .skip(*offset)
                .take(PAGE)
                .find(matches),
            Self::Apps(_, menu, offset) => menu
                .choices
                .iter()
                .map(|c| c.number)
                .skip(*offset)
                .take(PAGE)
                .find(matches),
            Self::Draft(_) => None,
        }
    }

    fn mark(&self, words: &str) -> Option<Mark> {
        let Self::Controls(_, page) = self else {
            return None;
        };
        match words {
            "undo pin" | "unpin" => Some(Mark::Undo),
            "larger labels" => Some(Mark::Size(page.size.saturating_add(4))),
            "smaller labels" => Some(Mark::Size(page.size.saturating_sub(4))),
            _ => {
                let (verb, target) = words.split_once(' ')?;
                let target = target.strip_prefix("number ").unwrap_or(target);
                let n = if target == "that" {
                    page.selected?
                } else {
                    self.spoken_number(target)?
                };
                Some(match verb {
                    "highlight" => Mark::Highlight(n),
                    "describe" => Mark::Describe(n),
                    "pin" => Mark::Pin(n),
                    _ => return None,
                })
            }
        }
    }

    fn read(&self) -> String {
        let page = match self {
            Self::Controls(_, page) => page,
            Self::Windows(_, menu, offset) => return navigation::read(menu, *offset),
            Self::Apps(_, menu, offset) => return menu.read(*offset, PAGE),
            Self::Draft(_) => return String::new(),
        };
        let mut lines = vec![];
        for item in &page.items {
            let label: String = item.name.chars().take(64).collect();
            let role: String = item.role.chars().take(32).collect();
            lines.push(format!("Number {}, {label} {role}.", item.number));
        }
        if let Some(pin) = &page.pin {
            lines.push(format!("Number {} is pinned.", pin.number));
        }
        if page.more {
            lines.push("Say next for more.".into());
        }
        lines.join(" ")
    }
}

async fn present(
    controls: &mut dyn Controls,
    id: ObservationId,
    command: Mark,
    previous: Option<Menu>,
) -> Reply {
    match controls.present(id, command).await {
        Ok(page) if page.items.is_empty() => Reply::note("No matching controls. Say show choices."),
        Ok(page) => {
            let missing = match command {
                Mark::Highlight(n) | Mark::Pin(n) => !page.drawn.contains(&n),
                _ => false,
            };
            let mut reply = Reply::offer(Menu::Controls(id, page));
            if missing {
                reply.line.insert_str(0, "I can't place a mark there. ");
            }
            reply
        }
        Err(overlay::Failure::Changed) => Reply::note(REFRESH),
        Err(reason) => Reply {
            kind: Kind::Note,
            line: if reason == overlay::Failure::LastGroup {
                "That's the last group."
            } else {
                "There's no pin."
            }
            .into(),
            menu: previous,
        },
    }
}

struct Reply {
    line: String,
    menu: Option<Menu>,
    kind: super::output::Kind,
}

impl Reply {
    fn classified(line: impl Into<String>, kind: Kind) -> Self {
        Self {
            line: line.into(),
            menu: None,
            kind,
        }
    }
    fn note(line: impl Into<String>) -> Self {
        Self::classified(line, Kind::Note)
    }
    fn receipt(line: impl Into<String>) -> Self {
        Self::classified(line, Kind::Receipt)
    }
    fn answer(line: impl Into<String>) -> Self {
        Self::classified(line, Kind::Answer)
    }
    fn shell(outcome: shell::Outcome) -> Self {
        use shell::Outcome::*;
        let kind = match outcome {
            AppOpened { .. } | WorkspaceSwitched { .. } | WindowMovedToWorkspace { .. } => {
                Kind::VisibleSuccess
            }
            AppChoices(_) | AppMultipleWindows { .. } => Kind::Question,
            ScreenshotLocation(_) | CurrentWorkspace { .. } => Kind::Answer,
            ScreenshotSaved(_)
            | AppAlreadyFocused { .. }
            | AlreadyOnWorkspace { .. }
            | AlreadyOnTargetWorkspace { .. } => Kind::Receipt,
            _ => Kind::Note,
        };
        Self::classified(outcome.spoken(), kind)
    }
    fn edited(outcome: &edit::Outcome) -> Self {
        use edit::Outcome::*;
        Self::classified(
            outcome.spoken(),
            match outcome {
                Done | Undone => Kind::VisibleSuccess,
                ReadBack(_) | Instructions => Kind::Answer,
                Ambiguous(_) => Kind::Question,
                _ => Kind::Note,
            },
        )
    }

    fn offer(menu: Menu) -> Self {
        Self {
            line: menu.read(),
            menu: Some(menu),
            kind: super::output::Kind::Answer,
        }
    }
}

async fn navigate(controls: &mut dyn Controls, input: Action, menu: Option<Menu>) -> Reply {
    let input = match input {
        Action::Other(ref words) => match menu.as_ref().and_then(|m| m.spoken_number(words)) {
            Some(number) => Action::Choose(number),
            None => return Reply::answer(HELP),
        },
        Action::Named(ref words)
            if let Some(number) = menu.as_ref().and_then(|m| m.spoken_number(words)) =>
        {
            Action::Choose(number)
        }
        other => other,
    };
    if let Some(m) = controls.memory()
        && !matches!(input, Action::Memory(_))
    {
        m.heard_other();
    }
    match input {
        Action::Memory(command) => match remember::answer(controls, command).await {
            Some(reply) => reply,
            None => Reply::answer(HELP),
        },
        Action::Effort(command) => remember::effort(controls, command).await,
        Action::Shell(command) => match controls.shell(command).await {
            (shell::Outcome::AppChoices(menu), Some(id)) => Reply::offer(Menu::Apps(id, menu, 0)),
            (outcome, _) => Reply::shell(outcome),
        },
        Action::Edit(command) if controls.addressed() => controls.draft(Draft::Edit(command)).await,
        Action::Draft(draft) if !draft.opens() && !controls.addressed() => Reply::note(T3_FIRST),
        Action::Draft(draft) => {
            let draft = match draft {
                Draft::Send(_) => Draft::Send(match menu {
                    Some(Menu::Draft(revision)) => Some(revision),
                    _ => None,
                }),
                other => other,
            };
            controls.draft(draft).await
        }
        Action::Notes(command) => {
            let kind = match command {
                notes::Command::Read(_)
                | notes::Command::List { .. }
                | notes::Command::Search { .. } => Kind::Answer,
                _ => Kind::Receipt,
            };
            let line = controls.notes(command).await;
            if line == modules::NOTES_OFF {
                Reply::note(line)
            } else {
                Reply::classified(line, kind)
            }
        }
        Action::Terminal(command) => {
            use terminal::Outcome::*;
            let outcome = controls.terminal(command).await;
            let kind = match outcome {
                Running(_) | Idle | NoOutput | Text(_) => Kind::Answer,
                Drafted | Kept | Cleared | DraftDiscarded | Started | InterruptSent | Cancelled => {
                    Kind::Receipt
                }
                _ => Kind::Note,
            };
            Reply::classified(outcome.spoken(), kind)
        }
        Action::Pointer(command) => {
            let result = controls.pointer(command).await;
            if matches!(result, Err(pointer::Failure::Uncertain)) {
                controls.cancel();
            }
            let kind = match &result {
                Ok(pointer::Event::Position { .. }) => Kind::Answer,
                Ok(pointer::Event::Grid(marks)) if !marks.is_empty() => Kind::VisibleSuccess,
                Ok(pointer::Event::Outcome(pointer::Outcome::DragOutcomeUnknown)) => Kind::Note,
                Ok(pointer::Event::Outcome(_)) => Kind::Receipt,
                _ => Kind::Note,
            };
            Reply::classified(modules::pointer_line(&result), kind)
        }
        Action::Browser(command, _) => {
            let outcome = controls.browser(command).await;
            if outcome.is_uncertain() {
                controls.cancel();
            }
            modules::browser_reply(&outcome)
        }
        Action::Edit(command) => {
            let started = Instant::now();
            let kind = command.clone();
            let outcome = controls.edit(command).await;
            if outcome == edit::Outcome::Uncertain {
                controls.cancel();
            }
            let mut reply = Reply::edited(&outcome);
            let kept = memory::record::edit(&kind, &outcome, started.elapsed());
            remember::keep(controls, &mut reply, kept).await;
            reply
        }
        Action::Enter => {
            controls.access(portal::Mode::Startup).await;
            Reply::answer(HELP)
        }
        Action::Setup | Action::Access => {
            let mode = if matches!(input, Action::Setup) {
                portal::Mode::Setup
            } else {
                portal::Mode::Startup
            };
            let status = controls.access(mode).await;
            let kind = match status {
                portal::Status::Active { .. } => Kind::Answer,
                portal::Status::Opening => Kind::Receipt,
                _ => Kind::Note,
            };
            Reply::classified(status.spoken(), kind)
        }
        Action::Window(command) => navigation::handle(controls, command).await,
        Action::Show | Action::Buttons | Action::Named(_) => {
            let spoken = match &input {
                Action::Named(name) => Some(name.as_str()),
                _ => None,
            };
            // An adopted alias names the control it stands for; the control
            // is still looked up afresh.
            let aliased = match spoken {
                Some(words) => remember::alias(controls, words).await,
                None => None,
            };
            let name = aliased.as_ref().map(|(_, n)| n.as_str()).or(spoken);
            let observed = controls.observe(name).await;
            if let (Some((app, _)), Some(words), Some(m)) = (&aliased, spoken, controls.memory()) {
                let hit = observed.as_ref().is_ok_and(|v| v.choices.len() == 1);
                m.alias_used(app, words, hit);
            }
            match observed {
                Ok(view) => {
                    if let Some(label) = name {
                        match view.choices.as_slice() {
                            // Nothing accessible by that name: look for it.
                            [] => return click_on_screen(controls, label).await,
                            [choice] => {
                                return activate(
                                    controls,
                                    view.id,
                                    &overlay::Item::from(choice),
                                    spoken,
                                )
                                .await;
                            }
                            _ => {
                                let mut reply = present(controls, view.id, Mark::Show, None).await;
                                remember::rank(controls, label, &view.choices, &mut reply).await;
                                return reply;
                            }
                        }
                    } else if view.choices.is_empty() {
                        return Reply::note("I found no available controls.");
                    }
                    let command = if matches!(input, Action::Buttons) {
                        Mark::Buttons
                    } else {
                        Mark::Show
                    };
                    present(controls, view.id, command, None).await
                }
                // No accessibility: the screen is the evidence.
                Err(Failure::Unavailable(_)) if let Some(label) = name => {
                    click_on_screen(controls, label).await
                }
                Err(Failure::Unavailable(reason)) => Reply::note(format!("{reason} {REFRESH}")),
                Err(_) => {
                    controls.cancel();
                    Reply::note(format!("I lost the desktop connection. {REFRESH}"))
                }
            }
        }
        Action::Next | Action::Back | Action::Mark(_) => match menu {
            Some(current @ Menu::Controls(id, _)) => {
                let command = match input {
                    Action::Back => Mark::Previous,
                    Action::Next => Mark::Next,
                    Action::Mark(words) => {
                        let Some(command) = current.mark(&words) else {
                            return Reply {
                                kind: Kind::Question,
                                line: "Say a number from the current group.".into(),
                                menu: Some(current),
                            };
                        };
                        command
                    }
                    _ => unreachable!(),
                };
                present(controls, id, command, Some(current)).await
            }
            Some(Menu::Windows(id, windows, mut offset)) => {
                if matches!(input, Action::Back) {
                    offset = offset.saturating_sub(PAGE);
                } else if matches!(input, Action::Next) && offset + PAGE < windows.places.len() {
                    offset += PAGE;
                }
                Reply::offer(Menu::Windows(id, windows, offset))
            }
            Some(Menu::Apps(id, apps, mut offset)) => {
                if matches!(input, Action::Back) {
                    offset = offset.saturating_sub(PAGE);
                } else if matches!(input, Action::Next) && offset + PAGE < apps.choices.len() {
                    offset += PAGE;
                }
                Reply::offer(Menu::Apps(id, apps, offset))
            }
            Some(Menu::Draft(_)) | None => Reply::note(REFRESH),
        },
        Action::Choose(number) => match menu {
            Some(Menu::Apps(id, apps, offset)) => {
                let shown = apps
                    .choices
                    .iter()
                    .skip(offset)
                    .take(PAGE)
                    .any(|c| c.number == number);
                if !shown {
                    return Reply::note("Say a number from the applications I just read.");
                }
                Reply::shell(controls.choose_app(id, number).await)
            }
            Some(Menu::Windows(id, windows, offset)) => {
                let Some((_, place)) = windows
                    .places
                    .iter()
                    .enumerate()
                    .skip(offset)
                    .take(PAGE)
                    .find(|(index, _)| *index as u64 + 1 == number)
                else {
                    return Reply::note("Say list windows to hear the current choices.");
                };
                navigation::run(controls, id, windows::Command::Focus(place.handle.clone())).await
            }
            Some(Menu::Controls(id, page)) => {
                let Some(choice) = page.items.iter().find(|c| c.number == number) else {
                    return Reply {
                        kind: Kind::Note,
                        line: REFRESH.into(),
                        menu: Some(Menu::Controls(id, page)),
                    };
                };
                activate(controls, id, choice, None).await
            }
            Some(Menu::Draft(_)) | None => Reply::note(REFRESH),
        },
        _ => Reply::answer(HELP),
    }
}

/// A named control that accessibility can't offer: one visible reading of
/// the label, one press, then a look. Never a second press on a lost reply.
async fn click_on_screen(controls: &mut dyn Controls, label: &str) -> Reply {
    let started = Instant::now();
    let seen = controls.point(label).await;
    let mut reply = match seen {
        hands::Seen::Unavailable => Reply::note("I couldn't find that control. Say show choices."),
        hands::Seen::Uncertain => {
            controls.cancel();
            Reply::note(hands::Seen::Uncertain.spoken(label))
        }
        seen => Reply::classified(
            seen.spoken(label),
            match seen {
                hands::Seen::Clicked { changed: true } => Kind::VisibleSuccess,
                hands::Seen::Ambiguous(_) => Kind::Question,
                _ => Kind::Note,
            },
        ),
    };
    let kept = remember::clicked(label, seen, started.elapsed());
    remember::keep(controls, &mut reply, kept).await;
    reply
}

async fn activate(
    controls: &mut dyn Controls,
    id: ObservationId,
    choice: &overlay::Item,
    cue: Option<&str>,
) -> Reply {
    let started = Instant::now();
    // Only conventional activation verbs. Never run the first
    // arbitrary action offered by an application.
    let Some(verb) = ACTIVATE
        .into_iter()
        .find(|v| choice.verbs.iter().any(|verb| verb == v))
    else {
        return Reply::note("I can't activate that control.");
    };
    let outcome = controls.perform(id, choice.number, verb).await;
    let mut reply = Reply::note(match outcome {
        Outcome::Done => "Done.",
        Outcome::Unchanged => "Nothing changed.",
        Outcome::TargetChanged => "That moved. Say show choices again.",
        Outcome::Blocked => "I couldn't use that control. Say show choices again.",
        Outcome::Uncertain => {
            controls.cancel();
            "I couldn't verify the result. Check the destination before trying again."
        }
    });
    if outcome == Outcome::Done {
        reply.kind = Kind::VisibleSuccess;
    }
    let kept = memory::record::activation(
        &choice.role,
        &choice.name,
        verb,
        cue,
        &outcome,
        started.elapsed(),
    );
    remember::keep(controls, &mut reply, kept).await;
    reply
}

// Navigation, readback and reading use the same accessible output. A menu
// becomes actionable only after the output reports successful delivery.
#[async_trait]
trait Feedback: Send {
    async fn say(&mut self, line: &str, d: &Daemon, stop: &CancellationToken) -> bool;
    async fn read(
        &mut self,
        command: reader::Command,
        controls: &mut dyn Controls,
        d: &Daemon,
        stop: &CancellationToken,
    );

    /// A read-only guess about the one unnamed control, said like a reading.
    async fn explain(&mut self, controls: &mut dyn Controls, d: &Daemon, stop: &CancellationToken) {
        let line = controls.explain().await;
        self.say(line.as_deref().unwrap_or(EXPLAIN_NONE), d, stop)
            .await;
    }
}

#[async_trait]
impl Feedback for reader::Reader {
    async fn say(&mut self, line: &str, d: &Daemon, stop: &CancellationToken) -> bool {
        reader::Reader::say(self, line, d, stop).await
    }

    async fn read(
        &mut self,
        command: reader::Command,
        controls: &mut dyn Controls,
        d: &Daemon,
        stop: &CancellationToken,
    ) {
        if let reader::Command::Screen { changes } = command {
            self.clear_status();
            let line = match (controls.screen(changes).await, changes) {
                (Some(text), true) => format!("Possible text changes on this monitor. {text}"),
                (Some(text), false) => format!("Text I can make out on this monitor. {text}"),
                (None, true) => "I can't verify a text change on screen. Say read screen.".into(),
                (None, false) => {
                    "I don't have current screen text. Say check desktop access or read text."
                        .into()
                }
            };
            self.say(&line, d, stop).await;
        } else {
            self.run(command, controls.reading(), d, stop).await;
        }
    }

    async fn explain(&mut self, controls: &mut dyn Controls, d: &Daemon, stop: &CancellationToken) {
        // Like reading the screen: the status line must not be in the frame.
        self.clear_status();
        let line = controls.explain().await;
        self.say(line.as_deref().unwrap_or(EXPLAIN_NONE), d, stop)
            .await;
    }
}

/// The words after an entry to desktop mode ("desktop mode", "start" or
/// "enter desktop mode"), or None when the words are not one. The rest is
/// the first request, said in the same breath; empty when there is none.
pub(crate) fn desktop_entry(words: &str) -> Option<String> {
    static ENTRY: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)^[\s,.;:!?…—–-]*(?:(?:hey|okay|ok)\W+)?(?:ghost\W+)?(?:(?:start|enter)\s+)?desktop\s+mode\b[\s,.;:!?…—–-]*",
        )
        .unwrap()
    });
    let found = ENTRY.find(words)?;
    Some(words[found.end()..].trim().to_owned())
}

pub(crate) struct Coordinator {
    mode: Mode,
    opening: Option<Action>,
    controls: Local,
    reader: reader::Reader,
    /// Off by default. Its aliases and scanning apply only when the
    /// operator's `adaptive.json` turns it on.
    adaptive: AdaptiveController,
    /// Ghost's own session: Jev, anticipation and the seat loop.
    desk: desk::Desk,
}

impl Coordinator {
    pub(crate) fn new(d: &Arc<Daemon>) -> Self {
        // Jev decides by default. Its key is resolved like every provider
        // key (ghost_core::environment, through the daemon's settings).
        let cfg = d.cfg();
        let jev = super::decide::client(
            Some(cfg.typesafe_api_key.as_str()),
            Some(cfg.openrouter_api_key.as_str()),
        )
        .ok()
        .map(Arc::from);
        // In Ghost's own session the owner holds the compositor's Stop.
        let seat_stop = super::compositor::adopted().map(|seat| {
            let [_, _, stop, _] = seat.0;
            super::compositor::Stop::from_fd(stop)
        });
        let mut desk = desk::Desk::new(jev);
        if seat_stop.is_some() {
            // Ghost's own session: the operator's trial trace switch.
            desk.trial = desk::trace::Recorder::start();
            // Ghost's own session: the drawn state in its top layer.
            desk.state = Arc::new(super::state::Mark::session());
        }
        Self {
            desk,
            mode: Mode::Off,
            opening: None,
            controls: Local {
                seat_stop,
                vault: d.passwords(),
                memory: Some(memory::Memory::new(d.late.store.get().cloned())),
                modules: modules::Modules::new(
                    d.late.store.get().cloned(),
                    Some(crate::t3::T3Transport::new(
                        crate::t3::CliConfig::default(),
                        crate::t3::LinkStore::in_dir(&d.cfg().data_dir),
                    )),
                ),
                ..Default::default()
            },
            reader: reader::Reader::default(),
            adaptive: AdaptiveController::load_or_default(&d.cfg().config_dir),
        }
    }

    pub(crate) fn active(&self) -> bool {
        self.mode != Mode::Off
    }

    /// Only a spoken wake may take the floor. Keep a bare number and
    /// ordinary speech with the current conversation until entry.
    pub(crate) fn enter(&mut self, d: &Daemon, words: &str) -> bool {
        let core = normalize(words);
        let answer_setting = self.controls.seat_mode()
            && matches!(
                super::output::command(&core),
                Some(super::output::Control::SetVoice(_))
            );
        // In Ghost's session a request said in the same breath as the
        // entry is the first request: every word is for Ghost (ADR 0082).
        let first = desktop_entry(words)
            .filter(|rest| !rest.is_empty() && self.controls.seat_mode() && !answer_setting);
        let opening = match core.as_str() {
            "desktop mode" | "start desktop mode" | "enter desktop mode" => Action::Enter,
            "show choices" | "show desktop choices" => Action::Show,
            _ if answer_setting || first.is_some() => Action::Enter,
            _ => return false,
        };
        let bridge = d.late.voice_bridge.get();
        if !d.mic.is_off() && !d.own_voice_now() && !bridge.is_some_and(|b| b.own_voice_now()) {
            if let Some(b) = bridge {
                b.desktop(true);
            }
            self.mode = Mode::Navigation;
            self.opening = Some(opening);
            if answer_setting {
                self.desk.open_with_answer_control(words);
            } else if let Some(first) = first {
                self.desk.open_with_answer_control(&first);
            }
        }
        true
    }

    pub(crate) fn leave(&mut self, d: &Daemon) {
        self.controls.cancel();
        self.reader.clear();
        self.adaptive.retire();
        if let Some(t3) = &mut self.controls.modules.t3 {
            t3.addressed = false;
        }
        self.opening = None;
        self.mode = Mode::Off;
        if let Some(b) = d.late.voice_bridge.get() {
            b.desktop(false);
        }
    }

    pub(crate) async fn shutdown(&mut self, d: &Daemon) {
        self.leave(d);
        let _ = self.controls.reap().await;
    }

    pub(crate) async fn wait(&mut self, d: &Daemon) -> Option<PassiveWake> {
        let listener = lock(&d.listener).clone()?;
        let manual = lock(&d.manual).clone()?;
        if d.mic.is_off() || d.stop.is_cancelled() {
            if d.mic.is_off() {
                self.desk.state.set(super::state::State::MicOff);
            }
            return None;
        }
        if self.controls.seat_mode() {
            // Ghost's own session: partial words and onsets prepare while
            // the person speaks; the final words decide.
            self.opening = None;
            let Ok((mut rx, partials)) =
                listener.commands_with_partials(crate::wake::PartialConfig::default())
            else {
                tracing::warn!("desktop: microphone unavailable");
                self.desk.state.set(super::state::State::NoMic);
                return None;
            };
            return tokio::select! {
                biased;
                text = manual.wait() => Some(PassiveWake::Session(text)),
                wake = desk::listen(
                    d,
                    &mut self.mode,
                    &mut self.controls,
                    &mut self.reader,
                    &mut rx,
                    Some(partials),
                    &mut self.desk,
                ) => wake,
            };
        }
        let Ok(mut rx) = listener.commands() else {
            tracing::warn!("desktop: microphone unavailable");
            return None;
        };
        tokio::select! {
            biased;
            text = manual.wait() => Some(PassiveWake::Session(text)),
            wake = listen_with(
                d,
                &mut self.mode,
                self.opening.take(),
                &mut self.controls,
                &mut self.reader,
                &mut rx,
                Some(&mut self.adaptive).filter(|a| a.enabled()),
            ) => wake,
        }
    }

    /// Another owner needs the microphone. Retire the menu and all work
    /// before waiting for audio teardown. Dictation can return to navigation.
    pub(crate) fn interrupt(&mut self) {
        self.opening = None;
        self.controls.cancel();
    }
}

/// Do not queue a second action while inspecting, dispatching or speaking.
/// In particular a number must *start* after its own page finished playing.
/// Stop and quiet can cut across speech. Neither can cause new input.
#[derive(PartialEq, Eq)]
enum Activity {
    Listening,
    Working,
    Speaking,
}

async fn receive(
    rx: &mut mpsc::Receiver<Utterance>,
    after: Instant,
    activity: Activity,
    adaptive: Option<&AdaptiveController>,
) -> Option<Action> {
    while let Some(u) = rx.recv().await {
        let input = route(&u.words, adaptive);
        if matches!(input, Action::Stop(_)) {
            tracing::debug!(
                recognition_ms = (u.recognized - u.endpoint).as_millis() as u64,
                routing_ms = u.recognized.elapsed().as_millis() as u64,
                "desktop: stop recognized"
            );
            return Some(input);
        }
        if matches!(input, Action::Quiet) {
            if activity == Activity::Speaking {
                return Some(input);
            }
            continue;
        }
        if activity == Activity::Speaking || u.began < after {
            continue;
        }
        if activity == Activity::Listening
            || matches!(
                input,
                Action::Pause | Action::Exit | Action::Off | Action::Note(..)
            )
        {
            return Some(input);
        }
    }
    None
}

#[cfg(test)]
async fn listen(
    d: &Daemon,
    mode: &mut Mode,
    next: Option<Action>,
    controls: &mut dyn Controls,
    output: &mut dyn Feedback,
    rx: &mut mpsc::Receiver<Utterance>,
) -> Option<PassiveWake> {
    listen_with(d, mode, next, controls, output, rx, None).await
}

/// Mirror the menu the operator just heard into the scanner, or retire it.
fn mirror(adaptive: &mut AdaptiveController, menu: Option<&Menu>, at: Duration) {
    match menu {
        Some(Menu::Controls(id, page)) => {
            adaptive.offer_page(*id, page, at);
        }
        Some(Menu::Windows(id, windows, _)) => {
            adaptive.offer_windows(*id, windows, at);
        }
        // The scanner has no application menus yet: a number still works.
        Some(Menu::Apps(..) | Menu::Draft(_)) | None => adaptive.retire(),
    }
}

/// One adaptive alias. With nothing to scan it is the plain command. In a
/// scan, an activation goes to the menu it was offered from and nothing else.
enum Selected {
    Again(Action),
    Say(String),
}

fn select(
    adaptive: &mut AdaptiveController,
    event: SelectionEvent,
    menu: Option<&Menu>,
) -> Selected {
    if !adaptive.scanning() {
        return match event.command {
            SelectionCommand::Next => Selected::Again(Action::Next),
            SelectionCommand::Back => Selected::Again(Action::Back),
            SelectionCommand::Stop => Selected::Again(Action::Stop(Instant::now())),
            _ => Selected::Say(REFRESH.into()),
        };
    }
    let effect = adaptive.apply(event);
    match effect.scan {
        ScanEffect::Activate {
            observation, item, ..
        } if menu.and_then(Menu::id) == Some(observation) => {
            Selected::Again(Action::Choose(item.number))
        }
        ScanEffect::Activate { .. } | ScanEffect::StaleTarget { .. } | ScanEffect::NoChoices => {
            adaptive.retire();
            Selected::Say(REFRESH.into())
        }
        ScanEffect::GoBack => Selected::Again(Action::Back),
        ScanEffect::Stopped { .. } => Selected::Again(Action::Stop(Instant::now())),
        _ => Selected::Say(
            effect
                .feedback
                .spoken
                .clone()
                .or_else(|| effect.feedback.enlarged.as_ref().map(|c| c.status_line()))
                .unwrap_or_else(|| "Okay.".into()),
        ),
    }
}

async fn listen_with(
    d: &Daemon,
    mode: &mut Mode,
    mut next: Option<Action>,
    controls: &mut dyn Controls,
    output: &mut dyn Feedback,
    rx: &mut mpsc::Receiver<Utterance>,
    mut adaptive: Option<&mut AdaptiveController>,
) -> Option<PassiveWake> {
    let origin = Instant::now();
    let mut menu = None;
    let mut after = Instant::now();
    loop {
        let input = match next.take() {
            Some(input) => input,
            None => receive(rx, after, Activity::Listening, adaptive.as_deref()).await?,
        };
        if d.mic.is_off() || d.stop.is_cancelled() {
            return None;
        }
        let previous = menu.as_ref().and_then(Menu::marks);
        // A scan step keeps the scanner where it is. Everything else that
        // answers re-offers the menu it leaves, or retires the scan.
        let mut rescan = true;
        let reply = match input {
            Action::Stop(decided) => {
                controls.cancel();
                menu = None;
                if let Some(a) = adaptive.as_deref_mut() {
                    a.retire();
                }
                after = after.max(decided);
                if let Some(b) = d.late.voice_bridge.get() {
                    b.silence();
                }
                tracing::debug!(
                    cancel_us = decided.elapsed().as_micros() as u64,
                    "desktop: cancellation issued"
                );
                continue;
            }
            Action::Exit => return None,
            Action::Off => {
                controls.cancel();
                if d.mic.off(None).is_ok() {
                    return None;
                }
                Reply::note("I couldn't turn off the microphone.")
            }
            Action::Pause => {
                controls.cancel();
                *mode = Mode::Paused;
                Reply::receipt("Commands paused. Say resume commands to continue.")
            }
            Action::Resume => {
                *mode = Mode::Navigation;
                Reply::receipt("Desktop commands are on.")
            }
            _ if *mode == Mode::Paused => continue,
            Action::Note(kind, first) => return Some(PassiveWake::Note(kind, first)),
            Action::Select(event) => {
                let Some(a) = adaptive.as_deref_mut() else {
                    continue;
                };
                match select(a, event, menu.as_ref()) {
                    Selected::Again(action) => {
                        next = Some(action);
                        continue;
                    }
                    Selected::Say(line) => {
                        rescan = false;
                        Reply {
                            kind: Kind::Answer,
                            line,
                            menu: menu.take(),
                        }
                    }
                }
            }
            input @ (Action::Read(_) | Action::Explain) => {
                menu = None;
                let cancel = d.stop.child_token();
                let _on_interrupt = cancel.clone().drop_guard();
                tokio::select! {
                    biased;
                    interruption = receive(rx, after, Activity::Speaking, adaptive.as_deref()) => {
                        cancel.cancel();
                        let interruption = interruption?;
                        if !matches!(interruption, Action::Quiet) {
                            next = Some(interruption);
                            continue;
                        }
                    }
                    _ = async {
                        match input {
                            Action::Read(command) => output.read(command, controls, d, &cancel).await,
                            _ => output.explain(controls, d, &cancel).await,
                        }
                    } => {}
                }
                if let Some(a) = adaptive.as_deref_mut() {
                    a.retire();
                }
                after = Instant::now() + Duration::from_millis(1000);
                // Offline help and repeat may never have polled the document.
                if let Some(id) = previous {
                    tokio::select! {
                        biased;
                        interruption = receive(rx, after, Activity::Working, adaptive.as_deref()) => next = Some(interruption?),
                        _ = controls.present(id, Mark::Hide) => {}
                    }
                }
                continue;
            }
            // The browser goes first for words the reader also knows. With no
            // browser in front, the same words are the reader's.
            Action::Browser(command, Some(reading)) => {
                menu = None;
                let outcome = tokio::select! {
                    biased;
                    interruption = receive(rx, after, Activity::Working, adaptive.as_deref()) => {
                        next = Some(interruption?);
                        continue;
                    }
                    outcome = controls.browser(command) => outcome,
                };
                if outcome == browser::Outcome::Failed(browser::Failure::NotBrowser) {
                    next = Some(Action::Read(reading));
                    continue;
                }
                if outcome.is_uncertain() {
                    controls.cancel();
                }
                modules::browser_reply(&outcome)
            }
            input => {
                tokio::select! {
                    biased;
                    interruption = receive(rx, after, Activity::Working, adaptive.as_deref()) => {
                        next = Some(interruption?);
                        continue;
                    }
                    reply = navigate(controls, input, menu.take()) => reply,
                }
            }
        };
        menu = None;
        let offered = reply.menu.as_ref().and_then(Menu::marks);
        let cancel = d.stop.child_token();
        let _on_interrupt = cancel.clone().drop_guard();
        tokio::select! {
            biased;
            interruption = receive(rx, after, Activity::Speaking, adaptive.as_deref()) => {
                cancel.cancel();
                let interruption = interruption?;
                if !matches!(interruption, Action::Quiet) {
                    next = Some(interruption);
                }
            }
            delivered = output.say(&reply.line, d, &cancel) => {
                if delivered {
                    menu = reply.menu;
                }
            }
        }
        if let Some(a) = adaptive.as_deref_mut()
            && (rescan || menu.is_none())
        {
            mirror(a, menu.as_ref(), origin.elapsed());
        }
        after = Instant::now() + Duration::from_millis(1000);
        // A partial offer cannot take a number. Retire its drawing too,
        // without making Stop wait on the worker. An old ID cannot hide
        // the next menu, even when the two have identical numbers.
        if next.is_none()
            && menu.is_none()
            && let Some(id) = offered.or(previous)
        {
            tokio::select! {
                biased;
                interruption = receive(rx, after, Activity::Working, adaptive.as_deref()) => next = Some(interruption?),
                _ = controls.present(id, Mark::Hide) => {}
            }
        }
    }
}
