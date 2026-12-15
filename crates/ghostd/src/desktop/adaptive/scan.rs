//! Group-then-item scanning state machine over Ghost's existing numbered desktop
//! menus (ADR 0082, #241).
//!
//! Invariants:
//! - Choices belong to one [`ObservationId`]; retiring or activating consumes
//!   the active menu so stale numbers can never fire.
//! - Never requires a timed response: step-scanning waits indefinitely,
//!   auto-scanning can be paused at any time and pauses gently after idle cycles
//!   instead of timing out, and pending picks never auto-confirm or auto-cancel.
//! - Mistaken-selection recovery takes one `Back`: cancelling a pending item
//!   pick returns to that item, and `Back` inside a group returns to its group.
//! - On-screen text is bounded, redacted data and never a command.

use std::fmt;
use std::time::Duration;

use ghost_core::redact::redact_text;

use super::super::decision::ACTIVATE;
use super::super::{overlay, targets::Choice, windows, worker::ObservationId};
use super::input::{InputSource, SelectionCommand, SelectionEvent};
use super::prefs::{GroupingStrategy, ScanPreferences};

/// Upper bound on items retained in one adaptive choice set.
pub const MAX_CHOICES: usize = 200;
const MAX_LABEL_CHARS: usize = 64;
const MAX_ROLE_CHARS: usize = 32;

/// Whether the active menu selects AT-SPI controls or GNOME windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    Controls,
    Windows,
}

/// One bounded, redacted choice item drawn from an existing numbered menu.
#[derive(Clone, PartialEq, Eq)]
pub struct ChoiceItem {
    pub number: u64,
    pub label: String,
    pub role: String,
    /// True only when the control advertises an allowed activation verb from
    /// `decision::ACTIVATE`, or the window has a live activation target.
    pub activatable: bool,
    /// First allowed activation verb for controls (never arbitrary action 0).
    pub verb: Option<String>,
    /// Window handle when `MenuKind::Windows`.
    pub window_handle: Option<String>,
}

impl fmt::Debug for ChoiceItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChoiceItem")
            .field("number", &self.number)
            .field("role", &self.role)
            .field("activatable", &self.activatable)
            .finish()
    }
}

impl ChoiceItem {
    pub fn control(
        number: u64,
        label: impl Into<String>,
        role: impl Into<String>,
        verb: Option<String>,
    ) -> Self {
        let activatable = verb.as_deref().is_some_and(|v| ACTIVATE.contains(&v));
        Self {
            number,
            label: sanitize_text(&label.into(), MAX_LABEL_CHARS),
            role: sanitize_text(&role.into(), MAX_ROLE_CHARS),
            activatable,
            verb: if activatable { verb } else { None },
            window_handle: None,
        }
    }

    pub fn window(
        number: u64,
        label: impl Into<String>,
        handle: impl Into<String>,
        activatable: bool,
    ) -> Self {
        Self {
            number,
            label: sanitize_text(&label.into(), MAX_LABEL_CHARS),
            role: "window".into(),
            activatable,
            verb: None,
            window_handle: Some(handle.into()),
        }
    }
}

impl From<&Choice> for ChoiceItem {
    fn from(choice: &Choice) -> Self {
        let target = &choice.target;
        let raw_name = if target.name.trim().is_empty() {
            choice.labels.first().map_or("", String::as_str)
        } else {
            &target.name
        };
        let verb = ACTIVATE
            .into_iter()
            .find(|v| target.verbs.contains(*v))
            .map(str::to_owned);
        let activatable = target.visible && target.enabled && verb.is_some();
        Self {
            number: choice.number,
            label: sanitize_text(raw_name, MAX_LABEL_CHARS),
            role: sanitize_text(&target.role, MAX_ROLE_CHARS),
            activatable,
            verb: if activatable { verb } else { None },
            window_handle: None,
        }
    }
}

impl From<&overlay::Item> for ChoiceItem {
    fn from(item: &overlay::Item) -> Self {
        let verb = ACTIVATE
            .into_iter()
            .find(|v| item.verbs.iter().any(|candidate| candidate == v))
            .map(str::to_owned);
        let activatable = verb.is_some();
        Self {
            number: item.number,
            label: sanitize_text(&item.name, MAX_LABEL_CHARS),
            role: sanitize_text(&item.role, MAX_ROLE_CHARS),
            activatable,
            verb,
            window_handle: None,
        }
    }
}

/// A complete, observation-bound set of choices to scan or pick from.
#[derive(Clone, PartialEq, Eq)]
pub struct ChoiceSet {
    pub observation: ObservationId,
    pub kind: MenuKind,
    pub items: Vec<ChoiceItem>,
}

impl fmt::Debug for ChoiceSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChoiceSet")
            .field("observation", &self.observation)
            .field("kind", &self.kind)
            .field("count", &self.items.len())
            .finish()
    }
}

impl ChoiceSet {
    pub fn new(observation: ObservationId, kind: MenuKind, mut items: Vec<ChoiceItem>) -> Self {
        items.truncate(MAX_CHOICES);
        Self {
            observation,
            kind,
            items,
        }
    }

    pub fn from_controls(observation: ObservationId, choices: &[Choice]) -> Self {
        let items = choices
            .iter()
            .filter(|c| c.target.visible && c.target.enabled)
            .take(MAX_CHOICES)
            .map(ChoiceItem::from)
            .collect();
        Self {
            observation,
            kind: MenuKind::Controls,
            items,
        }
    }

    pub fn from_page(observation: ObservationId, page: &overlay::Page) -> Self {
        let items = page
            .items
            .iter()
            .take(MAX_CHOICES)
            .map(ChoiceItem::from)
            .collect();
        Self {
            observation,
            kind: MenuKind::Controls,
            items,
        }
    }

    pub fn from_windows(observation: ObservationId, menu: &windows::Menu) -> Self {
        let items = menu
            .places
            .iter()
            .take(MAX_CHOICES)
            .enumerate()
            .map(|(index, place)| {
                let raw = place
                    .app_id
                    .as_deref()
                    .and_then(|s| s.strip_suffix(".desktop"))
                    .and_then(|s| s.rsplit('.').next())
                    .unwrap_or("Window");
                let mut label = match raw {
                    "TextEditor" => "Text editor".to_string(),
                    "Nautilus" => "Files".to_string(),
                    other => other.to_string(),
                };
                if place.dialog {
                    label.push_str(", dialog");
                }
                if place.focused {
                    label.push_str(", current");
                }
                ChoiceItem::window(
                    index as u64 + 1,
                    label,
                    place.handle.clone(),
                    place.target.is_some(),
                )
            })
            .collect();
        Self {
            observation,
            kind: MenuKind::Windows,
            items,
        }
    }
}

/// One scannable group of choices.
#[derive(Clone, PartialEq, Eq)]
pub struct ScanGroup {
    pub index: usize,
    pub label: String,
    pub items: Vec<ChoiceItem>,
}

impl fmt::Debug for ScanGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScanGroup")
            .field("index", &self.index)
            .field("count", &self.items.len())
            .finish()
    }
}

/// Public snapshot of the scanner's current position for accessible feedback.
#[derive(Clone, PartialEq, Eq)]
pub enum ScanView {
    Idle,
    Group {
        group_index: usize,
        group_count: usize,
        group: ScanGroup,
        paused: bool,
    },
    Item {
        group_index: usize,
        group_count: usize,
        item_index: usize,
        item_count: usize,
        group: ScanGroup,
        item: ChoiceItem,
        paused: bool,
    },
    Confirming {
        group_index: usize,
        group_count: usize,
        item_index: usize,
        item_count: usize,
        group: ScanGroup,
        item: ChoiceItem,
    },
}

impl fmt::Debug for ScanView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Idle => f.write_str("ScanView::Idle"),
            Self::Group {
                group_index,
                group_count,
                paused,
                ..
            } => f
                .debug_struct("ScanView::Group")
                .field("group", &(group_index + 1))
                .field("of", group_count)
                .field("paused", paused)
                .finish(),
            Self::Item {
                group_index,
                item_index,
                item,
                paused,
                ..
            } => f
                .debug_struct("ScanView::Item")
                .field("group", &(group_index + 1))
                .field("item", &(item_index + 1))
                .field("number", &item.number)
                .field("paused", paused)
                .finish(),
            Self::Confirming { item, .. } => f
                .debug_struct("ScanView::Confirming")
                .field("number", &item.number)
                .finish(),
        }
    }
}

/// Result produced by the scanner for the coordinator to act on or announce.
#[derive(Clone, PartialEq, Eq)]
pub enum ScanEffect {
    /// Highlight moved or state updated; announce the new view.
    Updated(ScanView),
    /// User entered a group from group-level scanning.
    EnteredGroup(ScanView),
    /// User picked an item and entered non-timed confirmation so one `Back`
    /// can cancel a mistaken selection.
    PendingConfirmation(ScanView),
    /// One-step `Back` recovered from a mistaken group or item selection.
    Recovered(ScanView),
    /// Auto-scan paused gently after idle cycles; choices remain intact.
    AutoPaused(ScanView),
    /// User explicitly paused or resumed scanning.
    PauseChanged { paused: bool, view: ScanView },
    /// Confirmed activation bound to one observation. Consumes the active menu.
    Activate {
        observation: ObservationId,
        kind: MenuKind,
        item: ChoiceItem,
        source: InputSource,
    },
    /// User issued `Back` at the top of the menu; coordinator may go back to
    /// the previous page or window.
    GoBack,
    /// Immediate local stop: scanner retired and coordinator cancels work.
    Stopped { source: InputSource, at: Duration },
    /// A directly named number is not in the current observation.
    StaleTarget { number: u64 },
    /// Selected control has no allowed activation verb.
    NotActivatable { item: ChoiceItem },
    /// Command arrived when no choices were offered.
    NoChoices,
}

impl fmt::Debug for ScanEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Updated(v) => f.debug_tuple("Updated").field(v).finish(),
            Self::EnteredGroup(v) => f.debug_tuple("EnteredGroup").field(v).finish(),
            Self::PendingConfirmation(v) => f.debug_tuple("PendingConfirmation").field(v).finish(),
            Self::Recovered(v) => f.debug_tuple("Recovered").field(v).finish(),
            Self::AutoPaused(v) => f.debug_tuple("AutoPaused").field(v).finish(),
            Self::PauseChanged { paused, view } => f
                .debug_struct("PauseChanged")
                .field("paused", paused)
                .field("view", view)
                .finish(),
            Self::Activate {
                observation,
                kind,
                item,
                source,
            } => f
                .debug_struct("Activate")
                .field("observation", observation)
                .field("kind", kind)
                .field("number", &item.number)
                .field("source", source)
                .finish(),
            Self::GoBack => f.write_str("GoBack"),
            Self::Stopped { source, at } => f
                .debug_struct("Stopped")
                .field("source", source)
                .field("at", at)
                .finish(),
            Self::StaleTarget { number } => f
                .debug_struct("StaleTarget")
                .field("number", number)
                .finish(),
            Self::NotActivatable { item } => f
                .debug_struct("NotActivatable")
                .field("number", &item.number)
                .finish(),
            Self::NoChoices => f.write_str("NoChoices"),
        }
    }
}

#[derive(Clone, Debug)]
enum Phase {
    Idle,
    Groups {
        group_index: usize,
        paused: bool,
        auto_paused: bool,
        idle_cycles: u8,
        next_step_at: Option<Duration>,
    },
    Items {
        group_index: usize,
        item_index: usize,
        paused: bool,
        auto_paused: bool,
        idle_cycles: u8,
        next_step_at: Option<Duration>,
    },
    Confirming {
        group_index: usize,
        item_index: usize,
        item: ChoiceItem,
    },
}

/// Group-then-item scanning engine.
pub struct Scanner {
    prefs: ScanPreferences,
    observation: Option<ObservationId>,
    kind: MenuKind,
    groups: Vec<ScanGroup>,
    phase: Phase,
}

impl Scanner {
    pub fn new(prefs: ScanPreferences) -> Self {
        Self {
            prefs,
            observation: None,
            kind: MenuKind::Controls,
            groups: Vec::new(),
            phase: Phase::Idle,
        }
    }

    pub fn update_prefs(&mut self, prefs: ScanPreferences, now: Duration) {
        self.prefs = prefs;
        let pace = Duration::from_millis(self.prefs.pace_ms);
        match &mut self.phase {
            Phase::Groups {
                paused,
                next_step_at,
                ..
            }
            | Phase::Items {
                paused,
                next_step_at,
                ..
            } => {
                *next_step_at = if self.prefs.auto_advance && !*paused {
                    Some(now + pace)
                } else {
                    None
                };
            }
            Phase::Idle | Phase::Confirming { .. } => {}
        }
    }

    pub fn is_active(&self) -> bool {
        !matches!(self.phase, Phase::Idle)
    }

    pub fn observation(&self) -> Option<ObservationId> {
        self.observation
    }

    /// Next monotonic timestamp when auto-scan should step, or `None` when
    /// step-scanning, paused, confirming, or idle.
    pub fn next_step_at(&self) -> Option<Duration> {
        match self.phase {
            Phase::Groups {
                paused: false,
                next_step_at,
                ..
            }
            | Phase::Items {
                paused: false,
                next_step_at,
                ..
            } if self.prefs.auto_advance => next_step_at,
            _ => None,
        }
    }

    /// Offer a fresh choice set bound to `choices.observation`. Supersedes any
    /// previous menu. When choices span multiple groups, starts at group level;
    /// when all choices fit in one group, enters item level directly.
    pub fn offer(&mut self, choices: ChoiceSet, now: Duration) -> ScanView {
        if choices.items.is_empty() {
            self.retire();
            return ScanView::Idle;
        }
        self.observation = Some(choices.observation);
        self.kind = choices.kind;
        self.groups = build_groups(choices.items, self.prefs.group_size, self.prefs.grouping);
        let next_step_at = self
            .prefs
            .auto_advance
            .then(|| now + Duration::from_millis(self.prefs.pace_ms));
        self.phase = if self.groups.len() == 1 {
            Phase::Items {
                group_index: 0,
                item_index: 0,
                paused: false,
                auto_paused: false,
                idle_cycles: 0,
                next_step_at,
            }
        } else {
            Phase::Groups {
                group_index: 0,
                paused: false,
                auto_paused: false,
                idle_cycles: 0,
                next_step_at,
            }
        };
        self.view()
    }

    /// Clear active choices and pending state.
    pub fn retire(&mut self) {
        self.observation = None;
        self.groups.clear();
        self.phase = Phase::Idle;
    }

    pub fn view(&self) -> ScanView {
        match &self.phase {
            Phase::Idle => ScanView::Idle,
            Phase::Groups {
                group_index,
                paused,
                ..
            } => ScanView::Group {
                group_index: *group_index,
                group_count: self.groups.len(),
                group: self.groups[*group_index].clone(),
                paused: *paused,
            },
            Phase::Items {
                group_index,
                item_index,
                paused,
                ..
            } => {
                let group = &self.groups[*group_index];
                ScanView::Item {
                    group_index: *group_index,
                    group_count: self.groups.len(),
                    item_index: *item_index,
                    item_count: group.items.len(),
                    group: group.clone(),
                    item: group.items[*item_index].clone(),
                    paused: *paused,
                }
            }
            Phase::Confirming {
                group_index,
                item_index,
                item,
            } => {
                let group = &self.groups[*group_index];
                ScanView::Confirming {
                    group_index: *group_index,
                    group_count: self.groups.len(),
                    item_index: *item_index,
                    item_count: group.items.len(),
                    group: group.clone(),
                    item: item.clone(),
                }
            }
        }
    }

    /// Process one [`SelectionEvent`] from any adaptive input source.
    pub fn apply(&mut self, event: SelectionEvent) -> ScanEffect {
        if event.command == SelectionCommand::Stop {
            self.retire();
            return ScanEffect::Stopped {
                source: event.source,
                at: event.at,
            };
        }
        if matches!(self.phase, Phase::Idle) {
            return if event.command == SelectionCommand::Back {
                ScanEffect::GoBack
            } else {
                ScanEffect::NoChoices
            };
        }
        if let Some(target_number) = event.target_number
            && event.command == SelectionCommand::Pick
        {
            return self.pick_by_number(target_number, event.source);
        }
        let pace = Duration::from_millis(self.prefs.pace_ms);
        let schedule = |paused: bool| {
            if self.prefs.auto_advance && !paused {
                Some(event.at + pace)
            } else {
                None
            }
        };
        match event.command {
            SelectionCommand::Stop => unreachable!("handled above"),
            SelectionCommand::PauseScan => match &mut self.phase {
                Phase::Groups {
                    paused,
                    auto_paused,
                    next_step_at,
                    idle_cycles,
                    ..
                }
                | Phase::Items {
                    paused,
                    auto_paused,
                    next_step_at,
                    idle_cycles,
                    ..
                } => {
                    *paused = true;
                    *auto_paused = false;
                    *next_step_at = None;
                    *idle_cycles = 0;
                    ScanEffect::PauseChanged {
                        paused: true,
                        view: self.view(),
                    }
                }
                Phase::Confirming { .. } => ScanEffect::PauseChanged {
                    paused: true,
                    view: self.view(),
                },
                Phase::Idle => ScanEffect::NoChoices,
            },
            SelectionCommand::ResumeScan => match &mut self.phase {
                Phase::Groups {
                    paused,
                    auto_paused,
                    next_step_at,
                    idle_cycles,
                    ..
                }
                | Phase::Items {
                    paused,
                    auto_paused,
                    next_step_at,
                    idle_cycles,
                    ..
                } => {
                    *paused = false;
                    *auto_paused = false;
                    *idle_cycles = 0;
                    *next_step_at = if self.prefs.auto_advance {
                        Some(event.at + pace)
                    } else {
                        None
                    };
                    ScanEffect::PauseChanged {
                        paused: false,
                        view: self.view(),
                    }
                }
                Phase::Confirming { .. } => ScanEffect::Updated(self.view()),
                Phase::Idle => ScanEffect::NoChoices,
            },
            SelectionCommand::Next => match self.phase.clone() {
                Phase::Groups {
                    group_index,
                    paused,
                    auto_paused,
                    ..
                } => {
                    let keep_paused = paused && !auto_paused;
                    let next_group = (group_index + 1) % self.groups.len();
                    self.phase = Phase::Groups {
                        group_index: next_group,
                        paused: keep_paused,
                        auto_paused: false,
                        idle_cycles: 0,
                        next_step_at: schedule(keep_paused),
                    };
                    ScanEffect::Updated(self.view())
                }
                Phase::Items {
                    group_index,
                    item_index,
                    paused,
                    auto_paused,
                    ..
                } => {
                    let keep_paused = paused && !auto_paused;
                    let count = self.groups[group_index].items.len();
                    let next_item = (item_index + 1) % count;
                    self.phase = Phase::Items {
                        group_index,
                        item_index: next_item,
                        paused: keep_paused,
                        auto_paused: false,
                        idle_cycles: 0,
                        next_step_at: schedule(keep_paused),
                    };
                    ScanEffect::Updated(self.view())
                }
                Phase::Confirming {
                    group_index,
                    item_index,
                    ..
                } => {
                    let count = self.groups[group_index].items.len();
                    let next_item = (item_index + 1) % count;
                    self.phase = Phase::Items {
                        group_index,
                        item_index: next_item,
                        paused: false,
                        auto_paused: false,
                        idle_cycles: 0,
                        next_step_at: schedule(false),
                    };
                    ScanEffect::Recovered(self.view())
                }
                Phase::Idle => ScanEffect::NoChoices,
            },
            SelectionCommand::Back => match self.phase.clone() {
                Phase::Confirming {
                    group_index,
                    item_index,
                    ..
                } => {
                    // One-step recovery from a mistaken item pick. In step-scan
                    // it waits indefinitely; in auto-scan it grants a full pace
                    // interval before advancing so the operator is never rushed.
                    self.phase = Phase::Items {
                        group_index,
                        item_index,
                        paused: false,
                        auto_paused: false,
                        idle_cycles: 0,
                        next_step_at: schedule(false),
                    };
                    ScanEffect::Recovered(self.view())
                }
                Phase::Items {
                    group_index,
                    item_index,
                    ..
                } => {
                    if self.groups.len() > 1 {
                        // One-step recovery from entering the wrong group.
                        self.phase = Phase::Groups {
                            group_index,
                            paused: false,
                            auto_paused: false,
                            idle_cycles: 0,
                            next_step_at: schedule(false),
                        };
                        ScanEffect::Recovered(self.view())
                    } else if item_index > 0 {
                        self.phase = Phase::Items {
                            group_index,
                            item_index: item_index - 1,
                            paused: false,
                            auto_paused: false,
                            idle_cycles: 0,
                            next_step_at: schedule(false),
                        };
                        ScanEffect::Recovered(self.view())
                    } else {
                        ScanEffect::GoBack
                    }
                }
                Phase::Groups {
                    group_index,
                    paused,
                    auto_paused,
                    ..
                } => {
                    let keep_paused = paused && !auto_paused;
                    if group_index > 0 {
                        self.phase = Phase::Groups {
                            group_index: group_index - 1,
                            paused: keep_paused,
                            auto_paused: false,
                            idle_cycles: 0,
                            next_step_at: schedule(keep_paused),
                        };
                        ScanEffect::Recovered(self.view())
                    } else {
                        ScanEffect::GoBack
                    }
                }
                Phase::Idle => ScanEffect::GoBack,
            },
            SelectionCommand::Pick => match self.phase.clone() {
                Phase::Groups { group_index, .. } => {
                    self.phase = Phase::Items {
                        group_index,
                        item_index: 0,
                        paused: false,
                        auto_paused: false,
                        idle_cycles: 0,
                        next_step_at: schedule(false),
                    };
                    ScanEffect::EnteredGroup(self.view())
                }
                Phase::Items {
                    group_index,
                    item_index,
                    ..
                } => {
                    let item = self.groups[group_index].items[item_index].clone();
                    self.stage_or_activate(group_index, item_index, item, event.source)
                }
                Phase::Confirming { item, .. } => self.finalize_activation(item, event.source),
                Phase::Idle => ScanEffect::NoChoices,
            },
        }
    }

    /// Advance auto-scan highlight if `now` reached `next_step_at`.
    /// Never auto-picks, never times out, and never discards choices.
    pub fn tick(&mut self, now: Duration) -> Option<ScanEffect> {
        if !self.prefs.auto_advance {
            return None;
        }
        let pace = Duration::from_millis(self.prefs.pace_ms);
        let max_cycles = self.prefs.max_idle_cycles;
        match &mut self.phase {
            Phase::Groups {
                group_index,
                paused,
                auto_paused,
                idle_cycles,
                next_step_at,
            } if !*paused && next_step_at.is_some_and(|t| now >= t) => {
                let next = (*group_index + 1) % self.groups.len();
                *group_index = next;
                if next == 0 {
                    *idle_cycles = idle_cycles.saturating_add(1);
                    if max_cycles > 0 && *idle_cycles >= max_cycles {
                        *paused = true;
                        *auto_paused = true;
                        *next_step_at = None;
                        return Some(ScanEffect::AutoPaused(self.view()));
                    }
                }
                *next_step_at = Some(now + pace);
                Some(ScanEffect::Updated(self.view()))
            }
            Phase::Items {
                group_index,
                item_index,
                paused,
                auto_paused,
                idle_cycles,
                next_step_at,
            } if !*paused && next_step_at.is_some_and(|t| now >= t) => {
                let count = self.groups[*group_index].items.len();
                let next = (*item_index + 1) % count;
                *item_index = next;
                if next == 0 {
                    *idle_cycles = idle_cycles.saturating_add(1);
                    if max_cycles > 0 && *idle_cycles >= max_cycles {
                        *paused = true;
                        *auto_paused = true;
                        *next_step_at = None;
                        return Some(ScanEffect::AutoPaused(self.view()));
                    }
                }
                *next_step_at = Some(now + pace);
                Some(ScanEffect::Updated(self.view()))
            }
            _ => None,
        }
    }

    fn pick_by_number(&mut self, target_number: u64, source: InputSource) -> ScanEffect {
        if let Phase::Confirming { item, .. } = &self.phase
            && item.number == target_number
        {
            return self.finalize_activation(item.clone(), source);
        }
        let found = self.groups.iter().enumerate().find_map(|(gi, group)| {
            group
                .items
                .iter()
                .enumerate()
                .find(|(_, item)| item.number == target_number)
                .map(|(ii, item)| (gi, ii, item.clone()))
        });
        let Some((group_index, item_index, item)) = found else {
            return ScanEffect::StaleTarget {
                number: target_number,
            };
        };
        self.stage_or_activate(group_index, item_index, item, source)
    }

    fn stage_or_activate(
        &mut self,
        group_index: usize,
        item_index: usize,
        item: ChoiceItem,
        source: InputSource,
    ) -> ScanEffect {
        if !item.activatable {
            return ScanEffect::NotActivatable { item };
        }
        if self.prefs.confirm_item_pick {
            self.phase = Phase::Confirming {
                group_index,
                item_index,
                item,
            };
            ScanEffect::PendingConfirmation(self.view())
        } else {
            self.finalize_activation(item, source)
        }
    }

    fn finalize_activation(&mut self, item: ChoiceItem, source: InputSource) -> ScanEffect {
        let Some(observation) = self.observation else {
            return ScanEffect::NoChoices;
        };
        let kind = self.kind;
        self.retire();
        ScanEffect::Activate {
            observation,
            kind,
            item,
            source,
        }
    }
}

fn build_groups(
    items: Vec<ChoiceItem>,
    group_size: usize,
    strategy: GroupingStrategy,
) -> Vec<ScanGroup> {
    let size = group_size.clamp(2, 10);
    match strategy {
        GroupingStrategy::FixedSize => items
            .chunks(size)
            .enumerate()
            .map(|(index, chunk)| {
                let first = chunk.first().map_or(0, |i| i.number);
                let last = chunk.last().map_or(0, |i| i.number);
                let label = if first == last {
                    format!("Group {}, number {first}", index + 1)
                } else {
                    format!("Group {}, numbers {first} to {last}", index + 1)
                };
                ScanGroup {
                    index,
                    label,
                    items: chunk.to_vec(),
                }
            })
            .collect(),
        GroupingStrategy::ByRole => {
            let mut order: Vec<(&'static str, Vec<ChoiceItem>)> = Vec::new();
            for item in items {
                let bucket = role_bucket(&item.role);
                if let Some((_, list)) = order.iter_mut().find(|(name, _)| *name == bucket) {
                    list.push(item);
                } else {
                    order.push((bucket, vec![item]));
                }
            }
            let mut groups = Vec::new();
            for (bucket, bucket_items) in order {
                let parts = bucket_items.len().div_ceil(size);
                for (part, chunk) in bucket_items.chunks(size).enumerate() {
                    let index = groups.len();
                    let label = if parts == 1 {
                        format!("{bucket}, {} items", chunk.len())
                    } else {
                        format!("{bucket} part {}, {} items", part + 1, chunk.len())
                    };
                    groups.push(ScanGroup {
                        index,
                        label,
                        items: chunk.to_vec(),
                    });
                }
            }
            groups
        }
    }
}

fn role_bucket(role: &str) -> &'static str {
    match role.to_ascii_lowercase().as_str() {
        "button" | "push button" | "toggle button" => "Buttons",
        "link" | "hyperlink" => "Links",
        "entry" | "text" | "spin button" | "combo box" => "Inputs",
        "check box" | "radio button" | "switch" => "Toggles",
        "menu item" | "menu" | "tab" | "page tab" => "Menus",
        "window" | "dialog" => "Windows",
        _ => "Controls",
    }
}

/// Sanitize and redact application-provided text so control characters,
/// newlines, or vault secrets never cross into feedback output.
pub(crate) fn sanitize_text(raw: &str, max_chars: usize) -> String {
    let redacted = redact_text(raw);
    let mut out = String::new();
    let mut prev_space = true;
    for ch in redacted.chars() {
        if ch.is_control() || ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
        if out.chars().count() >= max_chars {
            break;
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        "unnamed".into()
    } else {
        trimmed.to_owned()
    }
}
