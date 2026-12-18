//! The seat worker's copy of the model, kept current on its own thread:
//! it waits for the compositor's WORLD_CHANGED notice (or a poke from the
//! worker, or a second at most), reads WORLD once, builds a [`Desktop`],
//! and pushes it to the coordinator on the worker's push line. The
//! installed catalog is rescanned when its directories change.
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use super::super::compositor::{Client, World, WorldSignal};
use super::super::shell::{XdgEnv, default_search_dirs};
use super::{Apps, Desktop, FocusedField, Launcher, Output, Win};

/// How long the thread waits for a notice before reading anyway.
const IDLE: Duration = Duration::from_secs(1);
/// How often the catalog's directories are checked for a change.
const RESCAN: Duration = Duration::from_secs(2);

/// FIELDS flags (compositor/protocol.h).
const TEXT_ENABLED: u64 = 1;
const PROTECTED: u64 = 2 | 4;

#[derive(Default)]
struct State {
    desktop: Option<Arc<Desktop>>,
    world: Option<World>,
    referenced: Option<u64>,
    launcher: Option<Launcher>,
    apps: Arc<Apps>,
}

#[derive(Clone)]
pub struct Live {
    state: Arc<Mutex<State>>,
    signal: WorldSignal,
    running: Arc<AtomicBool>,
}

fn guard<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Live {
    /// Start the reader. `line` is the push line to the coordinator, if
    /// this worker has one.
    pub fn start(
        client: Arc<Mutex<Client>>,
        signal: WorldSignal,
        line: Option<UnixStream>,
    ) -> std::io::Result<Self> {
        let live = Self {
            state: Arc::new(Mutex::new(State {
                apps: Arc::new(Apps::load(1)),
                ..State::default()
            })),
            signal,
            running: Arc::new(AtomicBool::new(true)),
        };
        let me = live.clone();
        std::thread::Builder::new()
            .name("desktop-world".into())
            .spawn(move || me.run(client, line))?;
        Ok(live)
    }

    /// A model with no compositor, for tests.
    #[cfg(test)]
    pub fn fixed(desktop: Desktop) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                apps: desktop.apps.clone(),
                desktop: Some(Arc::new(desktop)),
                ..State::default()
            })),
            signal: WorldSignal::default(),
            running: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::Relaxed);
        self.signal.poke();
    }

    /// The model as of the last read. Microseconds: an `Arc` clone.
    pub fn current(&self) -> Option<Arc<Desktop>> {
        guard(&self.state).desktop.clone()
    }

    pub(crate) fn painted_answer(&self, generation: u64, token: u64) -> Option<bool> {
        let state = guard(&self.state);
        let world = state.world.as_ref()?;
        (world.generation == generation).then(|| {
            world
                .answer_tokens
                .iter()
                .zip(&world.drawn_answers)
                .any(|(id, answer)| *id == token && answer.showing)
        })
    }

    pub fn apps(&self) -> Arc<Apps> {
        guard(&self.state).apps.clone()
    }

    /// Read the compositor now, on the caller's thread, and publish.
    pub fn refresh(&self, client: &Mutex<Client>) -> Option<Arc<Desktop>> {
        let world = guard(client).world().ok()?;
        Some(self.publish(world, None))
    }

    /// Scan the catalog now (an entry may have been written since the last
    /// scan) and publish the model with it when it changed.
    pub fn rescan(&self) {
        let version = guard(&self.state).apps.version;
        let apps = Apps::load(version + 1);
        let mut s = guard(&self.state);
        if apps.entries != s.apps.entries
            || apps.sites != s.apps.sites
            || apps.roles != s.apps.roles
            || apps.search != s.apps.search
        {
            s.apps = Arc::new(apps);
            Self::rebuild(&mut s);
            drop(s);
            self.signal.poke();
        }
    }

    /// The window Ghost last acted on or opened ("that one").
    pub fn refer(&self, id: Option<u64>) {
        let mut s = guard(&self.state);
        if s.referenced != id {
            s.referenced = id;
            Self::rebuild(&mut s);
            drop(s);
            self.signal.poke();
        }
    }

    pub fn referenced(&self) -> Option<u64> {
        guard(&self.state).referenced
    }

    /// The application list as it is on screen, or None once hidden.
    pub fn show_launcher(&self, launcher: Option<Launcher>) {
        let mut s = guard(&self.state);
        if s.launcher != launcher {
            s.launcher = launcher;
            Self::rebuild(&mut s);
            drop(s);
            self.signal.poke();
        }
    }

    pub fn launcher(&self) -> Option<Launcher> {
        guard(&self.state).launcher.clone()
    }

    fn rebuild(s: &mut State) {
        if let Some(world) = &s.world {
            s.desktop = Some(Arc::new(build(
                world,
                s.apps.clone(),
                s.referenced,
                s.launcher.clone(),
            )));
        }
    }

    fn publish(&self, world: World, apps: Option<Arc<Apps>>) -> Arc<Desktop> {
        let mut s = guard(&self.state);
        if let Some(apps) = apps {
            s.apps = apps;
        }
        if world.list[0] == 0
            && s.world
                .as_ref()
                .is_some_and(|p| p.list[0] != 0 || p.generation != world.generation)
        {
            s.launcher = None;
        }
        let desktop = Arc::new(build(
            &world,
            s.apps.clone(),
            s.referenced,
            s.launcher.clone(),
        ));
        s.world = Some(world);
        s.desktop = Some(desktop.clone());
        desktop
    }

    fn run(self, client: Arc<Mutex<Client>>, mut line: Option<UnixStream>) {
        let mut seen = 0;
        let mut pushed: Option<Arc<Desktop>> = None;
        let mut pushed_apps = 0;
        let mut fingerprint = catalog_fingerprint();
        let mut scanned = Instant::now();
        let mut first = true;
        while self.running.load(Ordering::Relaxed) {
            // Read at once on start: the first request may be waiting.
            if !std::mem::take(&mut first) {
                seen = self.signal.wait(seen, IDLE).max(seen);
            }
            if !self.running.load(Ordering::Relaxed) {
                break;
            }
            let mut apps = None;
            if scanned.elapsed() >= RESCAN {
                scanned = Instant::now();
                let now = catalog_fingerprint();
                if now != fingerprint {
                    fingerprint = now;
                    let version = guard(&self.state).apps.version + 1;
                    apps = Some(Arc::new(Apps::load(version)));
                }
            }
            let world = guard(&client).world();
            let desktop = match world {
                Ok(world) => self.publish(world, apps),
                Err(_) => {
                    if let Some(apps) = apps {
                        let mut s = guard(&self.state);
                        s.apps = apps;
                        Self::rebuild(&mut s);
                    }
                    let Some(d) = self.current() else {
                        continue;
                    };
                    d
                }
            };
            // Anything the coordinator has not seen goes down the line.
            let Some(stream) = line.as_mut() else {
                continue;
            };
            let mut ok = true;
            if desktop.apps.version != pushed_apps {
                ok &= push(
                    stream,
                    &super::super::worker::wire::Push::Apps(Box::new((*desktop.apps).clone())),
                )
                .is_ok();
                pushed_apps = desktop.apps.version;
            }
            if !pushed.as_deref().is_some_and(|p| same(p, &desktop)) {
                let mut bare = (*desktop).clone();
                bare.apps = Arc::new(Apps {
                    version: desktop.apps.version,
                    ..Apps::default()
                });
                ok &= push(
                    stream,
                    &super::super::worker::wire::Push::Desktop(Box::new(bare)),
                )
                .is_ok();
                pushed = Some(desktop);
            }
            if !ok {
                // The coordinator went away: the worker ends with it.
                line = None;
            }
        }
    }
}

fn push(stream: &mut UnixStream, value: &super::super::worker::wire::Push) -> std::io::Result<()> {
    super::super::worker::wire::send_blocking(stream, value)
}

/// What changes when an entry is added, removed or edited: each catalog
/// directory's and each entry's modification time, the default handlers
/// and the operator's site list.
fn catalog_fingerprint() -> Vec<(PathBuf, Option<SystemTime>)> {
    let env = XdgEnv::from_process();
    let mut paths: Vec<PathBuf> = default_search_dirs(&env)
        .into_iter()
        .map(|d| d.path)
        .collect();
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env.home.as_ref().map(|h| h.join(".config")));
    if let Some(c) = &config {
        paths.push(c.join("mimeapps.list"));
        paths.push(c.join("user-dirs.dirs"));
    }
    if let Some(f) = super::sites::file() {
        paths.push(f);
    }
    if let Some(f) = super::apps::roles_file() {
        paths.push(f);
    }
    paths
        .into_iter()
        .map(|p| {
            let t = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
            (p, t)
        })
        .collect()
}

/// The same desktop, whenever it was read.
fn same(a: &Desktop, b: &Desktop) -> bool {
    a.serial == b.serial
        && a.generation == b.generation
        && a.referenced == b.referenced
        && a.launcher == b.launcher
        && a.apps.version == b.apps.version
}

/// The model from one WORLD answer.
pub fn build(
    world: &World,
    apps: Arc<Apps>,
    referenced: Option<u64>,
    launcher: Option<Launcher>,
) -> Desktop {
    let outputs: Vec<Output> = world
        .outputs
        .iter()
        .map(|o| Output {
            id: o.id,
            name: o.name.clone(),
            bounds: o.bounds,
            scale_milli: o.scale_milli,
            transform: o.transform,
            work_area: o.work_area,
            fullscreen: (o.fullscreen != 0).then_some(o.fullscreen),
            focused: o.id == world.focused_output,
        })
        .collect();
    let fullscreen = |id: u64| outputs.iter().any(|o| o.fullscreen == Some(id));
    let mut windows = Vec::new();
    let mut stack = 0;
    let mut hidden = false;
    for (i, w) in world.windows.iter().enumerate() {
        if w.id == 0 {
            stack = 0;
            continue;
        }
        if w.minimized && !hidden {
            hidden = true;
            stack = 0;
        }
        windows.push(Win {
            id: w.id,
            app_id: w.app_id.clone(),
            title: w.title.clone(),
            output: (w.output != 0).then_some(w.output),
            bounds: w.bounds,
            focused: w.focused,
            minimized: w.minimized,
            fullscreen: fullscreen(w.id),
            stack,
            desktop_id: apps.owner_of(&w.app_id).map(|a| a.desktop_id.clone()),
            pid: world.pids.get(i).copied().unwrap_or(0),
        });
        stack += 1;
    }
    let focused = windows.iter().find(|w| w.focused).map(|w| w.id);
    let field = (world.field != 0 && world.field_flags & TEXT_ENABLED != 0).then(|| FocusedField {
        surface: world.field,
        window: windows
            .iter()
            .any(|w| w.id == world.field)
            .then_some(world.field)
            .or(focused),
        protected: world.field_flags & PROTECTED != 0,
        nonempty: nonempty(world.field_flags),
    });
    let referenced = referenced.filter(|id| windows.iter().any(|w| w.id == *id));
    Desktop {
        serial: world.serial,
        generation: world.generation,
        epoch: world.epoch,
        taken_ns: super::super::seat::now_ns(),
        outputs,
        windows,
        focused,
        referenced,
        field,
        keyboard: (world.keyboard != 0).then_some(world.keyboard),
        launcher,
        list_drawn: (world.list[0] != 0).then_some(world.list),
        drawn_answers: world.drawn_answers.clone(),
        marks: world.marks,
        apps,
    }
}

/// Whether the focused field holds text, from its FIELDS flags: known only
/// for an enabled, unprotected editor whose surrounding text the
/// compositor holds (bit 8); bit 16 says it is not empty.
pub fn nonempty(flags: u64) -> Option<bool> {
    let enabled_unprotected = flags & 0b111 == 1;
    (enabled_unprotected && flags & 8 != 0).then_some(flags & 16 != 0)
}

#[cfg(test)]
mod tests {
    use super::nonempty;

    #[test]
    fn a_field_says_it_holds_text_only_when_its_editor_told_the_compositor() {
        for (case, flags, expected) in [
            ("no text input", 0, None),
            ("unknown surrounding text", 1, None),
            ("protected input, text known", 1 | 2 | 8 | 16, None),
            ("password manager, text known", 1 | 4 | 8, None),
            ("known empty", 1 | 8, Some(false)),
            ("known not empty", 1 | 8 | 16, Some(true)),
            ("not enabled", 8 | 16, None),
        ] {
            assert_eq!(nonempty(flags), expected, "{case} (flags {flags:#b})");
        }
    }
}
