//! Accessibility as read-only evidence about what is inside one compositor
//! window (docs/benchmarks/2026-12-17-accessibility-evidence.md).
//!
//! The session's switch (`GHOST_DESKTOP_ACCESSIBILITY=on|off`, off by
//! default) decides whether any of this runs: off, [`shared`] is `None` and
//! nothing connects or asks. On, a window's structure is read from the
//! accessibility tree only when it agrees with the compositor: the
//! application on the bus is the window's own process (the bus daemon's
//! word for the connection, never the application's), one of its top-level
//! frames has the window's size and focus, and every node kept lies inside
//! that window. Otherwise the answer is nothing.
//!
//! Read-only: no accessibility action is invoked, no value set, no focus
//! moved. A node is a candidate or a fact for a proof; input still goes
//! through the compositor's seat, bound to a surface and a box, and the
//! compositor's own facts decide every proof. Names are application text:
//! data, bounded, never logged, never an instruction. A password field's
//! name and text are never read.
//!
//! Bounded and cancellable: one window per read, a node and depth budget,
//! and a deadline ([`DEADLINE`]); a late answer is dropped.

mod bind;
mod read;
#[cfg(test)]
mod tests;
// The worker's Desk includes offer.rs (the call for FocusField) and the
// measurement lab, lab.rs (worker/desk.rs).

use std::sync::OnceLock;
use std::time::Duration;

pub use bind::{Facts, Item, Kind, Name, Structure, to_layout, to_output, vetoed};

use crate::desktop::world::Desktop;

/// The variable that turns accessibility on for the session and the worker.
pub const SWITCH: &str = "GHOST_DESKTOP_ACCESSIBILITY";

/// The longest one window's read may take; a later answer is dropped.
/// Measured under load 13 to 37 (docs/benchmarks/2026-12-17-accessibility-evidence.md):
/// the editable-area search FocusField uses takes 1 to 61 ms median (Chrome
/// 37 to 41, p95 53), and a whole-window walk 4 to 185 ms (Chrome's p95 281,
/// which is why Chrome uses the one-call search). Nothing waits for it past
/// [`GRACE`]; this only bounds the work a slow application can cause.
pub const DEADLINE: Duration = Duration::from_millis(150);

/// Whether the session's switch is on.
pub fn enabled() -> bool {
    std::env::var(SWITCH).as_deref() == Ok("on")
}

/// The worker's one connection to the accessibility bus, started in the
/// background the first time it is asked for. `None` while the switch is off.
pub fn shared() -> Option<&'static Source> {
    static SOURCE: OnceLock<Option<Source>> = OnceLock::new();
    SOURCE
        .get_or_init(|| enabled().then(Source::start))
        .as_ref()
}

/// A connection to the accessibility bus that may not be ready yet.
pub struct Source {
    conn: std::sync::Arc<tokio::sync::OnceCell<zbus::Connection>>,
}

impl Source {
    /// Connect in the background: a read before the connection exists
    /// answers nothing rather than waiting for it.
    fn start() -> Self {
        let conn = std::sync::Arc::new(tokio::sync::OnceCell::new());
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let cell = conn.clone();
            runtime.spawn(async move {
                for _ in 0..20 {
                    if let Some(c) = read::connect().await {
                        let _ = cell.set(c);
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            });
        }
        Self { conn }
    }

    /// For a lab: wait for the connection, up to `limit`.
    #[cfg(test)]
    pub async fn ready(&self, limit: Duration) -> bool {
        let until = tokio::time::Instant::now() + limit;
        while tokio::time::Instant::now() < until {
            if self.conn.get().is_some() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    }

    /// Lab only: why a window does or does not agree.
    #[cfg(test)]
    pub async fn explain(&self, facts: &Facts) -> serde_json::Value {
        match self.conn.get() {
            Some(c) => read::explain(&read::Live::new(c.clone()), facts).await,
            None => serde_json::json!({"connected": false}),
        }
    }

    /// One window's structure, or nothing when it is not available within
    /// `deadline` or the tree does not agree with the compositor.
    /// The editable areas only, by the one-call search where the window's
    /// toolkit offers it.
    #[cfg(test)]
    pub async fn editables(&self, facts: &Facts, deadline: Duration) -> Option<Structure> {
        let conn = self.conn.get()?.clone();
        let bus = read::Live::new(conn);
        tokio::time::timeout(
            deadline,
            read::editables(&bus, facts, read::Budget::default()),
        )
        .await
        .ok()
        .flatten()
    }

    pub async fn window(&self, facts: &Facts, deadline: Duration) -> Option<Structure> {
        let conn = self.conn.get()?.clone();
        let bus = read::Live::new(conn);
        tokio::time::timeout(deadline, read::window(&bus, facts, read::Budget::default()))
            .await
            .ok()
            .flatten()
    }
}

/// The compositor's facts about window `id`, for a read bound to it.
/// `surface` is the window's toplevel surface in layout coordinates, from a
/// current receipt: a client's own shadow is part of it and a title bar the
/// compositor draws is not, which is what Chromium and Electron measure
/// from. `content` is the compositor's content box, what GTK 4 measures
/// from. Without either, the window's model bounds.
pub fn facts(
    desktop: &Desktop,
    id: u64,
    surface: Option<[i32; 4]>,
    content: Option<[i32; 4]>,
) -> Option<Facts> {
    let win = desktop.windows.iter().find(|w| w.id == id)?;
    let output = desktop.outputs.iter().find(|o| Some(o.id) == win.output)?;
    (win.pid != 0 && !win.minimized).then(|| Facts {
        pid: win.pid,
        bounds: surface.unwrap_or(win.bounds),
        alt: [
            content.filter(|c| surface.is_some_and(|s| s != *c)),
            surface.filter(|s| *s != win.bounds).map(|_| win.bounds),
        ],
        focused: desktop.focused == Some(id),
        output: output.bounds,
        scale_milli: output.scale_milli,
    })
}

/// An editable area offered to `FocusField` as a candidate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Area {
    /// Global logical coordinates (layout): left, top, width, height.
    pub bounds: [i32; 4],
    /// The tree's name for it, bounded: application text, data only, for
    /// matching the person's own name for the field. Never logged.
    pub label: Name,
}

/// For `FocusField`: the editable areas of window `id` that the tree and
/// the compositor agree on, largest first, never a password field. Empty
/// when the switch is off, the bus is not ready, the read is late
/// ([`DEADLINE`]), or the process or geometry disagrees. A candidate only:
/// the press still goes through the seat, and only the compositor's model
/// proves a field took the keyboard.
pub async fn editable_areas(
    desktop: &Desktop,
    id: u64,
    surface: Option<[i32; 4]>,
    content: Option<[i32; 4]>,
) -> Vec<Area> {
    let (Some(source), Some(facts)) = (shared(), facts(desktop, id, surface, content)) else {
        return Vec::new();
    };
    let Some(structure) = source.window(&facts, DEADLINE).await else {
        return Vec::new();
    };
    bind::editable_areas(&structure)
}

/// The editable areas of a structure already read, as [`editable_areas`]
/// gives them.
pub fn areas(structure: &Structure) -> Vec<Area> {
    bind::editable_areas(structure)
}

/// How long `FocusField` may wait, once its pixel candidates are ready, for
/// a structural read it started at the same moment, before it goes on with
/// pixels alone. A read that misses it is not cancelled: it finishes in the
/// background (within [`DEADLINE`]) and is kept for [`KEPT`], so the next
/// request on the same window answers at once.
pub const GRACE: Duration = Duration::from_millis(40);

/// How long an answer is kept, and only while the window's facts and the
/// desktop's generation are unchanged (any focus, geometry or window change).
pub const KEPT: Duration = Duration::from_millis(1000);

struct Kept {
    id: u64,
    generation: u64,
    facts: Facts,
    at: tokio::time::Instant,
    found: Found,
}

fn kept() -> &'static std::sync::Mutex<Option<Kept>> {
    static KEPT_AREAS: OnceLock<std::sync::Mutex<Option<Kept>>> = OnceLock::new();
    KEPT_AREAS.get_or_init(|| std::sync::Mutex::new(None))
}

/// What a structural read found for `FocusField`: the editable areas to
/// offer, and what the tree says is pressed (to veto a pixel candidate).
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub areas: Vec<Area>,
    /// Buttons, links, toggles, menu items: layout coordinates.
    pub pressed: Vec<[i32; 4]>,
}

impl Found {
    /// The tree says this pixel candidate (layout coordinates) is a button,
    /// not a place to type. Never true when nothing was read.
    pub fn vetoes(&self, candidate: [i32; 4]) -> bool {
        let editable: Vec<[i32; 4]> = self.areas.iter().map(|a| a.bounds).collect();
        bind::vetoed(candidate, &self.pressed, &editable)
    }
}

/// A structural answer on its way: started at once, collected later.
pub enum Pending {
    Ready(Found),
    Reading(tokio::task::JoinHandle<Option<Found>>),
}

impl Pending {
    /// Whatever has arrived, waiting at most [`GRACE`] more. A read still
    /// running then is left to finish and be kept; nothing waits for it.
    pub async fn within_grace(self) -> Found {
        match self {
            Self::Ready(found) => found,
            Self::Reading(read) => match tokio::time::timeout(GRACE, read).await {
                Ok(Ok(Some(found))) => found,
                _ => Found::default(),
            },
        }
    }
}

/// [`editable_areas`] started without making anyone wait: the kept answer
/// when it still holds, else a read running in the background.
pub fn editable_areas_start(
    desktop: &Desktop,
    id: u64,
    surface: Option<[i32; 4]>,
    content: Option<[i32; 4]>,
) -> Pending {
    let (Some(source), Some(facts)) = (shared(), facts(desktop, id, surface, content)) else {
        tracing::debug!("structure: no facts for window {id}");
        return Pending::Ready(Found::default());
    };
    let generation = desktop.generation;
    if let Some(k) = kept().lock().unwrap().as_ref()
        && k.id == id
        && k.generation == generation
        && k.facts == facts
        && k.at.elapsed() < KEPT
    {
        return Pending::Ready(k.found.clone());
    }
    let Some(conn) = source.conn.get().cloned() else {
        return Pending::Ready(Found::default());
    };
    Pending::Reading(tokio::spawn(async move {
        let bus = read::Live::new(conn);
        let s = tokio::time::timeout(
            DEADLINE,
            read::editables(&bus, &facts, read::Budget::default()),
        )
        .await
        .ok()
        .flatten();
        if s.is_none() {
            tracing::debug!("structure: window {id} late or not bound");
        }
        let s = s?;
        let found = Found {
            areas: bind::editable_areas(&s),
            pressed: bind::pressed(&s),
        };
        *kept().lock().unwrap() = Some(Kept {
            id,
            generation,
            facts,
            at: tokio::time::Instant::now(),
            found: found.clone(),
        });
        Some(found)
    }))
}
