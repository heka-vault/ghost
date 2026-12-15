//! Window navigation for one desktop worker (ADR 0082). Observe before the
//! first command and after errors. Each request is bound to the last observation.
//! Shell rechecks its revision in the same turn as the change. Only a fresh
//! observation of the effect completes it. Never retry an uncertain change.

use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::time::{sleep, timeout};

type Frame = [i32; 4];

#[derive(Debug, Deserialize)]
pub struct Monitor {
    pub frame: Option<Frame>,
    pub scale: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct Focus {
    pub handle: String,
    pub frame: Option<Frame>,
    pub monitor: Option<u32>,
    pub fullscreen: bool,
    pub showing: Option<bool>,
}

/// A root window and its current activation destination. A dialog belongs to
/// its root's place in history. Multiple competing dialogs have no target.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Place {
    pub handle: String,
    pub target: Option<String>,
    pub app_id: Option<String>,
    pub workspace: Option<u32>,
    pub focused: bool,
    pub dialog: bool,
}

/// The v1 Shell snapshot plus the navigation fields returned by Windows().
#[derive(Debug, Deserialize)]
pub struct Snapshot {
    version: u32,
    pub(super) revision: String,
    pub session: String,
    pub focus_generation: u64,
    pub workspace_generation: u64,
    pub display_generation: u64,
    pub workspace: Option<u32>,
    pub monitors: Vec<Monitor>,
    pub focus: Option<Focus>,
    pub work_area: Option<Frame>,
    pub windows: Vec<Place>,
}

impl Snapshot {
    pub fn current(&self) -> Option<&Place> {
        self.windows.iter().find(|w| w.focused)
    }

    fn place(&self, handle: &str) -> Option<&Place> {
        self.windows.iter().find(|w| w.handle == handle)
    }

    fn showing(&self) -> Option<(&Place, &Focus)> {
        let focus = self.focus.as_ref()?;
        let place = self.current()?;
        (focus.showing == Some(true) && place.target.as_ref() == Some(&focus.handle))
            .then_some((place, focus))
    }
}

/// The coordinator can describe and select places, but only the worker
/// retains the Shell revision and can dispatch the matching action.
#[derive(Debug, Deserialize, Serialize)]
pub struct Menu {
    pub places: Vec<Place>,
    pub previous: Option<String>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub enum Side {
    Left,
    Right,
}

#[derive(Deserialize, Serialize)]
pub enum Command {
    Focus(String),
    Open(String),
    Other,
    Back,
    Tile(Side),
    Move(u32),
}

#[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum Failure {
    Unavailable,
    Changed,
    Ambiguous,
    NoPrevious,
    Refused,
    Uncertain,
}

impl Failure {
    pub fn spoken(&self) -> &'static str {
        match self {
            Self::Unavailable => "I can't reach the window helper. You can still ask for help.",
            Self::Changed => "The desktop changed. Ask what’s here to get the current windows.",
            Self::Ambiguous => "There’s more than one choice. Ask me to list the windows.",
            Self::NoPrevious => "There’s no earlier window. Ask me which windows are open.",
            Self::Refused => "I couldn’t do that. Ask me which windows you can switch to.",
            Self::Uncertain => "I couldn’t verify that. Ask where you are before trying again.",
        }
    }
}

enum Request<'a> {
    Focus(&'a Place),
    Open(&'a str),
    Tile(Side, Frame),
    Move(u32),
}

impl Request<'_> {
    fn observed(&self, before: &Snapshot, after: &Snapshot) -> bool {
        let Some((place, focus)) = after.showing() else {
            return false;
        };
        let same_layout = !place.dialog
            && !focus.fullscreen
            && before.focus_generation == after.focus_generation
            && before.workspace_generation == after.workspace_generation
            && before.display_generation == after.display_generation
            && before.workspace == after.workspace
            && before.current().is_some_and(|w| w.handle == place.handle);
        match self {
            Self::Focus(w) => place.handle == w.handle && place.target == w.target,
            Self::Open(id) => {
                place.app_id.as_deref() == Some(id) && before.place(&place.handle).is_none()
            }
            Self::Tile(_, frame) => {
                same_layout
                    && focus.frame == Some(*frame)
                    && before.work_area == after.work_area
                    && before.focus.as_ref().and_then(|f| f.monitor) == focus.monitor
            }
            Self::Move(index) => {
                same_layout
                    && focus.monitor == Some(*index)
                    && after.monitors.get(*index as usize).is_some()
            }
        }
    }
}

#[async_trait]
trait Shell: Send + Sync {
    async fn read(&self) -> Option<Snapshot>;
    async fn request(&self, revision: &str, request: &Request<'_>) -> Option<bool>;
}

const NAME: &str = "dev.heka.Ghost.Desktop";
const PATH: &str = "/dev/heka/Ghost/Desktop";

#[async_trait]
impl Shell for zbus::Connection {
    async fn read(&self) -> Option<Snapshot> {
        let reply = self
            .call_method(Some(NAME), PATH, Some(NAME), "Windows", &())
            .await
            .ok()?;
        let body = reply.body();
        let json: &str = body.deserialize().ok()?;
        serde_json::from_str(json).ok()
    }

    async fn request(&self, revision: &str, request: &Request<'_>) -> Option<bool> {
        let (method, argument) = match request {
            Request::Focus(w) => ("Focus", w.handle.as_str()),
            Request::Open(id) => ("Open", *id),
            Request::Tile(Side::Left, _) => ("Tile", "left"),
            Request::Tile(Side::Right, _) => ("Tile", "right"),
            Request::Move(index) => {
                let reply = self
                    .call_method(Some(NAME), PATH, Some(NAME), "Move", &(revision, *index))
                    .await
                    .ok()?;
                return reply.body().deserialize().ok();
            }
        };
        let reply = self
            .call_method(Some(NAME), PATH, Some(NAME), method, &(revision, argument))
            .await
            .ok()?;
        reply.body().deserialize().ok()
    }
}

pub struct Navigator {
    shell: Box<dyn Shell>,
    view: Option<Snapshot>,
    // Most recent last. Only live root handles from this Shell session.
    history: Vec<String>,
}

impl Navigator {
    pub fn new(bus: zbus::Connection) -> Self {
        Self {
            shell: Box::new(bus),
            view: None,
            history: Vec::new(),
        }
    }

    pub async fn observe(&mut self) -> Result<&Snapshot, Failure> {
        let Some(view) = timeout(Duration::from_millis(500), self.shell.read())
            .await
            .ok()
            .flatten()
            .filter(|v| v.version == 1 && !v.session.is_empty() && !v.revision.is_empty())
        else {
            self.view = None;
            self.history.clear();
            return Err(Failure::Unavailable);
        };
        if self
            .view
            .as_ref()
            .is_none_or(|old| old.session != view.session)
        {
            self.history.clear();
        }
        self.record(view);
        Ok(self.view.as_ref().unwrap())
    }

    fn record(&mut self, view: Snapshot) {
        self.history.retain(|id| view.place(id).is_some());
        if let Some(current) = view.current()
            && self.history.last() != Some(&current.handle)
        {
            if self.history.len() == 32 {
                self.history.remove(0);
            }
            self.history.push(current.handle.clone());
        }
        self.view = Some(view);
    }

    pub fn previous(&self) -> Option<&Place> {
        self.previous_in(self.view.as_ref()?)
    }

    fn previous_in<'a>(&self, view: &'a Snapshot) -> Option<&'a Place> {
        self.history
            .iter()
            .rev()
            .find_map(|id| view.place(id).filter(|w| !w.focused))
    }

    pub async fn perform(&mut self, command: Command) -> Result<&Snapshot, Failure> {
        // Cancellation during dispatch or readback must retire this observation.
        let before = self.view.take().ok_or(Failure::Unavailable)?;
        let back = matches!(command, Command::Back);
        let request = match self.resolve(&before, &command) {
            Ok(request) => request,
            Err(error) => {
                self.view = Some(before);
                return Err(error);
            }
        };
        let result = timeout(Duration::from_secs(2), async {
            match self.shell.request(&before.revision, &request).await {
                Some(true) => {}
                Some(false) => return Err(Failure::Refused),
                None => return Err(Failure::Uncertain),
            }
            loop {
                let after = self.shell.read().await.ok_or(Failure::Uncertain)?;
                if after.version != 1
                    || after.session != before.session
                    || after.revision.is_empty()
                {
                    return Err(Failure::Uncertain);
                }
                if request.observed(&before, &after) {
                    return Ok(after);
                }
                sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .unwrap_or(Err(Failure::Uncertain));
        match result {
            Ok(view) => {
                if back && before.current().is_some() {
                    self.history.pop();
                }
                self.record(view);
                Ok(self.view.as_ref().unwrap())
            }
            Err(error) => {
                if error == Failure::Uncertain {
                    self.history.clear();
                } else {
                    self.view = Some(before);
                }
                Err(error)
            }
        }
    }

    fn resolve<'a>(
        &self,
        view: &'a Snapshot,
        command: &'a Command,
    ) -> Result<Request<'a>, Failure> {
        let activate = |w: &'a Place| {
            w.target
                .as_ref()
                .map(|_| Request::Focus(w))
                .ok_or(Failure::Ambiguous)
        };
        let layout = || {
            let (w, focus) = view.showing().ok_or(Failure::Changed)?;
            if w.dialog || focus.fullscreen || focus.monitor.is_none() {
                return Err(Failure::Refused);
            }
            Ok(())
        };
        match command {
            Command::Focus(id) => activate(view.place(id).ok_or(Failure::Changed)?),
            Command::Back => activate(self.previous_in(view).ok_or(Failure::NoPrevious)?),
            Command::Other => {
                let mut other = view.windows.iter().filter(|w| !w.focused);
                let w = other.next().ok_or(Failure::Refused)?;
                if other.next().is_some() {
                    return Err(Failure::Ambiguous);
                }
                activate(w)
            }
            Command::Open(id) => {
                let valid = id.strip_suffix(".desktop").is_some_and(|name| {
                    name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
                });
                if id.len() > 255 || !valid {
                    return Err(Failure::Refused);
                }
                let mut matches = view
                    .windows
                    .iter()
                    .filter(|w| w.app_id.as_deref() == Some(id.as_str()));
                match (matches.next(), matches.next()) {
                    (None, _) => Ok(Request::Open(id)),
                    (Some(w), None) => activate(w),
                    _ => Err(Failure::Ambiguous),
                }
            }
            Command::Move(index) => {
                layout()?;
                view.monitors
                    .get(*index as usize)
                    .map(|_| Request::Move(*index))
                    .ok_or(Failure::Changed)
            }
            Command::Tile(side) => {
                layout()?;
                let [x, y, width, height] = view.work_area.ok_or(Failure::Changed)?;
                if width < 2 || height <= 0 {
                    return Err(Failure::Refused);
                }
                let half = width / 2;
                let frame = match side {
                    Side::Left => [x, y, half, height],
                    Side::Right => [
                        x.checked_add(half).ok_or(Failure::Changed)?,
                        y,
                        width - half,
                        height,
                    ],
                };
                Ok(Request::Tile(*side, frame))
            }
        }
    }
}

#[cfg(test)]
mod tests;
