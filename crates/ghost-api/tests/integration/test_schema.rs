//! The committed `packages/api/openapi.json` matches `ghost_api::openapi::document()` byte for
//! byte once pretty-printed. Regenerate with `make api-schema`.

use serde_json::Value;

fn committed() -> Value {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/api/openapi.json");
    serde_json::from_str(&std::fs::read_to_string(&path).expect("packages/api/openapi.json"))
        .unwrap()
}

#[test]
fn the_committed_document_is_current() {
    let ours = ghost_api::openapi::document();
    let theirs = committed();
    assert_eq!(
        ours, theirs,
        "packages/api/openapi.json is stale: run `make api-schema`"
    );
}

#[test]
fn openapi_contract_exposes_dictation_routes_and_events() {
    let doc = ghost_api::openapi::document();
    let paths: Vec<&str> = doc["paths"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    for p in [
        "/health",
        "/status",
        "/listening",
        "/devices",
        "/settings",
        "/dictation",
        "/dictation/start",
        "/dictation/stop",
        "/dictation/toggle",
        "/dictation/cancel",
        "/dictation/key",
        "/speech-models",
        "/passwords",
        "/reports",
        "/uninstall",
    ] {
        assert!(paths.contains(&p), "missing path {p}");
    }
    let schemas = doc["components"]["schemas"].as_object().unwrap();
    for s in [
        "StatusEvent",
        "LogEvent",
        "DictationEvent",
        "DictationLiveView",
        "DictationScene",
    ] {
        assert!(schemas.contains_key(s), "missing schema {s}");
    }
}
