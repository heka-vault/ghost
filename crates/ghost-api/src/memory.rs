//! What Ghost's memory is made of (#196): `GET /memory` now, `GET /memory/history` as the
//! daemon's 15-minute samples. Numbers and Ghost's own model names only: never words,
//! paths, an app's or a model's text.

use axum::Json;
use axum::extract::{Query, State};
use chrono::{Duration, Utc};
use ghost_core::memory;
use serde::Deserialize;
use utoipa::IntoParams;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::deps::SharedDeps;
use crate::error::{ApiError, ApiResult, HTTPValidationError};
use crate::models::{
    MemoryHeapView, MemoryHistoryView, MemoryProcessView, MemorySampleView, MemoryTasksView,
    MemoryView, ModelLoadView,
};

/// Tasks alive on the runtime and its workers; None outside one (a test without it).
fn tasks() -> Option<MemoryTasksView> {
    let handle = tokio::runtime::Handle::try_current().ok()?;
    let m = handle.metrics();
    Some(MemoryTasksView {
        alive: m.num_alive_tasks() as u64,
        workers: m.num_workers() as u64,
    })
}

/// The view of a snapshot, the models' loads and the runtime's tasks.
pub fn view(
    s: &memory::Snapshot,
    loads: Vec<memory::Load>,
    tasks: Option<MemoryTasksView>,
) -> MemoryView {
    let p = s.process;
    MemoryView {
        at: Utc::now(),
        process: MemoryProcessView {
            resident: p.resident,
            anonymous: p.anonymous,
            file: p.file,
            swapped: p.swapped,
            peak_resident: p.peak_resident,
            threads: p.threads,
            open_files: p.open_files,
        },
        heap: s.heap.map(|h| MemoryHeapView {
            in_use: h.in_use,
            free: h.free,
            mapped: h.mapped,
        }),
        rust_heap: s.rust_heap,
        native_heap: s
            .heap
            .zip(s.rust_heap)
            .map(|(h, rust)| h.in_use.saturating_sub(rust)),
        tasks,
        models: loads
            .into_iter()
            .map(|l| ModelLoadView {
                model: l.model,
                ms: l.ms,
                bytes: l.bytes,
            })
            .collect(),
    }
}

/// What Ghost's memory is made of now: the process, the heap (glibc's and Rust's), the
/// runtime's tasks, and what each speech model cost to load.
#[utoipa::path(get, path = "/memory", operation_id = "memory_memory_get", tag = "developer",
    summary = "Memory",
    description = "What Ghost's memory is made of now: the process as the kernel sees it, glibc's heap (in use and held free), what Ghost's own Rust code holds, the async runtime's live tasks, and what each speech model cost to load. Numbers only.",
    responses((status = 200, description = "Successful Response", body = MemoryView)))]
async fn memory_now(State(deps): State<SharedDeps>) -> Json<MemoryView> {
    Json(view(
        &memory::snapshot(),
        deps.control.model_loads(),
        tasks(),
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct HistoryQuery {
    /// Hours back from now, at most a week (168); a day when left out.
    pub hours: Option<i64>,
}

/// The daemon's memory samples, one every 15 minutes, kept a week.
#[utoipa::path(get, path = "/memory/history", operation_id = "memory_history_memory_history_get", tag = "developer",
    summary = "Memory history",
    description = "The daemon's memory samples, one every 15 minutes, kept for a week, oldest first: so growth shows as a line. Numbers only.",
    params(HistoryQuery),
    responses((status = 200, description = "Successful Response", body = MemoryHistoryView),
              (status = 422, description = "Validation Error", body = HTTPValidationError)))]
async fn memory_history(
    State(deps): State<SharedDeps>,
    Query(q): Query<HistoryQuery>,
) -> ApiResult<Json<MemoryHistoryView>> {
    let hours = q.hours.unwrap_or(24);
    if !(1..=memory::SAMPLES_KEPT_DAYS * 24).contains(&hours) {
        return Err(ApiError::invalid(
            &["query", "hours"],
            "from 1 to 168 hours",
            "value_error",
        ));
    }
    let samples = deps
        .store
        .memory_samples_since(Utc::now() - Duration::hours(hours))
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(MemoryHistoryView {
        every_secs: memory::SAMPLE_EVERY_SECS,
        samples: samples
            .into_iter()
            .map(|s| MemorySampleView {
                at: s.at,
                resident: s.resident,
                anonymous: s.anonymous,
                swapped: s.swapped,
                heap_in_use: s.heap_in_use,
                heap_free: s.heap_free,
                rust_heap: s.rust_heap,
                threads: s.threads,
                open_files: s.open_files,
                tasks: s.tasks,
            })
            .collect(),
    }))
}

pub fn router() -> OpenApiRouter<SharedDeps> {
    OpenApiRouter::new()
        .routes(routes!(memory_now))
        .routes(routes!(memory_history))
}

/// The runtime's live tasks, for the daemon's own samples.
pub fn alive_tasks() -> Option<u64> {
    tasks().map(|t| t.alive)
}
