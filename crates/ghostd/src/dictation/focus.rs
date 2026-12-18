//! Which text field has the keyboard, for a spoken dictation's one typing
//! (docs/design/ghost-voice-interface.md): asked through AT-SPI on the desktop's accessibility
//! bus when the dictation starts and again just before its text is typed. Only identity is
//! read: the application's bus name, the object's path, its states and the interfaces it
//! implements. Never its text, its name or description, the caret, or anything on screen, and
//! none of it is logged.
//!
//! What this can and can't tell: a field is a target only when exactly one window says it is
//! active and, inside it, the focused object says it is editable, not read-only, and
//! implements `EditableText`. An app that exposes nothing (Chromium and Electron unless
//! accessibility is on, many terminals, some XWayland apps) has no target, and the dictation
//! falls back to the clipboard instead of typing. A field the same as at the start is the same bus name and
//! the same object path: an app may in principle reuse a path, and focus may move in the few
//! milliseconds between the check and the keys, so this narrows the wrong-window case; it is
//! no guarantee.

use std::time::{Duration, Instant};

use async_trait::async_trait;

/// An object on the accessibility bus: its application's unique bus name and its path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Node {
    pub bus: String,
    pub path: String,
}

/// The editable field that had the keyboard. Compared, never shown or logged.
#[derive(Clone, PartialEq, Eq)]
pub struct Target(Node);

impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Target(..)")
    }
}

#[cfg(test)]
impl Target {
    /// A field by a name, for a test's keyboard.
    pub fn named(path: &str) -> Self {
        Target(Node {
            bus: ":1.1".into(),
            path: path.into(),
        })
    }
}

/// Outcome of probing the focused AT-SPI2 node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FocusKind {
    /// An editable, non-password text field was found in AT-SPI2.
    Editable(Target),
    /// A protected password field (`ATSPI_ROLE_PASSWORD_TEXT`) is focused.
    Protected,
    /// No editable AT-SPI2 node exposed (e.g. Electron, terminal, XWayland, no a11y bus).
    None,
}

/// Asks which editable field has the keyboard now.
#[async_trait]
pub trait Focus: Send + Sync {
    /// The field, or None when there is none or it can't be told reliably.
    async fn editable(&self) -> Option<Target>;
    /// Probe the focused node, distinguishing a protected password field from an absent tree.
    async fn probe(&self) -> FocusKind {
        match self.editable().await {
            Some(t) => FocusKind::Editable(t),
            None => FocusKind::None,
        }
    }
}

/// No focus information: spoken dictation falls back to the clipboard.
pub struct NoFocus;

#[async_trait]
impl Focus for NoFocus {
    async fn editable(&self) -> Option<Target> {
        None
    }
}

// --- the search, over any tree -------------------------------------------------------------

/// AT-SPI's state bits (`AtspiStateType`).
pub mod state {
    pub const ACTIVE: u32 = 1;
    pub const DEFUNCT: u32 = 6;
    pub const EDITABLE: u32 = 7;
    pub const FOCUSED: u32 = 12;
    pub const SHOWING: u32 = 25;
    pub const MANAGES_DESCENDANTS: u32 = 31;
    pub const READ_ONLY: u32 = 43;
}

/// AT-SPI's role numbers (`AtspiRole` from `atspi-constants.h`: 39 is PANEL, 40 is PASSWORD_TEXT).
pub mod role {
    pub const PASSWORD_TEXT: u32 = 40;
}

/// The interface a field must implement to be typed into.
pub const EDITABLE_TEXT: &str = "org.a11y.atspi.EditableText";

/// An object's states, as AT-SPI sends them: two 32-bit words.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct States(pub u64);

impl States {
    pub fn from_words(words: &[u32]) -> Self {
        let lo = u64::from(words.first().copied().unwrap_or(0));
        let hi = u64::from(words.get(1).copied().unwrap_or(0));
        Self(lo | (hi << 32))
    }
    pub fn of(bits: &[u32]) -> Self {
        Self(bits.iter().fold(0, |s, b| s | (1u64 << b)))
    }
    pub fn has(self, bit: u32) -> bool {
        self.0 & (1u64 << bit) != 0
    }
}

/// What the search asks of each object. None is "couldn't tell", which the search never
/// takes as a yes.
#[async_trait]
pub trait Tree: Send + Sync {
    async fn children(&self, node: &Node) -> Option<Vec<Node>>;
    async fn states(&self, node: &Node) -> Option<States>;
    async fn interfaces(&self, node: &Node) -> Option<Vec<String>>;
    async fn role(&self, _node: &Node) -> Option<u32> {
        None
    }
}

/// How far a search may go before it gives up and says there is no target.
#[derive(Debug, Clone, Copy)]
pub struct Budget {
    pub apps: usize,
    pub windows: usize,
    pub nodes: usize,
    pub children: usize,
    pub time: Duration,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            apps: 96,
            windows: 24,
            nodes: 2_500,
            children: 400,
            time: Duration::from_millis(700),
        }
    }
}

/// Probe the focused node under `root`, distinguishing an editable field, a protected
/// password field (`ATSPI_ROLE_PASSWORD_TEXT`), and an absent/unexposed accessibility tree.
pub async fn find_focus(tree: &dyn Tree, root: &Node, budget: Budget) -> FocusKind {
    let deadline = Instant::now() + budget.time;
    let out_of_time = || Instant::now() >= deadline;
    let Some(apps) = tree.children(root).await else {
        return FocusKind::None;
    };
    let mut active = None;
    for app in apps.iter().take(budget.apps) {
        if out_of_time() {
            return FocusKind::None;
        }
        let Some(windows) = tree.children(app).await else {
            continue;
        };
        for w in windows.iter().take(budget.windows) {
            let Some(s) = tree.states(w).await else {
                continue;
            };
            if s.has(state::ACTIVE) && !s.has(state::DEFUNCT) {
                if active.is_some() {
                    return FocusKind::None; // two windows say they are active: can't tell which
                }
                active = Some(w.clone());
            }
        }
    }
    let Some(window) = active else {
        return FocusKind::None;
    };
    // Depth first through what is showing, the window's own children first.
    let mut stack = vec![window.clone()];
    let mut seen = 0usize;
    while let Some(node) = stack.pop() {
        seen += 1;
        if seen > budget.nodes || out_of_time() {
            return FocusKind::None;
        }
        let s = if node == window {
            States::of(&[state::SHOWING])
        } else {
            let Some(st) = tree.states(&node).await else {
                return FocusKind::None;
            };
            st
        };
        if s.has(state::DEFUNCT) {
            continue;
        }
        if s.has(state::FOCUSED) {
            if tree.role(&node).await == Some(role::PASSWORD_TEXT) {
                return FocusKind::Protected;
            }
            if !s.has(state::EDITABLE) || s.has(state::READ_ONLY) {
                return FocusKind::None;
            }
            let Some(interfaces) = tree.interfaces(&node).await else {
                return FocusKind::None;
            };
            return if interfaces.iter().any(|i| i == EDITABLE_TEXT) {
                FocusKind::Editable(Target(node))
            } else {
                FocusKind::None
            };
        }
        // What isn't showing can't have the keyboard; a container that makes its children on
        // demand (a long list) is not walked.
        if !s.has(state::SHOWING) || s.has(state::MANAGES_DESCENDANTS) {
            continue;
        }
        if let Some(children) = tree.children(&node).await {
            stack.extend(children.into_iter().take(budget.children).rev());
        }
    }
    FocusKind::None
}

/// The editable field that has the keyboard under `root` (the registry's desktop), or None:
/// no window or more than one says it is active, nothing focused within the budget, or what is
/// focused is not an editable, writable text field.
pub async fn find_editable(tree: &dyn Tree, root: &Node, budget: Budget) -> Option<Target> {
    match find_focus(tree, root, budget).await {
        FocusKind::Editable(t) => Some(t),
        FocusKind::Protected | FocusKind::None => None,
    }
}

// --- AT-SPI over D-Bus ---------------------------------------------------------------------

const A11Y_BUS: &str = "org.a11y.Bus";
const A11Y_PATH: &str = "/org/a11y/bus";
pub const REGISTRY: &str = "org.a11y.atspi.Registry";
pub const ROOT: &str = "/org/a11y/atspi/accessible/root";
pub const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
/// The longest one object may take to answer: an app that hangs is skipped.
pub const CALL_WAIT: Duration = Duration::from_millis(150);

/// The desktop's accessibility bus, connected at first use and again after a failure.
#[derive(Default)]
pub struct AtspiFocus {
    conn: tokio::sync::Mutex<Option<zbus::Connection>>,
}

impl AtspiFocus {
    pub async fn connection(&self) -> Option<zbus::Connection> {
        let mut held = self.conn.lock().await;
        if let Some(c) = held.as_ref() {
            return Some(c.clone());
        }
        let session = zbus::Connection::session().await.ok()?;
        let reply = tokio::time::timeout(
            Duration::from_secs(1),
            session.call_method(Some(A11Y_BUS), A11Y_PATH, Some(A11Y_BUS), "GetAddress", &()),
        )
        .await
        .ok()?
        .ok()?;
        let address: String = reply.body().deserialize().ok()?;
        let conn = tokio::time::timeout(Duration::from_secs(1), async {
            zbus::connection::Builder::address(address.as_str())?
                .build()
                .await
        })
        .await
        .ok()?
        .ok()?;
        *held = Some(conn.clone());
        Some(conn)
    }
}

#[async_trait]
impl Focus for AtspiFocus {
    async fn editable(&self) -> Option<Target> {
        match self.probe().await {
            FocusKind::Editable(t) => Some(t),
            FocusKind::Protected | FocusKind::None => None,
        }
    }

    async fn probe(&self) -> FocusKind {
        let Some(conn) = self.connection().await else {
            tracing::info!("dictation: no accessibility bus; no text field can be checked");
            return FocusKind::None;
        };
        let tree = Atspi(conn);
        let root = Node {
            bus: REGISTRY.into(),
            path: ROOT.into(),
        };
        let found = find_focus(&tree, &root, Budget::default()).await;
        if found == FocusKind::None {
            tracing::info!("dictation: no editable text field could be told to have the keyboard");
        }
        found
    }
}

pub struct Atspi(pub zbus::Connection);

impl Atspi {
    pub async fn call<R>(&self, node: &Node, method: &str) -> Option<R>
    where
        R: for<'d> serde::Deserialize<'d> + zbus::zvariant::Type,
    {
        let reply = tokio::time::timeout(
            CALL_WAIT,
            self.0.call_method(
                Some(node.bus.as_str()),
                node.path.as_str(),
                Some(ACCESSIBLE),
                method,
                &(),
            ),
        )
        .await
        .ok()?
        .ok()?;
        reply.body().deserialize::<R>().ok()
    }
}

#[async_trait]
impl Tree for Atspi {
    async fn children(&self, node: &Node) -> Option<Vec<Node>> {
        let kids: Vec<(String, zbus::zvariant::OwnedObjectPath)> =
            self.call(node, "GetChildren").await?;
        Some(
            kids.into_iter()
                .map(|(bus, path)| Node {
                    bus,
                    path: path.as_str().to_owned(),
                })
                .collect(),
        )
    }

    async fn states(&self, node: &Node) -> Option<States> {
        let words: Vec<u32> = self.call(node, "GetState").await?;
        Some(States::from_words(&words))
    }

    async fn interfaces(&self, node: &Node) -> Option<Vec<String>> {
        self.call(node, "GetInterfaces").await
    }

    async fn role(&self, node: &Node) -> Option<u32> {
        self.call(node, "GetRole").await
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    /// A tree written out: each node's children, states and interfaces.
    #[derive(Default)]
    struct Fake {
        kids: HashMap<String, Vec<String>>,
        states: HashMap<String, States>,
        roles: HashMap<String, u32>,
        editable: Vec<String>,
        asked: std::sync::Mutex<usize>,
    }

    fn n(path: &str) -> Node {
        Node {
            bus: format!(":1.{}", path.split('/').nth(1).unwrap_or("0")),
            path: path.into(),
        }
    }

    impl Fake {
        fn kid(mut self, parent: &str, child: &str) -> Self {
            self.kids
                .entry(parent.into())
                .or_default()
                .push(child.into());
            self
        }
        fn state(mut self, path: &str, bits: &[u32]) -> Self {
            self.states.insert(path.into(), States::of(bits));
            self
        }
        fn text(mut self, path: &str) -> Self {
            self.editable.push(path.into());
            self
        }
        fn role(mut self, path: &str, r: u32) -> Self {
            self.roles.insert(path.into(), r);
            self
        }
    }

    #[async_trait]
    impl Tree for Fake {
        async fn children(&self, node: &Node) -> Option<Vec<Node>> {
            *self.asked.lock().unwrap() += 1;
            Some(
                self.kids
                    .get(&node.path)
                    .map(|k| k.iter().map(|p| n(p)).collect())
                    .unwrap_or_default(),
            )
        }
        async fn states(&self, node: &Node) -> Option<States> {
            *self.asked.lock().unwrap() += 1;
            Some(self.states.get(&node.path).copied().unwrap_or_default())
        }
        async fn interfaces(&self, node: &Node) -> Option<Vec<String>> {
            Some(if self.editable.contains(&node.path) {
                vec![EDITABLE_TEXT.into(), "org.a11y.atspi.Text".into()]
            } else {
                vec!["org.a11y.atspi.Text".into()]
            })
        }
        async fn role(&self, node: &Node) -> Option<u32> {
            self.roles.get(&node.path).copied()
        }
    }

    use state::*;

    /// Two apps; the editor's window is active and its field focused.
    fn desk() -> Fake {
        Fake::default()
            .kid("root", "/1/app")
            .kid("root", "/2/app")
            .kid("/1/app", "/1/win")
            .kid("/2/app", "/2/win")
            .state("/1/win", &[ACTIVE, SHOWING])
            .state("/2/win", &[SHOWING])
            .kid("/1/win", "/1/panel")
            .kid("/1/win", "/1/hidden")
            .state("/1/panel", &[SHOWING])
            .state("/1/hidden", &[])
            .kid("/1/hidden", "/1/stale")
            .state("/1/stale", &[FOCUSED, EDITABLE])
            .text("/1/stale")
            .kid("/1/panel", "/1/field")
            .state("/1/field", &[SHOWING, FOCUSED, EDITABLE])
            .text("/1/field")
    }

    async fn find(f: &Fake) -> Option<Target> {
        find_editable(f, &n("root"), Budget::default()).await
    }

    #[tokio::test]
    async fn the_focused_editable_field_in_the_one_active_window_is_the_target() {
        let t = find(&desk()).await.expect("a target");
        assert_eq!(t, Target(n("/1/field")));
        assert_eq!(format!("{t:?}"), "Target(..)", "never printed");
    }

    #[tokio::test]
    async fn no_target_unless_one_active_window_has_a_field_that_can_be_typed_into() {
        // A focused field that is read-only, not editable, or has no EditableText.
        for bits in [
            &[SHOWING, FOCUSED, EDITABLE, READ_ONLY][..],
            &[SHOWING, FOCUSED][..],
        ] {
            assert_eq!(find(&desk().state("/1/field", bits)).await, None);
        }
        let mut f = desk();
        f.editable.clear();
        assert_eq!(find(&f).await, None);
        // No window, or two windows, say they are active.
        assert_eq!(find(&desk().state("/1/win", &[SHOWING])).await, None);
        assert_eq!(
            find(&desk().state("/2/win", &[ACTIVE, SHOWING])).await,
            None
        );
        assert_eq!(find(&Fake::default()).await, None);
        // A hidden or defunct subtree is not walked: only the hidden branch has a focused
        // field, and it is never found.
        assert_eq!(find(&desk().state("/1/field", &[SHOWING])).await, None);
        let f = desk().state("/1/panel", &[SHOWING, DEFUNCT]);
        assert_eq!(find(&f).await, None);
        // A budget ends the search.
        let tight = Budget {
            nodes: 2,
            ..Budget::default()
        };
        assert_eq!(find_editable(&desk(), &n("root"), tight).await, None);
    }

    #[tokio::test]
    async fn focus_moving_to_another_field_gives_another_target() {
        let before = find(&desk()).await;
        let moved = desk()
            .state("/1/field", &[SHOWING, EDITABLE])
            .kid("/1/panel", "/1/other")
            .state("/1/other", &[SHOWING, FOCUSED, EDITABLE])
            .text("/1/other");
        let after = find(&moved).await;
        assert!(after.is_some());
        assert_ne!(before, after);
    }

    #[tokio::test]
    async fn password_role_is_detected_as_protected_even_when_editable() {
        let f = desk().role("/1/field", role::PASSWORD_TEXT);
        assert_eq!(
            find_focus(&f, &n("root"), Budget::default()).await,
            FocusKind::Protected
        );
        assert_eq!(find(&f).await, None);
    }

    #[test]
    fn states_come_as_two_words() {
        let s = States::from_words(&[1 << FOCUSED, 1 << (READ_ONLY - 32)]);
        assert!(s.has(FOCUSED));
        assert!(s.has(READ_ONLY));
        assert!(!s.has(EDITABLE));
    }
}
