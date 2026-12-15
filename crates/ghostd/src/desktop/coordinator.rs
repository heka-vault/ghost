//! One local input owner (ADR 0082). A spoken "desktop mode" takes the
//! floor until "exit desktop mode". No unknown words fall through to T3.
//! Literal recording owns the microphone outright. Only its existing separate
//! "Ghost, cancel dictation" and "Ghost, stop dictating" interrupt the text.
//! F9, including words which sound like controls, keeps its own semantics.

mod navigation;
#[cfg(test)]
mod tests;

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use super::{atspi, edit, overlay, portal, reader, windows};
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
    Other(Zeroizing<String>),
}

fn action(words: &str) -> Action {
    // Strip only a leading address. A wake phrase embedded in text must
    // never turn the remainder into a new command.
    static ADDRESS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?i)^\s*(?:(?:hey|okay|ok)\W+)?ghost\b\W*").unwrap());
    let words = ADDRESS.replace(words, "");
    if let Some((kind, first)) = ghost_voice::wakeword::dictation_opening(&words) {
        return Action::Note(kind, Zeroizing::new(first.to_owned()));
    }
    // The literal payload retains case, punctuation and non-ASCII text.
    // "Write this down" still belongs to explicit voice notes above.
    if let Some(command) = edit::parse(&words) {
        return Action::Edit(command);
    }
    let normalized = normalize(&words);
    let core = normalized.strip_prefix("please ").unwrap_or(&normalized);
    let core = core.strip_suffix(" please").unwrap_or(core);
    match core {
        "stop" | "cancel" => Action::Stop(Instant::now()),
        "stop reading" | "stop speaking" | "stop talking" => Action::Quiet,
        phrase if ghost_voice::intents::STOP_LISTENING.contains(&phrase) => Action::Off,
        "pause commands" => Action::Pause,
        "resume commands" => Action::Resume,
        "exit desktop mode" | "leave desktop mode" => Action::Exit,
        phrase if let Some(command) = reader::parse(phrase) => match command {
            reader::Command::Pause => Action::Quiet,
            other => Action::Read(other),
        },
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

#[async_trait]
trait Controls: Send {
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
}

#[derive(Default)]
struct Local {
    vault: Option<Arc<Passwords>>,
    worker: Option<Worker>,
    retiring: Option<JoinHandle<std::io::Result<()>>>,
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
        if let Some(worker) = self.worker.take() {
            worker.cancel();
            self.retiring = Some(tokio::spawn(worker.shutdown()));
        }
    }
}

enum Menu {
    Controls(ObservationId, overlay::Page),
    Windows(ObservationId, windows::Menu, usize),
}

impl Menu {
    fn marks(&self) -> Option<ObservationId> {
        match self {
            Self::Controls(id, _) => Some(*id),
            Self::Windows(..) => None,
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
        Ok(page) if page.items.is_empty() => Reply::say("No matching controls. Say show choices."),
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
        Err(overlay::Failure::Changed) => Reply::say(REFRESH),
        Err(reason) => Reply {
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
}

impl Reply {
    fn say(line: impl Into<String>) -> Self {
        Self {
            line: line.into(),
            menu: None,
        }
    }

    fn offer(menu: Menu) -> Self {
        Self {
            line: menu.read(),
            menu: Some(menu),
        }
    }
}

async fn navigate(controls: &mut dyn Controls, input: Action, menu: Option<Menu>) -> Reply {
    let input = match input {
        Action::Other(ref words) => match menu.as_ref().and_then(|m| m.spoken_number(words)) {
            Some(number) => Action::Choose(number),
            None => return Reply::say(HELP),
        },
        Action::Named(ref words)
            if let Some(number) = menu.as_ref().and_then(|m| m.spoken_number(words)) =>
        {
            Action::Choose(number)
        }
        other => other,
    };
    match input {
        Action::Edit(command) => {
            let outcome = controls.edit(command).await;
            if outcome == edit::Outcome::Uncertain {
                controls.cancel();
            }
            Reply::say(outcome.spoken())
        }
        Action::Enter => {
            controls.access(portal::Mode::Startup).await;
            Reply::say(HELP)
        }
        Action::Setup | Action::Access => {
            let mode = if matches!(input, Action::Setup) {
                portal::Mode::Setup
            } else {
                portal::Mode::Startup
            };
            Reply::say(controls.access(mode).await.spoken())
        }
        Action::Window(command) => navigation::handle(controls, command).await,
        Action::Show | Action::Buttons | Action::Named(_) => {
            let name = match &input {
                Action::Named(name) => Some(name.as_str()),
                _ => None,
            };
            match controls.observe(name).await {
                Ok(view) => {
                    if name.is_some() {
                        match view.choices.as_slice() {
                            [] => {
                                return Reply::say(
                                    "I couldn't find that control. Say show choices.",
                                );
                            }
                            [choice] => {
                                return activate(controls, view.id, &overlay::Item::from(choice))
                                    .await;
                            }
                            _ => {}
                        }
                    } else if view.choices.is_empty() {
                        return Reply::say("I found no available controls.");
                    }
                    let command = if matches!(input, Action::Buttons) {
                        Mark::Buttons
                    } else {
                        Mark::Show
                    };
                    present(controls, view.id, command, None).await
                }
                Err(Failure::Unavailable(reason)) => Reply::say(format!("{reason} {REFRESH}")),
                Err(_) => {
                    controls.cancel();
                    Reply::say(format!("I lost the desktop connection. {REFRESH}"))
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
            None => Reply::say(REFRESH),
        },
        Action::Choose(number) => match menu {
            Some(Menu::Windows(id, windows, offset)) => {
                let Some((_, place)) = windows
                    .places
                    .iter()
                    .enumerate()
                    .skip(offset)
                    .take(PAGE)
                    .find(|(index, _)| *index as u64 + 1 == number)
                else {
                    return Reply::say("Say list windows to hear the current choices.");
                };
                navigation::run(controls, id, windows::Command::Focus(place.handle.clone())).await
            }
            Some(Menu::Controls(id, page)) => {
                let Some(choice) = page.items.iter().find(|c| c.number == number) else {
                    return Reply {
                        line: REFRESH.into(),
                        menu: Some(Menu::Controls(id, page)),
                    };
                };
                activate(controls, id, choice).await
            }
            None => Reply::say(REFRESH),
        },
        _ => Reply::say(HELP),
    }
}

async fn activate(controls: &mut dyn Controls, id: ObservationId, choice: &overlay::Item) -> Reply {
    // Only conventional activation verbs. Never run the first
    // arbitrary action offered by an application.
    let Some(verb) = ACTIVATE
        .into_iter()
        .find(|v| choice.verbs.iter().any(|verb| verb == v))
    else {
        return Reply::say("I can't activate that control.");
    };
    Reply::say(match controls.perform(id, choice.number, verb).await {
        Outcome::Done => "Done.",
        Outcome::Unchanged => "Nothing changed.",
        Outcome::TargetChanged => "That moved. Say show choices again.",
        Outcome::Blocked => "I couldn't use that control. Say show choices again.",
        Outcome::Uncertain => {
            controls.cancel();
            "I couldn't verify the result. Check the destination before trying again."
        }
    })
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
}

pub(crate) struct Coordinator {
    mode: Mode,
    opening: Option<Action>,
    controls: Local,
    reader: reader::Reader,
}

impl Coordinator {
    pub(crate) fn new(d: &Arc<Daemon>) -> Self {
        Self {
            mode: Mode::Off,
            opening: None,
            controls: Local {
                vault: d.passwords(),
                ..Default::default()
            },
            reader: reader::Reader::default(),
        }
    }

    pub(crate) fn active(&self) -> bool {
        self.mode != Mode::Off
    }

    /// Only a spoken wake may take the floor. Keep a bare number and
    /// ordinary speech with the current conversation until entry.
    pub(crate) fn enter(&mut self, d: &Daemon, words: &str) -> bool {
        let opening = match normalize(words).as_str() {
            "desktop mode" | "start desktop mode" | "enter desktop mode" => Action::Enter,
            "show choices" | "show desktop choices" => Action::Show,
            _ => return false,
        };
        let bridge = d.late.voice_bridge.get();
        if !d.mic.is_off() && !d.own_voice_now() && !bridge.is_some_and(|b| b.own_voice_now()) {
            if let Some(b) = bridge {
                b.desktop(true);
            }
            self.mode = Mode::Navigation;
            self.opening = Some(opening);
        }
        true
    }

    pub(crate) fn leave(&mut self, d: &Daemon) {
        self.controls.cancel();
        self.reader.clear();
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
            return None;
        }
        let Ok(mut rx) = listener.commands() else {
            tracing::warn!("desktop: microphone unavailable");
            return None;
        };
        tokio::select! {
            biased;
            text = manual.wait() => Some(PassiveWake::Session(text)),
            wake = listen(d, &mut self.mode, self.opening.take(), &mut self.controls, &mut self.reader, &mut rx) => wake,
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
) -> Option<Action> {
    while let Some(u) = rx.recv().await {
        let input = action(&u.words);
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

async fn listen(
    d: &Daemon,
    mode: &mut Mode,
    mut next: Option<Action>,
    controls: &mut dyn Controls,
    output: &mut dyn Feedback,
    rx: &mut mpsc::Receiver<Utterance>,
) -> Option<PassiveWake> {
    let mut menu = None;
    let mut after = Instant::now();
    loop {
        let input = match next.take() {
            Some(input) => input,
            None => receive(rx, after, Activity::Listening).await?,
        };
        if d.mic.is_off() || d.stop.is_cancelled() {
            return None;
        }
        let previous = menu.as_ref().and_then(Menu::marks);
        let reply = match input {
            Action::Stop(decided) => {
                controls.cancel();
                menu = None;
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
                Reply::say("I couldn't turn off the microphone.")
            }
            Action::Pause => {
                controls.cancel();
                *mode = Mode::Paused;
                Reply::say("Commands paused. Say resume commands to continue.")
            }
            Action::Resume => {
                *mode = Mode::Navigation;
                Reply::say("Desktop commands are on.")
            }
            _ if *mode == Mode::Paused => continue,
            Action::Note(kind, first) => return Some(PassiveWake::Note(kind, first)),
            Action::Read(command) => {
                menu = None;
                let cancel = d.stop.child_token();
                let _on_interrupt = cancel.clone().drop_guard();
                tokio::select! {
                    biased;
                    interruption = receive(rx, after, Activity::Speaking) => {
                        cancel.cancel();
                        let interruption = interruption?;
                        if !matches!(interruption, Action::Quiet) {
                            next = Some(interruption);
                            continue;
                        }
                    }
                    _ = output.read(command, controls, d, &cancel) => {}
                }
                after = Instant::now() + Duration::from_millis(1000);
                // Offline help and repeat may never have polled the document.
                if let Some(id) = previous {
                    tokio::select! {
                        biased;
                        interruption = receive(rx, after, Activity::Working) => next = Some(interruption?),
                        _ = controls.present(id, Mark::Hide) => {}
                    }
                }
                continue;
            }
            input => {
                tokio::select! {
                    biased;
                    interruption = receive(rx, after, Activity::Working) => {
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
            interruption = receive(rx, after, Activity::Speaking) => {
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
                interruption = receive(rx, after, Activity::Working) => next = Some(interruption?),
                _ = controls.present(id, Mark::Hide) => {}
            }
        }
    }
}
