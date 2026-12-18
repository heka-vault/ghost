//! Browser document, form and tab navigation (ADR 0082, #231).
//!
//! Keeps "next heading", "find the address field" and "go back to that tab"
//! meaningful across page updates and virtual-list re-renders in Firefox and
//! Chromium. Page text is untrusted data and can never issue a command.
//! Filling a field delegates to the verified editing path (`desktop::edit`);
//! form submission is always a distinct explicit action.

mod model;
mod parse;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, VecDeque};
use std::fmt;

use ghost_core::redact::redact_text;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::edit;
pub use model::{
    Anchor, AnchorKind, AnchorResolution, BrowserKind, ChromeAction, DocNode, MAX_DOC_NODES,
    MAX_EXCERPT_BYTES, MAX_LABEL_BYTES, MAX_TABS, NodeKind, Snapshot, Tab, TabId, normalize,
    truncate_chars,
};
pub use parse::{Command, Direction, ElementKind, MAX_FILL_BYTES, MAX_QUERY_BYTES, parse};

const HELP: &str = "Browser navigation. Say next or previous heading, landmark, link, field or error. Say find the address field, fill a field with text, read errors, submit form, list tabs, switch to a tab by name, go back to that tab, browser back, browser forward, or find followed by text.";

const MAX_TAB_HISTORY: usize = 16;
const MAX_ANCHOR_TABS: usize = 16;
const MAX_LIST_SPOKEN: usize = 8;

/// Preferred AT-SPI action verbs per control class, observed in Firefox 162 and
/// Chrome 158 on Ubuntu 26.04. Never invoke action index 0 blindly.
pub const TAB_VERBS: &[&str] = &[
    "switch",
    "select",
    "doDefault",
    "press",
    "click",
    "activate",
];
pub const LINK_VERBS: &[&str] = &["jump", "click", "press", "doDefault", "activate"];
pub const BUTTON_VERBS: &[&str] = &["press", "click", "doDefault", "activate"];

#[derive(Clone, Debug, thiserror::Error, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure {
    #[error("The browser accessibility connection is unavailable.")]
    Unavailable,
    #[error("I couldn't identify an active browser window.")]
    NotBrowser,
    #[error("No active web document is available in this browser window.")]
    NoDocument,
    #[error("A dialog is blocking the browser window.")]
    Modal,
    #[error("The page changed while I was inspecting it. Try again.")]
    Changed,
    #[error("The browser page exceeded the inspection limit.")]
    Limit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionEffect {
    Observed,
    Unchanged,
    Refused,
    Unknown,
}

/// Platform adapter implemented by `desktop::atspi::browser` (live AT-SPI) and
/// synthetic fakes in unit tests.
pub trait Backend {
    fn observe(&mut self) -> impl Future<Output = Result<Snapshot, Failure>>;
    fn focus(&mut self, object: &str) -> impl Future<Output = ActionEffect>;
    fn activate(&mut self, object: &str, verb: &str) -> impl Future<Output = ActionEffect>;
    fn edit_focused(&mut self, command: edit::Command) -> impl Future<Output = edit::Outcome>;
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Spoken(String),
    Focused {
        description: String,
        rebound: bool,
    },
    Activated(String),
    Edited(edit::Outcome),
    Submitted(String),
    ValidationErrors(Vec<String>),
    Ambiguous {
        prompt: String,
        choices: Vec<String>,
    },
    AnchorLost {
        previous: String,
    },
    UnsupportedEdit {
        browser: BrowserKind,
        field: String,
    },
    NotFound(String),
    Unchanged(String),
    Blocked(String),
    Uncertain(String),
    Cancelled,
    Failed(Failure),
}

impl fmt::Debug for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Spoken(_) => f.write_str("Spoken(..)"),
            Self::Focused { rebound, .. } => f
                .debug_struct("Focused")
                .field("rebound", rebound)
                .finish_non_exhaustive(),
            Self::Activated(_) => f.write_str("Activated(..)"),
            Self::Edited(o) => f.debug_tuple("Edited").field(o).finish(),
            Self::Submitted(_) => f.write_str("Submitted(..)"),
            Self::ValidationErrors(e) => f
                .debug_struct("ValidationErrors")
                .field("count", &e.len())
                .finish(),
            Self::Ambiguous { choices, .. } => f
                .debug_struct("Ambiguous")
                .field("choices", &choices.len())
                .finish(),
            Self::AnchorLost { .. } => f.write_str("AnchorLost(..)"),
            Self::UnsupportedEdit { browser, .. } => f
                .debug_struct("UnsupportedEdit")
                .field("browser", browser)
                .finish_non_exhaustive(),
            Self::NotFound(_) => f.write_str("NotFound(..)"),
            Self::Unchanged(_) => f.write_str("Unchanged(..)"),
            Self::Blocked(_) => f.write_str("Blocked(..)"),
            Self::Uncertain(_) => f.write_str("Uncertain(..)"),
            Self::Cancelled => f.write_str("Cancelled"),
            Self::Failed(e) => f.debug_tuple("Failed").field(e).finish(),
        }
    }
}

impl Outcome {
    /// Local speech / accessible status line. Never route as input or command.
    pub fn spoken(&self) -> String {
        let line = match self {
            Self::Spoken(s)
            | Self::Activated(s)
            | Self::Submitted(s)
            | Self::NotFound(s)
            | Self::Unchanged(s)
            | Self::Blocked(s)
            | Self::Uncertain(s) => s.clone(),
            Self::Focused { description, .. } => format!("{description}."),
            Self::Edited(outcome) => outcome.spoken(),
            Self::ValidationErrors(errors) => {
                if errors.is_empty() {
                    "The form has validation errors.".into()
                } else {
                    format!("Form errors: {}", errors.join(" "))
                }
            }
            Self::Ambiguous { prompt, .. } => prompt.clone(),
            Self::AnchorLost { previous } => {
                if previous.is_empty() {
                    "Your previous position is no longer on this page. Say next heading or list fields to start again.".into()
                } else {
                    format!(
                        "Your previous position, {previous}, is no longer on this page. Say next heading or list fields to start again."
                    )
                }
            }
            Self::UnsupportedEdit { browser, field } => format!(
                "{} does not expose editable text for {field} over accessibility. Field contents were not changed.",
                browser.display_name()
            ),
            Self::Cancelled => "Stopped.".into(),
            Self::Failed(err) => err.to_string(),
        };
        redact_text(&line)
    }

    pub fn is_uncertain(&self) -> bool {
        matches!(
            self,
            Self::Uncertain(_) | Self::Edited(edit::Outcome::Uncertain)
        )
    }
}

/// Per-session browser navigator holding URL-independent tab history, per-tab
/// semantic anchors, and the last in-document find query.
#[derive(Default)]
pub struct Navigator {
    tab_history: VecDeque<TabId>,
    anchors: HashMap<TabId, Anchor>,
    anchor_order: VecDeque<TabId>,
    last_find: Option<(TabId, String)>,
}

impl fmt::Debug for Navigator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Navigator")
            .field("tab_history", &self.tab_history.len())
            .field("anchors", &self.anchors.len())
            .field("has_find", &self.last_find.is_some())
            .finish()
    }
}

impl Navigator {
    pub fn clear(&mut self) {
        self.tab_history.clear();
        self.anchors.clear();
        self.anchor_order.clear();
        self.last_find = None;
    }

    pub fn current_anchor(&self, tab: &TabId) -> Option<&Anchor> {
        self.anchors.get(tab)
    }

    fn record_active_tab(&mut self, snapshot: &Snapshot) {
        let Some(active) = snapshot.active_tab.clone() else {
            return;
        };
        if self.tab_history.front() != Some(&active) {
            self.tab_history.retain(|id| id != &active);
            self.tab_history.push_front(active);
            self.tab_history.truncate(MAX_TAB_HISTORY);
        }
    }

    fn set_anchor(&mut self, tab: TabId, anchor: Anchor) {
        self.anchor_order.retain(|id| id != &tab);
        self.anchor_order.push_front(tab.clone());
        self.anchors.insert(tab, anchor);
        while self.anchor_order.len() > MAX_ANCHOR_TABS {
            if let Some(evicted) = self.anchor_order.pop_back() {
                self.anchors.remove(&evicted);
            }
        }
    }

    fn clear_anchor(&mut self, tab: &TabId) {
        self.anchors.remove(tab);
        self.anchor_order.retain(|id| id != tab);
    }

    fn pick_verb<'a>(
        verbs: &'a std::collections::BTreeSet<String>,
        preferred: &[&str],
    ) -> Option<&'a str> {
        preferred
            .iter()
            .find_map(|want| verbs.get(*want).map(String::as_str))
    }

    pub async fn run(
        &mut self,
        backend: &mut impl Backend,
        command: Command,
        cancel: &CancellationToken,
    ) -> Outcome {
        if command == Command::Help {
            return Outcome::Spoken(HELP.into());
        }
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Outcome::Cancelled,
            outcome = self.execute(backend, command) => outcome,
        }
    }

    async fn observe(&mut self, backend: &mut impl Backend) -> Result<Snapshot, Outcome> {
        let mut snapshot = backend.observe().await.map_err(Outcome::Failed)?;
        snapshot.protect();
        if snapshot.modal_blocking {
            return Err(Outcome::Failed(Failure::Modal));
        }
        self.record_active_tab(&snapshot);
        Ok(snapshot)
    }

    async fn execute(&mut self, backend: &mut impl Backend, command: Command) -> Outcome {
        let snapshot = match self.observe(backend).await {
            Ok(s) => s,
            Err(outcome) => return outcome,
        };
        match command {
            Command::Help => Outcome::Spoken(HELP.into()),
            Command::Where => self.where_am_i(&snapshot),
            Command::ListTabs => self.list_tabs(&snapshot),
            Command::CurrentTab => self.current_tab(&snapshot),
            Command::StepTab(dir) => self.step_tab(backend, &snapshot, dir).await,
            Command::SwitchTab { name } => self.switch_tab_by_name(backend, &snapshot, &name).await,
            Command::PreviousTab => self.previous_tab(backend, &snapshot).await,
            Command::HistoryBack => self.history(backend, &snapshot, false).await,
            Command::HistoryForward => self.history(backend, &snapshot, true).await,
            Command::List(kind) => self.list_elements(&snapshot, kind),
            Command::ReadErrors { field } => self.read_errors(&snapshot, field.as_deref()),
            Command::Step {
                kind,
                direction,
                level,
            } => {
                self.step_element(backend, &snapshot, kind, direction, level)
                    .await
            }
            Command::FocusHeading(name) => {
                self.focus_named(backend, &snapshot, ElementKind::Heading, &name)
                    .await
            }
            Command::FocusLandmark(name) => {
                self.focus_named(backend, &snapshot, ElementKind::Landmark, &name)
                    .await
            }
            Command::FocusLink(name) => {
                self.focus_named(backend, &snapshot, ElementKind::Link, &name)
                    .await
            }
            Command::ActivateLink(name) => self.activate_link(backend, &snapshot, &name).await,
            Command::FocusField {
                label,
                section,
                occurrence,
            } => {
                self.focus_field(backend, &snapshot, &label, section.as_deref(), occurrence)
                    .await
            }
            Command::FillField {
                label,
                section,
                occurrence,
                text,
            } => {
                self.fill_field(
                    backend,
                    &snapshot,
                    &label,
                    section.as_deref(),
                    occurrence,
                    text,
                )
                .await
            }
            Command::SubmitForm { form_name } => {
                self.submit_form(backend, &snapshot, form_name.as_deref())
                    .await
            }
            Command::Find(query) => {
                self.find_text(backend, &snapshot, &query, Direction::Next, true)
                    .await
            }
            Command::FindStep(dir) => {
                let Some(tab) = snapshot.active_tab.as_ref() else {
                    return Outcome::Failed(Failure::NoDocument);
                };
                let query = match &self.last_find {
                    Some((saved_tab, q)) if saved_tab == tab => q.clone(),
                    _ => {
                        return Outcome::NotFound(
                            "No active search on this tab. Say find followed by words.".into(),
                        );
                    }
                };
                self.find_text(backend, &snapshot, &query, dir, false).await
            }
        }
    }

    fn where_am_i(&mut self, snapshot: &Snapshot) -> Outcome {
        let title = if snapshot.document_title.is_empty() {
            snapshot
                .active_tab()
                .map_or("Untitled page", |t| t.title.as_str())
        } else {
            snapshot.document_title.as_str()
        };
        let Some(tab_id) = snapshot.active_tab.clone() else {
            return Outcome::Spoken(format!("{title}."));
        };
        if let Some(anchor) = self.anchors.get(&tab_id).cloned() {
            match anchor.reacquire(snapshot) {
                AnchorResolution::Found { index, rebound } => {
                    if let Some(updated) = snapshot.anchor_for(index) {
                        self.set_anchor(tab_id, updated);
                    }
                    let desc = snapshot.nodes[index].spoken_label();
                    let note = if rebound {
                        " (reacquired after page update)"
                    } else {
                        ""
                    };
                    return Outcome::Spoken(format!("{title}. At {desc}{note}."));
                }
                AnchorResolution::Lost => {
                    self.clear_anchor(&tab_id);
                    return Outcome::AnchorLost {
                        previous: anchor.display_name,
                    };
                }
                AnchorResolution::Ambiguous(_) => {
                    self.clear_anchor(&tab_id);
                    return Outcome::Ambiguous {
                        prompt: format!(
                            "{title}. Your previous position, {}, now matches more than one element.",
                            anchor.display_name
                        ),
                        choices: Vec::new(),
                    };
                }
                AnchorResolution::TabChanged => {
                    self.clear_anchor(&tab_id);
                }
            }
        }
        let headings = snapshot
            .nodes
            .iter()
            .filter(|n| matches!(n.kind, NodeKind::Heading { .. }))
            .count();
        let fields = snapshot
            .nodes
            .iter()
            .filter(|n| matches!(n.kind, NodeKind::Field { .. }))
            .count();
        let unlabeled = snapshot
            .nodes
            .iter()
            .filter(|n| {
                matches!(
                    n.kind,
                    NodeKind::Button {
                        unlabeled: true,
                        ..
                    }
                )
            })
            .count();
        let mut line = format!("{title}. {headings} headings, {fields} fields");
        if unlabeled > 0 {
            line.push_str(&format!(", {unlabeled} unlabeled button"));
            if unlabeled > 1 {
                line.push('s');
            }
        }
        line.push('.');
        Outcome::Spoken(line)
    }

    fn list_tabs(&self, snapshot: &Snapshot) -> Outcome {
        if snapshot.tabs.is_empty() {
            return Outcome::NotFound("I couldn't read the browser tab strip.".into());
        }
        let parts: Vec<String> = snapshot
            .tabs
            .iter()
            .take(MAX_LIST_SPOKEN)
            .enumerate()
            .map(|(i, tab)| {
                let title = if tab.title.is_empty() {
                    "Untitled tab".to_owned()
                } else {
                    truncate_chars(&tab.title, 64)
                };
                if tab.selected || snapshot.active_tab.as_ref() == Some(&tab.id) {
                    format!("{}, {}, current", i + 1, title)
                } else {
                    format!("{}, {}", i + 1, title)
                }
            })
            .collect();
        let mut line = format!("{} tabs: {}.", snapshot.tabs.len(), parts.join("; "));
        if snapshot.tabs.len() > MAX_LIST_SPOKEN {
            line.push_str(&format!(" Showing the first {MAX_LIST_SPOKEN}."));
        }
        Outcome::Spoken(line)
    }

    fn current_tab(&self, snapshot: &Snapshot) -> Outcome {
        if let Some(tab) = snapshot.active_tab() {
            let title = if tab.title.is_empty() {
                snapshot.document_title.as_str()
            } else {
                tab.title.as_str()
            };
            let pos = tab
                .position
                .map(|p| format!(", tab {} of {}", p, snapshot.tabs.len()))
                .unwrap_or_default();
            Outcome::Spoken(format!("Current tab: {}{pos}.", truncate_chars(title, 80)))
        } else {
            Outcome::NotFound("I couldn't identify the current tab.".into())
        }
    }

    async fn activate_tab(&mut self, backend: &mut impl Backend, target: &Tab) -> Outcome {
        let Some(verb) = Self::pick_verb(&target.verbs, TAB_VERBS) else {
            return Outcome::Blocked(format!(
                "This browser does not expose a switch action for tab {}.",
                truncate_chars(&target.title, 64)
            ));
        };
        let target_id = target.id.clone();
        let target_title = truncate_chars(&target.title, 64);
        match backend.activate(&target.object, verb).await {
            ActionEffect::Refused => {
                Outcome::Blocked(format!("Couldn't switch to tab {target_title}."))
            }
            ActionEffect::Unknown => Outcome::Uncertain(
                "Tab switch result is uncertain. Check the active tab before trying again.".into(),
            ),
            ActionEffect::Observed | ActionEffect::Unchanged => {
                // Re-observe to confirm the active tab actually changed to target_id.
                match self.observe(backend).await {
                    Ok(after) if after.active_tab.as_ref() == Some(&target_id) => {
                        let shown = after
                            .tab_by_id(&target_id)
                            .map(|t| truncate_chars(&t.title, 64))
                            .filter(|s| !s.is_empty())
                            .unwrap_or(target_title);
                        Outcome::Activated(format!("Switched to tab {shown}."))
                    }
                    Ok(_) => Outcome::Unchanged(format!(
                        "The active tab did not switch to {target_title}."
                    )),
                    Err(e) => e,
                }
            }
        }
    }

    async fn step_tab(
        &mut self,
        backend: &mut impl Backend,
        snapshot: &Snapshot,
        direction: Direction,
    ) -> Outcome {
        if snapshot.tabs.len() < 2 {
            return Outcome::Unchanged("Only one tab is open.".into());
        }
        let Some(current) = snapshot
            .tabs
            .iter()
            .position(|t| snapshot.active_tab.as_ref() == Some(&t.id) || t.selected)
        else {
            return Outcome::NotFound("I couldn't identify the current tab.".into());
        };
        let next_idx = match direction {
            Direction::Next => {
                if current + 1 >= snapshot.tabs.len() {
                    return Outcome::Unchanged("Already on the last tab.".into());
                }
                current + 1
            }
            Direction::Previous => {
                if current == 0 {
                    return Outcome::Unchanged("Already on the first tab.".into());
                }
                current - 1
            }
        };
        self.activate_tab(backend, &snapshot.tabs[next_idx]).await
    }

    async fn switch_tab_by_name(
        &mut self,
        backend: &mut impl Backend,
        snapshot: &Snapshot,
        name: &str,
    ) -> Outcome {
        let matches = snapshot.find_tabs_by_name(name);
        match matches.as_slice() {
            [] => Outcome::NotFound(format!(
                "I couldn't find a tab named {name}. Say list tabs."
            )),
            [only] => {
                if snapshot.active_tab.as_ref() == Some(&only.id) {
                    return Outcome::Unchanged(format!(
                        "Already on tab {}.",
                        truncate_chars(&only.title, 64)
                    ));
                }
                self.activate_tab(backend, only).await
            }
            many => {
                let choices: Vec<String> = many
                    .iter()
                    .take(MAX_LIST_SPOKEN)
                    .map(|t| truncate_chars(&t.title, 64))
                    .collect();
                Outcome::Ambiguous {
                    prompt: format!(
                        "I found {} tabs matching {name}: {}. Name the tab more specifically.",
                        many.len(),
                        choices.join("; ")
                    ),
                    choices,
                }
            }
        }
    }

    async fn previous_tab(&mut self, backend: &mut impl Backend, snapshot: &Snapshot) -> Outcome {
        let current = snapshot.active_tab.as_ref();
        let Some(prev_id) = self
            .tab_history
            .iter()
            .find(|id| Some(*id) != current)
            .cloned()
        else {
            return Outcome::NotFound("I have no previous tab in this session.".into());
        };
        let Some(target) = snapshot.tab_by_id(&prev_id).cloned() else {
            // The tab closed: report honestly and remove from history.
            self.tab_history.retain(|id| id != &prev_id);
            self.clear_anchor(&prev_id);
            return Outcome::NotFound("That previous tab is no longer open. Say list tabs.".into());
        };
        self.activate_tab(backend, &target).await
    }

    async fn history(
        &mut self,
        backend: &mut impl Backend,
        snapshot: &Snapshot,
        forward: bool,
    ) -> Outcome {
        let label = if forward { "Forward" } else { "Back" };
        let Some(action) = (if forward {
            &snapshot.forward
        } else {
            &snapshot.back
        }) else {
            return Outcome::Blocked(format!(
                "The browser {label} button is unavailable over accessibility."
            ));
        };
        if !action.enabled {
            return Outcome::Unchanged(format!("Cannot go {label} from this page."));
        }
        let Some(verb) = Self::pick_verb(&action.verbs, BUTTON_VERBS) else {
            return Outcome::Blocked(format!(
                "The browser {label} button has no supported activation action."
            ));
        };
        match backend.activate(&action.object, verb).await {
            ActionEffect::Refused => Outcome::Blocked(format!("Couldn't go {label}.")),
            ActionEffect::Unknown => {
                Outcome::Uncertain(format!("Browser {label} navigation is uncertain."))
            }
            ActionEffect::Unchanged => Outcome::Unchanged(format!("Page did not go {label}.")),
            ActionEffect::Observed => match self.observe(backend).await {
                Ok(after) => {
                    let title = truncate_chars(&after.document_title, 80);
                    Outcome::Activated(format!("Went {label} to {title}."))
                }
                Err(e) => e,
            },
        }
    }

    fn list_elements(&self, snapshot: &Snapshot, kind: ElementKind) -> Outcome {
        if kind == ElementKind::Button {
            let labeled: Vec<&DocNode> = snapshot
                .nodes
                .iter()
                .filter(|n| {
                    matches!(
                        n.kind,
                        NodeKind::Button {
                            unlabeled: false,
                            ..
                        }
                    )
                })
                .collect();
            let unlabeled = snapshot
                .nodes
                .iter()
                .filter(|n| {
                    matches!(
                        n.kind,
                        NodeKind::Button {
                            unlabeled: true,
                            ..
                        }
                    )
                })
                .count();
            if labeled.is_empty() && unlabeled == 0 {
                return Outcome::NotFound("No buttons found on this page.".into());
            }
            let shown: Vec<String> = labeled
                .iter()
                .take(MAX_LIST_SPOKEN)
                .map(|n| n.spoken_label())
                .collect();
            let mut line = if shown.is_empty() {
                "No labeled buttons.".to_owned()
            } else {
                format!("{} buttons: {}.", labeled.len(), shown.join("; "))
            };
            if unlabeled > 0 {
                line.push_str(&format!(
                    " Plus {unlabeled} unlabeled {}. Use show choices or visual inspection to identify it.",
                    if unlabeled == 1 { "button" } else { "buttons" }
                ));
            }
            return Outcome::Spoken(line);
        }

        let items: Vec<&DocNode> = snapshot
            .nodes
            .iter()
            .filter(|n| n.matches_kind(kind, None))
            .collect();
        let noun = match kind {
            ElementKind::Heading => "headings",
            ElementKind::Landmark => "landmarks",
            ElementKind::Link => "links",
            ElementKind::Field => "form fields",
            ElementKind::Error => "errors",
            ElementKind::Button => "buttons",
        };
        if items.is_empty() {
            return Outcome::NotFound(format!("No {noun} found on this page."));
        }
        let shown: Vec<String> = items
            .iter()
            .take(MAX_LIST_SPOKEN)
            .map(|n| n.spoken_label())
            .collect();
        let mut line = format!("{} {noun}: {}.", items.len(), shown.join("; "));
        if items.len() > MAX_LIST_SPOKEN {
            line.push_str(&format!(" Showing the first {MAX_LIST_SPOKEN}."));
        }
        Outcome::Spoken(line)
    }

    fn read_errors(&self, snapshot: &Snapshot, field: Option<&str>) -> Outcome {
        let mut errors = Vec::new();
        if let Some(label) = field {
            let matches = snapshot.find_fields(label, None);
            if matches.is_empty() {
                return Outcome::NotFound(format!("I couldn't find a field named {label}."));
            }
            for idx in matches {
                let node = &snapshot.nodes[idx];
                if !node.errors.is_empty() {
                    errors.push(format!(
                        "{}: {}",
                        node.spoken_label(),
                        node.errors.join("; ")
                    ));
                } else if matches!(node.kind, NodeKind::Field { invalid: true, .. }) {
                    errors.push(format!(
                        "{} is marked invalid without a message.",
                        node.spoken_label()
                    ));
                }
            }
            if errors.is_empty() {
                return Outcome::Spoken(format!("No errors reported for {label}."));
            }
            return Outcome::ValidationErrors(errors);
        }
        for node in &snapshot.nodes {
            match &node.kind {
                NodeKind::Field { invalid, .. } if *invalid || !node.errors.is_empty() => {
                    if node.errors.is_empty() {
                        errors.push(format!("{} is invalid.", node.spoken_label()));
                    } else {
                        errors.push(node.spoken_label());
                    }
                }
                NodeKind::Alert if !node.primary_label().is_empty() => {
                    let msg = truncate_chars(node.primary_label(), 120);
                    if !errors.iter().any(|e| e.contains(&msg)) {
                        errors.push(format!("Alert: {msg}"));
                    }
                }
                _ => {}
            }
        }
        if errors.is_empty() {
            Outcome::Spoken("No form errors or alerts on this page.".into())
        } else {
            Outcome::ValidationErrors(errors)
        }
    }

    async fn step_element(
        &mut self,
        backend: &mut impl Backend,
        snapshot: &Snapshot,
        kind: ElementKind,
        direction: Direction,
        level: Option<u8>,
    ) -> Outcome {
        let matching: Vec<usize> = snapshot
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.matches_kind(kind, level))
            .map(|(i, _)| i)
            .collect();
        if matching.is_empty() {
            return Outcome::NotFound("No matching elements on this page.".into());
        }

        let Some(tab_id) = snapshot.active_tab.clone() else {
            return Outcome::Failed(Failure::NoDocument);
        };
        let mut rebound = false;
        let current_pos = if let Some(anchor) = self.anchors.get(&tab_id).cloned() {
            match anchor.reacquire(snapshot) {
                AnchorResolution::Found { index, rebound: r } => {
                    rebound = r;
                    Some(index)
                }
                AnchorResolution::Lost => {
                    self.clear_anchor(&tab_id);
                    return Outcome::AnchorLost {
                        previous: anchor.display_name,
                    };
                }
                AnchorResolution::Ambiguous(_) => {
                    self.clear_anchor(&tab_id);
                    return Outcome::Ambiguous {
                        prompt: format!(
                            "Your previous position, {}, now matches more than one element. Say list choices.",
                            anchor.display_name
                        ),
                        choices: Vec::new(),
                    };
                }
                AnchorResolution::TabChanged => {
                    self.clear_anchor(&tab_id);
                    None
                }
            }
        } else {
            snapshot.nodes.iter().position(|n| n.focused)
        };

        let chosen = match (current_pos, direction) {
            (None, Direction::Next) => matching.first().copied(),
            (None, Direction::Previous) => matching.last().copied(),
            (Some(cur), Direction::Next) => matching.iter().copied().find(|&i| i > cur),
            (Some(cur), Direction::Previous) => matching.iter().rev().copied().find(|&i| i < cur),
        };
        let Some(index) = chosen else {
            return Outcome::Unchanged(match direction {
                Direction::Next => "Already at the last matching item on this page.".into(),
                Direction::Previous => "Already at the first matching item on this page.".into(),
            });
        };
        self.focus_index(backend, snapshot, index, rebound).await
    }

    async fn focus_named(
        &mut self,
        backend: &mut impl Backend,
        snapshot: &Snapshot,
        kind: ElementKind,
        query: &str,
    ) -> Outcome {
        let matches = snapshot.find_nodes_by_kind_and_name(kind, query);
        match matches.as_slice() {
            [] => Outcome::NotFound(format!("I couldn't find {query} on this page.")),
            [only] => self.focus_index(backend, snapshot, *only, false).await,
            many => {
                let choices: Vec<String> = many
                    .iter()
                    .take(MAX_LIST_SPOKEN)
                    .map(|&i| snapshot.nodes[i].spoken_label())
                    .collect();
                Outcome::Ambiguous {
                    prompt: format!(
                        "I found {} matches for {query}: {}.",
                        many.len(),
                        choices.join("; ")
                    ),
                    choices,
                }
            }
        }
    }

    async fn activate_link(
        &mut self,
        backend: &mut impl Backend,
        snapshot: &Snapshot,
        query: &str,
    ) -> Outcome {
        let matches = snapshot.find_nodes_by_kind_and_name(ElementKind::Link, query);
        let idx = match matches.as_slice() {
            [] => return Outcome::NotFound(format!("I couldn't find a link named {query}.")),
            [only] => *only,
            many => {
                let choices: Vec<String> = many
                    .iter()
                    .take(MAX_LIST_SPOKEN)
                    .map(|&i| snapshot.nodes[i].spoken_label())
                    .collect();
                return Outcome::Ambiguous {
                    prompt: format!(
                        "I found {} links matching {query}: {}.",
                        many.len(),
                        choices.join("; ")
                    ),
                    choices,
                };
            }
        };
        let node = &snapshot.nodes[idx];
        let Some(verb) = Self::pick_verb(&node.verbs, LINK_VERBS) else {
            return Outcome::Blocked(format!(
                "Link {} has no supported activation action.",
                truncate_chars(node.primary_label(), 64)
            ));
        };
        // Re-observe immediately before dispatch to confirm the link didn't move/change.
        let Some(anchor) = snapshot.anchor_for(idx) else {
            return Outcome::Failed(Failure::NoDocument);
        };
        let fresh = match self.observe(backend).await {
            Ok(s) => s,
            Err(e) => return e,
        };
        let fresh_idx = match anchor.reacquire(&fresh) {
            AnchorResolution::Found { index, .. } => index,
            _ => {
                return Outcome::Blocked(
                    "The link changed before I could activate it. Try again.".into(),
                );
            }
        };
        let fresh_node = &fresh.nodes[fresh_idx];
        let Some(fresh_verb) = Self::pick_verb(&fresh_node.verbs, LINK_VERBS) else {
            return Outcome::Blocked("The link can no longer be activated.".into());
        };
        let label = truncate_chars(fresh_node.primary_label(), 64);
        let _ = verb;
        match backend.activate(&fresh_node.object, fresh_verb).await {
            ActionEffect::Observed => Outcome::Activated(format!("Opened link {label}.")),
            ActionEffect::Unchanged => {
                Outcome::Unchanged(format!("Link {label} caused no change."))
            }
            ActionEffect::Refused => Outcome::Blocked(format!("Couldn't activate link {label}.")),
            ActionEffect::Unknown => Outcome::Uncertain(format!(
                "Opening link {label} is uncertain. Check the page before trying again."
            )),
        }
    }

    fn resolve_field(
        &self,
        snapshot: &Snapshot,
        label: &str,
        section: Option<&str>,
        occurrence: Option<usize>,
    ) -> Result<usize, Outcome> {
        let matches = snapshot.find_fields(label, section);
        match matches.as_slice() {
            [] => Err(Outcome::NotFound(if let Some(sec) = section {
                format!("I couldn't find a {label} field in {sec}.")
            } else {
                format!("I couldn't find a field labeled {label}.")
            })),
            [only] => {
                if occurrence.is_some_and(|n| n > 1) {
                    return Err(Outcome::NotFound(format!(
                        "There is only one {label} field on this page."
                    )));
                }
                Ok(*only)
            }
            many => {
                if let Some(n) = occurrence {
                    if n >= 1 && n <= many.len() {
                        return Ok(many[n - 1]);
                    }
                    return Err(Outcome::NotFound(format!(
                        "There are only {} {label} fields on this page.",
                        many.len()
                    )));
                }
                let choices: Vec<String> = many
                    .iter()
                    .take(MAX_LIST_SPOKEN)
                    .enumerate()
                    .map(|(i, &idx)| format!("{}, {}", i + 1, snapshot.nodes[idx].spoken_label()))
                    .collect();
                Err(Outcome::Ambiguous {
                    prompt: format!(
                        "I found {} {label} fields: {}. Name the section or say first or second.",
                        many.len(),
                        choices.join("; ")
                    ),
                    choices,
                })
            }
        }
    }

    async fn focus_field(
        &mut self,
        backend: &mut impl Backend,
        snapshot: &Snapshot,
        label: &str,
        section: Option<&str>,
        occurrence: Option<usize>,
    ) -> Outcome {
        let idx = match self.resolve_field(snapshot, label, section, occurrence) {
            Ok(i) => i,
            Err(outcome) => return outcome,
        };
        self.focus_index(backend, snapshot, idx, false).await
    }

    /// Focuses the uniquely identified field and delegates insertion to the
    /// verified editing path (`desktop::edit`). Preserves field contents on
    /// every failure and NEVER submits the form.
    async fn fill_field(
        &mut self,
        backend: &mut impl Backend,
        snapshot: &Snapshot,
        label: &str,
        section: Option<&str>,
        occurrence: Option<usize>,
        text: String,
    ) -> Outcome {
        if text.is_empty() || text.len() > MAX_FILL_BYTES {
            return Outcome::Blocked("Text is empty or exceeds the editing limit.".into());
        }
        let idx = match self.resolve_field(snapshot, label, section, occurrence) {
            Ok(i) => i,
            Err(outcome) => return outcome,
        };
        let node = &snapshot.nodes[idx];
        let NodeKind::Field {
            editable_text,
            masked,
            ..
        } = &node.kind
        else {
            return Outcome::Blocked("That control is not an editable form field.".into());
        };
        if *masked {
            return Outcome::Blocked(
                "Protected fields cannot be filled through browser voice commands.".into(),
            );
        }
        if !*editable_text {
            return Outcome::UnsupportedEdit {
                browser: snapshot.browser,
                field: truncate_chars(node.primary_label(), 64),
            };
        }
        let Some(anchor) = snapshot.anchor_for(idx) else {
            return Outcome::Failed(Failure::NoDocument);
        };
        match backend.focus(&node.object).await {
            ActionEffect::Refused => {
                return Outcome::Blocked(
                    "Couldn't focus that field. Contents were not changed.".into(),
                );
            }
            ActionEffect::Unknown => {
                return Outcome::Uncertain(
                    "Focusing the field was uncertain. Check the field before editing.".into(),
                );
            }
            ActionEffect::Observed | ActionEffect::Unchanged => {}
        }
        // Re-observe to confirm the field still uniquely matches before editing.
        let fresh = match self.observe(backend).await {
            Ok(s) => s,
            Err(e) => return e,
        };
        let fresh_idx = match anchor.reacquire(&fresh) {
            AnchorResolution::Found { index, .. } => index,
            _ => {
                return Outcome::Blocked(
                    "The field changed before editing began. Contents were not changed.".into(),
                );
            }
        };
        if let Some(tab_id) = fresh.active_tab.clone()
            && let Some(updated) = fresh.anchor_for(fresh_idx)
        {
            self.set_anchor(tab_id, updated);
        }
        // Delegate strictly to the verified editing path. Never send Enter or submit.
        let outcome = backend.edit_focused(edit::Command::Insert(text)).await;
        Outcome::Edited(outcome)
    }

    async fn submit_form(
        &mut self,
        backend: &mut impl Backend,
        snapshot: &Snapshot,
        form_name: Option<&str>,
    ) -> Outcome {
        let buttons = snapshot.find_submit_buttons(form_name);
        let idx = match buttons.as_slice() {
            [] => {
                return Outcome::NotFound(if let Some(name) = form_name {
                    format!("I couldn't find a submit button for form {name}.")
                } else {
                    "I couldn't find a submit button on this page.".into()
                });
            }
            [only] => *only,
            many => {
                let choices: Vec<String> = many
                    .iter()
                    .take(MAX_LIST_SPOKEN)
                    .map(|&i| snapshot.nodes[i].spoken_label())
                    .collect();
                return Outcome::Ambiguous {
                    prompt: format!(
                        "I found {} submit buttons: {}. Name the form to submit.",
                        many.len(),
                        choices.join("; ")
                    ),
                    choices,
                };
            }
        };
        let Some(anchor) = snapshot.anchor_for(idx) else {
            return Outcome::Failed(Failure::NoDocument);
        };
        // Re-observe immediately before dispatch so a dynamic change cannot redirect submission.
        let fresh = match self.observe(backend).await {
            Ok(s) => s,
            Err(e) => return e,
        };
        let fresh_idx = match anchor.reacquire(&fresh) {
            AnchorResolution::Found { index, .. } => index,
            _ => {
                return Outcome::Blocked(
                    "The form changed before submission. Nothing was submitted.".into(),
                );
            }
        };
        let fresh_btn = &fresh.nodes[fresh_idx];
        let Some(verb) = Self::pick_verb(&fresh_btn.verbs, BUTTON_VERBS) else {
            return Outcome::Blocked(
                "The submit button cannot be activated over accessibility.".into(),
            );
        };
        let label = truncate_chars(fresh_btn.primary_label(), 64);
        let before_errors = collect_errors(&fresh);
        // Single dispatch; never retry an uncertain submission.
        match backend.activate(&fresh_btn.object, verb).await {
            ActionEffect::Refused => {
                Outcome::Blocked(format!("Form submission refused for {label}."))
            }
            ActionEffect::Unknown => Outcome::Uncertain(
                "Form submission result is uncertain. Check the page before trying again.".into(),
            ),
            ActionEffect::Unchanged => {
                Outcome::Unchanged("Submitting the form caused no visible change.".into())
            }
            ActionEffect::Observed => match self.observe(backend).await {
                Ok(after) => {
                    let after_errors = collect_errors(&after);
                    if !after_errors.is_empty() && after_errors != before_errors {
                        Outcome::ValidationErrors(after_errors)
                    } else {
                        Outcome::Submitted(format!("Submitted via {label}."))
                    }
                }
                Err(_) => Outcome::Submitted(format!("Submitted via {label}.")),
            },
        }
    }

    async fn find_text(
        &mut self,
        backend: &mut impl Backend,
        snapshot: &Snapshot,
        query: &str,
        direction: Direction,
        fresh_query: bool,
    ) -> Outcome {
        let Some(tab_id) = snapshot.active_tab.clone() else {
            return Outcome::Failed(Failure::NoDocument);
        };
        let hits = snapshot.find_text(query);
        if hits.is_empty() {
            return Outcome::NotFound(format!("No match for {query} on this page."));
        }
        self.last_find = Some((tab_id.clone(), query.to_owned()));
        let mut rebound = false;
        let current_pos = if fresh_query {
            None
        } else if let Some(anchor) = self.anchors.get(&tab_id).cloned() {
            match anchor.reacquire(snapshot) {
                AnchorResolution::Found { index, rebound: r } => {
                    rebound = r;
                    Some(index)
                }
                AnchorResolution::Lost => {
                    self.clear_anchor(&tab_id);
                    return Outcome::AnchorLost {
                        previous: anchor.display_name,
                    };
                }
                AnchorResolution::Ambiguous(_) | AnchorResolution::TabChanged => {
                    self.clear_anchor(&tab_id);
                    None
                }
            }
        } else {
            None
        };
        let chosen = match (current_pos, direction) {
            (None, Direction::Next) => hits.first().copied(),
            (None, Direction::Previous) => hits.last().copied(),
            (Some(cur), Direction::Next) => hits.iter().copied().find(|&i| i > cur),
            (Some(cur), Direction::Previous) => hits.iter().rev().copied().find(|&i| i < cur),
        };
        let Some(index) = chosen else {
            return Outcome::Unchanged(match direction {
                Direction::Next => format!("No further match for {query}."),
                Direction::Previous => format!("No earlier match for {query}."),
            });
        };
        self.focus_index(backend, snapshot, index, rebound).await
    }

    async fn focus_index(
        &mut self,
        backend: &mut impl Backend,
        snapshot: &Snapshot,
        index: usize,
        rebound: bool,
    ) -> Outcome {
        let node = &snapshot.nodes[index];
        let _ = backend.focus(&node.object).await;
        if let Some(tab_id) = snapshot.active_tab.clone()
            && let Some(anchor) = snapshot.anchor_for(index)
        {
            self.set_anchor(tab_id, anchor);
        }
        Outcome::Focused {
            description: node.spoken_label(),
            rebound,
        }
    }
}

fn collect_errors(snapshot: &Snapshot) -> Vec<String> {
    let mut out = Vec::new();
    for node in &snapshot.nodes {
        for err in &node.errors {
            if !err.is_empty() && !out.contains(err) {
                out.push(err.clone());
            }
        }
        if matches!(node.kind, NodeKind::Alert) {
            let text = node.primary_label();
            if !text.is_empty() && !out.iter().any(|e| e == text) {
                out.push(text.to_owned());
            }
        }
    }
    out
}
