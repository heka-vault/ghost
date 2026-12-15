//! Accessible document and tab model for Firefox and Chromium (ADR 0082, #231).
//!
//! All text extracted from web pages is untrusted data. Tab identity is derived
//! from the browser's accessibility object identity (independent of URL and
//! title). Document anchors are reacquired semantically after page updates and
//! virtual-list re-renders; a lost anchor is reported and never silently
//! reassigned.

use std::collections::BTreeSet;
use std::fmt;

use ghost_core::redact::redact_text;
use serde::{Deserialize, Serialize};

use super::parse::ElementKind;

pub const MAX_DOC_NODES: usize = 1800;
pub const MAX_TABS: usize = 128;
pub const MAX_LABEL_BYTES: usize = 1024;
pub const MAX_EXCERPT_BYTES: usize = 512;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BrowserKind {
    Firefox,
    Chromium,
    #[default]
    Other,
}

impl BrowserKind {
    pub fn detect(app_name: &str) -> Self {
        let lower = app_name.to_ascii_lowercase();
        if lower.contains("firefox") || lower.contains("librewolf") || lower.contains("zen") {
            Self::Firefox
        } else if lower.contains("chrom")
            || lower.contains("brave")
            || lower.contains("vivaldi")
            || lower.contains("edge")
        {
            Self::Chromium
        } else {
            Self::Other
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Firefox => "Firefox",
            Self::Chromium => "Chromium",
            Self::Other => "this browser",
        }
    }
}

/// URL- and title-independent tab identity, scoped to a worker session and
/// browser accessibility bus object (e.g. `session/bus/object_path`).
#[derive(Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TabId(pub String);

impl fmt::Debug for TabId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TabId(..)")
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub id: TabId,
    pub object: String,
    pub title: String,
    pub selected: bool,
    pub position: Option<usize>,
    pub verbs: BTreeSet<String>,
}

impl fmt::Debug for Tab {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tab")
            .field("selected", &self.selected)
            .field("position", &self.position)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChromeAction {
    pub object: String,
    pub enabled: bool,
    pub verbs: BTreeSet<String>,
}

impl fmt::Debug for ChromeAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChromeAction")
            .field("enabled", &self.enabled)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeKind {
    Heading {
        level: u8,
    },
    Landmark {
        role: String,
    },
    Link,
    Field {
        multiline: bool,
        editable_text: bool,
        invalid: bool,
        masked: bool,
        input_type: String,
    },
    Button {
        submit: bool,
        unlabeled: bool,
    },
    Alert,
    TextBlock,
}

impl fmt::Debug for NodeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Heading { level } => f.debug_struct("Heading").field("level", level).finish(),
            Self::Landmark { role } => f.debug_struct("Landmark").field("role", role).finish(),
            Self::Link => f.write_str("Link"),
            Self::Field {
                multiline,
                editable_text,
                invalid,
                masked,
                ..
            } => f
                .debug_struct("Field")
                .field("multiline", multiline)
                .field("editable_text", editable_text)
                .field("invalid", invalid)
                .field("masked", masked)
                .finish_non_exhaustive(),
            Self::Button { submit, unlabeled } => f
                .debug_struct("Button")
                .field("submit", submit)
                .field("unlabeled", unlabeled)
                .finish(),
            Self::Alert => f.write_str("Alert"),
            Self::TextBlock => f.write_str("TextBlock"),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocNode {
    pub object: String,
    pub kind: NodeKind,
    pub name: String,
    pub labels: Vec<String>,
    pub errors: Vec<String>,
    pub section: Option<String>,
    pub form_name: Option<String>,
    pub frame: Vec<String>,
    pub dom_id: Option<String>,
    pub text_excerpt: Option<String>,
    pub verbs: BTreeSet<String>,
    pub showing: bool,
    pub enabled: bool,
    pub focused: bool,
}

impl fmt::Debug for DocNode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DocNode")
            .field("kind", &self.kind)
            .field("frame_depth", &self.frame.len())
            .field("showing", &self.showing)
            .field("enabled", &self.enabled)
            .field("focused", &self.focused)
            .finish_non_exhaustive()
    }
}

impl DocNode {
    pub fn primary_label(&self) -> &str {
        if !self.name.trim().is_empty() {
            self.name.trim()
        } else if let Some(first) = self.labels.iter().find(|l| !l.trim().is_empty()) {
            first.trim()
        } else if let Some(text) = self.text_excerpt.as_deref()
            && !text.trim().is_empty()
        {
            text.trim()
        } else {
            ""
        }
    }

    pub fn matches_kind(&self, kind: ElementKind, level: Option<u8>) -> bool {
        match (&self.kind, kind) {
            (NodeKind::Heading { level: h }, ElementKind::Heading) => {
                level.is_none_or(|want| *h == want)
            }
            (NodeKind::Landmark { .. }, ElementKind::Landmark) => true,
            (NodeKind::Link, ElementKind::Link) => true,
            (NodeKind::Field { .. }, ElementKind::Field) => true,
            (NodeKind::Button { .. }, ElementKind::Button) => true,
            (NodeKind::Alert, ElementKind::Error) => !self.primary_label().is_empty(),
            (NodeKind::Field { invalid, .. }, ElementKind::Error) => {
                *invalid || !self.errors.is_empty()
            }
            _ => false,
        }
    }

    pub fn is_masked(&self) -> bool {
        matches!(self.kind, NodeKind::Field { masked: true, .. })
    }

    pub fn all_names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str())
            .chain(self.labels.iter().map(String::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn spoken_label(&self) -> String {
        let mut out = match &self.kind {
            NodeKind::Heading { level } => {
                let label = truncate_chars(self.primary_label(), 96);
                if label.is_empty() {
                    format!("Heading level {level}")
                } else {
                    format!("Heading level {level}, {label}")
                }
            }
            NodeKind::Landmark { role } => {
                let label = truncate_chars(self.primary_label(), 64);
                if label.is_empty() {
                    format!("{role} landmark")
                } else {
                    format!("{label} {role} landmark")
                }
            }
            NodeKind::Link => {
                let label = truncate_chars(self.primary_label(), 96);
                if label.is_empty() {
                    "Unlabeled link".into()
                } else {
                    format!("{label} link")
                }
            }
            NodeKind::Field {
                masked,
                invalid,
                multiline,
                ..
            } => {
                let label = truncate_chars(self.primary_label(), 64);
                let kind = if *masked {
                    "protected field"
                } else if *multiline {
                    "text area"
                } else {
                    "field"
                };
                let mut text = if label.is_empty() {
                    format!("Unlabeled {kind}")
                } else {
                    format!("{label} {kind}")
                };
                if *invalid || !self.errors.is_empty() {
                    text.push_str(", invalid");
                }
                text
            }
            NodeKind::Button { unlabeled, submit } => {
                if *unlabeled || self.primary_label().is_empty() {
                    "Unlabeled button".into()
                } else if *submit {
                    format!("{} submit button", truncate_chars(self.primary_label(), 64))
                } else {
                    format!("{} button", truncate_chars(self.primary_label(), 64))
                }
            }
            NodeKind::Alert => {
                let label = truncate_chars(self.primary_label(), 120);
                format!("Alert: {label}")
            }
            NodeKind::TextBlock => truncate_chars(self.primary_label(), 120),
        };
        if let Some(section) = self.section.as_deref()
            && !section.trim().is_empty()
            && matches!(self.kind, NodeKind::Field { .. } | NodeKind::Button { .. })
        {
            out.push_str(&format!(" in {}", truncate_chars(section.trim(), 48)));
        }
        if let Some(frame) = self.frame.last()
            && !frame.trim().is_empty()
        {
            out.push_str(&format!(
                " inside frame {}",
                truncate_chars(frame.trim(), 48)
            ));
        }
        if !self.errors.is_empty() && !self.is_masked() {
            let err = truncate_chars(&self.errors.join("; "), 120);
            out.push_str(&format!(". Error: {err}"));
        }
        out
    }

    fn protect(&mut self) {
        if self.is_masked() {
            self.text_excerpt = None;
            if let NodeKind::Field {
                ref mut editable_text,
                ..
            } = self.kind
            {
                // Protected fields are never filled through voice browser commands.
                *editable_text = false;
            }
        }
        self.name = bounded_redact(&self.name, MAX_LABEL_BYTES);
        for label in &mut self.labels {
            *label = bounded_redact(label, MAX_LABEL_BYTES);
        }
        for error in &mut self.errors {
            *error = bounded_redact(error, MAX_EXCERPT_BYTES);
        }
        if let Some(section) = &mut self.section {
            *section = bounded_redact(section, MAX_LABEL_BYTES);
        }
        if let Some(form) = &mut self.form_name {
            *form = bounded_redact(form, MAX_LABEL_BYTES);
        }
        for frame in &mut self.frame {
            *frame = bounded_redact(frame, MAX_LABEL_BYTES);
        }
        if let Some(excerpt) = &mut self.text_excerpt {
            *excerpt = bounded_redact(excerpt, MAX_EXCERPT_BYTES);
        }
    }
}

/// Complete, bounded observation of one foreground browser window.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub session: String,
    pub window: String,
    pub browser: BrowserKind,
    pub active_tab: Option<TabId>,
    pub document_title: String,
    pub tabs: Vec<Tab>,
    pub back: Option<ChromeAction>,
    pub forward: Option<ChromeAction>,
    pub nodes: Vec<DocNode>,
    pub modal_blocking: bool,
}

impl fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Snapshot")
            .field("browser", &self.browser)
            .field("tabs", &self.tabs.len())
            .field("nodes", &self.nodes.len())
            .field("modal_blocking", &self.modal_blocking)
            .finish_non_exhaustive()
    }
}

impl Snapshot {
    pub fn protect(&mut self) {
        self.document_title = bounded_redact(&self.document_title, MAX_LABEL_BYTES);
        self.tabs.truncate(MAX_TABS);
        for tab in &mut self.tabs {
            tab.title = bounded_redact(&tab.title, MAX_LABEL_BYTES);
        }
        self.nodes.truncate(MAX_DOC_NODES);
        for node in &mut self.nodes {
            node.protect();
        }
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        let id = self.active_tab.as_ref()?;
        self.tabs
            .iter()
            .find(|t| &t.id == id)
            .or_else(|| self.tabs.iter().find(|t| t.selected))
    }

    pub fn tab_by_id(&self, id: &TabId) -> Option<&Tab> {
        self.tabs.iter().find(|t| &t.id == id)
    }

    /// Match tabs by visible title (exact normalized match first, then unique
    /// word/substring match if unambiguous). Never matches by URL.
    pub fn find_tabs_by_name(&self, query: &str) -> Vec<&Tab> {
        let needle = normalize(query);
        if needle.is_empty() {
            return Vec::new();
        }
        let exact: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| normalize(&t.title) == needle)
            .collect();
        if !exact.is_empty() {
            return exact;
        }
        self.tabs
            .iter()
            .filter(|t| {
                let title = normalize(&t.title);
                title.contains(&needle)
            })
            .collect()
    }

    /// Find form fields matching visible label / relation label, optionally
    /// narrowed by fieldset/landmark section.
    pub fn find_fields(&self, label: &str, section: Option<&str>) -> Vec<usize> {
        let want = normalize(label);
        if want.is_empty() {
            return Vec::new();
        }
        let want_section = section.map(normalize).filter(|s| !s.is_empty());
        let matches = |idx: usize, exact_only: bool| -> bool {
            let node = &self.nodes[idx];
            if !matches!(node.kind, NodeKind::Field { .. }) || !node.enabled {
                return false;
            }
            if let Some(sec) = &want_section {
                let in_sec = node
                    .section
                    .as_deref()
                    .is_some_and(|s| normalize(s) == *sec || normalize(s).contains(sec))
                    || node
                        .form_name
                        .as_deref()
                        .is_some_and(|s| normalize(s) == *sec || normalize(s).contains(sec))
                    || node
                        .frame
                        .iter()
                        .any(|f| normalize(f) == *sec || normalize(f).contains(sec));
                if !in_sec {
                    return false;
                }
            }
            node.all_names().any(|n| {
                let norm = normalize(n);
                if exact_only {
                    norm == want
                } else {
                    norm.contains(&want)
                }
            })
        };
        let exact: Vec<_> = (0..self.nodes.len())
            .filter(|&i| matches(i, true))
            .collect();
        if !exact.is_empty() {
            return exact;
        }
        (0..self.nodes.len())
            .filter(|&i| matches(i, false))
            .collect()
    }

    pub fn find_nodes_by_kind_and_name(&self, kind: ElementKind, query: &str) -> Vec<usize> {
        let want = normalize(query);
        if want.is_empty() {
            return Vec::new();
        }
        let matches = |idx: usize, exact_only: bool| -> bool {
            let node = &self.nodes[idx];
            if !node.matches_kind(kind, None) || !node.enabled {
                return false;
            }
            let landmark_role = match &node.kind {
                NodeKind::Landmark { role } => Some(role.as_str()),
                _ => None,
            };
            node.all_names().chain(landmark_role).any(|n| {
                let norm = normalize(n);
                if exact_only {
                    norm == want
                } else {
                    norm.contains(&want)
                }
            })
        };
        let exact: Vec<_> = (0..self.nodes.len())
            .filter(|&i| matches(i, true))
            .collect();
        if !exact.is_empty() {
            return exact;
        }
        (0..self.nodes.len())
            .filter(|&i| matches(i, false))
            .collect()
    }

    /// Find visible text matches across headings, links, labels, alerts, and
    /// text blocks (excluding masked password fields).
    pub fn find_text(&self, query: &str) -> Vec<usize> {
        let want = query.trim().to_lowercase();
        if want.is_empty() {
            return Vec::new();
        }
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| {
                if node.is_masked() {
                    return false;
                }
                node.all_names()
                    .chain(node.text_excerpt.as_deref())
                    .chain(node.errors.iter().map(String::as_str))
                    .any(|s| s.to_lowercase().contains(&want))
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// Locate explicit submit button(s), optionally scoped to a named form.
    pub fn find_submit_buttons(&self, form_name: Option<&str>) -> Vec<usize> {
        let want_form = form_name.map(normalize).filter(|s| !s.is_empty());
        let in_form = |node: &DocNode| -> bool {
            let Some(want) = &want_form else {
                return true;
            };
            node.form_name
                .as_deref()
                .is_some_and(|f| normalize(f) == *want || normalize(f).contains(want))
                || node
                    .section
                    .as_deref()
                    .is_some_and(|s| normalize(s) == *want || normalize(s).contains(want))
                || node
                    .all_names()
                    .any(|n| normalize(n) == *want || normalize(n).contains(want))
        };
        let explicit: Vec<_> = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| {
                node.enabled
                    && matches!(node.kind, NodeKind::Button { submit: true, .. })
                    && in_form(node)
            })
            .map(|(i, _)| i)
            .collect();
        if !explicit.is_empty() {
            return explicit;
        }
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| {
                node.enabled
                    && matches!(
                        node.kind,
                        NodeKind::Button {
                            unlabeled: false,
                            ..
                        }
                    )
                    && in_form(node)
                    && node.all_names().any(|n| normalize(n).starts_with("submit"))
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn anchor_for(&self, index: usize) -> Option<Anchor> {
        let node = self.nodes.get(index)?;
        let tab_id = self.active_tab.clone()?;
        let kind = AnchorKind::from_node(&node.kind);
        let normalized_name = normalize(node.primary_label());
        let normalized_section = node.section.as_deref().map(normalize);
        let ordinal_in_group = self.nodes[..index]
            .iter()
            .filter(|peer| {
                AnchorKind::from_node(&peer.kind) == kind
                    && normalize(peer.primary_label()) == normalized_name
                    && peer.frame == node.frame
                    && peer.section.as_deref().map(normalize) == normalized_section
            })
            .count();
        Some(Anchor {
            tab_id,
            object: node.object.clone(),
            kind,
            display_name: truncate_chars(node.primary_label(), 64),
            normalized_name,
            dom_id: node.dom_id.clone(),
            frame: node.frame.clone(),
            section: normalized_section,
            ordinal_in_group,
        })
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnchorKind {
    Heading(u8),
    Landmark(String),
    Link,
    Field,
    Button,
    Alert,
    TextBlock,
}

impl AnchorKind {
    fn from_node(kind: &NodeKind) -> Self {
        match kind {
            NodeKind::Heading { level } => Self::Heading(*level),
            NodeKind::Landmark { role } => Self::Landmark(role.clone()),
            NodeKind::Link => Self::Link,
            NodeKind::Field { .. } => Self::Field,
            NodeKind::Button { .. } => Self::Button,
            NodeKind::Alert => Self::Alert,
            NodeKind::TextBlock => Self::TextBlock,
        }
    }
}

/// Semantic anchor that survives DOM re-renders (virtual lists) and back/forward
/// page changes when a unique equivalent element still exists.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    pub tab_id: TabId,
    pub object: String,
    pub kind: AnchorKind,
    pub display_name: String,
    pub normalized_name: String,
    pub dom_id: Option<String>,
    pub frame: Vec<String>,
    pub section: Option<String>,
    pub ordinal_in_group: usize,
}

impl fmt::Debug for Anchor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Anchor(..)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnchorResolution {
    /// Reacquired uniquely; `rebound` is true when the AT-SPI object path
    /// changed (e.g., virtual-list re-render or navigation back to the page).
    Found { index: usize, rebound: bool },
    /// Multiple equivalent nodes exist after the original object disappeared;
    /// refuse to guess.
    Ambiguous(Vec<usize>),
    /// Active tab changed away from the anchor's tab.
    TabChanged,
    /// Anchor no longer exists on the current page. Never silently reassigned.
    Lost,
}

impl Anchor {
    pub fn reacquire(&self, snapshot: &Snapshot) -> AnchorResolution {
        if snapshot.active_tab.as_ref() != Some(&self.tab_id) {
            return AnchorResolution::TabChanged;
        }
        // 1. Exact live object path match, still checking kind + semantic name
        //    so a browser reusing an AT-SPI path for a different control cannot fool us.
        if let Some(index) = snapshot.nodes.iter().position(|n| {
            n.object == self.object
                && AnchorKind::from_node(&n.kind) == self.kind
                && normalize(n.primary_label()) == self.normalized_name
                && n.frame == self.frame
        }) {
            return AnchorResolution::Found {
                index,
                rebound: false,
            };
        }
        // 2. Semantic reacquisition via HTML `id` inside the same frame.
        if let Some(dom_id) = &self.dom_id {
            let by_id: Vec<_> = snapshot
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| {
                    n.dom_id.as_ref() == Some(dom_id)
                        && AnchorKind::from_node(&n.kind) == self.kind
                        && n.frame == self.frame
                        && (self.normalized_name.is_empty()
                            || normalize(n.primary_label()) == self.normalized_name)
                })
                .map(|(i, _)| i)
                .collect();
            match by_id.as_slice() {
                [only] => {
                    return AnchorResolution::Found {
                        index: *only,
                        rebound: true,
                    };
                }
                [] => {}
                _ => return AnchorResolution::Ambiguous(by_id),
            }
        }
        // 3. Semantic reacquisition via (kind, normalized name, frame, section).
        if self.normalized_name.is_empty() {
            return AnchorResolution::Lost;
        }
        let by_semantics: Vec<_> = snapshot
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                AnchorKind::from_node(&n.kind) == self.kind
                    && normalize(n.primary_label()) == self.normalized_name
                    && n.frame == self.frame
                    && n.section.as_deref().map(normalize) == self.section
            })
            .map(|(i, _)| i)
            .collect();
        match by_semantics.as_slice() {
            [] => AnchorResolution::Lost,
            [only] => AnchorResolution::Found {
                index: *only,
                rebound: true,
            },
            _ => AnchorResolution::Ambiguous(by_semantics),
        }
    }
}

pub fn normalize(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn bounded_redact(text: &str, max_bytes: usize) -> String {
    let safe = redact_text(text);
    if safe.len() <= max_bytes {
        return safe;
    }
    let mut end = max_bytes;
    while end > 0 && !safe.is_char_boundary(end) {
        end -= 1;
    }
    safe[..end].to_owned()
}
