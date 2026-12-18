//! Resolve the one foreground subtree before reading any names. Unlike a search
//! for the first match, a partial tree cannot establish uniqueness.

use std::collections::HashSet;

use zbus::names::UniqueName;

use super::{Budget, Failure, Node, REGISTRY, ROOT, States, Tree, state::*};

pub(super) enum Identity {
    Desktop,
    #[cfg(any(test, feature = "test-helpers"))]
    Fixture(String),
}

impl Identity {
    fn accepts(&self, _app: &Node) -> bool {
        match self {
            Self::Desktop => true,
            #[cfg(any(test, feature = "test-helpers"))]
            Self::Fixture(bus) => _app.bus == *bus,
        }
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct Entry {
    pub node: Node,
    pub states: States,
    pub parent: Option<Node>,
}

#[derive(PartialEq, Eq)]
pub(super) struct Scope {
    pub window: Node,
    pub modal: Option<Node>,
    pub focus: Option<Node>,
    pub entries: Vec<Entry>,
}

impl Scope {
    // Only a fixture is allowed to lack keyboard focus after scan().
    pub(super) fn field(&self) -> Option<&Node> {
        #[cfg(test)]
        if self.focus.is_none() {
            let mut fields = self.entries.iter().filter(|e| e.states.has(EDITABLE));
            let only = fields.next()?;
            return fields.next().is_none().then_some(&only.node);
        }
        self.focus.as_ref()
    }
}

fn visible(s: States) -> bool {
    s.has(SHOWING) && s.has(VISIBLE) && !s.has(ICONIFIED) && !s.has(DEFUNCT) && !s.has(STALE)
}

fn valid(node: &Node) -> bool {
    node.bus.starts_with(':')
        && UniqueName::try_from(node.bus.as_str()).is_ok()
        && node.path.len() <= 1024
        && node.path != "/org/a11y/atspi/null"
}

async fn children(tree: &dyn Tree, node: &Node, limit: usize) -> Result<Vec<Node>, Failure> {
    let children = tree.children(node).await.ok_or(Failure::Changed)?;
    if children.len() > limit {
        return Err(Failure::Limit);
    }
    if children
        .iter()
        .any(|child| !valid(child) || (node.bus != REGISTRY && child.bus != node.bus))
    {
        return Err(Failure::Changed);
    }
    Ok(children)
}

async fn foreground(tree: &dyn Tree, identity: &Identity, budget: Budget) -> Result<Node, Failure> {
    let root = Node {
        bus: REGISTRY.into(),
        path: ROOT.into(),
    };
    let mut windows = Vec::new();
    for app in children(tree, &root, budget.apps).await? {
        if !identity.accepts(&app) {
            continue;
        }
        for node in children(tree, &app, budget.windows).await? {
            let states = tree.states(&node).await.ok_or(Failure::Changed)?;
            if visible(states) {
                windows.push((node, states));
            } else if states.has(ACTIVE) {
                return Err(Failure::NoWindow);
            }
        }
    }

    let mut active = windows.iter().filter(|(_, s)| s.has(ACTIVE));
    let selected = active.next();
    if active.next().is_some() {
        return Err(Failure::NoWindow);
    }
    #[cfg(any(test, feature = "test-helpers"))]
    let selected = if matches!(identity, Identity::Fixture(_)) && selected.is_none() {
        windows
            .iter()
            .find(|(_, s)| s.has(MODAL))
            .or_else(|| (windows.len() == 1).then(|| &windows[0]))
    } else {
        selected
    };

    let (window, _) = selected.ok_or(Failure::NoWindow)?;
    // An inactive dialog in this app can still be blocking its parent.
    if windows
        .iter()
        .any(|(n, s)| n.bus == window.bus && n != window && s.has(MODAL))
    {
        return Err(Failure::Modal);
    }
    Ok(window.clone())
}

pub(super) async fn scan(
    tree: &dyn Tree,
    identity: &Identity,
    budget: Budget,
) -> Result<Scope, Failure> {
    let window = foreground(tree, identity, budget).await?;
    let mut stack = vec![(window.clone(), None, false)];
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    let mut modal = None;
    while let Some((node, parent, inside)) = stack.pop() {
        if seen.len() >= budget.nodes {
            return Err(Failure::Limit);
        }
        if !seen.insert(node.clone()) {
            return Err(Failure::Changed);
        }
        let states = tree.states(&node).await.ok_or(Failure::Changed)?;
        if !visible(states) {
            if node == window || states.has(FOCUSED) {
                return Err(Failure::Changed);
            }
            continue;
        }
        if node == window && matches!(identity, Identity::Desktop) && !states.has(ACTIVE) {
            return Err(Failure::NoWindow);
        }
        if states.has(MODAL) {
            if modal.is_some() {
                return Err(Failure::Modal);
            }
            modal = Some(node.clone());
            entries.clear();
        }
        let inside = inside || states.has(MODAL);
        if !states.has(MANAGES_DESCENDANTS) {
            let kids = children(tree, &node, budget.children).await?;
            if seen.len() + stack.len() + kids.len() > budget.nodes {
                return Err(Failure::Limit);
            }
            stack.extend(
                kids.into_iter()
                    .rev()
                    .map(|n| (n, Some(node.clone()), inside)),
            );
        }
        if modal.is_none() || inside {
            entries.push(Entry {
                node,
                states,
                parent,
            });
        }
    }
    let mut focused = entries
        .iter()
        .filter(|e| e.node != window && e.states.has(FOCUSED));
    let focus = focused.next().map(|e| e.node.clone());
    if focused.next().is_some() || (focus.is_none() && matches!(identity, Identity::Desktop)) {
        return Err(Failure::NoFocus);
    }
    Ok(Scope {
        window,
        modal,
        focus,
        entries,
    })
}
