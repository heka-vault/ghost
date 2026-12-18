//! The read: find the window's application by its process, its frame by
//! size and focus, then walk that frame's showing subtree breadth first with
//! a few dozen requests in flight. Only queries; nothing here invokes,
//! sets or focuses anything.

use async_trait::async_trait;
use futures::future::join_all;

use super::bind::{self, Facts, Frame, Item, Kind, Name, Structure};
use crate::atspi::native;
use ghost_desktop_platform::focus::{Atspi, Node, REGISTRY, ROOT, States, Tree};

/// AT-SPI state bits (`AtspiStateType`) this read uses.
pub(super) mod state {
    pub use ghost_desktop_platform::focus::state::{
        ACTIVE, DEFUNCT, EDITABLE, FOCUSED, READ_ONLY, SHOWING,
    };
    pub const ICONIFIED: u32 = 15;
    pub const MULTI_LINE: u32 = 17;
    pub const ENABLED: u32 = 8;
    pub const SENSITIVE: u32 = 24;
    pub const MANAGES_DESCENDANTS: u32 = 31;
}
use state::*;

/// How much one read may visit.
#[derive(Clone, Copy, Debug)]
pub(super) struct Budget {
    pub apps: usize,
    pub nodes: usize,
    pub children: usize,
    pub depth: usize,
    /// Requests in flight at once.
    pub wide: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            apps: 96,
            nodes: 1_500,
            children: 400,
            depth: 64,
            wide: 32,
        }
    }
}

/// The questions a read asks. `None` is "couldn't tell".
#[async_trait]
pub(super) trait Bus: Send + Sync {
    async fn apps(&self) -> Option<Vec<Node>>;
    /// The process of an application's connection, from the bus daemon.
    async fn pid(&self, app: &Node) -> Option<u32>;
    async fn children(&self, node: &Node) -> Option<Vec<Node>>;
    async fn states(&self, node: &Node) -> Option<States>;
    async fn role(&self, node: &Node) -> Option<String>;
    /// Window-relative logical pixels.
    async fn extents(&self, node: &Node) -> Option<[i32; 4]>;
    async fn name(&self, node: &Node) -> Option<String>;
    async fn interfaces(&self, node: &Node) -> Option<Vec<String>>;
    /// Collection.GetMatches under `node`: every descendant with all of
    /// these states and any of these roles (bit sets; empty matches all).
    async fn matches(&self, node: &Node, states: &[i32], roles: &[i32]) -> Option<Vec<Node>>;
}

const COLLECTION: &str = "org.a11y.atspi.Collection";
const ROLE_DOCUMENT_WEB: u32 = 95;
/// Push and toggle buttons, links, menu items, check and radio boxes, combo
/// boxes and tabs: things to press, never a place to type.
const ROLES_PRESSED: [u32; 11] = [43, 62, 88, 35, 7, 44, 11, 37, 8, 45, 43];
const MATCH_ALL: i32 = 1;
const MATCH_ANY: i32 = 2;

fn bits(set: &[u32], words: usize) -> Vec<i32> {
    let mut out = vec![0i32; words];
    for b in set {
        if let Some(w) = out.get_mut(*b as usize / 32) {
            *w |= (1u32 << (b % 32)) as i32;
        }
    }
    out
}

/// The session's accessibility bus: `AT_SPI_BUS_ADDRESS` in Ghost's own
/// session, the session bus's `org.a11y.Bus` in an installed one.
pub(super) async fn connect() -> Option<zbus::Connection> {
    use std::time::Duration;
    if let Ok(address) = std::env::var("AT_SPI_BUS_ADDRESS")
        && !address.is_empty()
    {
        return tokio::time::timeout(Duration::from_secs(1), async {
            zbus::connection::Builder::address(address.as_str())
                .ok()?
                .build()
                .await
                .ok()
        })
        .await
        .ok()
        .flatten();
    }
    ghost_desktop_platform::focus::AtspiFocus::default()
        .connection()
        .await
}

pub(super) struct Live(Atspi);

impl Live {
    pub fn new(conn: zbus::Connection) -> Self {
        Self(Atspi(conn))
    }
}

#[async_trait]
impl Bus for Live {
    async fn apps(&self) -> Option<Vec<Node>> {
        self.0
            .children(&Node {
                bus: REGISTRY.into(),
                path: ROOT.into(),
            })
            .await
    }

    async fn pid(&self, app: &Node) -> Option<u32> {
        let reply = tokio::time::timeout(
            ghost_desktop_platform::focus::CALL_WAIT,
            self.0.0.call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetConnectionUnixProcessID",
                &(app.bus.as_str(),),
            ),
        )
        .await
        .ok()?
        .ok()?;
        reply.body().deserialize::<u32>().ok()
    }

    async fn children(&self, node: &Node) -> Option<Vec<Node>> {
        self.0.children(node).await
    }

    async fn states(&self, node: &Node) -> Option<States> {
        self.0.states(node).await
    }

    async fn role(&self, node: &Node) -> Option<String> {
        self.0.call(node, "GetRoleName").await
    }

    async fn extents(&self, node: &Node) -> Option<[i32; 4]> {
        native::bounds(&self.0, node).await
    }

    async fn name(&self, node: &Node) -> Option<String> {
        let value = native::property(
            &self.0,
            node,
            ghost_desktop_platform::focus::ACCESSIBLE,
            "Name",
        )
        .await
        .ok()?;
        String::try_from(value).ok()
    }

    async fn interfaces(&self, node: &Node) -> Option<Vec<String>> {
        self.0.interfaces(node).await
    }

    async fn matches(&self, node: &Node, states: &[i32], roles: &[i32]) -> Option<Vec<Node>> {
        type Rule = (
            Vec<i32>,
            i32,
            std::collections::HashMap<String, String>,
            i32,
            Vec<i32>,
            i32,
            Vec<String>,
            i32,
            bool,
        );
        let rule: Rule = (
            states.to_vec(),
            MATCH_ALL,
            Default::default(),
            MATCH_ALL,
            roles.to_vec(),
            if roles.iter().any(|r| *r != 0) {
                MATCH_ANY
            } else {
                MATCH_ALL
            },
            Vec::new(),
            MATCH_ALL,
            false,
        );
        let found: Vec<(String, zbus::zvariant::OwnedObjectPath)> = native::request(
            &self.0,
            node,
            COLLECTION,
            "GetMatches",
            // Canonical order (1; 0 is SORT_ORDER_INVALID and matches
            // nothing), no limit on the count, the whole subtree.
            &(rule, 1u32, 0i32, true),
        )
        .await
        .ok()?;
        Some(
            found
                .into_iter()
                .map(|(bus, path)| Node {
                    bus,
                    path: path.as_str().to_owned(),
                })
                .collect(),
        )
    }
}

fn valid(node: &Node) -> bool {
    node.bus.starts_with(':') && node.path.len() <= 1024 && node.path != "/org/a11y/atspi/null"
}

/// The frame that is the compositor's window, among the top-level children
/// of every application whose connection belongs to the window's process.
async fn frame_of(bus: &dyn Bus, facts: &Facts, budget: Budget) -> Option<Node> {
    let apps = bus.apps().await?;
    if apps.len() > budget.apps {
        return None;
    }
    let pids = join_all(apps.iter().map(|a| bus.pid(a))).await;
    let mut tops = Vec::new();
    for (app, pid) in apps.iter().zip(pids) {
        if pid == Some(facts.pid) && valid(app) {
            let kids = bus.children(app).await?;
            tops.extend(kids.into_iter().filter(|k| k.bus == app.bus && valid(k)));
        }
    }
    if tops.is_empty() || tops.len() > budget.children {
        return None;
    }
    let seen = join_all(tops.iter().map(|t| async {
        let (states, rect) = futures::join!(bus.states(t), bus.extents(t));
        (states, rect)
    }))
    .await;
    let frames: Vec<Frame> = seen
        .iter()
        .enumerate()
        .filter_map(|(index, (states, rect))| {
            let (s, [_, _, w, h]) = ((*states)?, (*rect)?);
            Some(Frame {
                index,
                size: [w, h],
                active: s.has(ACTIVE),
                showing: s.has(SHOWING) && !s.has(ICONIFIED) && !s.has(DEFUNCT),
            })
        })
        .collect();
    bind::frame(&frames, facts).map(|i| tops[i].clone())
}

struct Pending {
    node: Node,
    parent: String,
    in_editable: bool,
    depth: usize,
    /// Divide this subtree's bounds by this, in thousandths (a page in
    /// device pixels); 1000 otherwise.
    scale: u32,
}

/// One window's structure, or None when the tree does not agree with the
/// compositor or a budget runs out.
pub(super) async fn window(bus: &dyn Bus, facts: &Facts, budget: Budget) -> Option<Structure> {
    let mut bound = None;
    for rect in std::iter::once(Some(facts.bounds))
        .chain(facts.alt)
        .flatten()
    {
        let f = Facts {
            bounds: rect,
            alt: [None; 2],
            ..*facts
        };
        if let Some(frame) = frame_of(bus, &f, budget).await {
            bound = Some((frame, f));
            break;
        }
    }
    let (frame, facts) = bound?;
    let facts = &facts;
    let mut out = Structure {
        bound: Some(*facts),
        ..Structure::default()
    };
    let mut level = vec![Pending {
        node: frame,
        parent: String::new(),
        in_editable: false,
        depth: 0,
        scale: 1000,
    }];
    while !level.is_empty() {
        let mut next = Vec::new();
        for chunk in level.chunks(budget.wide.max(1)) {
            let seen = join_all(chunk.iter().map(|p| visit(bus, p, facts))).await;
            for (pending, visit) in chunk.iter().zip(seen) {
                out.nodes += 1;
                if out.nodes > budget.nodes {
                    return None;
                }
                let Some(v) = visit else { continue };
                out.dialog |= bind::dialog(&v.role);
                out.dropped += usize::from(v.outside);
                match v.item {
                    Some(item) if bind::inside(item.rect, facts) => out.items.push(item),
                    Some(_) => out.dropped += 1,
                    None => {}
                }
                if pending.depth + 1 > budget.depth || v.children.len() > budget.children {
                    continue;
                }
                next.extend(v.children.into_iter().filter(valid).map(|node| Pending {
                    node,
                    parent: v.role.clone(),
                    in_editable: v.editable,
                    depth: pending.depth + 1,
                    scale: v.scale,
                }));
            }
        }
        level = next;
    }
    Some(out)
}

struct Visit {
    role: String,
    scale: u32,
    /// A page whose own bounds lie outside the window: not entered.
    outside: bool,
    editable: bool,
    item: Option<Item>,
    children: Vec<Node>,
}

async fn visit(bus: &dyn Bus, p: &Pending, facts: &Facts) -> Option<Visit> {
    let (states, role, children) = futures::join!(
        bus.states(&p.node),
        bus.role(&p.node),
        bus.children(&p.node)
    );
    let (states, role) = (states?, role?);
    let mut scale = p.scale;
    let mut outside = false;
    if bind::document(&role) && p.scale == 1000 {
        match bus.extents(&p.node).await {
            Some(r) if bind::inside(r, facts) => {}
            Some(r) => match bind::device_scale(r, facts) {
                Some(s) => scale = s,
                None => outside = true,
            },
            None => outside = true,
        }
    }
    if !states.has(SHOWING) || states.has(DEFUNCT) || outside {
        return Some(Visit {
            scale,
            outside,
            role,
            editable: p.in_editable,
            item: None,
            children: Vec::new(),
        });
    }
    let editable = states.has(EDITABLE) && !states.has(READ_ONLY);
    let kind = if bind::protected(&role) {
        Some(Kind::Protected)
    } else if editable && !p.in_editable {
        Some(Kind::Editable {
            multi_line: states.has(MULTI_LINE),
        })
    } else if p.in_editable {
        None
    } else if bind::control(&role) {
        Some(Kind::Control)
    } else if bind::row(&role) {
        Some(Kind::Row)
    } else {
        None
    };
    let item = match kind {
        None => None,
        Some(kind) => {
            let read_name = kind != Kind::Protected;
            let (rect, name) = futures::join!(bus.extents(&p.node), async {
                if read_name {
                    bus.name(&p.node).await
                } else {
                    None
                }
            });
            rect.map(|rect| Item {
                rect: bind::unscale(rect, scale),
                kind,
                role: role.chars().take(64).collect(),
                parent: p.parent.chars().take(64).collect(),
                name: name.map(|n| Name::bounded(&n)).unwrap_or_default(),
                focused: states.has(FOCUSED),
                enabled: states.has(SENSITIVE) || states.has(ENABLED),
            })
        }
    };
    // A list that manages its descendants may hold thousands of virtual
    // children; the visible rows come through the budget like any others.
    // A password field's insides are never read.
    let children = if kind == Some(Kind::Protected) {
        Vec::new()
    } else if states.has(MANAGES_DESCENDANTS) {
        children
            .map(|c| c.into_iter().take(200).collect())
            .unwrap_or_default()
    } else {
        children.unwrap_or_default()
    };
    Some(Visit {
        scale,
        outside: false,
        role,
        editable: editable || p.in_editable,
        item,
        children,
    })
}

/// Lab only: why a window does or does not agree, in numbers and states.
#[cfg(test)]
pub(super) async fn explain(bus: &dyn Bus, facts: &Facts) -> serde_json::Value {
    let Some(apps) = bus.apps().await else {
        return serde_json::json!({"apps": null});
    };
    let pids = join_all(apps.iter().map(|a| bus.pid(a))).await;
    let mut frames = Vec::new();
    for (app, pid) in apps.iter().zip(&pids) {
        if *pid == Some(facts.pid) {
            for top in bus.children(app).await.unwrap_or_default() {
                let (s, r) = futures::join!(bus.states(&top), bus.extents(&top));
                frames.push(serde_json::json!({
                    "size": r.map(|[_, _, w, h]| [w, h]),
                    "active": s.map(|s| s.has(ACTIVE)),
                    "showing": s.map(|s| s.has(SHOWING)),
                }));
            }
        }
    }
    serde_json::json!({
        "apps": apps.len(),
        "same_pid": pids.iter().filter(|p| **p == Some(facts.pid)).count(),
        "window": [facts.bounds[2], facts.bounds[3]],
        "focused": facts.focused,
        "frames": frames,
    })
}

/// The editable areas only, for `FocusField`: one Collection search for them
/// where the frame offers it (Chromium, Electron, GTK 3, Firefox), else the
/// walk. The binding, scale and inside rules are the walk's.
pub(super) async fn editables(bus: &dyn Bus, facts: &Facts, budget: Budget) -> Option<Structure> {
    let mut bound = None;
    for rect in std::iter::once(Some(facts.bounds))
        .chain(facts.alt)
        .flatten()
    {
        let f = Facts {
            bounds: rect,
            alt: [None; 2],
            ..*facts
        };
        if let Some(frame) = frame_of(bus, &f, budget).await {
            bound = Some((frame, f));
            break;
        }
    }
    let (frame, facts) = bound?;
    let collection = bus
        .interfaces(&frame)
        .await
        .is_some_and(|i| i.iter().any(|n| n == COLLECTION));
    if !collection {
        return window(bus, &facts, budget).await;
    }
    let (pages, editable, pressed) = (
        bits(&[ROLE_DOCUMENT_WEB], 5),
        bits(&[EDITABLE], 2),
        bits(&ROLES_PRESSED, 5),
    );
    let (docs, found, controls) = futures::join!(
        bus.matches(&frame, &[], &pages),
        bus.matches(&frame, &editable, &[]),
        bus.matches(&frame, &[], &pressed)
    );
    let (docs, found) = (docs?, found?);
    let controls = controls.unwrap_or_default();
    if found.len() > budget.children || docs.len() > 8 || controls.len() > budget.children {
        return None;
    }
    // Each page's scale from its own bounds; its editable nodes by a second
    // search under it.
    let mut scale_of = std::collections::HashMap::new();
    for doc in docs.iter().filter(|d| valid(d)) {
        let scale = match bus.extents(doc).await {
            Some(r) if bind::inside(r, &facts) => Some(1000),
            Some(r) => bind::device_scale(r, &facts),
            None => None,
        };
        for node in bus.matches(doc, &editable, &[]).await? {
            scale_of.insert(node, scale);
        }
        for node in bus.matches(doc, &[], &pressed).await.unwrap_or_default() {
            scale_of.insert(node, scale);
        }
    }
    let seen = join_all(
        found
            .iter()
            .chain(&controls)
            .filter(|n| valid(n))
            .map(|n| async {
                let (states, role, rect) =
                    futures::join!(bus.states(n), bus.role(n), bus.extents(n));
                let (states, role, rect) = (states?, role?, rect?);
                let scale = *scale_of.get(n).unwrap_or(&Some(1000));
                if !states.has(SHOWING) || states.has(DEFUNCT) {
                    return None;
                }
                // Read-only text is not a place to type, and not a button either.
                if states.has(READ_ONLY) && !bind::control(&role) {
                    return None;
                }
                let kind = if bind::protected(&role) {
                    Kind::Protected
                } else if bind::control(&role) || !states.has(EDITABLE) {
                    Kind::Control
                } else {
                    Kind::Editable {
                        multi_line: states.has(MULTI_LINE),
                    }
                };
                let name = match kind {
                    Kind::Editable { .. } => bus.name(n).await,
                    _ => None,
                };
                Some((
                    scale,
                    Item {
                        kind,
                        role: role.chars().take(64).collect(),
                        parent: String::new(),
                        rect,
                        name: name.map(|n| Name::bounded(&n)).unwrap_or_default(),
                        focused: states.has(FOCUSED),
                        enabled: states.has(SENSITIVE) || states.has(ENABLED),
                    },
                ))
            }),
    )
    .await;
    let mut out = Structure {
        bound: Some(facts),
        nodes: found.len(),
        ..Structure::default()
    };
    let mut items = Vec::new();
    for (scale, mut item) in seen.into_iter().flatten() {
        match scale {
            Some(s) => item.rect = bind::unscale(item.rect, s),
            None => {
                out.dropped += 1;
                continue;
            }
        }
        if bind::inside(item.rect, &facts) {
            items.push(item);
        } else {
            out.dropped += 1;
        }
    }
    // The outermost only: a paragraph inside a text area is part of it. A
    // field of its own (an entry) inside a larger area is still a field.
    let part = |role: &str| {
        matches!(
            role,
            "paragraph" | "section" | "static" | "heading" | "text" | "block quote"
        )
    };
    let within = |a: [i32; 4], b: [i32; 4]| {
        a != b
            && a[0] >= b[0]
            && a[1] >= b[1]
            && a[0] + a[2] <= b[0] + b[2]
            && a[1] + a[3] <= b[1] + b[3]
    };
    out.items = items
        .iter()
        .enumerate()
        .filter(|(_, it)| matches!(it.kind, Kind::Editable { .. } | Kind::Protected))
        .filter(|(i, it)| {
            !items.iter().enumerate().any(|(j, other)| {
                (j != *i && part(&it.role) && within(it.rect, other.rect))
                    || (j < *i && other.rect == it.rect)
            })
        })
        .map(|(_, it)| it.clone())
        .chain(items.iter().filter(|it| it.kind == Kind::Control).cloned())
        .collect();
    Some(out)
}
