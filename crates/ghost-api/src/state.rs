//! Live daemon state and `/events` fan-out.
//!
//! Dictation's live views flow on their own dedicated channels (`dictation_live` and
//! `dictation_composer`), never the general event bus, and finished `Draft` words reach only
//! the composer channel (`X-Ghost-Composer: 1`).

use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::Instant;

use chrono::{DateTime, Utc};
use tokio::sync::broadcast;

use crate::models::{Build, DebugAudioMark, Event, NotListening, Phase, Status};

/// Capacity for slow subscribers before dropping oldest events.
pub const BUS_CAPACITY: usize = 256;

pub fn now() -> DateTime<Utc> {
    ghost_core::time::utcnow()
}

/// Fan-out bus for `status` and `log` events.
#[derive(Debug, Clone)]
pub struct EventBus {
    tx: broadcast::Sender<String>,
    taps: broadcast::Sender<String>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(BUS_CAPACITY)
    }
}

impl EventBus {
    pub fn new(maxsize: usize) -> Self {
        let (tx, _) = broadcast::channel(maxsize.max(1));
        let (taps, _) = broadcast::channel(maxsize.max(1));
        Self { tx, taps }
    }

    pub fn tap(&self) -> broadcast::Receiver<String> {
        self.taps.subscribe()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.tx.subscribe()
    }

    pub fn publish(&self, event: &Event) {
        if let Ok(payload) = serde_json::to_string(event) {
            if self.taps.receiver_count() > 0 {
                let _ = self.taps.send(payload.clone());
            }
            let _ = self.tx.send(payload);
        }
    }

    pub fn subscribers(&self) -> usize {
        self.tx.receiver_count()
    }
}

pub type StatusProvider = Arc<dyn Fn() -> Status + Send + Sync>;

#[derive(Debug, Clone)]
struct Fields {
    version: String,
    build: Build,
    phase: Phase,
    models_ready: bool,
    not_listening: Option<NotListening>,
    debug_audio: Option<DebugAudioMark>,
}

/// Shared live state owned by the daemon and read by the control API.
pub struct DaemonState {
    fields: Mutex<Fields>,
    started: Instant,
    pub bus: EventBus,
    /// Dictation live previews (draft text stripped before sending).
    dictation_live: broadcast::Sender<String>,
    /// Composer channel (receives finished `Draft` words; held by the desktop shell).
    dictation_composer: broadcast::Sender<String>,
    provider: RwLock<Option<StatusProvider>>,
}

impl std::fmt::Debug for DaemonState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let fields = self.lock();
        f.debug_struct("DaemonState")
            .field("phase", &fields.phase)
            .field("models_ready", &fields.models_ready)
            .finish_non_exhaustive()
    }
}

impl DaemonState {
    pub fn new(version: impl Into<String>) -> Self {
        Self::with_build(version, Build::default())
    }

    pub fn with_build(version: impl Into<String>, build: Build) -> Self {
        Self {
            fields: Mutex::new(Fields {
                version: version.into(),
                build,
                phase: Phase::Starting,
                models_ready: false,
                not_listening: None,
                debug_audio: None,
            }),
            started: Instant::now(),
            bus: EventBus::default(),
            dictation_live: broadcast::channel(64).0,
            dictation_composer: broadcast::channel(64).0,
            provider: RwLock::new(None),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Fields> {
        self.fields.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_status_provider(&self, provider: StatusProvider) {
        *self.provider.write().unwrap_or_else(|e| e.into_inner()) = Some(provider);
    }

    pub fn status(&self) -> Status {
        if let Some(p) = self
            .provider
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            return p();
        }
        self.base_status()
    }

    pub fn base_status(&self) -> Status {
        let f = self.lock();
        Status {
            version: f.version.clone(),
            build: f.build.clone(),
            phase: f.phase,
            models_ready: f.models_ready,
            uptime_secs: (self.started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
            not_listening: f.not_listening.clone(),
            debug_audio: f.debug_audio.clone(),
        }
    }

    pub fn publish_status(&self) {
        self.bus.publish(&Event::Status {
            status: self.status(),
        });
    }

    pub fn phase(&self) -> Phase {
        self.lock().phase
    }

    pub fn set_phase(&self, phase: Phase) {
        {
            let mut f = self.lock();
            if f.phase == phase {
                return;
            }
            f.phase = phase;
        }
        self.publish_status();
    }

    pub fn models_ready(&self) -> bool {
        self.lock().models_ready
    }

    pub fn set_models_ready(&self, ready: bool) {
        {
            let mut f = self.lock();
            if f.models_ready == ready {
                return;
            }
            f.models_ready = ready;
        }
        self.publish_status();
    }

    pub fn not_listening(&self) -> Option<NotListening> {
        self.lock().not_listening.clone()
    }

    pub fn set_not_listening(&self, state: Option<NotListening>) {
        {
            let mut f = self.lock();
            if f.not_listening == state {
                return;
            }
            f.not_listening = state;
        }
        self.publish_status();
    }

    pub fn debug_audio(&self) -> Option<DebugAudioMark> {
        self.lock().debug_audio.clone()
    }

    pub fn set_debug_audio(&self, mark: Option<DebugAudioMark>) {
        {
            let mut f = self.lock();
            if f.debug_audio == mark {
                return;
            }
            f.debug_audio = mark;
        }
        self.publish_status();
    }

    pub fn log(&self, level: impl Into<String>, message: impl Into<String>) {
        self.bus.publish(&Event::Log {
            level: level.into(),
            message: message.into(),
            at: now(),
        });
    }

    /// Publish a live dictation view: preview subscribers never receive finished `Draft`
    /// text; only the composer subscriber (`X-Ghost-Composer: 1`) receives it, and nothing
    /// ever touches the general event bus.
    pub fn publish_dictation(&self, view: &crate::dictation::DictationLiveView) {
        let preview = self.dictation_live.receiver_count() > 0;
        let composer = self.has_dictation_composer();
        if !preview && !composer {
            return;
        }
        let mut payload = serde_json::json!({ "type": "dictation", "dictation": view });
        let words = payload.to_string();
        if preview {
            let event = if view.scene == crate::dictation::DictationScene::Draft
                || view.copy_to_clipboard
            {
                payload["dictation"]["text"] = serde_json::Value::Null;
                payload["dictation"]["copy_to_clipboard"] = serde_json::Value::Bool(false);
                payload.to_string()
            } else {
                words.clone()
            };
            let _ = self.dictation_live.send(event);
        }
        if composer {
            let _ = self.dictation_composer.send(words);
        }
    }

    pub fn has_dictation_composer(&self) -> bool {
        self.dictation_composer.receiver_count() > 0
    }

    pub fn dictation_composer(&self) -> broadcast::Receiver<String> {
        self.dictation_composer.subscribe()
    }

    pub fn dictation_live(&self) -> broadcast::Receiver<String> {
        self.dictation_live.subscribe()
    }
}
