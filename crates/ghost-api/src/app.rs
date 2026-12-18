//! Dictation-only HTTP + WebSocket routes over the local Unix socket.

use std::collections::{BTreeMap, BTreeSet};

use axum::Json;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::response::Response;
use axum::routing::get;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::deps::{Deps, SharedDeps};
use crate::error::{ApiError, ApiResult, Body, HTTPValidationError};
use crate::models::{
    AudioInputBody, DevicesView, ListeningRequest, ListeningView, SECRET_KEYS, SETTINGS_KEYS,
    SettingsResult, SettingsUpdate, SettingsView, Status,
};
use crate::passwords::secret_states;

pub const TITLE: &str = "Ghost control API";
pub const DESCRIPTION: &str = "Local dictation control surface for ghostd over a Unix socket. Desktop shell and CLI talk to this; live events stream over /events.";

pub fn status_snapshot(deps: &Deps) -> Status {
    deps.state.status()
}

/// Health check.
#[utoipa::path(get, path = "/health", operation_id = "health_health_get",
    tag = "health", summary = "Health check",
    responses((status = 200, description = "Successful Response", body = Value)))]
async fn health() -> Json<Value> {
    Json(json!({ "ok": true }))
}

/// Current daemon status.
#[utoipa::path(get, path = "/status", operation_id = "status_status_get",
    tag = "status", summary = "Current daemon status",
    responses((status = 200, description = "Successful Response", body = Status)))]
async fn status(State(deps): State<SharedDeps>) -> Json<Status> {
    Json(status_snapshot(&deps))
}

/// Current listening state.
#[utoipa::path(get, path = "/listening", operation_id = "get_listening_listening_get",
    tag = "listening", summary = "Whether Ghost is listening",
    responses((status = 200, description = "Successful Response", body = ListeningView)))]
async fn get_listening(State(deps): State<SharedDeps>) -> Json<ListeningView> {
    let nl = deps.state.not_listening();
    Json(ListeningView {
        listening: nl.is_none(),
        until: nl.and_then(|n| n.until),
    })
}

/// Toggle listening (command-triggered dictation).
#[utoipa::path(put, path = "/listening", operation_id = "set_listening_listening_put",
    tag = "listening", summary = "Turn listening on or off",
    request_body = ListeningRequest,
    responses(
        (status = 200, description = "Successful Response", body = ListeningView),
        (status = 422, description = "Validation Error", body = HTTPValidationError),
    ))]
async fn set_listening(
    State(deps): State<SharedDeps>,
    Body(body): Body<ListeningRequest>,
) -> ApiResult<Json<ListeningView>> {
    let nl = deps
        .controller
        .set_listening(body.listening, body.minutes)
        .await
        .map_err(ApiError::unavailable)?;
    Ok(Json(ListeningView {
        listening: nl.is_none(),
        until: nl.and_then(|n| n.until),
    }))
}

fn devices_snapshot(deps: &Deps) -> DevicesView {
    let (inputs, outputs) = deps.devices.as_ref().map(|d| d.list()).unwrap_or_default();
    let env = deps.environ();
    let current_input = env
        .get("GHOST_INPUT_DEVICE")
        .filter(|s| !s.trim().is_empty())
        .cloned();
    let current_output = env
        .get("GHOST_OUTPUT_DEVICE")
        .filter(|s| !s.trim().is_empty())
        .cloned();
    DevicesView {
        inputs,
        outputs,
        current_input,
        current_output,
    }
}

/// Available PipeWire audio inputs and outputs.
#[utoipa::path(get, path = "/devices", operation_id = "devices_devices_get",
    tag = "devices", summary = "Audio inputs and outputs",
    responses((status = 200, description = "Successful Response", body = DevicesView)))]
async fn devices(State(deps): State<SharedDeps>) -> Json<DevicesView> {
    Json(devices_snapshot(&deps))
}

/// Available PipeWire audio inputs and outputs (alias for Settings mic picker).
#[utoipa::path(get, path = "/audio/devices", operation_id = "audio_devices_get",
    tag = "devices", summary = "List audio devices",
    responses((status = 200, description = "Successful Response", body = DevicesView)))]
async fn audio_devices(State(deps): State<SharedDeps>) -> Json<DevicesView> {
    Json(devices_snapshot(&deps))
}

/// Select the active microphone input device (persisted in `settings.env` and applied live).
#[utoipa::path(put, path = "/audio/input", operation_id = "audio_input_set",
    tag = "devices", summary = "Select audio input device",
    request_body = AudioInputBody,
    responses(
        (status = 200, description = "Successful Response", body = DevicesView),
        (status = 422, description = "Validation Error", body = HTTPValidationError),
    ))]
async fn audio_input_set(
    State(deps): State<SharedDeps>,
    Body(body): Body<AudioInputBody>,
) -> ApiResult<Json<DevicesView>> {
    let chosen = body
        .device
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut values = BTreeMap::new();
    values.insert("GHOST_INPUT_DEVICE".to_string(), chosen);
    if let Some(path) = &deps.settings_path {
        ghost_core::envfile::update_env(path, &values, 0o600)
            .map_err(|e| ApiError::internal(e.to_string()))?;
    }
    deps.controller.apply_settings(&values);
    Ok(Json(devices_snapshot(&deps)))
}

/// Read editable settings from `settings.env`.
#[utoipa::path(get, path = "/settings", operation_id = "get_settings_settings_get",
    tag = "settings", summary = "Read settings",
    responses((status = 200, description = "Successful Response", body = SettingsView)))]
async fn get_settings(State(deps): State<SharedDeps>) -> Json<SettingsView> {
    let saved = deps.settings();
    let env = deps.environ();
    let mut values = BTreeMap::new();
    for key in SETTINGS_KEYS {
        if let Some(v) = saved.get(key).or_else(|| env.get(key)) {
            values.insert(key.to_string(), v.clone());
        }
    }
    let path = deps
        .settings_path
        .as_ref()
        .map(|p| crate::passwords::tilde(p))
        .unwrap_or_default();
    Json(SettingsView {
        path,
        values,
        secrets: secret_states(&deps),
    })
}

/// Update editable settings in `settings.env` and apply live where supported.
#[utoipa::path(put, path = "/settings", operation_id = "update_settings_settings_put",
    tag = "settings", summary = "Update settings",
    request_body = SettingsUpdate,
    responses(
        (status = 200, description = "Successful Response", body = SettingsResult),
        (status = 422, description = "Validation Error", body = HTTPValidationError),
    ))]
async fn update_settings(
    State(deps): State<SharedDeps>,
    Body(body): Body<SettingsUpdate>,
) -> ApiResult<Json<SettingsResult>> {
    let allowed: BTreeSet<&str> = SETTINGS_KEYS.into_iter().collect();
    let secrets: BTreeSet<&str> = SECRET_KEYS.into_iter().collect();
    for key in body.values.keys() {
        if secrets.contains(key.as_str()) {
            return Err(ApiError::new(
                400,
                format!("{key} is a password; save it through /passwords/{key}"),
            ));
        }
        if !allowed.contains(key.as_str()) {
            return Err(ApiError::new(400, format!("unknown setting '{key}'")));
        }
    }
    let path = deps
        .settings_path
        .as_ref()
        .ok_or_else(|| ApiError::unavailable("settings.env path is not configured"))?;
    ghost_core::envfile::update_env(path, &body.values, 0o600)
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let saved: Vec<String> = body.values.keys().cloned().collect();
    let applied = deps.controller.apply_settings(&body.values);
    let applied_set: BTreeSet<&str> = applied.iter().map(String::as_str).collect();
    let restart_required: Vec<String> = saved
        .iter()
        .filter(|k| !applied_set.contains(k.as_str()))
        .cloned()
        .collect();
    Ok(Json(SettingsResult {
        saved,
        applied,
        restart_required,
    }))
}

/// Header marking the desktop shell's composer WebSocket connection (`X-Ghost-Composer: 1`).
pub const COMPOSER_HEADER: &str = "x-ghost-composer";

struct ComposerFlag(bool);

impl<S: Send + Sync> FromRequestParts<S> for ComposerFlag {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let is_composer = parts
            .headers
            .get(COMPOSER_HEADER)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| matches!(v.trim(), "1" | "true" | "yes"));
        Ok(Self(is_composer))
    }
}

async fn events_ws(
    State(deps): State<SharedDeps>,
    ComposerFlag(is_composer): ComposerFlag,
    ws: WebSocketUpgrade,
) -> Response {
    ws.on_upgrade(move |socket| serve_events(socket, deps, is_composer))
}

async fn serve_events(mut socket: WebSocket, deps: SharedDeps, is_composer: bool) {
    let mut bus_rx = deps.state.bus.subscribe();
    let mut dict_rx = if is_composer {
        deps.state.dictation_composer()
    } else {
        deps.state.dictation_live()
    };

    // Initial status snapshot on connect.
    if let Ok(initial) = serde_json::to_string(&crate::models::Event::Status {
        status: status_snapshot(&deps),
    }) && socket.send(Message::Text(initial.into())).await.is_err()
    {
        return;
    }

    loop {
        tokio::select! {
            msg = bus_rx.recv() => match msg {
                Ok(text) => {
                    if socket.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            },
            msg = dict_rx.recv() => match msg {
                Ok(text) => {
                    if socket.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(Message::Ping(p))) => {
                    if socket.send(Message::Pong(p)).await.is_err() {
                        break;
                    }
                }
                Some(Ok(_)) => {}
                Some(Err(_)) => break,
            }
        }
    }
}

/// Build the Axum router and OpenAPI spec from `deps`.
pub fn create_app(deps: SharedDeps) -> (axum::Router, utoipa::openapi::OpenApi) {
    let (router, api) = OpenApiRouter::new()
        .routes(routes!(health))
        .routes(routes!(status))
        .routes(routes!(get_listening, set_listening))
        .routes(routes!(devices))
        .routes(routes!(audio_devices))
        .routes(routes!(audio_input_set))
        .routes(routes!(get_settings, update_settings))
        .merge(crate::dictation::router())
        .merge(crate::speech_models::router())
        .merge(crate::passwords::router())
        .merge(crate::reports::router())
        .merge(crate::uninstall::router())
        .split_for_parts();

    let router = router.route("/events", get(events_ws)).with_state(deps);

    (router, crate::openapi::finish(api))
}
