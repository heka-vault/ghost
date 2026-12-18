//! OpenAPI document generation for the dictation control API.

use ghost_core::time::OffsetDateTime;
use serde_json::Value;
use utoipa::openapi::{Info, OpenApi};
use utoipa::{PartialSchema, ToSchema};

use crate::error::{HTTPValidationError, ValidationError};
use crate::models::Status;

#[derive(ToSchema)]
pub struct StatusEvent {
    #[serde(default)]
    #[schema(value_type = String, default = "status")]
    pub r#type: String,
    pub status: Status,
}

#[derive(ToSchema)]
pub struct LogEvent {
    #[serde(default)]
    #[schema(value_type = String, default = "log")]
    pub r#type: String,
    pub level: String,
    pub message: String,
    pub at: OffsetDateTime,
}

#[derive(ToSchema)]
pub struct DictationEvent {
    #[serde(default)]
    #[schema(value_type = String, default = "dictation")]
    pub r#type: String,
    pub dictation: crate::dictation::DictationLiveView,
}

#[derive(ToSchema)]
#[serde(untagged)]
#[schema(discriminator(property_name = "type", mapping(
    ("status" = "#/components/schemas/StatusEvent"),
    ("log" = "#/components/schemas/LogEvent"),
    ("dictation" = "#/components/schemas/DictationEvent"),
)))]
pub enum Event {
    Status(StatusEvent),
    Log(LogEvent),
    Dictation(DictationEvent),
}

/// Populate OpenAPI info and event schemas.
pub fn finish(mut api: OpenApi) -> OpenApi {
    api.info = Info::new(crate::app::TITLE, crate::models::API_VERSION);
    api.info.description = Some(crate::app::DESCRIPTION.to_string());
    let components = api.components.get_or_insert_default();
    for (name, schema) in [
        ("HTTPValidationError", HTTPValidationError::schema()),
        ("ValidationError", ValidationError::schema()),
        ("StatusEvent", StatusEvent::schema()),
        ("LogEvent", LogEvent::schema()),
        ("DictationEvent", DictationEvent::schema()),
        (
            "DictationLiveView",
            crate::dictation::DictationLiveView::schema(),
        ),
        ("DictationScene", crate::dictation::DictationScene::schema()),
        ("StyleBucket", crate::dictation::StyleBucket::schema()),
        ("ClipboardMode", crate::dictation::ClipboardMode::schema()),
        (
            "HistoryRetention",
            crate::dictation::HistoryRetention::schema(),
        ),
        ("DeliveryKind", crate::dictation::DeliveryKind::schema()),
    ] {
        components.schemas.entry(name.to_string()).or_insert(schema);
    }
    api
}

/// Render OpenAPI document with deterministically sorted JSON keys.
pub fn to_json(api: &OpenApi) -> Value {
    sorted(serde_json::to_value(api).unwrap_or(Value::Null))
}

fn sorted(v: Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut pairs: Vec<(String, Value)> = m.into_iter().collect();
            pairs.sort_by(|a, b| a.0.cmp(&b.0));
            let mut out = serde_json::Map::new();
            for (k, v) in pairs {
                out.insert(k, sorted(v));
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.into_iter().map(sorted).collect()),
        other => other,
    }
}

/// Export OpenAPI JSON with minimal/unavailable backing (used by `ghost-api-export`).
pub fn document() -> Value {
    use std::sync::Arc;

    use crate::controller::Unavailable;
    use crate::deps::Deps;
    use crate::state::DaemonState;

    let state = Arc::new(DaemonState::new("schema"));
    let deps = Arc::new(Deps::minimal(state, Arc::new(Unavailable)));
    let (_, api) = crate::app::create_app(deps);
    to_json(&api)
}
