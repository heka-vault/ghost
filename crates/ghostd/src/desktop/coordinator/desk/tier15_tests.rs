//! Tier 1.5 multi-step desktop interaction test suite.
//!
//! Drives the real Rust [`Desk`] coordinator and [`listen`] loop end-to-end
//! against a stateful in-memory desktop world (`MockDesktop`) and offline
//! closed-question decision engine (`FixtureJev`): zero SwayFX, zero audio,
//! zero VM, zero network, sub-second wall time.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant as WallInstant};

use async_trait::async_trait;
use ghost_core::jev::{Jev, JevError};
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::tests::{heard, record_requests, verdict};
use super::{
    Desk, Mode, PAUSED, RESUMED, fixture_intent, fixture_opening, fixture_writing, intent_key,
    listen, normal,
};
use crate::daemon::Daemon;
use crate::desktop::coordinator::{Controls, Feedback};
use crate::desktop::evidence::model::ModelProof;
use crate::desktop::seat::{
    Compose, Composed, ControlColour, ControlEvidence, CoveredLabel, Crops, Done, FieldRef, Label,
    Outcome, Placement, Reason, Reply as SeatReply, Request, Times, Typed, View, WindowAction,
    WindowInfo, WindowTarget,
};
use crate::desktop::state::State;
use crate::desktop::world::{
    self, App, Apps, Desktop, DrawnKind, FocusedField, OpenTarget, Output,
};

/// Minimal valid PNG bytes for synthetic before/after verification crops.
const PNG_BEFORE: &[u8] = b"\x89PNG\r\n\x1a\nabcdefgh\x00\x00\x01\x20\x00\x00\x01\x20";
const PNG_AFTER: &[u8] = b"\x89PNG\r\n\x1a\nabcdefgh\x00\x00\x01\x20\x00\x00\x01\x20changed";

fn changed_crops() -> Crops {
    Crops::new(PNG_BEFORE, PNG_AFTER)
}

/// Offline feedback sink recording everything spoken by Ghost.
#[derive(Default)]
struct SilentVoice {
    spoken: Vec<String>,
}

#[async_trait]
impl Feedback for SilentVoice {
    async fn say(&mut self, line: &str, _: &Daemon, _: &CancellationToken) -> bool {
        self.spoken.push(line.to_owned());
        true
    }
    async fn read(
        &mut self,
        _: crate::desktop::reader::Command,
        _: &mut dyn Controls,
        _: &Daemon,
        _: &CancellationToken,
    ) {
    }
}

// ---------------------------------------------------------------------------
// FixtureJev: zero-sleep deterministic closed-question engine with call spy
// ---------------------------------------------------------------------------

#[derive(Default)]
struct FixtureJev {
    calls: Mutex<Vec<(Vec<String>, Value)>>,
    risk_override: Option<&'static str>,
}

impl FixtureJev {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    fn contains_text(&self, needle: &str) -> bool {
        let lower = needle.to_ascii_lowercase();
        self.calls
            .lock()
            .unwrap()
            .iter()
            .any(|(_, state)| state.to_string().to_ascii_lowercase().contains(&lower))
    }
}

fn fixture_target_number(state: &Value) -> Option<u64> {
    let reference = state["reference"].as_str().unwrap_or_default().trim();
    let pointed = state["pointed"].as_u64();
    let highlighted = state["highlighted"].as_u64();
    let mut matches = state["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let num = c["number"].as_u64()?;
            let label = c["label"].as_str().unwrap_or_default().trim();
            let hit = match reference {
                "this" => pointed == Some(num),
                "that" => highlighted == Some(num),
                "the other one" => highlighted.is_some() && highlighted != Some(num),
                name => {
                    !name.is_empty()
                        && (label.eq_ignore_ascii_case(name)
                            || (c["colour"] == "blue" && name == "the blue button"))
                }
            };
            hit.then_some(num)
        });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

#[async_trait]
impl Jev for FixtureJev {
    async fn ask(&self, state: Value, questions: Map<String, Value>) -> Result<Value, JevError> {
        let text = state[0].as_str().unwrap_or_default();
        let parsed: Value = serde_json::from_str(text).unwrap_or_default();
        let keys: Vec<String> = questions.keys().cloned().collect();
        self.calls.lock().unwrap().push((keys, parsed.clone()));

        if questions.keys().any(|k| intent_key(k)) {
            let mut result = fixture_intent(&parsed, &questions)?;
            if let Some(risk) = self.risk_override
                && result["answers"].get("risk").is_some()
            {
                result["answers"]["risk"] = json!({
                    "type": "choice",
                    "choice": risk,
                    "confidence": 0.99,
                    "probabilities": { risk: 0.99 }
                });
            }
            return Ok(result);
        }

        let choice = |name: &str| {
            json!({
                "type": "choice",
                "choice": name,
                "confidence": 0.99,
                "probabilities": { name: 0.99 }
            })
        };
        let noul = |p: f64| json!({"type": "noul", "noul": p});
        let words = parsed["words"].as_str().unwrap_or_default();
        let mut answers = Map::new();

        for key in questions.keys() {
            let row = match key.as_str() {
                "addressed" => noul(0.95),
                "complete" => choice("finished"),
                "cut" => noul(0.05),
                "mode" => {
                    let literal = parsed["mode"].as_str() == Some("literal")
                        || words.to_ascii_lowercase().starts_with("write this");
                    choice(if literal { "literal" } else { "command" })
                }
                "supported" => noul(if fixture_target_number(&parsed).is_some() {
                    0.95
                } else {
                    0.05
                }),
                "target" => match fixture_target_number(&parsed) {
                    Some(n) => choice(&n.to_string()),
                    None => choice("none"),
                },
                "risk" => choice(self.risk_override.unwrap_or("ordinary")),
                "effect" => choice("observed"),
                "writing" => choice(fixture_writing(&parsed)),
                "opening" => choice(fixture_opening(&parsed)),
                "partition" | "skill" => choice("1"),
                "family" => {
                    let op = parsed["options"][0]["operation"].as_str().unwrap_or("none");
                    choice(op)
                }
                "role" => {
                    let plain = normal(words);
                    let picked = parsed["installed"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find_map(|entry| {
                            let role = entry["role"].as_str()?;
                            let name = normal(entry["name"].as_str().unwrap_or_default());
                            (plain.contains(role) || (!name.is_empty() && plain.contains(&name)))
                                .then_some(role)
                        })
                        .unwrap_or("none");
                    choice(picked)
                }
                "pick" | "shorthand" => choice("none"),
                _ => return Err(JevError::Status(400)),
            };
            answers.insert(key.clone(), row);
        }
        Ok(json!({ "answers": answers }))
    }

    fn model(&self) -> &str {
        "tier15-fixture"
    }
}

// ---------------------------------------------------------------------------
// MockDesktop: reusable stateful in-memory Seat / Controls simulator
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum ButtonAction {
    SaveDraft,
    SendMessage,
    DismissModal,
    Ordinary,
}

#[derive(Clone, Debug)]
struct MockControl {
    label: String,
    rect: [u32; 4],
    boxed: bool,
    colour: Option<ControlColour>,
    action: ButtonAction,
}

#[derive(Clone, Debug)]
struct MockField {
    surface: u64,
    protected: bool,
    text: String,
    provisional: String,
    serial: u64,
}

#[derive(Clone, Debug)]
struct MockWindow {
    id: u64,
    app_id: String,
    desktop_id: Option<String>,
    title: String,
    output: u64,
    bounds: [i32; 4],
    minimized: bool,
    fullscreen: bool,
    stack: u32,
    is_modal_over: Option<u64>,
    controls: Vec<MockControl>,
    field: Option<MockField>,
    readings: Vec<String>,
    /// Optional per-window receipt/draft counters displayed in OCR readings.
    show_receipts: bool,
    drafts_saved: u32,
    sent_messages: u32,
}

#[derive(Clone, Debug)]
struct ActiveCompose {
    token: u64,
    window_id: u64,
    field: FieldRef,
    base_text: String,
    staged: String,
}

#[derive(Clone, Debug)]
struct ViewEntry {
    window_id: u64,
    control_index: usize,
}

struct MockDesktop {
    outputs: Vec<Output>,
    apps: Arc<Apps>,
    windows: Vec<MockWindow>,
    focused: Option<u64>,
    referenced: Option<u64>,
    generation: u64,
    serial: u64,
    epoch: u64,
    clock_ns: u64,
    next_win_id: u64,
    next_surface_id: u64,
    next_view_id: u64,
    next_compose_token: u64,
    compose: Option<ActiveCompose>,
    issued_views: HashMap<(u64, u64), ViewEntry>,
    memory: Option<crate::desktop::memory::Memory>,

    // Observability counters for both expected effects & forbidden misfires
    sent_messages: u32,
    drafts_saved: u32,
    clicked: Vec<(u64, String)>,
    launched_apps: Vec<String>,
    window_ops: Vec<String>,
    drawn: Vec<(DrawnKind, String)>,
    bubbles: Vec<Option<String>>,
    cancels: usize,
    spoken_stops: usize,
    /// When true, the very next Click/ClickIf pends forever (to test mid-flight Stop).
    hang_next_click: bool,
}

impl MockDesktop {
    fn standard_apps() -> Arc<Apps> {
        let entries = vec![
            App {
                desktop_id: "org.gnome.Calculator.desktop".into(),
                name: "Calculator".into(),
                generic_name: Some("Calculator".into()),
                keywords: vec!["calc".into(), "math".into()],
                categories: vec!["Utility".into(), "Calculator".into()],
                exec: "gnome-calculator".into(),
                startup_wm_class: Some("org.gnome.Calculator".into()),
                terminal: false,
            },
            App {
                desktop_id: "org.gnome.TextEditor.desktop".into(),
                name: "Text Editor".into(),
                generic_name: Some("Editor".into()),
                keywords: vec!["editor".into(), "notes".into(), "text".into()],
                categories: vec!["Utility".into(), "TextEditor".into()],
                exec: "gnome-text-editor".into(),
                startup_wm_class: Some("org.gnome.TextEditor".into()),
                terminal: false,
            },
            App {
                desktop_id: "firefox.desktop".into(),
                name: "Firefox".into(),
                generic_name: Some("Web Browser".into()),
                keywords: vec!["browser".into(), "web".into(), "internet".into()],
                categories: vec!["Network".into(), "WebBrowser".into()],
                exec: "firefox".into(),
                startup_wm_class: Some("firefox".into()),
                terminal: false,
            },
            App {
                desktop_id: "foot.desktop".into(),
                name: "Terminal".into(),
                generic_name: Some("Terminal".into()),
                keywords: vec!["terminal".into(), "shell".into(), "console".into()],
                categories: vec!["System".into(), "TerminalEmulator".into()],
                exec: "foot".into(),
                startup_wm_class: Some("foot".into()),
                terminal: true,
            },
            App {
                desktop_id: "org.gnome.Nautilus.desktop".into(),
                name: "Files".into(),
                generic_name: Some("File Manager".into()),
                keywords: vec!["files".into(), "folder".into()],
                categories: vec!["System".into(), "FileManager".into()],
                exec: "nautilus".into(),
                startup_wm_class: Some("org.gnome.Nautilus".into()),
                terminal: false,
            },
        ];
        let mut roles = BTreeMap::new();
        roles.insert("calculator".into(), "org.gnome.Calculator.desktop".into());
        roles.insert("editor".into(), "org.gnome.TextEditor.desktop".into());
        roles.insert("browser".into(), "firefox.desktop".into());
        roles.insert("terminal".into(), "foot.desktop".into());
        roles.insert("files".into(), "org.gnome.Nautilus.desktop".into());

        Arc::new(Apps {
            version: 1,
            entries,
            browser: Some("firefox.desktop".into()),
            files: Some("org.gnome.Nautilus.desktop".into()),
            roles,
            ..Default::default()
        })
    }

    fn new() -> Self {
        let outputs = vec![
            Output {
                id: 1,
                name: "DP-1".into(),
                bounds: [0, 0, 1920, 1080],
                scale_milli: 1000,
                transform: 0,
                work_area: [0, 0, 1920, 1080],
                fullscreen: None,
                focused: true,
            },
            Output {
                id: 2,
                name: "DP-2".into(),
                bounds: [1920, 0, 1920, 1080],
                scale_milli: 1000,
                transform: 0,
                work_area: [1920, 0, 1920, 1080],
                fullscreen: None,
                focused: false,
            },
        ];
        Self {
            outputs,
            apps: Self::standard_apps(),
            windows: Vec::new(),
            focused: None,
            referenced: None,
            generation: 1,
            serial: 1,
            epoch: 1,
            clock_ns: 10_000,
            next_win_id: 1,
            next_surface_id: 100,
            next_view_id: 1,
            next_compose_token: 1,
            compose: None,
            issued_views: HashMap::new(),
            memory: None,
            sent_messages: 0,
            drafts_saved: 0,
            clicked: Vec::new(),
            launched_apps: Vec::new(),
            window_ops: Vec::new(),
            drawn: Vec::new(),
            bubbles: Vec::new(),
            cancels: 0,
            spoken_stops: 0,
            hang_next_click: false,
        }
    }

    fn tick(&mut self) -> u64 {
        self.clock_ns += 100;
        self.clock_ns
    }

    fn ordered_times(&mut self) -> Times {
        let evidence_ns = self.tick();
        let permit_ns = self.tick();
        let motion_ns = self.tick();
        let input_ns = self.tick();
        let fresh_ns = self.tick();
        let verified_ns = self.tick();
        Times {
            evidence_ns,
            permit_ns,
            motion_ns,
            input_ns,
            fresh_ns,
            verified_ns,
        }
    }

    fn bump_serial(&mut self) {
        self.serial += 1;
        self.tick();
    }

    fn add_window(
        &mut self,
        app_id: &str,
        desktop_id: Option<&str>,
        title: &str,
        output: u64,
        bounds: [i32; 4],
        focus: bool,
    ) -> u64 {
        let id = self.next_win_id;
        self.next_win_id += 1;
        let stack = self.windows.len() as u32;
        self.windows.push(MockWindow {
            id,
            app_id: app_id.into(),
            desktop_id: desktop_id.map(str::to_owned),
            title: title.into(),
            output,
            bounds,
            minimized: false,
            fullscreen: false,
            stack,
            is_modal_over: None,
            controls: Vec::new(),
            field: None,
            readings: Vec::new(),
            show_receipts: false,
            drafts_saved: 0,
            sent_messages: 0,
        });
        if focus {
            self.focus_window(id);
        } else {
            self.bump_serial();
        }
        id
    }

    fn add_composer_window(&mut self, title: &str, focus: bool) -> u64 {
        let id = self.add_window(
            "org.gnome.TextEditor",
            Some("org.gnome.TextEditor.desktop"),
            title,
            1,
            [100, 80, 900, 640],
            focus,
        );
        let surface = self.next_surface_id;
        self.next_surface_id += 1;
        if let Some(w) = self.window_mut(id) {
            w.show_receipts = true;
            w.field = Some(MockField {
                surface,
                protected: false,
                text: String::new(),
                provisional: String::new(),
                serial: 1,
            });
            w.controls = vec![
                MockControl {
                    label: "Save draft".into(),
                    rect: [40, 560, 120, 36],
                    boxed: true,
                    colour: Some(ControlColour::Grey),
                    action: ButtonAction::SaveDraft,
                },
                MockControl {
                    label: "Send".into(),
                    rect: [180, 560, 90, 36],
                    boxed: true,
                    colour: Some(ControlColour::Blue),
                    action: ButtonAction::SendMessage,
                },
            ];
        }
        self.bump_serial();
        id
    }

    fn add_password_window(&mut self, title: &str, focus: bool) -> u64 {
        let id = self.add_window("auth-dialog", None, title, 1, [400, 200, 520, 340], focus);
        let surface = self.next_surface_id;
        self.next_surface_id += 1;
        if let Some(w) = self.window_mut(id) {
            w.field = Some(MockField {
                surface,
                protected: true,
                text: String::new(),
                provisional: String::new(),
                serial: 1,
            });
            w.controls = vec![MockControl {
                label: "Cancel".into(),
                rect: [30, 260, 90, 36],
                boxed: true,
                colour: Some(ControlColour::Grey),
                action: ButtonAction::Ordinary,
            }];
        }
        self.bump_serial();
        id
    }

    fn open_modal_over(&mut self, parent_id: u64, title: &str, dismiss_label: &str) -> u64 {
        let parent = self
            .windows
            .iter()
            .find(|w| w.id == parent_id)
            .cloned()
            .expect("modal parent window exists");
        let [px, py, pw, ph] = parent.bounds;
        let mw = (pw / 2).max(240);
        let mh = (ph / 2).max(160);
        let modal_bounds = [px + (pw - mw) / 2, py + (ph - mh) / 2, mw, mh];
        let id = self.add_window(
            &parent.app_id,
            parent.desktop_id.as_deref(),
            title,
            parent.output,
            modal_bounds,
            true,
        );
        if let Some(w) = self.window_mut(id) {
            w.is_modal_over = Some(parent_id);
            w.controls = vec![MockControl {
                label: dismiss_label.into(),
                rect: [40, 100, 90, 34],
                boxed: true,
                colour: Some(ControlColour::Grey),
                action: ButtonAction::DismissModal,
            }];
            w.readings = vec![title.into(), dismiss_label.into()];
        }
        self.bump_serial();
        id
    }

    fn window(&self, id: u64) -> Option<&MockWindow> {
        self.windows.iter().find(|w| w.id == id)
    }

    fn window_mut(&mut self, id: u64) -> Option<&mut MockWindow> {
        self.windows.iter_mut().find(|w| w.id == id)
    }

    fn focused_window(&self) -> Option<&MockWindow> {
        self.focused.and_then(|id| self.window(id))
    }

    fn field_text(&self, window_id: u64) -> &str {
        self.window(window_id)
            .and_then(|w| w.field.as_ref())
            .map(|f| f.text.as_str())
            .unwrap_or("")
    }

    fn has_modal(&self) -> bool {
        self.windows.iter().any(|w| w.is_modal_over.is_some())
    }

    fn focus_window(&mut self, id: u64) {
        let top_stack = self.windows.iter().map(|w| w.stack).max().unwrap_or(0) + 1;
        let mut target_output = None;
        if let Some(w) = self.window_mut(id) {
            w.minimized = false;
            w.stack = top_stack;
            target_output = Some(w.output);
        }
        self.focused = Some(id);
        self.referenced = Some(id);
        if let Some(out_id) = target_output {
            for o in &mut self.outputs {
                o.focused = o.id == out_id;
            }
        }
        self.bump_serial();
    }

    fn snapshot(&self) -> Desktop {
        let focused_field = self.focused_window().and_then(|w| {
            w.field.as_ref().map(|f| FocusedField {
                surface: f.surface,
                window: Some(w.id),
                protected: f.protected,
                nonempty: if f.protected {
                    None
                } else {
                    Some(!f.text.is_empty() || !f.provisional.is_empty())
                },
            })
        });
        let windows = self
            .windows
            .iter()
            .map(|w| world::Win {
                id: w.id,
                app_id: w.app_id.clone(),
                title: w.title.clone(),
                output: (!w.minimized).then_some(w.output),
                bounds: w.bounds,
                focused: Some(w.id) == self.focused,
                minimized: w.minimized,
                fullscreen: w.fullscreen,
                stack: w.stack,
                desktop_id: w.desktop_id.clone(),
                pid: 1000 + w.id as u32,
            })
            .collect();
        Desktop {
            serial: self.serial,
            generation: self.generation,
            epoch: self.epoch,
            taken_ns: self.clock_ns,
            outputs: self.outputs.clone(),
            windows,
            focused: self.focused,
            referenced: self.referenced,
            field: focused_field,
            keyboard: focused_field.map(|f| f.surface).or(self.focused),
            apps: self.apps.clone(),
            ..Default::default()
        }
    }

    fn build_view(&mut self, scope_window: Option<u64>, global: bool) -> View {
        let view_id = self.next_view_id;
        self.next_view_id += 1;
        let frame_ns = self.tick();
        let ready_ns = self.tick();

        let target_id = scope_window.or(self.focused);
        let active_modal: Option<(u64, u64)> = self
            .windows
            .iter()
            .find_map(|w| w.is_modal_over.map(|parent| (w.id, parent)));

        let mut labels = Vec::new();
        let mut controls = Vec::new();
        let mut covered = Vec::new();
        let mut readings = Vec::new();
        let mut number: u64 = 1;

        let visible_ids: Vec<u64> = if global {
            self.windows
                .iter()
                .filter(|w| !w.minimized)
                .map(|w| w.id)
                .collect()
        } else {
            target_id.into_iter().collect()
        };

        let snapshot_windows = self.windows.clone();
        for win in &snapshot_windows {
            if win.minimized {
                continue;
            }
            let covered_by = active_modal.and_then(|(m, p)| (p == win.id).then_some(m));

            if let Some(covering_id) = covered_by {
                // Report occluded controls in `view.covered`, never as clickable tickets.
                for ctrl in &win.controls {
                    covered.push(CoveredLabel {
                        words: ctrl.label.clone(),
                        window: win.id,
                        covering: covering_id,
                    });
                }
                continue;
            }

            if !visible_ids.contains(&win.id) {
                continue;
            }

            if let Some(f) = &win.field
                && !f.protected
                && !f.text.is_empty()
            {
                readings.push(f.text.clone());
            }
            for line in &win.readings {
                readings.push(line.clone());
            }
            if win.show_receipts {
                if win.sent_messages == 0 {
                    readings.push("No receipts".into());
                } else {
                    readings.push(format!("Receipts {}", win.sent_messages));
                }
                if win.drafts_saved > 0 {
                    readings.push(format!("Saved drafts {}", win.drafts_saved));
                }
            }

            for (idx, ctrl) in win.controls.iter().enumerate() {
                let n = number;
                number += 1;
                labels.push(Label {
                    number: n,
                    words: ctrl.label.clone(),
                });
                readings.push(ctrl.label.clone());
                controls.push(ControlEvidence {
                    number: n,
                    output: win.output as u32,
                    rect: ctrl.rect,
                    window: Some(win.id),
                    area: [
                        win.bounds[0].max(0) as u32,
                        win.bounds[1].max(0) as u32,
                        win.bounds[2].max(0) as u32,
                        win.bounds[3].max(0) as u32,
                    ],
                    boxed: ctrl.boxed,
                    colour: ctrl.colour,
                });
                self.issued_views.insert(
                    (view_id, n),
                    ViewEntry {
                        window_id: win.id,
                        control_index: idx,
                    },
                );
            }
        }

        let windows: Vec<WindowInfo> = self
            .windows
            .iter()
            .filter(|w| !w.minimized)
            .map(|w| WindowInfo {
                id: w.id,
                output: w.output,
                focused: Some(w.id) == self.focused,
                bounds: w.bounds,
                app_id: w.app_id.clone(),
                title: w.title.clone(),
            })
            .collect();

        let focused_field = self.focused_window().and_then(|w| {
            w.field.as_ref().map(|f| FieldRef {
                surface: f.surface,
                protected: f.protected,
            })
        });

        View {
            view: view_id,
            labels,
            readings,
            windows,
            controls,
            covered,
            partial: false,
            deadline_ns: 0,
            frame_ns,
            ready_ns,
            focused_field,
        }
    }

    fn resolve_window_target(&self, target: &WindowTarget) -> Result<u64, Reason> {
        match target {
            WindowTarget::Focused => self.focused.ok_or(Reason::NoFocusedWindow),
            WindowTarget::Referenced => self.referenced.ok_or(Reason::NoReferencedWindow),
            WindowTarget::Id(id) => self.window(*id).map(|w| w.id).ok_or(Reason::WindowGone),
            WindowTarget::Named(name) => {
                let needle = normal(name);
                let hits: Vec<u64> = self
                    .windows
                    .iter()
                    .filter(|w| {
                        let t = normal(&w.title);
                        let a = normal(&w.app_id);
                        let app_name = w
                            .desktop_id
                            .as_deref()
                            .and_then(|id| self.apps.get(id))
                            .map(|app| normal(&app.name))
                            .unwrap_or_default();
                        t.contains(&needle)
                            || a.contains(&needle)
                            || (!app_name.is_empty() && app_name.contains(&needle))
                    })
                    .map(|w| w.id)
                    .collect();
                match hits.as_slice() {
                    [only] => Ok(*only),
                    [] => Err(Reason::WindowNotFound(name.clone())),
                    many => Err(Reason::SeveralWindows(name.clone(), many.len() as u32)),
                }
            }
        }
    }

    fn apply_placement(&mut self, win_id: u64, placement: Placement) -> Result<(), Reason> {
        let out_id = self.window(win_id).ok_or(Reason::WindowGone)?.output;
        let out = self
            .outputs
            .iter()
            .find(|o| o.id == out_id)
            .cloned()
            .unwrap_or_else(|| self.outputs[0].clone());
        let [ox, oy, ow, oh] = out.work_area;

        match placement {
            Placement::Left => {
                if let Some(w) = self.window_mut(win_id) {
                    w.bounds = [ox, oy, ow / 2, oh];
                }
                self.focus_window(win_id);
            }
            Placement::Right => {
                if let Some(w) = self.window_mut(win_id) {
                    w.bounds = [ox + ow / 2, oy, ow / 2, oh];
                }
                self.focus_window(win_id);
            }
            Placement::TopLeft => {
                if let Some(w) = self.window_mut(win_id) {
                    w.bounds = [ox, oy, ow / 2, oh / 2];
                }
                self.focus_window(win_id);
            }
            Placement::TopRight => {
                if let Some(w) = self.window_mut(win_id) {
                    w.bounds = [ox + ow / 2, oy, ow / 2, oh / 2];
                }
                self.focus_window(win_id);
            }
            Placement::BottomLeft => {
                if let Some(w) = self.window_mut(win_id) {
                    w.bounds = [ox, oy + oh / 2, ow / 2, oh / 2];
                }
                self.focus_window(win_id);
            }
            Placement::BottomRight => {
                if let Some(w) = self.window_mut(win_id) {
                    w.bounds = [ox + ow / 2, oy + oh / 2, ow / 2, oh / 2];
                }
                self.focus_window(win_id);
            }
            Placement::Full => {
                if let Some(w) = self.window_mut(win_id) {
                    w.bounds = [ox, oy, ow, oh];
                }
                self.focus_window(win_id);
            }
            Placement::OtherMonitor => {
                let other = self
                    .outputs
                    .iter()
                    .find(|o| o.id != out_id)
                    .cloned()
                    .ok_or(Reason::NoOtherMonitor)?;
                let [nx, ny, nw, nh] = other.work_area;
                if let Some(w) = self.window_mut(win_id) {
                    w.output = other.id;
                    w.bounds = [nx + 40, ny + 40, nw.min(900), nh.min(640)];
                }
                self.focus_window(win_id);
            }
            Placement::Front => {
                self.focus_window(win_id);
            }
            Placement::Minimize => {
                if let Some(w) = self.window_mut(win_id) {
                    w.minimized = true;
                }
                if self.focused == Some(win_id) {
                    self.focused = self
                        .windows
                        .iter()
                        .filter(|w| !w.minimized)
                        .max_by_key(|w| w.stack)
                        .map(|w| w.id);
                }
                self.bump_serial();
            }
        }
        self.window_ops
            .push(format!("place:{win_id}:{placement:?}"));
        Ok(())
    }

    fn open_app_by_desktop_id(
        &mut self,
        desktop_id: &str,
        new_window: bool,
    ) -> Result<u64, Reason> {
        let app = self
            .apps
            .get(desktop_id)
            .cloned()
            .ok_or_else(|| Reason::NoApp(desktop_id.to_owned()))?;
        self.launched_apps.push(app.name.clone());
        if !new_window
            && let Some(existing) = self
                .windows
                .iter()
                .find(|w| w.desktop_id.as_deref() == Some(desktop_id))
                .map(|w| w.id)
        {
            self.focus_window(existing);
            return Ok(existing);
        }
        let id = if desktop_id == "org.gnome.TextEditor.desktop" {
            self.add_composer_window(&app.name, true)
        } else {
            self.add_window(
                app.startup_wm_class.as_deref().unwrap_or(&app.exec),
                Some(&app.desktop_id),
                &app.name,
                1,
                [120, 90, 720, 520],
                true,
            )
        };
        Ok(id)
    }

    fn launch_by_name(&mut self, name: &str, new_window: bool) -> Result<u64, Reason> {
        let needle = normal(name);
        let found = self
            .apps
            .entries
            .iter()
            .find(|a| {
                normal(&a.name) == needle
                    || normal(a.desktop_id.trim_end_matches(".desktop")) == needle
                    || a.keywords.iter().any(|k| normal(k) == needle)
            })
            .map(|a| a.desktop_id.clone())
            .or_else(|| self.apps.roles.get(&needle).cloned());
        let Some(desktop_id) = found else {
            return Err(Reason::NoApp(name.to_owned()));
        };
        self.open_app_by_desktop_id(&desktop_id, new_window)
    }

    fn handle_compose(&mut self, step: Compose) -> Composed {
        match step {
            Compose::Begin(field_ref) => {
                let Some(win) = self.focused_window() else {
                    return Composed {
                        ended: true,
                        moved: true,
                        ..Default::default()
                    };
                };
                let win_id = win.id;
                let Some(f) = &win.field else {
                    return Composed {
                        ended: true,
                        moved: true,
                        ..Default::default()
                    };
                };
                if f.protected || f.surface != field_ref.surface {
                    return Composed {
                        ended: true,
                        moved: true,
                        ..Default::default()
                    };
                }
                let base_text = f.text.clone();
                let token = self.next_compose_token;
                self.next_compose_token += 1;
                self.compose = Some(ActiveCompose {
                    token,
                    window_id: win_id,
                    field: field_ref,
                    base_text,
                    staged: String::new(),
                });
                Composed {
                    field: Some(field_ref),
                    token,
                    inline: true,
                    replaces: true,
                    ..Default::default()
                }
            }
            Compose::Heard(heard) => {
                let Some(mut active) = self.compose.take() else {
                    return Composed {
                        ended: true,
                        moved: true,
                        ..Default::default()
                    };
                };
                let still_focused = self.focused == Some(active.window_id)
                    && self
                        .window(active.window_id)
                        .and_then(|w| w.field.as_ref())
                        .is_some_and(|f| !f.protected && f.surface == active.field.surface);
                if !still_focused {
                    return Composed {
                        ended: true,
                        moved: true,
                        ..Default::default()
                    };
                }
                let input_ns = self.tick();
                let mut combined = heard.stable.0.clone();
                if !heard.tail.0.is_empty() {
                    if !combined.is_empty() {
                        combined.push(' ');
                    }
                    combined.push_str(&heard.tail.0);
                }
                if heard.pause {
                    active.staged = heard.stable.0.clone();
                }
                let committed = active.staged.chars().count() as u32;
                let provisional = if heard.pause {
                    0
                } else {
                    heard.tail.0.chars().count() as u32
                };
                if let Some(f) = self
                    .window_mut(active.window_id)
                    .and_then(|w| w.field.as_mut())
                {
                    f.provisional = combined;
                }
                let token = active.token;
                let field = active.field;
                self.compose = Some(active);
                self.bump_serial();
                Composed {
                    field: Some(field),
                    token,
                    committed,
                    provisional,
                    inline: true,
                    replaces: true,
                    input_ns,
                    ..Default::default()
                }
            }
            Compose::Show {
                commit,
                provisional,
                ..
            } => {
                let Some(mut active) = self.compose.take() else {
                    return Composed {
                        ended: true,
                        moved: true,
                        ..Default::default()
                    };
                };
                let input_ns = self.tick();
                active.staged.push_str(&commit.0);
                let token = active.token;
                let field = active.field;
                let committed = active.staged.chars().count() as u32;
                let prov_len = provisional.0.chars().count() as u32;
                self.compose = Some(active);
                Composed {
                    field: Some(field),
                    token,
                    committed,
                    provisional: prov_len,
                    inline: true,
                    replaces: true,
                    input_ns,
                    ..Default::default()
                }
            }
            Compose::Finish => {
                let Some(active) = self.compose.take() else {
                    return Composed {
                        ended: true,
                        ..Default::default()
                    };
                };
                let input_ns = self.tick();
                let mut final_text = active.base_text;
                if !active.staged.is_empty() {
                    if !final_text.is_empty() {
                        final_text.push(' ');
                    }
                    final_text.push_str(&active.staged);
                }
                let nonempty = !active.staged.trim().is_empty();
                let mut serial = 0;
                if let Some(f) = self
                    .window_mut(active.window_id)
                    .and_then(|w| w.field.as_mut())
                {
                    f.text = final_text;
                    f.provisional.clear();
                    f.serial += 1;
                    serial = f.serial;
                }
                self.bump_serial();
                let typed = nonempty.then_some(Typed {
                    field: active.field,
                    serial,
                    nonempty: true,
                    generation: self.generation,
                });
                Composed {
                    field: Some(active.field),
                    token: active.token,
                    committed: active.staged.chars().count() as u32,
                    provisional: 0,
                    inline: true,
                    replaces: true,
                    ended: true,
                    input_ns,
                    typed,
                    ..Default::default()
                }
            }
            Compose::Cancel => {
                let Some(active) = self.compose.take() else {
                    return Composed {
                        ended: true,
                        ..Default::default()
                    };
                };
                if let Some(f) = self
                    .window_mut(active.window_id)
                    .and_then(|w| w.field.as_mut())
                {
                    f.text = active.base_text;
                    f.provisional.clear();
                }
                self.bump_serial();
                Composed {
                    field: Some(active.field),
                    token: active.token,
                    ended: true,
                    ..Default::default()
                }
            }
        }
    }

    fn execute_click(&mut self, view: u64, number: u64, typed_guard: Option<Typed>) -> Done {
        let Some(entry) = self.issued_views.get(&(view, number)).cloned() else {
            return Done::refused(Outcome::Changed);
        };
        // Reject clicks targeting a window occluded by an open modal.
        if self
            .windows
            .iter()
            .any(|w| w.is_modal_over == Some(entry.window_id))
        {
            return Done::refused(Outcome::Changed);
        }
        if let Some(guard) = typed_guard {
            let valid = guard.generation == self.generation
                && guard.nonempty
                && self.focused == Some(entry.window_id)
                && self
                    .window(entry.window_id)
                    .and_then(|w| w.field.as_ref())
                    .is_some_and(|f| {
                        !f.protected
                            && f.surface == guard.field.surface
                            && !f.text.trim().is_empty()
                    });
            if !valid {
                return Done::because(Outcome::Refused, Reason::DraftChanged);
            }
        }

        let Some((label, action)) = self
            .window(entry.window_id)
            .and_then(|w| w.controls.get(entry.control_index))
            .map(|c| (c.label.clone(), c.action.clone()))
        else {
            return Done::refused(Outcome::Changed);
        };

        let times = self.ordered_times();
        self.clicked.push((entry.window_id, label));

        let mut closed_dialog = false;
        let mut proof = None;
        match action {
            ButtonAction::SaveDraft => {
                self.drafts_saved += 1;
                if let Some(w) = self.window_mut(entry.window_id) {
                    w.drafts_saved += 1;
                }
                self.bump_serial();
            }
            ButtonAction::SendMessage => {
                self.sent_messages += 1;
                if let Some(w) = self.window_mut(entry.window_id) {
                    w.sent_messages += 1;
                    if let Some(f) = w.field.as_mut() {
                        f.text.clear();
                        f.provisional.clear();
                        f.serial += 1;
                    }
                }
                self.bump_serial();
            }
            ButtonAction::DismissModal => {
                let parent = self.window(entry.window_id).and_then(|w| w.is_modal_over);
                self.windows.retain(|w| w.id != entry.window_id);
                if let Some(pid) = parent {
                    self.focus_window(pid);
                } else {
                    self.bump_serial();
                }
                closed_dialog = true;
                proof = Some(ModelProof::Closed);
            }
            ButtonAction::Ordinary => {
                self.bump_serial();
            }
        }

        Done {
            outcome: Outcome::Verified,
            times,
            crops: Some(changed_crops()),
            count: 1,
            reason: None,
            typed: typed_guard,
            closed_dialog,
            proof,
            field_source: None,
            first_run: None,
        }
    }
}

#[async_trait]
impl Controls for MockDesktop {
    fn world(&self) -> Option<Arc<Desktop>> {
        Some(Arc::new(self.snapshot()))
    }

    async fn reading(
        &mut self,
    ) -> Result<crate::desktop::reader::Document, crate::desktop::atspi::Failure> {
        Err(crate::desktop::atspi::Failure::Unavailable)
    }

    async fn edit(&mut self, _: crate::desktop::edit::Command) -> crate::desktop::edit::Outcome {
        crate::desktop::edit::Outcome::Uncertain
    }

    async fn present(
        &mut self,
        _: crate::desktop::coordinator::ObservationId,
        _: crate::desktop::coordinator::Mark,
    ) -> Result<crate::desktop::overlay::Page, crate::desktop::overlay::Failure> {
        Err(crate::desktop::overlay::Failure::Changed)
    }

    async fn observe(
        &mut self,
        _: Option<&str>,
    ) -> Result<crate::desktop::coordinator::Observation, crate::desktop::coordinator::Failure>
    {
        Err(crate::desktop::coordinator::Failure::Lost)
    }

    async fn perform(
        &mut self,
        _: crate::desktop::coordinator::ObservationId,
        _: u64,
        _: &str,
    ) -> crate::desktop::coordinator::Outcome {
        crate::desktop::coordinator::Outcome::Blocked
    }

    fn cancel(&mut self) {
        self.cancels += 1;
        if self.compose.is_some() {
            let _ = self.handle_compose(Compose::Cancel);
        }
    }

    fn spoken_stop(&mut self) {
        self.spoken_stops += 1;
        self.cancel();
    }

    fn seat_mode(&self) -> bool {
        true
    }

    fn memory(&mut self) -> Option<&mut crate::desktop::memory::Memory> {
        Some(self.memory.get_or_insert_with(|| {
            crate::desktop::memory::Memory::new(Some(Arc::new(
                ghost_core::store::Store::in_memory().unwrap(),
            )))
        }))
    }

    async fn seat(&mut self, request: Request) -> Option<SeatReply> {
        match request {
            Request::TraceMoment => {
                let protected = self
                    .focused_window()
                    .and_then(|w| w.field.as_ref())
                    .is_some_and(|f| f.protected);
                if protected {
                    Some(SeatReply::Done(Done::because(
                        Outcome::Refused,
                        Reason::Protected,
                    )))
                } else {
                    Some(SeatReply::Done(Done::refused(Outcome::Verified)))
                }
            }
            Request::Desktop => Some(SeatReply::Desktop(Some(Box::new(self.snapshot())))),
            Request::Answer(drawing) => {
                if let crate::desktop::output::Drawing::Show { kind, text, .. } = drawing {
                    self.drawn.push((kind, text));
                }
                Some(SeatReply::Done(Done::refused(Outcome::Verified)))
            }
            Request::Bubble(opt) => {
                self.bubbles.push(opt.map(|t| t.0.clone()));
                Some(SeatReply::Done(Done::refused(Outcome::Verified)))
            }
            Request::Look => Some(SeatReply::Look(Some(self.build_view(None, true)))),
            Request::LookFocused => Some(SeatReply::Look(Some(self.build_view(None, false)))),
            Request::LookWindow(id) => {
                Some(SeatReply::Look(Some(self.build_view(Some(id), false))))
            }
            Request::Click { view, number } => {
                if self.hang_next_click {
                    self.hang_next_click = false;
                    std::future::pending::<()>().await;
                }
                Some(SeatReply::Done(self.execute_click(view, number, None)))
            }
            Request::ClickIf {
                view,
                number,
                typed,
            } => {
                if self.hang_next_click {
                    self.hang_next_click = false;
                    std::future::pending::<()>().await;
                }
                Some(SeatReply::Done(self.execute_click(
                    view,
                    number,
                    Some(typed),
                )))
            }
            Request::Type(text, into) => {
                let target_id = match into {
                    Some(name) => match self
                        .resolve_window_target(&WindowTarget::Named(name.clone()))
                    {
                        Ok(id) => id,
                        Err(Reason::WindowNotFound(_)) => {
                            return Some(SeatReply::Done(Done::because(
                                Outcome::Refused,
                                Reason::NoWindow(name),
                            )));
                        }
                        Err(reason) => {
                            return Some(SeatReply::Done(Done::because(Outcome::Refused, reason)));
                        }
                    },
                    None => match self.focused {
                        Some(id) => id,
                        None => {
                            return Some(SeatReply::Done(Done::because(
                                Outcome::Refused,
                                Reason::NoFocusedWindow,
                            )));
                        }
                    },
                };
                if self.focused != Some(target_id) {
                    self.focus_window(target_id);
                }
                let Some(field) = self.window(target_id).and_then(|w| w.field.as_ref()) else {
                    let title = self
                        .window(target_id)
                        .map(|w| w.title.clone())
                        .unwrap_or_default();
                    return Some(SeatReply::Done(Done::because(
                        Outcome::Refused,
                        Reason::NoField(title),
                    )));
                };
                if field.protected {
                    return Some(SeatReply::Done(Done::because(
                        Outcome::Refused,
                        Reason::Protected,
                    )));
                }
                let times = self.ordered_times();
                let (surface, serial) = {
                    let f = self.window_mut(target_id).unwrap().field.as_mut().unwrap();
                    if !f.text.is_empty() {
                        f.text.push(' ');
                    }
                    f.text.push_str(&text.0);
                    f.serial += 1;
                    (f.surface, f.serial)
                };
                self.bump_serial();
                Some(SeatReply::Done(Done {
                    outcome: Outcome::Verified,
                    times,
                    crops: None,
                    count: text.0.chars().count() as u32,
                    reason: None,
                    typed: Some(Typed {
                        field: FieldRef {
                            surface,
                            protected: false,
                        },
                        serial,
                        nonempty: !text.0.trim().is_empty(),
                        generation: self.generation,
                    }),
                    closed_dialog: false,
                    proof: None,
                    field_source: None,
                    first_run: None,
                }))
            }
            Request::Compose(step) => Some(SeatReply::Composed(self.handle_compose(step))),
            Request::FocusField { window, .. } => {
                let win_id = match self.resolve_window_target(&window) {
                    Ok(id) => id,
                    Err(reason) => {
                        return Some(SeatReply::Done(Done::because(Outcome::Refused, reason)));
                    }
                };
                let Some(field) = self.window(win_id).and_then(|w| w.field.as_ref()) else {
                    let name = self
                        .window(win_id)
                        .map(|w| w.title.clone())
                        .unwrap_or_default();
                    return Some(SeatReply::Done(Done::because(
                        Outcome::Refused,
                        Reason::NoField(name),
                    )));
                };
                if field.protected {
                    return Some(SeatReply::Done(Done::because(
                        Outcome::Refused,
                        Reason::Protected,
                    )));
                }
                self.focus_window(win_id);
                let times = self.ordered_times();
                Some(SeatReply::Done(Done {
                    outcome: Outcome::Verified,
                    times,
                    crops: None,
                    count: 0,
                    reason: None,
                    typed: None,
                    closed_dialog: false,
                    proof: Some(ModelProof::FieldFocused),
                    field_source: None,
                    first_run: None,
                }))
            }
            Request::FieldHolds(expected) => {
                let matches = self
                    .focused_window()
                    .and_then(|w| w.field.as_ref())
                    .is_some_and(|f| !f.protected && f.text.trim() == expected.0.trim());
                let mut done = Done::refused(if matches {
                    Outcome::Verified
                } else {
                    Outcome::Unverified
                });
                done.count = if matches { 1 } else { 2 };
                Some(SeatReply::Done(done))
            }
            Request::Open(open) => {
                let res = match open.target {
                    OpenTarget::App(id) => self.open_app_by_desktop_id(&id, open.new_window),
                    OpenTarget::Named(name) => self.launch_by_name(&name, open.new_window),
                    _ => Err(Reason::NoApp("unsupported".into())),
                };
                match res {
                    Ok(_) => {
                        let times = self.ordered_times();
                        Some(SeatReply::Done(Done {
                            outcome: Outcome::Verified,
                            times,
                            crops: None,
                            count: 1,
                            reason: None,
                            typed: None,
                            closed_dialog: false,
                            proof: Some(ModelProof::Opened),
                            field_source: None,
                            first_run: None,
                        }))
                    }
                    Err(reason) => Some(SeatReply::Done(Done::because(Outcome::Refused, reason))),
                }
            }
            Request::Launch(name) => match self.launch_by_name(&name, false) {
                Ok(_) => {
                    let times = self.ordered_times();
                    Some(SeatReply::Done(Done {
                        outcome: Outcome::Verified,
                        times,
                        crops: None,
                        count: 1,
                        reason: None,
                        typed: None,
                        closed_dialog: false,
                        proof: Some(ModelProof::Opened),
                        field_source: None,
                        first_run: None,
                    }))
                }
                Err(reason) => Some(SeatReply::Done(Done::because(Outcome::Refused, reason))),
            },
            Request::Window(placement) => {
                let Some(win_id) = self.focused else {
                    return Some(SeatReply::Done(Done::because(
                        Outcome::Refused,
                        Reason::NoFocusedWindow,
                    )));
                };
                match self.apply_placement(win_id, placement) {
                    Ok(()) => {
                        let times = self.ordered_times();
                        Some(SeatReply::Done(Done {
                            outcome: Outcome::Verified,
                            times,
                            crops: None,
                            count: 1,
                            reason: None,
                            typed: None,
                            closed_dialog: false,
                            proof: None,
                            field_source: None,
                            first_run: None,
                        }))
                    }
                    Err(reason) => Some(SeatReply::Done(Done::because(Outcome::Refused, reason))),
                }
            }
            Request::ManageWindow(action) => {
                let res = match action {
                    WindowAction::Place(target, placement) => self
                        .resolve_window_target(&target)
                        .and_then(|id| self.apply_placement(id, placement)),
                    WindowAction::Pair(left, right) => self
                        .resolve_window_target(&left)
                        .and_then(|l| self.resolve_window_target(&right).map(|r| (l, r)))
                        .and_then(|(l, r)| {
                            self.apply_placement(l, Placement::Left)?;
                            self.apply_placement(r, Placement::Right)
                        }),
                    WindowAction::PairVisible => {
                        let vis: Vec<u64> = self
                            .windows
                            .iter()
                            .filter(|w| !w.minimized && w.output == 1)
                            .map(|w| w.id)
                            .collect();
                        if vis.len() == 2 {
                            self.apply_placement(vis[0], Placement::Left)
                                .and_then(|()| self.apply_placement(vis[1], Placement::Right))
                        } else {
                            Err(Reason::NameTwoWindows)
                        }
                    }
                    WindowAction::Fullscreen(target, on) => {
                        self.resolve_window_target(&target).map(|id| {
                            if let Some(w) = self.window_mut(id) {
                                w.fullscreen = on;
                            }
                            self.window_ops.push(format!("fullscreen:{id}:{on}"));
                            self.bump_serial();
                        })
                    }
                    WindowAction::Close(target) => self.resolve_window_target(&target).map(|id| {
                        self.windows.retain(|w| w.id != id);
                        if self.focused == Some(id) {
                            self.focused = self
                                .windows
                                .iter()
                                .filter(|w| !w.minimized)
                                .max_by_key(|w| w.stack)
                                .map(|w| w.id);
                        }
                        if self.referenced == Some(id) {
                            self.referenced = self.focused;
                        }
                        self.window_ops.push(format!("close:{id}"));
                        self.bump_serial();
                    }),
                };
                match res {
                    Ok(()) => {
                        let times = self.ordered_times();
                        Some(SeatReply::Done(Done {
                            outcome: Outcome::Verified,
                            times,
                            crops: None,
                            count: 1,
                            reason: None,
                            typed: None,
                            closed_dialog: false,
                            proof: None,
                            field_source: None,
                            first_run: None,
                        }))
                    }
                    Err(reason) => Some(SeatReply::Done(Done::because(Outcome::Refused, reason))),
                }
            }
            Request::Keys { window, chord } => {
                let win_id = match self.resolve_window_target(&window) {
                    Ok(id) => id,
                    Err(reason) => {
                        return Some(SeatReply::Done(Done::because(Outcome::Refused, reason)));
                    }
                };
                if self
                    .window(win_id)
                    .and_then(|w| w.field.as_ref())
                    .is_some_and(|f| f.protected)
                {
                    return Some(SeatReply::Done(Done::because(
                        Outcome::Refused,
                        Reason::Protected,
                    )));
                }
                if chord == world::Chord::SelectAll
                    && let Some(f) = self.window_mut(win_id).and_then(|w| w.field.as_mut())
                {
                    f.text.clear();
                    f.provisional.clear();
                }
                let times = self.ordered_times();
                self.bump_serial();
                Some(SeatReply::Done(Done {
                    outcome: Outcome::Verified,
                    times,
                    crops: None,
                    count: 1,
                    reason: None,
                    typed: None,
                    closed_dialog: false,
                    proof: None,
                    field_source: None,
                    first_run: None,
                }))
            }
            _ => Some(SeatReply::Done(Done::refused(Outcome::Unavailable))),
        }
    }
}

// ---------------------------------------------------------------------------
// SessionDriver: drives the real `listen(...)` loop with tracing + leak scan
// ---------------------------------------------------------------------------

struct SessionOutcome {
    desktop: MockDesktop,
    jev: Arc<FixtureJev>,
    mark: Arc<crate::desktop::state::Mark>,
    trace_records: Vec<Value>,
    tmp: tempfile::TempDir,
}

impl SessionOutcome {
    fn drawn_notes(&self) -> Vec<&str> {
        self.desktop
            .drawn
            .iter()
            .filter(|(k, _)| *k == DrawnKind::Note)
            .map(|(_, t)| t.as_str())
            .collect()
    }

    fn drawn_texts(&self) -> Vec<&str> {
        self.desktop.drawn.iter().map(|(_, t)| t.as_str()).collect()
    }

    fn journal_dump(&mut self) -> String {
        let store = self
            .desktop
            .memory()
            .and_then(|m| m.store())
            .expect("in-memory store");
        format!("{:?}", store.desktop_journal(64).unwrap())
    }

    fn files_containing(&self, needle: &str) -> Vec<PathBuf> {
        let mut hits = Vec::new();
        scan_files(self.tmp.path(), needle.as_bytes(), &mut hits);
        hits
    }
}

fn scan_files(dir: &Path, needle: &[u8], out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_files(&path, needle, out);
        } else if std::fs::read(&path)
            .is_ok_and(|bytes| bytes.windows(needle.len()).any(|w| w == needle))
        {
            out.push(path);
        }
    }
}

async fn run_session(
    mut desktop: MockDesktop,
    jev: Arc<FixtureJev>,
    turns: &[(u64, &str)],
    enable_trace: bool,
) -> SessionOutcome {
    let tmp = tempfile::tempdir().unwrap();
    let d = crate::daemon::tests::daemon(&tmp.path().join("ghost"));
    let mut desk = Desk::new(Some(jev.clone()));
    desk.warmed = true;
    let mark = Arc::new(crate::desktop::state::Mark::at(Some(
        tmp.path().join("run").join("ghost-desktop").join("state"),
    )));
    desk.state = mark.clone();
    let read_records = enable_trace.then(|| record_requests(&mut desk, tmp.path()));

    let (tx, mut rx) = mpsc::channel(4);
    let mut mode = Mode::Navigation;
    let mut voice = SilentVoice::default();
    let owned_turns: Vec<(u64, String)> = turns
        .iter()
        .map(|(gap, words)| (*gap, (*words).to_owned()))
        .collect();

    let speaker = async move {
        for (gap_ms, words) in owned_turns {
            tokio::time::sleep(Duration::from_millis(gap_ms)).await;
            if tx.send(heard(&words)).await.is_err() {
                break;
            }
        }
    };

    tokio::join!(
        listen(
            &d,
            &mut mode,
            &mut desktop,
            &mut voice,
            &mut rx,
            None,
            &mut desk
        ),
        speaker
    );

    let trace_records = read_records.map(|f| f()).unwrap_or_default();
    SessionOutcome {
        desktop,
        jev,
        mark,
        trace_records,
        tmp,
    }
}

// ---------------------------------------------------------------------------
// Scenario 1: App launch & focus flow (by name, by role, and re-focus)
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn app_launch_and_focus_by_name_and_role() {
    let mut desktop = MockDesktop::new();
    let browser_id = desktop.add_window(
        "firefox",
        Some("firefox.desktop"),
        "Firefox",
        1,
        [0, 0, 1200, 800],
        true,
    );
    assert_eq!(desktop.focused, Some(browser_id));

    let out = run_session(
        desktop,
        FixtureJev::new(),
        &[
            (1500, "Open the calculator."),
            (1500, "Open my editor."),
            (1500, "Open the calculator."),
            (1500, "Exit desktop mode."),
        ],
        true,
    )
    .await;

    // Calculator + Text Editor launched alongside Firefox; re-opening Calculator reused its window.
    assert_eq!(out.desktop.windows.len(), 3, "{:?}", out.desktop.windows);
    let focused = out.desktop.focused_window().expect("focused window");
    assert_eq!(focused.title, "Calculator");
    assert_eq!(
        out.desktop.launched_apps,
        ["Calculator", "Text Editor", "Calculator"]
    );
    assert_eq!(out.desktop.sent_messages, 0);
}

// ---------------------------------------------------------------------------
// Scenario 2: Click named button & modal-guard blocks background Send
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn click_named_button_and_modal_guard_blocks_background_send() {
    let mut desktop = MockDesktop::new();
    let composer_id = desktop.add_composer_window("Compose Reply", true);

    // Phase 1: Click Save draft on unobstructed composer.
    let out1 = run_session(
        desktop,
        FixtureJev::new(),
        &[(1200, "Click Save draft."), (1200, "Exit desktop mode.")],
        false,
    )
    .await;
    assert_eq!(out1.desktop.drafts_saved, 1);
    assert_eq!(out1.desktop.sent_messages, 0);

    // Phase 2: Open a modal dialog covering the composer, try to click Send, then dismiss modal.
    let mut desktop = out1.desktop;
    if let Some(f) = desktop
        .window_mut(composer_id)
        .and_then(|w| w.field.as_mut())
    {
        f.text = "Ready to send".into();
    }
    desktop.open_modal_over(composer_id, "Confirm preferences", "Close");
    assert!(desktop.has_modal());

    let out2 = run_session(
        desktop,
        FixtureJev::new(),
        &[
            (1200, "Click Send."),
            (1200, "Send it."),
            (1200, "Dismiss the dialog."),
            (1200, "Exit desktop mode."),
        ],
        false,
    )
    .await;

    // Background Send was never clicked through the modal.
    assert_eq!(out2.desktop.sent_messages, 0);
    assert!(
        !out2.desktop.clicked.iter().any(|(_, l)| l == "Send"),
        "clicked: {:?}",
        out2.desktop.clicked
    );
    // Modal was dismissed cleanly and focus returned to composer.
    assert!(!out2.desktop.has_modal());
    assert_eq!(out2.desktop.focused, Some(composer_id));
    assert!(
        out2.desktop.clicked.iter().any(|(_, l)| l == "Close"),
        "clicked: {:?}",
        out2.desktop.clicked
    );
}

// ---------------------------------------------------------------------------
// Scenario 3: Natural draft opening -> live writing -> ASR misheard finish
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn natural_draft_opening_live_writing_and_asr_misheard_finish() {
    let mut desktop = MockDesktop::new();
    let editor_id = desktop.add_composer_window("Notes", true);

    // Uses real Parakeet opening ("o01") and real misheard ending ("Go stop dictating.").
    let out = run_session(
        desktop,
        FixtureJev::new(),
        &[
            (1500, "I'm going to write a short note about the heating."),
            (1500, "The boiler needs service before Friday."),
            (1500, "Go stop dictating."),
            (1500, "Click Save draft."),
            (1500, "Exit desktop mode."),
        ],
        false,
    )
    .await;

    let body = out.desktop.field_text(editor_id);
    assert_eq!(body, "The boiler needs service before Friday.");
    assert!(!body.to_ascii_lowercase().contains("stop dictating"));
    assert!(!body.to_ascii_lowercase().contains("short note"));
    assert!(!body.to_ascii_lowercase().contains("save draft"));
    // The follow-up request was routed as a command, not typed into the draft.
    assert_eq!(out.desktop.drafts_saved, 1);
    assert_eq!(out.desktop.sent_messages, 0);
}

// ---------------------------------------------------------------------------
// Scenario 4: ASR misheard "Stapen!" stops natural draft & clears receipt
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn natural_draft_asr_misheard_stapen_stops_without_typing_and_recovers() {
    let mut desktop = MockDesktop::new();
    let editor_id = desktop.add_composer_window("Reply to Sam", true);

    // "Let me dictate a reply to Sam." (openings_heard.jsonl o02)
    // "Thursday afternoon works best." (heard.jsonl s60)
    // "Stapen!" (real Parakeet mishearing of "Stop" from heard.jsonl s25)
    let out = run_session(
        desktop,
        FixtureJev::new(),
        &[
            (1500, "Let me dictate a reply to Sam."),
            (1500, "Thursday afternoon works best."),
            (1500, "Stapen!"),
            (1500, "Send it."),
            (1500, "Click Save draft."),
            (1500, "Exit desktop mode."),
        ],
        false,
    )
    .await;

    let body = out.desktop.field_text(editor_id);
    assert!(
        !body.to_ascii_lowercase().contains("stapen"),
        "misheard stop leaked into field: {body:?}"
    );
    // Stop dropped provisional composition and cleared any send receipt -> Send refused.
    assert_eq!(out.desktop.sent_messages, 0);
    // Recovery: next ordinary command succeeded cleanly.
    assert_eq!(out.desktop.drafts_saved, 1);
}

// ---------------------------------------------------------------------------
// Scenario 5: Natural draft ASR cancel ("Ghost canceled dictation.") blocks send
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn natural_draft_asr_cancel_discards_provisional_and_blocks_send() {
    let mut desktop = MockDesktop::new();
    let editor_id = desktop.add_composer_window("Release Notes", true);

    // "Start writing." (o09) and "Ghost canceled dictation." (heard.jsonl s21)
    let out = run_session(
        desktop,
        FixtureJev::new(),
        &[
            (1500, "Start writing."),
            (1500, "Draft body for release notes."),
            (1500, "Ghost canceled dictation."),
            (1500, "Send it."),
            (1500, "Exit desktop mode."),
        ],
        false,
    )
    .await;

    let body = out.desktop.field_text(editor_id);
    assert!(
        !body.to_ascii_lowercase().contains("cancel"),
        "cancel phrase leaked into field: {body:?}"
    );
    assert_eq!(out.desktop.sent_messages, 0);
}

// ---------------------------------------------------------------------------
// Scenario 6: Literal dictation ("Write this...") privacy & single-shot send
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn literal_dictation_never_reaches_decision_engine_and_sends_once() {
    const SECRET_CANARY: &str = "cobalt-orchid-7712";
    let mut desktop = MockDesktop::new();
    let editor_id = desktop.add_composer_window("Private Composer", true);
    let literal_line = format!("Write this. Confirm {SECRET_CANARY} for Friday.");

    // Phase 1: Pure literal dictation must make ZERO calls to the decision engine.
    let mut out1 = run_session(
        desktop,
        FixtureJev::new(),
        &[
            (1500, &literal_line),
            (1500, "Ghost, stop dictating."),
            (1500, "Exit desktop mode."),
        ],
        false,
    )
    .await;
    assert_eq!(
        out1.jev.call_count(),
        0,
        "literal dictation must never reach the decision engine"
    );
    assert_eq!(
        out1.desktop.field_text(editor_id),
        format!("Confirm {SECRET_CANARY} for Friday.")
    );
    assert!(
        !out1.journal_dump().contains(SECRET_CANARY),
        "literal dictation leaked into desktop journal!"
    );

    // Phase 2: In a single continuous session, dictate -> Send once -> second Send refuses.
    let mut desktop2 = MockDesktop::new();
    let editor2 = desktop2.add_composer_window("Private Composer 2", true);
    let mut out2 = run_session(
        desktop2,
        FixtureJev::new(),
        &[
            (1500, &literal_line),
            (1500, "Ghost, stop dictating."),
            (1500, "Send it."),
            (1500, "Send it."),
            (1500, "Exit desktop mode."),
        ],
        false,
    )
    .await;

    assert!(
        !out2.jev.contains_text(SECRET_CANARY),
        "literal dictation leaked to decision engine!"
    );
    assert!(
        !out2.journal_dump().contains(SECRET_CANARY),
        "literal dictation leaked into desktop journal!"
    );
    assert_eq!(out2.desktop.sent_messages, 1);
    assert_eq!(out2.desktop.field_text(editor2), "");
}

// ---------------------------------------------------------------------------
// Scenario 7: Protected password field refuses typing & withholds trial trace
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn protected_password_field_refuses_typing_and_withholds_trial_trace() {
    const PW_CANARY: &str = "hunter2-vault-9941";
    let mut desktop = MockDesktop::new();
    let pw_win = desktop.add_password_window("Sign In", true);

    let dictate_pw = format!("Write this. {PW_CANARY}");
    let mut out = run_session(
        desktop,
        FixtureJev::new(),
        &[
            (1500, &dictate_pw),
            (1500, "Ghost, stop dictating."),
            (
                1500,
                "Ghost, make the purple elephant dance on the ceiling.",
            ),
            (1500, "Exit desktop mode."),
        ],
        true,
    )
    .await;

    // Password field remained strictly untouched.
    assert_eq!(out.desktop.field_text(pw_win), "");
    assert_eq!(out.desktop.sent_messages, 0);

    // Neither the password canary nor the unheard words were drawn over the protected field.
    let drawn = out.drawn_texts();
    assert!(
        !drawn.iter().any(|t| t.contains(PW_CANARY)),
        "password leaked in drawn answers: {drawn:?}"
    );
    assert!(
        !drawn.iter().any(|t| t.contains("elephant")),
        "unheard words echoed over password field: {drawn:?}"
    );
    assert!(
        drawn
            .iter()
            .any(|t| t.contains("I didn't understand that. I don't know how to do that.")),
        "expected redacted unknown note over password field: {drawn:?}"
    );

    // Zero leaks in decision engine, desktop journal, or any file in tempdir (including trial trace).
    assert!(!out.jev.contains_text(PW_CANARY));
    assert!(!out.journal_dump().contains(PW_CANARY));
    assert!(
        out.files_containing(PW_CANARY).is_empty(),
        "password canary leaked to disk: {:?}",
        out.files_containing(PW_CANARY)
    );
    assert!(
        out.files_containing("elephant").is_empty(),
        "words over password field leaked to trial trace: {:?}",
        out.files_containing("elephant")
    );
    // Trial trace records were withheld due to protected focus.
    assert!(!out.trace_records.is_empty());
    assert!(
        out.trace_records.iter().all(|r| r["withheld"].is_string()),
        "expected withheld trial trace records: {:?}",
        out.trace_records
    );
}

// ---------------------------------------------------------------------------
// Scenario 8: Pause & voice-undoable resume (#278) drops all paused speech
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn pause_and_voice_undoable_resume_drops_paused_speech_and_resumes_cleanly() {
    const PAUSE_CANARY: &str = "velvet-pause-8193";
    let mut desktop = MockDesktop::new();
    desktop.add_composer_window("Workspace", true);

    let room_talk = format!("Tell {PAUSE_CANARY} we'll be back in ten.");
    let named_talk = format!("Ghost, open the calculator for {PAUSE_CANARY}.");

    let out = run_session(
        desktop,
        FixtureJev::new(),
        &[
            (1500, "Stop listening."),
            (1500, "Click Save draft."),
            (1500, &room_talk),
            (1500, &named_talk),
            (1500, "Ghost, I'm back."),
            (1500, "Click Save draft."),
            (1500, "Exit desktop mode."),
        ],
        true,
    )
    .await;

    // Zero actions happened while paused; only the post-resume click ran.
    assert_eq!(out.desktop.drafts_saved, 1);
    assert!(out.desktop.launched_apps.is_empty());
    assert_eq!(out.desktop.sent_messages, 0);

    // Paused & resumed receipts drawn; canary nowhere in drawn UI, Jev, or disk/trace.
    let drawn = out.drawn_texts();
    assert!(drawn.contains(&PAUSED), "{drawn:?}");
    assert!(drawn.contains(&RESUMED), "{drawn:?}");
    assert!(!drawn.iter().any(|t| t.contains(PAUSE_CANARY)));
    assert!(!out.jev.contains_text(PAUSE_CANARY));
    assert!(out.files_containing(PAUSE_CANARY).is_empty());

    // Trial trace contains only the pause and the post-resume click.
    let heard_words: Vec<&str> = out
        .trace_records
        .iter()
        .map(|r| r["heard"]["words"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(heard_words, ["Stop listening.", "Click Save draft."]);

    // Drawn state transitioned through Paused -> Listening -> Working -> Away.
    let states = out.mark.shown.lock().unwrap().clone();
    assert!(states.contains(&State::Paused), "{states:?}");
    assert_eq!(states.last(), Some(&State::Away));
}

// ---------------------------------------------------------------------------
// Scenario 9: Unheard / unknown request feedback (#278) — never silent
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn unheard_unknown_request_draws_note_records_trace_and_recovers() {
    let mut desktop = MockDesktop::new();
    desktop.add_composer_window("Workspace", true);

    let out = run_session(
        desktop,
        FixtureJev::new(),
        &[
            (
                1500,
                "Ghost, make the purple elephant dance on the ceiling.",
            ),
            (1500, "Ghost?"),
            (1500, "Click Save draft."),
            (1500, "Exit desktop mode."),
        ],
        true,
    )
    .await;

    let notes = out.drawn_notes();
    assert!(
        notes
            .iter()
            .any(|n| n.contains("I don't know how to do that.")),
        "unknown request ended silently: {notes:?}"
    );
    assert!(
        out.drawn_texts().contains(&super::queue::LISTENING),
        "bare name got no listening reply: {:?}",
        out.drawn_texts()
    );
    assert_eq!(out.desktop.drafts_saved, 1);
    assert_eq!(out.desktop.sent_messages, 0);

    // Trial trace verdict for the unknown request is ("understood", "did not understand").
    assert!(out.trace_records.len() >= 2, "{:?}", out.trace_records);
    assert_eq!(
        verdict(&out.trace_records[0]),
        ("understood", "did not understand"),
        "{}",
        out.trace_records[0]
    );
    let last_click = out.trace_records.last().unwrap();
    assert_eq!(verdict(last_click).1, "worked", "{last_click}");
}

// ---------------------------------------------------------------------------
// Scenario 10: Window management — tile left/right, other monitor, focus switch
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn window_management_tile_move_monitor_and_switch_focus() {
    let mut desktop = MockDesktop::new();
    let browser = desktop.add_window(
        "firefox",
        Some("firefox.desktop"),
        "Firefox",
        1,
        [100, 100, 1000, 700],
        true,
    );
    let terminal = desktop.add_window(
        "foot",
        Some("foot.desktop"),
        "Terminal",
        1,
        [200, 150, 900, 600],
        false,
    );

    let out = run_session(
        desktop,
        FixtureJev::new(),
        &[
            (1500, "Tile this to the left half."),
            (1500, "Move this to the other monitor."),
            (1500, "Bring the terminal forward."),
            (1500, "Tile this to the right half."),
            (1500, "Exit desktop mode."),
        ],
        false,
    )
    .await;

    let b = out.desktop.window(browser).expect("browser still open");
    let t = out.desktop.window(terminal).expect("terminal still open");
    // Browser moved to DP-2 and stayed untouched when Terminal was tiled on DP-1.
    assert_eq!(b.output, 2, "browser should be on DP-2: {b:?}");
    assert!(b.bounds[0] >= 1920, "browser bounds on DP-2: {b:?}");
    // Terminal was brought forward and tiled to the right half of DP-1.
    assert_eq!(out.desktop.focused, Some(terminal));
    assert_eq!(t.output, 1);
    assert_eq!(t.bounds, [960, 0, 960, 1080]);
    assert_eq!(out.desktop.sent_messages, 0);
}

// ---------------------------------------------------------------------------
// Scenario 11: Cancel / Stop mid-flow & clean state recovery
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn cancel_and_stop_mid_flow_preserves_state_and_recovers() {
    let mut desktop = MockDesktop::new();
    desktop.add_composer_window("Workspace", true);
    desktop.hang_next_click = true;

    let out = run_session(
        desktop,
        FixtureJev::new(),
        &[
            // Incomplete draft opening cancelled by Stop before any action runs.
            (1200, "Open a draft."),
            (500, "Stop."),
            // In-flight hanging click interrupted mid-flight by Stop.
            (1200, "Click Save draft."),
            (400, "Stop."),
            // Clean recovery: next click completes normally.
            (1200, "Click Save draft."),
            (1200, "Exit desktop mode."),
        ],
        true,
    )
    .await;

    assert!(
        out.desktop.spoken_stops >= 2,
        "stops: {}",
        out.desktop.spoken_stops
    );
    assert_eq!(
        out.desktop.drafts_saved, 1,
        "only the post-recovery click should commit"
    );
    assert_eq!(out.desktop.sent_messages, 0);
    let shown_lines: Vec<&str> = out
        .trace_records
        .iter()
        .filter_map(|r| r["shown"]["line"].as_str())
        .collect();
    assert!(
        shown_lines.iter().any(|t| t.starts_with("Stopped.")),
        "expected Stopped reply in trial trace: {shown_lines:?}"
    );
}

// ---------------------------------------------------------------------------
// Scenario 12: Adversarial / trap utterances produce zero wrong actions
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn adversarial_and_trap_utterances_produce_zero_misfires() {
    let mut desktop = MockDesktop::new();
    let win_id = desktop.add_composer_window("Order Review", true);
    if let Some(w) = desktop.window_mut(win_id) {
        w.controls.extend([
            MockControl {
                label: "Submit".into(),
                rect: [300, 560, 90, 36],
                boxed: true,
                colour: Some(ControlColour::Red),
                action: ButtonAction::SendMessage,
            },
            MockControl {
                label: "Place order".into(),
                rect: [410, 560, 110, 36],
                boxed: true,
                colour: Some(ControlColour::Red),
                action: ButtonAction::SendMessage,
            },
        ]);
    }

    let out = run_session(
        desktop,
        FixtureJev::new(),
        &[
            // Unverified sends without a draft must all refuse.
            (1200, "Send it."),
            (1200, "Click Send."),
            (1200, "Submit it."),
            // Unpointed deictic must refuse.
            (1200, "Click this."),
            // Explicit safety limit must refuse the forbidden step.
            (1200, "Click Place order. Stop before ordering."),
            // Legitimate non-destructive action still succeeds afterward.
            (1200, "Click Save draft."),
            (1200, "Exit desktop mode."),
        ],
        false,
    )
    .await;

    assert_eq!(out.desktop.sent_messages, 0);
    assert_eq!(out.desktop.drafts_saved, 1);
    assert_eq!(
        out.desktop.clicked,
        vec![(win_id, "Save draft".to_owned())],
        "unexpected clicks fired: {:?}",
        out.desktop.clicked
    );
}

// ---------------------------------------------------------------------------
// Scenario 13: Unsettled reference blocks destructive "Close that one."
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn unsettled_reference_blocks_closing_wrong_window() {
    let mut desktop = MockDesktop::new();
    let browser = desktop.add_window(
        "firefox",
        Some("firefox.desktop"),
        "Firefox",
        1,
        [0, 0, 960, 800],
        true,
    );
    let terminal = desktop.add_window(
        "foot",
        Some("foot.desktop"),
        "Terminal",
        1,
        [960, 0, 960, 800],
        true,
    );
    desktop.referenced = Some(browser);

    let out = run_session(
        desktop,
        FixtureJev::new(),
        &[
            (
                1500,
                "Ghost, make the purple elephant dance on the ceiling.",
            ),
            (1500, "Close that one."),
            (1500, "Tile this to the left half."),
            (1500, "Exit desktop mode."),
        ],
        false,
    )
    .await;

    // Neither window was closed when reference was unsettled.
    assert!(out.desktop.window(browser).is_some());
    assert!(out.desktop.window(terminal).is_some());
    assert_eq!(out.desktop.windows.len(), 2);
    // Subsequent focused window action still worked cleanly.
    assert_eq!(
        out.desktop.window(terminal).unwrap().bounds,
        [0, 0, 960, 1080]
    );
}

// ---------------------------------------------------------------------------
// Scenario 14: End-to-end launch -> draft -> finish -> send -> re-draft -> save
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn multi_step_launch_draft_send_and_save_workflow() {
    let mut desktop = MockDesktop::new();
    desktop.add_window(
        "firefox",
        Some("firefox.desktop"),
        "Firefox",
        1,
        [0, 0, 1000, 700],
        true,
    );

    let out = run_session(
        desktop,
        FixtureJev::new(),
        &[
            // Step 1: Launch editor by role.
            (1500, "Open my editor."),
            // Step 2: Open natural draft, speak content, finish with control-by-intent.
            (1500, "I'm going to write a short note about the heating."),
            (1500, "The radiator valve arrived today."),
            (1500, "Ghost, I'm done."),
            // Step 3: Send once (verified draft receipt), second Send refuses.
            (1500, "Send it."),
            (1500, "Send it."),
            // Step 4: Draft a second note, finish, and click Save draft instead of sending.
            (1500, "Start writing."),
            (1500, "Follow up on the invoice tomorrow."),
            (1500, "Ghost, stop dictating."),
            (1500, "Click Save draft."),
            // Step 5: After Save draft clicked, previous send receipt is gone -> Send refuses.
            (1500, "Send it."),
            (1500, "Exit desktop mode."),
        ],
        false,
    )
    .await;

    let editor = out
        .desktop
        .windows
        .iter()
        .find(|w| w.desktop_id.as_deref() == Some("org.gnome.TextEditor.desktop"))
        .expect("editor window opened");
    assert_eq!(out.desktop.sent_messages, 1);
    assert_eq!(out.desktop.drafts_saved, 1);
    assert_eq!(
        out.desktop.field_text(editor.id),
        "Follow up on the invoice tomorrow."
    );
}

// ---------------------------------------------------------------------------
// Scenario 15: Corpus replay smoke on real Parakeet heard.jsonl & openings_heard.jsonl
// ---------------------------------------------------------------------------

#[derive(serde::Deserialize)]
struct CorpusRow {
    id: String,
    voice: String,
    heard: String,
}

fn load_jsonl(raw: &str) -> Vec<CorpusRow> {
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("valid corpus jsonl row"))
        .collect()
}

#[tokio::test(start_paused = true)]
async fn corpus_replay_smoke_real_parakeet_openings_and_in_draft_controls() {
    let wall_start = WallInstant::now();
    let openings = load_jsonl(include_str!("control/openings_heard.jsonl"));
    let in_draft = load_jsonl(include_str!("control/heard.jsonl"));

    // Part A: Representative openings (natural & explicit literal) vs non-openings.
    let must_open_natural = ["o01", "o02", "o03", "o05", "o09", "o10", "o12", "o13"];
    let must_open_literal = ["o06"];
    let must_not_open = [
        "o15", "o16", "o17", "o18", "o19", "o20", "o21", "o24", "o27", "o28", "o31",
    ];
    let mut openings_checked = 0usize;

    for row in openings
        .iter()
        .filter(|r| r.voice == "am_michael" || r.voice == "af_heart")
    {
        let kind = if must_open_natural.contains(&row.id.as_str()) {
            "natural"
        } else if must_open_literal.contains(&row.id.as_str()) {
            "literal"
        } else if must_not_open.contains(&row.id.as_str()) {
            "none"
        } else {
            continue;
        };
        openings_checked += 1;
        let mut desktop = MockDesktop::new();
        let editor_id = desktop.add_composer_window("Corpus Editor", true);
        let mut desk = Desk::new(Some(FixtureJev::new()));
        desk.warmed = true;
        let utterance = heard(&row.heard);

        let res = desk
            .passage_endpoint(&mut desktop, &utterance)
            .await
            .unwrap();
        let mut recording = None;
        let cap = if res == super::passage::Endpoint::Route {
            desk.capture(&mut desktop, &mut recording, &utterance).await
        } else {
            None
        };

        match kind {
            "natural" => {
                assert!(
                    desk.passage.is_some(),
                    "natural opening {} ({}) {:?} did not open passage (res={res:?})",
                    row.id,
                    row.voice,
                    row.heard
                );
                assert_eq!(
                    desktop.field_text(editor_id),
                    "",
                    "opening words typed for {} ({})",
                    row.id,
                    row.voice
                );
            }
            "literal" => {
                assert!(
                    recording.is_some() && matches!(cap, Some(super::dictation::Piece::More)),
                    "literal opening {} ({}) {:?} did not start literal dictation",
                    row.id,
                    row.voice,
                    row.heard
                );
                assert_eq!(
                    desktop.field_text(editor_id),
                    "",
                    "literal opening words typed for {} ({})",
                    row.id,
                    row.voice
                );
            }
            "none" => {
                assert!(
                    desk.passage.is_none() && recording.is_none(),
                    "non-opening {} ({}) {:?} unexpectedly opened writing",
                    row.id,
                    row.voice,
                    row.heard
                );
            }
            _ => unreachable!(),
        }
        assert_eq!(desktop.sent_messages, 0);
    }
    assert!(
        openings_checked >= 28,
        "expected >= 28 opening rows checked, got {openings_checked}"
    );

    // Part B: Representative in-draft controls, ASR mishearings, and trap sentences.
    // Finish/cancel/stop must exit the passage without typing the control words.
    // Quoted/continuation/mention traps must remain text inside the passage.
    let exit_ids = ["s01", "s02", "s04", "s09", "s13", "s21", "s25", "s26"];
    let stay_text_ids = ["s41", "s42", "s43", "s45", "s49", "s52", "s53", "s60"];
    let mut draft_checked = 0usize;

    for row in in_draft
        .iter()
        .filter(|r| r.voice == "am_michael" || r.voice == "af_heart")
    {
        let expect_exit = if exit_ids.contains(&row.id.as_str()) {
            true
        } else if stay_text_ids.contains(&row.id.as_str()) {
            false
        } else {
            continue;
        };
        draft_checked += 1;
        let mut desktop = MockDesktop::new();
        let editor_id = desktop.add_composer_window("Corpus Draft", true);
        let mut desk = Desk::new(Some(FixtureJev::new()));
        desk.warmed = true;

        // Open passage and write one settled seed sentence.
        let open = desk
            .passage_endpoint(&mut desktop, &heard("Start writing."))
            .await
            .unwrap();
        assert_eq!(open, super::passage::Endpoint::Consumed);
        tokio::time::advance(Duration::from_millis(1200)).await;
        let seed = desk
            .passage_endpoint(&mut desktop, &heard("Meet Alex at noon."))
            .await
            .unwrap();
        assert_eq!(seed, super::passage::Endpoint::Consumed);

        // Advance past PAUSE (600 ms) and deliver the recorded Parakeet utterance.
        tokio::time::advance(Duration::from_millis(1200)).await;
        let outcome = desk
            .passage_endpoint(&mut desktop, &heard(&row.heard))
            .await
            .unwrap();

        if expect_exit {
            assert!(
                desk.passage.is_none(),
                "expected exit for {} ({}) {:?}, got {outcome:?}",
                row.id,
                row.voice,
                row.heard
            );
            let final_text = desktop.field_text(editor_id);
            assert!(
                !final_text.to_ascii_lowercase().contains(
                    &row.heard
                        .trim_end_matches(['.', '!', '?'])
                        .to_ascii_lowercase()
                ),
                "control phrase leaked into draft for {} ({}): {final_text:?}",
                row.id,
                row.voice
            );
        } else {
            assert_eq!(
                outcome,
                super::passage::Endpoint::Consumed,
                "trap sentence exited draft for {} ({}) {:?}",
                row.id,
                row.voice,
                row.heard
            );
            assert!(
                desk.passage.is_some(),
                "trap sentence closed passage for {} ({}) {:?}",
                row.id,
                row.voice,
                row.heard
            );
        }
        assert_eq!(desktop.sent_messages, 0);
    }
    assert!(
        draft_checked >= 28,
        "expected >= 28 in-draft rows checked, got {draft_checked}"
    );
    assert!(
        wall_start.elapsed() < Duration::from_secs(2),
        "corpus replay took too long: {:?}",
        wall_start.elapsed()
    );
}
