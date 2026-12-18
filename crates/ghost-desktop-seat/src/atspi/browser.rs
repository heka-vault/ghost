//! Native AT-SPI browser adapter for Firefox and Chromium (ADR 0082, #231).
//!
//! Separates browser chrome (tab strip, Back/Forward buttons) from the active
//! `document web` subtree. Chrome traversal requires `SHOWING && VISIBLE` so
//! background tabs never leak into the active document; document traversal
//! requires `VISIBLE && !DEFUNCT && !STALE` so below-the-fold headings,
//! landmarks, form fields, links and iframes remain navigable.
//!
//! Verified field editing delegates directly to `Atspi::edit` (`desktop::edit`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Duration;

use tokio::time::{sleep, timeout};
use zbus::names::UniqueName;
use zbus::zvariant::OwnedObjectPath;

use super::{
    Atspi, Budget, Bus, Failure as AtspiFailure, Identity, Node, REGISTRY, ROOT, States, Tree, id,
    native::{self, property, request},
    state::*,
};
use crate::browser::{
    self, ActionEffect, BrowserKind, ChromeAction, DocNode, Failure, MAX_DOC_NODES,
    MAX_EXCERPT_BYTES, MAX_LABEL_BYTES, MAX_TABS, NodeKind, Snapshot, Tab, TabId, normalize,
};
use crate::edit;
use ghost_desktop_platform::focus::{ACCESSIBLE, EDITABLE_TEXT};

const ACTION: &str = "org.a11y.atspi.Action";
const COMPONENT: &str = "org.a11y.atspi.Component";
const TEXT: &str = "org.a11y.atspi.Text";

// Verified against gir1.2-atspi-2.0 on Ubuntu 26.04.
const REL_LABELLED_BY: u32 = 2;
const REL_DESCRIBED_BY: u32 = 18;
const REL_ERROR_MESSAGE: u32 = 21;

const STATE_MULTI_LINE: u32 = 17;
const STATE_INVALID_ENTRY: u32 = 36;

const ROLE_ALERT: u32 = 2;
const ROLE_INTERNAL_FRAME: u32 = 28;
const ROLE_LABEL: u32 = 29;
const ROLE_LIST_ITEM: u32 = 32;
const ROLE_PAGE_TAB: u32 = 37;
const ROLE_PANEL: u32 = 39;
const ROLE_PASSWORD_TEXT: u32 = 40;
const ROLE_PUSH_BUTTON: u32 = 43;
const ROLE_TEXT: u32 = 61;
const ROLE_PARAGRAPH: u32 = 73;
const ROLE_ENTRY: u32 = 79;
const ROLE_DOCUMENT_FRAME: u32 = 82;
const ROLE_HEADING: u32 = 83;
const ROLE_SECTION: u32 = 85;
const ROLE_FORM: u32 = 87;
const ROLE_LINK: u32 = 88;
const ROLE_DOCUMENT_WEB: u32 = 95;
const ROLE_NOTIFICATION: u32 = 101;
const ROLE_LANDMARK: u32 = 110;
const ROLE_STATIC: u32 = 116;

const MAX_CHROME_NODES: usize = 600;
const MAX_CHILDREN: usize = 250;
const MAX_IFRAME_DEPTH: usize = 4;
const SCAN_TIMEOUT: Duration = Duration::from_millis(1200);
const EFFECT_WAIT: Duration = Duration::from_millis(350);

type Attributes = HashMap<String, String>;
type Relations = Vec<(u32, Vec<(String, OwnedObjectPath)>)>;

const LANDMARK_ROLES: &[&str] = &[
    "banner",
    "navigation",
    "main",
    "complementary",
    "contentinfo",
    "form",
    "region",
    "search",
];

/// Connects `desktop::browser::Navigator` to the worker's existing `Atspi`
/// session and `edit::History` without duplicating connections or editing logic.
pub struct BrowserAdapter<'a> {
    atspi: &'a mut Atspi,
    history: &'a mut edit::History,
    live_nodes: HashMap<String, Node>,
}

impl<'a> BrowserAdapter<'a> {
    pub fn new(atspi: &'a mut Atspi, history: &'a mut edit::History) -> Self {
        Self {
            atspi,
            history,
            live_nodes: HashMap::new(),
        }
    }
}

impl browser::Backend for BrowserAdapter<'_> {
    async fn observe(&mut self) -> Result<Snapshot, Failure> {
        self.live_nodes.clear();
        let mut nodes = HashMap::new();
        let snapshot = timeout(SCAN_TIMEOUT, scan_browser(self.atspi, &mut nodes))
            .await
            .map_err(|_| Failure::Limit)??;
        self.live_nodes = nodes;
        Ok(snapshot)
    }

    async fn focus(&mut self, object: &str) -> ActionEffect {
        let Some(node) = self.live_nodes.get(object).cloned() else {
            return ActionEffect::Refused;
        };
        match request::<bool>(&self.atspi.bus, &node, COMPONENT, "GrabFocus", &()).await {
            Ok(true) => ActionEffect::Observed,
            Ok(false) => ActionEffect::Unchanged,
            Err(_) => ActionEffect::Unknown,
        }
    }

    async fn activate(&mut self, object: &str, verb: &str) -> ActionEffect {
        let Some(node) = self.live_nodes.get(object).cloned() else {
            return ActionEffect::Refused;
        };
        let Ok(action_index) = native::resolve(&self.atspi.bus, &node, verb).await else {
            return ActionEffect::Refused;
        };
        let before_epoch = self.atspi.events.generation();
        // Single dispatch. Never retry on transport error or uncertain effect.
        match native::invoke(&self.atspi.bus, &node, action_index).await {
            Ok(false) => return ActionEffect::Refused,
            Err(_) => return ActionEffect::Unknown,
            Ok(true) => {}
        }
        let observed = timeout(EFFECT_WAIT, async {
            loop {
                if self.atspi.events.generation() != before_epoch {
                    return true;
                }
                sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap_or(false);
        if observed {
            ActionEffect::Observed
        } else {
            ActionEffect::Unchanged
        }
    }

    async fn edit_focused(&mut self, command: edit::Command) -> edit::Outcome {
        self.atspi.edit(self.history, command).await
    }
}

fn valid_node(node: &Node) -> bool {
    node.bus.starts_with(':')
        && UniqueName::try_from(node.bus.as_str()).is_ok()
        && node.path.len() <= 1024
        && node.path != "/org/a11y/atspi/null"
}

fn chrome_visible(s: States) -> bool {
    s.has(SHOWING) && s.has(VISIBLE) && !s.has(ICONIFIED) && !s.has(DEFUNCT) && !s.has(STALE)
}

fn doc_visible(s: States) -> bool {
    s.has(VISIBLE) && !s.has(DEFUNCT) && !s.has(STALE)
}

fn is_masked(role: u32, attrs: &Attributes) -> bool {
    role == ROLE_PASSWORD_TEXT
        || attrs.iter().any(|(k, v)| {
            let key = k.to_ascii_lowercase();
            let val = v.to_ascii_lowercase();
            match key.as_str() {
                "password" | "protected" | "masked" | "hidden" | "invisible" => {
                    !matches!(val.as_str(), "" | "false" | "0" | "no")
                }
                "text-security" | "-webkit-text-security" => !matches!(val.as_str(), "" | "none"),
                "text-input-type" | "type" => val == "password",
                _ => false,
            }
        })
}

async fn bounded_children(bus: &Bus, node: &Node, limit: usize) -> Result<Vec<Node>, Failure> {
    let kids = bus.children(node).await.ok_or(Failure::Changed)?;
    if kids.len() > limit {
        return Err(Failure::Limit);
    }
    if kids
        .iter()
        .any(|c| !valid_node(c) || (node.bus != REGISTRY && c.bus != node.bus))
    {
        return Err(Failure::Changed);
    }
    Ok(kids)
}

async fn read_name(bus: &Bus, node: &Node) -> String {
    property(bus, node, ACCESSIBLE, "Name")
        .await
        .ok()
        .and_then(|v| String::try_from(v).ok())
        .filter(|s| s.len() <= MAX_LABEL_BYTES)
        .unwrap_or_default()
}

async fn read_attrs(bus: &Bus, node: &Node) -> Attributes {
    request::<Attributes>(bus, node, ACCESSIBLE, "GetAttributes", &())
        .await
        .unwrap_or_default()
}

async fn read_text(bus: &Bus, node: &Node, max_chars: usize) -> Option<String> {
    let count = i32::try_from(property(bus, node, TEXT, "CharacterCount").await.ok()?).ok()?;
    if count <= 0 {
        return None;
    }
    let end = (count as usize).min(max_chars) as i32;
    let raw: String = request(bus, node, TEXT, "GetText", &(0i32, end))
        .await
        .ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_EXCERPT_BYTES * 2 {
        return None;
    }
    Some(trimmed.to_owned())
}

async fn read_verbs(bus: &Bus, node: &Node, ifaces: &[String]) -> BTreeSet<String> {
    if !ifaces.iter().any(|i| i == ACTION) {
        return BTreeSet::new();
    }
    let Ok(Ok(count)) = property(bus, node, ACTION, "NActions")
        .await
        .map(i32::try_from)
    else {
        return BTreeSet::new();
    };
    if !(0..=32).contains(&count) {
        return BTreeSet::new();
    }
    let mut names = Vec::with_capacity(count as usize);
    for i in 0..count {
        if let Ok(name) = request::<String>(bus, node, ACTION, "GetName", &(i,)).await
            && !name.is_empty()
            && name.len() <= 128
        {
            names.push(name);
        }
    }
    // Keep only unique non-empty action verbs (matching atspi/native.rs).
    let mut counts = HashMap::<&str, usize>::new();
    for n in &names {
        *counts.entry(n.as_str()).or_insert(0) += 1;
    }
    names
        .iter()
        .filter(|n| counts[n.as_str()] == 1)
        .cloned()
        .collect()
}

/// Resolve AT-SPI relation target text from `Name` or fallback `Text::GetText`.
/// Chrome leaves `<label>` `Name` empty and exposes the label text in `Text`;
/// Firefox exposes both. Checking both works identically across browsers.
async fn read_relations(bus: &Bus, node: &Node) -> (Vec<String>, Vec<String>) {
    let Ok(rels) = request::<Relations>(bus, node, ACCESSIBLE, "GetRelationSet", &()).await else {
        return (Vec::new(), Vec::new());
    };
    let mut labels = Vec::new();
    let mut errors = Vec::new();
    for (kind, targets) in rels {
        let bucket = match kind {
            REL_LABELLED_BY => &mut labels,
            REL_ERROR_MESSAGE | REL_DESCRIBED_BY => &mut errors,
            _ => continue,
        };
        for (target_bus, path) in targets.into_iter().take(4) {
            if target_bus != node.bus {
                continue;
            }
            let target = Node {
                bus: target_bus,
                path: path.as_str().to_owned(),
            };
            if !valid_node(&target) {
                continue;
            }
            let mut text = read_name(bus, &target).await;
            if text.trim().is_empty() {
                text = read_text(bus, &target, 160).await.unwrap_or_default();
            }
            let text = text.trim().to_owned();
            if !text.is_empty() && !bucket.contains(&text) {
                // For DESCRIBED_BY, only include it as an error when the target
                // itself is an alert/notification or error-styled element, unless
                // explicitly linked via ERROR_MESSAGE.
                if kind == REL_DESCRIBED_BY {
                    let role = bus.call::<u32>(&target, "GetRole").await.unwrap_or(0);
                    let attrs = read_attrs(bus, &target).await;
                    let is_alert = matches!(role, ROLE_ALERT | ROLE_NOTIFICATION)
                        || attrs.get("xml-roles").map(String::as_str) == Some("alert")
                        || attrs
                            .get("class")
                            .is_some_and(|c| c.to_ascii_lowercase().contains("error"));
                    if !is_alert {
                        continue;
                    }
                }
                bucket.push(text);
            }
        }
    }
    (labels, errors)
}

async fn find_foreground_browser(
    bus: &Bus,
    identity: &Identity,
) -> Result<(Node, Node, BrowserKind, bool), Failure> {
    let root = Node {
        bus: REGISTRY.into(),
        path: ROOT.into(),
    };
    let budget = Budget::default();
    let apps = bounded_children(bus, &root, budget.apps).await?;
    let mut windows = Vec::new();
    for app in apps {
        #[cfg(any(test, feature = "test-helpers"))]
        if let Identity::Fixture(ref expected_bus) = *identity
            && app.bus != *expected_bus
        {
            continue;
        }
        let _ = identity;
        for win in bounded_children(bus, &app, budget.windows).await? {
            let Some(states) = bus.states(&win).await else {
                continue;
            };
            if chrome_visible(states) {
                windows.push((app.clone(), win, states));
            }
        }
    }
    let mut active = windows.iter().filter(|(_, _, s)| s.has(ACTIVE));
    let selected = active.next();
    if active.next().is_some() {
        return Err(Failure::NotBrowser);
    }
    #[cfg(any(test, feature = "test-helpers"))]
    let selected = if matches!(identity, Identity::Fixture(_)) && selected.is_none() {
        (windows.len() == 1).then(|| &windows[0])
    } else {
        selected
    };
    let (app, window, _) = selected.ok_or(Failure::NotBrowser)?;
    let modal_blocking = windows
        .iter()
        .any(|(_, n, s)| n.bus == window.bus && n != window && s.has(MODAL));
    let app_name = read_name(bus, app).await;
    let kind = BrowserKind::detect(&app_name);
    Ok((app.clone(), window.clone(), kind, modal_blocking))
}

async fn scan_browser(
    atspi: &mut Atspi,
    live_nodes: &mut HashMap<String, Node>,
) -> Result<Snapshot, Failure> {
    let bus = &atspi.bus;
    let (_app, window, browser, modal_blocking) =
        find_foreground_browser(bus, &atspi.identity).await?;
    let window_id = id(&window);
    if modal_blocking {
        return Ok(Snapshot {
            session: atspi.session.clone(),
            window: window_id,
            browser,
            modal_blocking: true,
            ..Snapshot::default()
        });
    }

    // 1. Walk SHOWING browser chrome to collect tabs, Back/Forward buttons,
    //    and locate the single top-level showing `document web`.
    let mut tabs = Vec::new();
    let mut back = None;
    let mut forward = None;
    let mut active_doc: Option<Node> = None;
    let mut stack = vec![window.clone()];
    let mut seen = HashSet::new();
    while let Some(node) = stack.pop() {
        if seen.len() >= MAX_CHROME_NODES {
            break;
        }
        if !seen.insert(node.clone()) {
            continue;
        }
        let Some(states) = bus.states(&node).await else {
            continue;
        };
        if !chrome_visible(states) {
            continue;
        }
        if states.has(MODAL) {
            return Ok(Snapshot {
                session: atspi.session.clone(),
                window: window_id,
                browser,
                modal_blocking: true,
                ..Snapshot::default()
            });
        }
        let role = bus.call::<u32>(&node, "GetRole").await.unwrap_or(0);
        if role == ROLE_DOCUMENT_WEB {
            if active_doc.is_none() {
                active_doc = Some(node.clone());
            }
            // Do not descend into document content during the chrome pass.
            continue;
        }
        if role == ROLE_PAGE_TAB && tabs.len() < MAX_TABS {
            let title = read_name(bus, &node).await;
            let attrs = read_attrs(bus, &node).await;
            let ifaces = bus.interfaces(&node).await.unwrap_or_default();
            let verbs = read_verbs(bus, &node, &ifaces).await;
            let obj = id(&node);
            let tab_id = TabId(format!("{}/{}", atspi.session, obj));
            live_nodes.insert(obj.clone(), node.clone());
            tabs.push(Tab {
                id: tab_id,
                object: obj,
                title,
                selected: states.has(SELECTED),
                position: attrs.get("posinset").and_then(|v| v.parse().ok()),
                verbs,
            });
            continue;
        }
        if role == ROLE_PUSH_BUTTON && (back.is_none() || forward.is_none()) {
            let name = read_name(bus, &node).await;
            let norm = normalize(&name);
            if norm == "back" || norm == "forward" {
                let ifaces = bus.interfaces(&node).await.unwrap_or_default();
                let verbs = read_verbs(bus, &node, &ifaces).await;
                let obj = id(&node);
                live_nodes.insert(obj.clone(), node.clone());
                let action = ChromeAction {
                    object: obj,
                    enabled: states.has(SENSITIVE) && !states.has(BUSY),
                    verbs,
                };
                if norm == "back" && back.is_none() {
                    back = Some(action);
                } else if norm == "forward" && forward.is_none() {
                    forward = Some(action);
                }
            }
        }
        if !states.has(MANAGES_DESCENDANTS)
            && let Ok(kids) = bounded_children(bus, &node, MAX_CHILDREN).await
        {
            stack.extend(kids.into_iter().rev());
        }
    }

    if browser == BrowserKind::Other && active_doc.is_none() {
        return Err(Failure::NotBrowser);
    }
    let active_tab = tabs
        .iter()
        .find(|t| t.selected)
        .or_else(|| tabs.first())
        .map(|t| t.id.clone());
    let Some(doc_root) = active_doc else {
        return Ok(Snapshot {
            session: atspi.session.clone(),
            window: window_id,
            browser,
            active_tab,
            tabs,
            back,
            forward,
            ..Snapshot::default()
        });
    };

    // 2. Walk the active `document web` (VISIBLE && !DEFUNCT && !STALE) so
    //    below-the-fold content and nested iframes are fully navigable.
    let document_title = read_name(bus, &doc_root).await;
    let mut doc_nodes = Vec::new();
    struct Frame {
        node: Node,
        frames: Vec<String>,
        section: Option<String>,
        form: Option<String>,
        is_root: bool,
    }
    let mut doc_stack = vec![Frame {
        node: doc_root.clone(),
        frames: Vec::new(),
        section: None,
        form: None,
        is_root: true,
    }];
    let mut doc_seen = HashSet::new();

    while let Some(item) = doc_stack.pop() {
        if doc_seen.len() >= MAX_DOC_NODES {
            break;
        }
        if !doc_seen.insert(item.node.clone()) {
            continue;
        }
        let Some(states) = bus.states(&item.node).await else {
            continue;
        };
        if !item.is_root && !doc_visible(states) {
            continue;
        }
        let role = bus.call::<u32>(&item.node, "GetRole").await.unwrap_or(0);
        let attrs = read_attrs(bus, &item.node).await;
        let name = read_name(bus, &item.node).await;

        let mut next_frames = item.frames.clone();
        if !item.is_root
            && matches!(
                role,
                ROLE_INTERNAL_FRAME | ROLE_DOCUMENT_WEB | ROLE_DOCUMENT_FRAME
            )
        {
            if next_frames.len() >= MAX_IFRAME_DEPTH {
                continue;
            }
            if role == ROLE_INTERNAL_FRAME {
                let label = if !name.trim().is_empty() {
                    name.trim().to_owned()
                } else if let Some(dom_id) = attrs.get("id") {
                    format!("frame#{dom_id}")
                } else {
                    format!("frame {}", next_frames.len() + 1)
                };
                next_frames.push(label);
            }
        }

        let xml_role = attrs.get("xml-roles").map(String::as_str);
        let mut next_section = item.section.clone();
        let mut next_form = item.form.clone();
        if (role == ROLE_FORM || xml_role == Some("form")) && !name.trim().is_empty() {
            next_form = Some(name.trim().to_owned());
            next_section = Some(name.trim().to_owned());
        } else if matches!(role, ROLE_PANEL | ROLE_LANDMARK | ROLE_SECTION)
            && !name.trim().is_empty()
        {
            next_section = Some(name.trim().to_owned());
        }

        let enabled = states.has(SENSITIVE) && !states.has(BUSY);
        let showing = states.has(SHOWING);
        let focused = states.has(FOCUSED);
        let dom_id = attrs.get("id").filter(|s| !s.is_empty()).cloned();

        if let Some(doc_node) = classify_node(
            bus,
            &item.node,
            role,
            states,
            &attrs,
            &name,
            &item.frames,
            item.section.clone(),
            item.form.clone(),
            dom_id,
            showing,
            enabled,
            focused,
        )
        .await
        {
            live_nodes.insert(doc_node.object.clone(), item.node.clone());
            doc_nodes.push(doc_node);
        }

        if !states.has(MANAGES_DESCENDANTS)
            && let Ok(kids) = bounded_children(bus, &item.node, MAX_CHILDREN).await
        {
            for child in kids.into_iter().rev() {
                doc_stack.push(Frame {
                    node: child,
                    frames: next_frames.clone(),
                    section: next_section.clone(),
                    form: next_form.clone(),
                    is_root: false,
                });
            }
        }
    }

    Ok(Snapshot {
        session: atspi.session.clone(),
        window: window_id,
        browser,
        active_tab,
        document_title,
        tabs,
        back,
        forward,
        nodes: doc_nodes,
        modal_blocking: false,
    })
}

#[allow(clippy::too_many_arguments)]
async fn classify_node(
    bus: &Bus,
    node: &Node,
    role: u32,
    states: States,
    attrs: &Attributes,
    name: &str,
    frames: &[String],
    section: Option<String>,
    form_name: Option<String>,
    dom_id: Option<String>,
    showing: bool,
    enabled: bool,
    focused: bool,
) -> Option<DocNode> {
    let xml_role = attrs.get("xml-roles").map(String::as_str);
    let obj = id(node);

    // 1. Form fields (check password/protected BEFORE reading text!).
    if matches!(role, ROLE_PASSWORD_TEXT | ROLE_ENTRY | ROLE_TEXT)
        && (role == ROLE_PASSWORD_TEXT || states.has(EDITABLE))
    {
        let masked = is_masked(role, attrs);
        let ifaces = bus.interfaces(node).await.unwrap_or_default();
        let editable_text = !masked && ifaces.iter().any(|i| i == EDITABLE_TEXT);
        let invalid = states.has(STATE_INVALID_ENTRY)
            || attrs.get("invalid").map(String::as_str) == Some("true");
        let (labels, errors) = read_relations(bus, node).await;
        let verbs = read_verbs(bus, node, &ifaces).await;
        let input_type = attrs
            .get("text-input-type")
            .or_else(|| attrs.get("tag"))
            .cloned()
            .unwrap_or_else(|| "text".into());
        return Some(DocNode {
            object: obj,
            kind: NodeKind::Field {
                multiline: states.has(STATE_MULTI_LINE)
                    || attrs.get("tag").map(String::as_str) == Some("textarea"),
                editable_text,
                invalid,
                masked,
                input_type,
            },
            name: name.to_owned(),
            labels,
            errors,
            section,
            form_name,
            frame: frames.to_vec(),
            dom_id,
            text_excerpt: None,
            verbs,
            showing,
            enabled,
            focused,
        });
    }

    // 2. Headings.
    if role == ROLE_HEADING {
        let level = attrs
            .get("level")
            .and_then(|s| s.parse::<u8>().ok())
            .filter(|&l| (1..=6).contains(&l))
            .unwrap_or(1);
        let mut heading_name = name.to_owned();
        if heading_name.trim().is_empty() {
            heading_name = read_text(bus, node, 160).await.unwrap_or_default();
        }
        return Some(DocNode {
            object: obj,
            kind: NodeKind::Heading { level },
            name: heading_name,
            labels: Vec::new(),
            errors: Vec::new(),
            section,
            form_name,
            frame: frames.to_vec(),
            dom_id,
            text_excerpt: None,
            verbs: BTreeSet::new(),
            showing,
            enabled,
            focused,
        });
    }

    // 3. Landmarks.
    if role == ROLE_LANDMARK
        || role == ROLE_FORM
        || xml_role.is_some_and(|r| LANDMARK_ROLES.contains(&r))
    {
        let landmark_role = xml_role
            .unwrap_or(if role == ROLE_FORM { "form" } else { "region" })
            .to_owned();
        return Some(DocNode {
            object: obj,
            kind: NodeKind::Landmark {
                role: landmark_role,
            },
            name: name.to_owned(),
            labels: Vec::new(),
            errors: Vec::new(),
            section,
            form_name,
            frame: frames.to_vec(),
            dom_id,
            text_excerpt: None,
            verbs: BTreeSet::new(),
            showing,
            enabled,
            focused,
        });
    }

    // 4. Links.
    if role == ROLE_LINK {
        let ifaces = bus.interfaces(node).await.unwrap_or_default();
        let verbs = read_verbs(bus, node, &ifaces).await;
        let mut link_name = name.to_owned();
        if link_name.trim().is_empty() {
            link_name = read_text(bus, node, 160).await.unwrap_or_default();
        }
        return Some(DocNode {
            object: obj,
            kind: NodeKind::Link,
            name: link_name,
            labels: Vec::new(),
            errors: Vec::new(),
            section,
            form_name,
            frame: frames.to_vec(),
            dom_id,
            text_excerpt: None,
            verbs,
            showing,
            enabled,
            focused,
        });
    }

    // 5. Buttons (including explicit submit detection and unlabeled button reporting).
    if role == ROLE_PUSH_BUTTON {
        let ifaces = bus.interfaces(node).await.unwrap_or_default();
        let verbs = read_verbs(bus, node, &ifaces).await;
        let (labels, errors) = read_relations(bus, node).await;
        let unlabeled = name.trim().is_empty() && labels.iter().all(|l| l.trim().is_empty());
        let submit = !unlabeled
            && (attrs.get("type").map(String::as_str) == Some("submit")
                || (form_name.is_some() && normalize(name).starts_with("submit")));
        return Some(DocNode {
            object: obj,
            kind: NodeKind::Button { submit, unlabeled },
            name: name.to_owned(),
            labels,
            errors,
            section,
            form_name,
            frame: frames.to_vec(),
            dom_id,
            text_excerpt: None,
            verbs,
            showing,
            enabled,
            focused,
        });
    }

    // 6. Alerts / notifications (`role="alert"`).
    if matches!(role, ROLE_ALERT | ROLE_NOTIFICATION) || xml_role == Some("alert") {
        let excerpt = read_text(bus, node, 200).await;
        if name.trim().is_empty() && excerpt.is_none() {
            return None;
        }
        return Some(DocNode {
            object: obj,
            kind: NodeKind::Alert,
            name: name.to_owned(),
            labels: Vec::new(),
            errors: Vec::new(),
            section,
            form_name,
            frame: frames.to_vec(),
            dom_id,
            text_excerpt: excerpt,
            verbs: BTreeSet::new(),
            showing,
            enabled,
            focused,
        });
    }

    // 7. Readable text blocks for in-document "find <text>".
    if matches!(
        role,
        ROLE_PARAGRAPH | ROLE_LABEL | ROLE_LIST_ITEM | ROLE_STATIC
    ) && !is_masked(role, attrs)
    {
        let excerpt = read_text(bus, node, 200).await;
        if name.trim().is_empty() && excerpt.is_none() {
            return None;
        }
        return Some(DocNode {
            object: obj,
            kind: NodeKind::TextBlock,
            name: name.to_owned(),
            labels: Vec::new(),
            errors: Vec::new(),
            section,
            form_name,
            frame: frames.to_vec(),
            dom_id,
            text_excerpt: excerpt,
            verbs: BTreeSet::new(),
            showing,
            enabled,
            focused,
        });
    }

    None
}

impl From<AtspiFailure> for Failure {
    fn from(value: AtspiFailure) -> Self {
        match value {
            AtspiFailure::Unavailable => Self::Unavailable,
            AtspiFailure::NoWindow | AtspiFailure::NoFocus => Self::NotBrowser,
            AtspiFailure::Modal => Self::Modal,
            AtspiFailure::Changed => Self::Changed,
            AtspiFailure::Limit => Self::Limit,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_field_attributes_are_detected_before_text_read() {
        for (role, key, val, expected) in [
            (ROLE_PASSWORD_TEXT, "tag", "input", true),
            (ROLE_ENTRY, "text-input-type", "password", true),
            (ROLE_ENTRY, "type", "password", true),
            (ROLE_ENTRY, "-webkit-text-security", "disc", true),
            (ROLE_ENTRY, "protected", "true", true),
            (ROLE_ENTRY, "protected", "false", false),
            (ROLE_ENTRY, "text-input-type", "text", false),
        ] {
            let attrs = Attributes::from([(key.into(), val.into())]);
            assert_eq!(is_masked(role, &attrs), expected, "{role} {key}={val}");
        }
    }

    #[tokio::test]
    #[ignore = "requires headless Mutter, Firefox or Chromium, and AT-SPI via tools/desktop-access/web/probe_browsers.py"]
    async fn native_browser_probe() {
        use std::{path::Path, process::Command as Launch};

        let launcher = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tools/desktop-access/web/probe_browsers.py");
        let status = Launch::new(launcher)
            .arg("--browser")
            .arg("all")
            .status()
            .expect("launch isolated browser probe");
        assert!(status.success(), "browser AT-SPI probe failed: {status}");
    }
}
