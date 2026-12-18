use axum::http::{Method, StatusCode};
use ghost_api::Phase;
use serde_json::json;

use crate::common::{World, req};

#[tokio::test]
async fn health_status_devices_listening_and_settings_round_trip() {
    let w = World::new();
    w.state.set_phase(Phase::Passive);
    w.state.set_models_ready(true);
    let app = w.app();

    let (st, body) = req(&app, Method::GET, "/health", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["ok"], true);

    let (st, body) = req(&app, Method::GET, "/status", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["phase"], "passive");
    assert_eq!(body["models_ready"], true);

    let (st, body) = req(&app, Method::GET, "/devices", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["inputs"].as_array().unwrap().len(), 1);
    assert_eq!(body["outputs"].as_array().unwrap().len(), 1);

    let (st, body) = req(
        &app,
        Method::PUT,
        "/listening",
        Some(json!({ "listening": false, "minutes": 15 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["listening"], false);
    assert!(body["until"].is_string());

    let (st, body) = req(
        &app,
        Method::PUT,
        "/settings",
        Some(json!({ "values": { "GHOST_CHIME": "0", "GHOST_INPUT_DEVICE": "mic.usb" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["applied"], json!(["GHOST_CHIME"]));
    assert_eq!(body["restart_required"], json!(["GHOST_INPUT_DEVICE"]));

    // Secrets cannot be saved via /settings.
    let (st, _) = req(
        &app,
        Method::PUT,
        "/settings",
        Some(json!({ "values": { "OPENROUTER_API_KEY": "sk-secret" } })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}
