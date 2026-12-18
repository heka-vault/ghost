use axum::http::{Method, StatusCode};
use serde_json::json;

use crate::common::{World, req};

#[tokio::test]
async fn passwords_are_write_only_and_never_returned() {
    let w = World::new();
    let app = w.app();
    let secret = "sk-or-secret-value-9876543210";

    let (st, body) = req(
        &app,
        Method::PUT,
        "/passwords/OPENROUTER_API_KEY",
        Some(json!({ "value": secret })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["set"], true);
    assert!(!body.to_string().contains(secret));

    let (st, list) = req(&app, Method::GET, "/passwords", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(!list.to_string().contains(secret));
    let entry = list["passwords"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "OPENROUTER_API_KEY")
        .unwrap();
    assert_eq!(entry["set"], true);
    assert_eq!(entry["in_vault"], true);

    let (st, del) = req(&app, Method::DELETE, "/passwords/OPENROUTER_API_KEY", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(del["set"], false);
}
