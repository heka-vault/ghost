#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use ghost_api::controller::Controller;
use ghost_api::deps::{Deps, DevicesPort, SharedDeps};
use ghost_api::models::{DeviceInfo, NotListening};
use ghost_api::state::DaemonState;
use ghost_core::passwords::{MemoryKeyring, Passwords, SharedEnviron};
use serde_json::Value;
use tower::ServiceExt;

#[derive(Default)]
pub struct FakeController {
    pub calls: Mutex<Vec<Value>>,
    pub listening: Mutex<Option<NotListening>>,
}

#[async_trait]
impl Controller for FakeController {
    async fn set_listening(
        &self,
        listening: bool,
        minutes: Option<u32>,
    ) -> Result<Option<NotListening>, String> {
        let next = if listening {
            None
        } else {
            let until =
                minutes.map(|m| chrono::Utc::now() + chrono::Duration::minutes(i64::from(m)));
            Some(NotListening { until })
        };
        *self.listening.lock().unwrap() = next.clone();
        self.calls
            .lock()
            .unwrap()
            .push(serde_json::json!(["set_listening", listening, minutes]));
        Ok(next)
    }

    fn apply_settings(&self, values: &BTreeMap<String, Option<String>>) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .push(serde_json::json!(["apply_settings", values]));
        values
            .keys()
            .filter(|k| matches!(k.as_str(), "GHOST_CHIME" | "GHOST_PAUSE_PLAYERS"))
            .cloned()
            .collect()
    }

    async fn passwords_opened(&self) {
        self.calls
            .lock()
            .unwrap()
            .push(serde_json::json!(["passwords_opened"]));
    }
}

pub struct FakeDevices;

impl DevicesPort for FakeDevices {
    fn list(&self) -> (Vec<DeviceInfo>, Vec<DeviceInfo>) {
        (
            vec![DeviceInfo {
                id: 1,
                name: "mic.usb".into(),
                description: "USB Mic".into(),
                direction: "input".into(),
                is_default: true,
            }],
            vec![DeviceInfo {
                id: 2,
                name: "speaker.usb".into(),
                description: "USB Speaker".into(),
                direction: "output".into(),
                is_default: true,
            }],
        )
    }
}

pub struct World {
    pub _tmp: tempfile::TempDir,
    pub state: Arc<DaemonState>,
    pub control: Arc<FakeController>,
    pub passwords: Arc<Passwords>,
    pub environ: SharedEnviron,
    pub settings_path: PathBuf,
}

impl World {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let state = Arc::new(DaemonState::new("test"));
        let control = Arc::new(FakeController::default());
        let ring = Arc::new(MemoryKeyring::new());
        let passwords = Arc::new(Passwords::new(tmp.path().join("passwords.vault"), ring));
        let _ = passwords.open();
        let environ = Arc::new(Mutex::new(HashMap::new()));
        let settings_path = tmp.path().join("settings.env");
        Self {
            _tmp: tmp,
            state,
            control,
            passwords,
            environ,
            settings_path,
        }
    }

    pub fn deps(&self) -> SharedDeps {
        let mut d = Deps::minimal(self.state.clone(), self.control.clone());
        d.devices = Some(Arc::new(FakeDevices));
        d.passwords = Some(self.passwords.clone());
        d.environ = Some(self.environ.clone());
        d.settings_path = Some(self.settings_path.clone());
        Arc::new(d)
    }

    pub fn app(&self) -> Router {
        ghost_api::router(self.deps())
    }
}

pub async fn req(
    app: &Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut b = Request::builder().method(method).uri(uri);
    let body = if let Some(json) = body {
        b = b.header("content-type", "application/json");
        Body::from(json.to_string())
    } else {
        Body::empty()
    };
    let res = app.clone().oneshot(b.body(body).unwrap()).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let val = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, val)
}
