//! Scoped API tests for the M5 local control API thread-link routes (`/thread-link` and
//! `/thread-link/choices`). Uses an in-memory fake `Controller` only: never invokes `t3`,
//! audio, or user data.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request};
use chrono::Utc;
use ghost_api::controller::{ModelCheckRun, ModelEnv, PhoneConnection, Refusal, Unavailable};
use ghost_api::error::{ApiError, ApiResult};
use ghost_api::models::{PhonePairing, PhoneView};
use ghost_api::thread_link::{
    ThreadChoiceView, ThreadLinkChoicesView, ThreadLinkProjectSelector, ThreadLinkSelectRequest,
    ThreadLinkState, ThreadLinkTarget, ThreadLinkUnlinkView, ThreadLinkView,
};
use ghost_api::{Controller, DaemonState, Deps};
use ghost_core::gate::WriteGate;
use ghost_core::models::Outcome;
use ghost_core::policy::{AutonomyPolicy, PolicyError};
use ghost_core::routes::RouteName;
use ghost_core::store::Store;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

struct FakeThreadLinkControl {
    current: Mutex<ThreadLinkView>,
    choices: Mutex<ThreadLinkChoicesView>,
    last_selector: Mutex<Option<ThreadLinkProjectSelector>>,
    last_select: Mutex<Option<ThreadLinkSelectRequest>>,
}

impl FakeThreadLinkControl {
    fn new() -> Self {
        Self {
            current: Mutex::new(ThreadLinkView::unlinked()),
            choices: Mutex::new(ThreadLinkChoicesView {
                environment_id: "local".into(),
                project_id: Some("proj-ghost".into()),
                choices: vec![ThreadChoiceView {
                    environment_id: "local".into(),
                    project_id: "proj-ghost".into(),
                    thread_id: "thr-docs".into(),
                    title: Some("\x1b[32mDocs\t\nrewrite\u{202E}!\x07".into()),
                    status: "idle".into(),
                    read_only: false,
                    linked: false,
                    updated_at: Some("2026-12-14T20:00:00Z".into()),
                }],
            }),
            last_selector: Mutex::new(None),
            last_select: Mutex::new(None),
        }
    }
}

#[async_trait]
impl Controller for FakeThreadLinkControl {
    async fn wake(&self, _first: Option<String>, _conversation: Option<String>) -> bool {
        false
    }
    async fn sleep(&self) -> bool {
        false
    }
    async fn set_listening(
        &self,
        _listening: bool,
        _minutes: Option<u32>,
    ) -> Result<Option<ghost_api::models::NotListening>, String> {
        Err("unused".into())
    }
    async fn say(&self, _text: String, _conversation: Option<String>) -> bool {
        false
    }
    async fn confirm_pending(&self) -> Option<Outcome> {
        None
    }
    async fn cancel_pending(&self) -> bool {
        false
    }
    async fn confirm_proposal(&self, _proposal_id: &str) -> Option<Outcome> {
        None
    }
    async fn cancel_proposal(&self, _proposal_id: &str) -> bool {
        false
    }
    fn reload_policy(&self) -> Result<AutonomyPolicy, PolicyError> {
        Ok(AutonomyPolicy::default())
    }
    fn apply_settings(&self, _values: &BTreeMap<String, Option<String>>) -> Vec<String> {
        Vec::new()
    }
    fn apply_model(&self, _values: &BTreeMap<String, Option<String>>) -> Vec<String> {
        Vec::new()
    }
    async fn check_model(&self, _env: ModelEnv) -> Option<ModelCheckRun> {
        None
    }
    fn routes_available(&self) -> Vec<RouteName> {
        vec![RouteName::Digest]
    }
    async fn switch_conversation(&self, _slug: &str) -> bool {
        false
    }
    async fn compact_conversation(&self, _slug: &str) -> bool {
        false
    }
    fn voices(&self) -> Vec<String> {
        Vec::new()
    }
    async fn sample_voice(&self, _voice: &str, _speed: f64, _text: Option<String>) -> bool {
        false
    }
    fn phone_pairing(&self) -> Option<PhonePairing> {
        None
    }
    fn phone_view(&self) -> PhoneView {
        PhoneView {
            address: None,
            addresses: Vec::new(),
            listen: Vec::new(),
            device: None,
        }
    }
    async fn forget_phone(&self) -> bool {
        false
    }
    fn admit_phone(&self) -> Option<Refusal> {
        Some(Refusal::NotReady)
    }
    async fn start_phone(
        &self,
        _connection: PhoneConnection,
        _conversation: Option<String>,
    ) -> Option<Refusal> {
        Some(Refusal::NotReady)
    }
    async fn end_phone(&self) -> bool {
        false
    }
    async fn passwords_opened(&self) {}

    async fn thread_link(&self) -> ApiResult<ThreadLinkView> {
        Ok(self.current.lock().unwrap().clone())
    }

    async fn thread_link_choices(
        &self,
        selector: ThreadLinkProjectSelector,
    ) -> ApiResult<ThreadLinkChoicesView> {
        *self.last_selector.lock().unwrap() = Some(selector);
        Ok(self.choices.lock().unwrap().clone())
    }

    async fn set_thread_link(&self, req: ThreadLinkSelectRequest) -> ApiResult<ThreadLinkView> {
        *self.last_select.lock().unwrap() = Some(req.clone());
        if req.thread_id == "missing" {
            return Err(ApiError::not_found("That T3 thread was not found."));
        }
        let view = ThreadLinkView {
            state: ThreadLinkState::Ready,
            verified: true,
            link: Some(ThreadLinkTarget {
                environment_id: req.environment_id.unwrap_or_else(|| "local".into()),
                project_id: req.project_id,
                thread_id: req.thread_id,
                linked_at: Utc::now(),
            }),
            title: Some("  Voice\nRefactor\x1b[0m  ".into()),
            problem: None,
        };
        *self.current.lock().unwrap() = view.clone();
        Ok(view)
    }

    async fn clear_thread_link(&self) -> ApiResult<ThreadLinkUnlinkView> {
        let mut current = self.current.lock().unwrap();
        let removed = current.link.is_some();
        *current = ThreadLinkView::unlinked();
        Ok(ThreadLinkUnlinkView { removed })
    }
}

fn app_with(control: Arc<dyn Controller>) -> Router {
    let store = Arc::new(Store::in_memory().unwrap());
    let gate = Arc::new(WriteGate::new(store.clone()));
    let state = Arc::new(DaemonState::new("test", "file"));
    let deps = Arc::new(Deps::minimal(state, control, store, gate));
    ghost_api::router(deps)
}

async fn send(app: &Router, method: Method, path: &str, body: Option<Value>) -> (u16, Value) {
    let mut builder = Request::builder().method(method).uri(path);
    let body = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            Body::from(serde_json::to_vec(&v).unwrap())
        }
        None => Body::empty(),
    };
    let resp = app
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = resp.status().as_u16();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

#[tokio::test]
async fn default_controller_methods_return_503_unavailable() {
    let app = app_with(Arc::new(Unavailable));

    let (s, _) = send(&app, Method::GET, "/thread-link", None).await;
    assert_eq!(s, 503);

    let (s, _) = send(
        &app,
        Method::POST,
        "/thread-link/choices",
        Some(json!({ "project_id": "proj-1" })),
    )
    .await;
    assert_eq!(s, 503);

    let (s, _) = send(
        &app,
        Method::PUT,
        "/thread-link",
        Some(json!({ "project_id": "proj-1", "thread_id": "thr-1" })),
    )
    .await;
    assert_eq!(s, 503);

    let (s, _) = send(&app, Method::DELETE, "/thread-link", None).await;
    assert_eq!(s, 503);
}

#[tokio::test]
async fn thread_link_choices_requires_explicit_project_id_or_absolute_path() {
    let control = Arc::new(FakeThreadLinkControl::new());
    let app = app_with(control.clone());

    // Neither provided: never guess cwd.
    let (s, _) = send(&app, Method::POST, "/thread-link/choices", Some(json!({}))).await;
    assert_eq!(s, 422);

    // Both provided: rejected as ambiguous.
    let (s, _) = send(
        &app,
        Method::POST,
        "/thread-link/choices",
        Some(json!({ "project_id": "proj-1", "project_path": "/tmp/repo" })),
    )
    .await;
    assert_eq!(s, 422);

    // Relative path: rejected so cwd cannot influence resolution.
    for bad_path in [".", "./ghost", "ghost", "   ", "-flag", "/tmp/bad\npath"] {
        let (s, _) = send(
            &app,
            Method::POST,
            "/thread-link/choices",
            Some(json!({ "project_path": bad_path })),
        )
        .await;
        assert_eq!(s, 422, "expected 422 for project_path {bad_path:?}");
    }

    // Invalid project_id syntax: rejected.
    for bad_id in ["", "-flag", "has space", "a/b", "a\\b", "bad\nid"] {
        let (s, _) = send(
            &app,
            Method::POST,
            "/thread-link/choices",
            Some(json!({ "project_id": bad_id })),
        )
        .await;
        assert_eq!(s, 422, "expected 422 for project_id {bad_id:?}");
    }

    // Unknown field rejected.
    let (s, _) = send(
        &app,
        Method::POST,
        "/thread-link/choices",
        Some(json!({ "project_id": "proj-1", "extra": true })),
    )
    .await;
    assert_eq!(s, 422);

    // Valid explicit project_id returns sanitized choices.
    let (s, body) = send(
        &app,
        Method::POST,
        "/thread-link/choices",
        Some(json!({ "project_id": "proj-ghost" })),
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(
        *control.last_selector.lock().unwrap(),
        Some(ThreadLinkProjectSelector::Id("proj-ghost".into()))
    );
    assert_eq!(body["environment_id"], "local");
    assert_eq!(body["project_id"], "proj-ghost");
    assert_eq!(body["choices"][0]["thread_id"], "thr-docs");
    assert_eq!(body["choices"][0]["title"], "Docs rewrite!");
    assert!(body["choices"][0].get("messages").is_none());

    // Valid explicit absolute project_path works.
    let (s, _) = send(
        &app,
        Method::POST,
        "/thread-link/choices",
        Some(json!({ "project_path": "/home/operator/projects/ghost" })),
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(
        *control.last_selector.lock().unwrap(),
        Some(ThreadLinkProjectSelector::Path(PathBuf::from(
            "/home/operator/projects/ghost"
        )))
    );
}

#[tokio::test]
async fn get_put_and_delete_thread_link_validate_and_sanitize() {
    let control = Arc::new(FakeThreadLinkControl::new());
    let app = app_with(control.clone());

    // Initially unlinked.
    let (s, body) = send(&app, Method::GET, "/thread-link", None).await;
    assert_eq!(s, 200);
    assert_eq!(body["state"], "unlinked");
    assert_eq!(body["verified"], false);
    assert!(body["link"].is_null());
    assert!(body["title"].is_null());
    assert!(body["problem"].is_null());

    // PUT requires both project_id and thread_id and validates identifiers.
    let (s, _) = send(
        &app,
        Method::PUT,
        "/thread-link",
        Some(json!({ "thread_id": "thr-1" })),
    )
    .await;
    assert_eq!(s, 422);
    let (s, _) = send(
        &app,
        Method::PUT,
        "/thread-link",
        Some(json!({ "project_id": "proj-1", "thread_id": "-bad" })),
    )
    .await;
    assert_eq!(s, 422);

    // PUT missing thread surfaces controller 404.
    let (s, _) = send(
        &app,
        Method::PUT,
        "/thread-link",
        Some(json!({ "project_id": "proj-ghost", "thread_id": "missing" })),
    )
    .await;
    assert_eq!(s, 404);

    // PUT valid selection saves and returns sanitized title, no messages field.
    let (s, body) = send(
        &app,
        Method::PUT,
        "/thread-link",
        Some(json!({ "project_id": "proj-ghost", "thread_id": "thr-voice" })),
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(body["state"], "ready");
    assert_eq!(body["verified"], true);
    assert_eq!(body["link"]["environment_id"], "local");
    assert_eq!(body["link"]["project_id"], "proj-ghost");
    assert_eq!(body["link"]["thread_id"], "thr-voice");
    assert_eq!(body["title"], "Voice Refactor");
    assert!(body["problem"].is_null());
    assert!(body.get("messages").is_none());

    // GET reflects stored link.
    let (s, body) = send(&app, Method::GET, "/thread-link", None).await;
    assert_eq!(s, 200);
    assert_eq!(body["state"], "ready");
    assert_eq!(body["link"]["thread_id"], "thr-voice");

    // DELETE unlinks explicitly and is idempotent.
    let (s, body) = send(&app, Method::DELETE, "/thread-link", None).await;
    assert_eq!(s, 200);
    assert_eq!(body, json!({ "removed": true }));

    let (s, body) = send(&app, Method::DELETE, "/thread-link", None).await;
    assert_eq!(s, 200);
    assert_eq!(body, json!({ "removed": false }));
}
