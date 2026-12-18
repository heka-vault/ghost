//! The committed `packages/api/openapi.json` is the document this crate generates, byte for
//! byte once both are pretty-printed: it is the contract `packages/client-ts` is generated
//! from (ADR 0013, ADR 0039). Regenerate with `make api-schema`.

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
fn openapi_contract_enforces_required_fields_routes_and_terminology() {
    let doc = ghost_api::openapi::document();
    // Every key route and event schema is present.
    let paths: Vec<&str> = doc["paths"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    for p in [
        "/status",
        "/wake",
        "/sleep",
        "/listening",
        "/session/say",
        "/proposals/pending/confirm",
        "/audit",
        "/sources",
        "/apps",
        "/catalog",
        "/permissions",
        "/policy",
        "/settings",
        "/devices",
        "/events/schema",
    ] {
        assert!(paths.contains(&p), "{p}");
    }
    let schemas = doc["components"]["schemas"].as_object().unwrap();
    assert!(schemas.contains_key("StatusEvent") && schemas.contains_key("LogEvent"));

    // Fields the daemon always writes stay required in the schema.
    for (name, field) in [
        ("Status", "apps"),
        ("Status", "build"),
        ("WatchingView", "watches"),
        ("HookInfo", "accepted"),
        ("ModelConnectionView", "values"),
        ("PermissionsView", "block"),
        ("AppAction", "conditional"),
    ] {
        let required = doc["components"]["schemas"][name]["required"]
            .as_array()
            .unwrap_or_else(|| panic!("{name} has no required list"));
        assert!(
            required.iter().any(|v| v == field),
            "{name}.{field} must be required"
        );
    }

    // No retired words (ADR 0022, ADR 0034, ADR 0035) in the contract or generated TS client.
    let text = serde_json::to_string(&doc).unwrap();
    assert!(!text.contains("mcp.json"));
    assert!(!text.to_lowercase().contains("ability"));
    assert!(!text.to_lowercase().contains("department"));
    assert!(!text.contains("\"is_default\""));
    for model in ["PendingProposal", "AuditEntry"] {
        assert!(
            doc["components"]["schemas"][model]["properties"]
                .as_object()
                .unwrap()
                .contains_key("source")
        );
    }
    let client = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/client-ts/src/index.ts");
    let client = std::fs::read_to_string(client).expect("packages/client-ts/src/index.ts");
    assert!(!client.contains("mcp.json"));
    assert!(!client.to_lowercase().contains("department"));
}
