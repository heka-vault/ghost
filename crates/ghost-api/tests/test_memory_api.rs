//! What Ghost's memory is made of (#196): the process, the heap, the runtime's tasks, the
//! models' loads, and the samples kept every 15 minutes. Numbers only.

mod common;

use chrono::{Duration, Utc};
use common::World;
use ghost_core::memory::{Sample, snapshot};

#[tokio::test]
async fn memory_reports_the_process_the_heap_and_the_models() {
    let w = World::new();
    let got = w.client().get("/memory").await;
    assert_eq!(got.status, 200, "{}", got.text);
    assert!(got["process"]["resident"].as_u64().unwrap() > 0);
    assert!(got["process"]["anonymous"].as_u64().unwrap() > 0);
    assert!(got["process"]["threads"].as_u64().unwrap() >= 1);
    assert!(got["process"]["open_files"].as_u64().unwrap() >= 1);
    assert!(got["tasks"]["alive"].as_u64().is_some());
    assert_eq!(got["models"][0]["model"], "parakeet");
    assert_eq!(got["models"][0]["ms"], 1900);
    assert_eq!(got["models"][0]["bytes"], 2u64 << 30);
    // Nothing in it is text but Ghost's own model names.
    let object = got.json.as_object().unwrap().clone();
    let keys: Vec<&str> = object.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "at",
            "heap",
            "models",
            "native_heap",
            "process",
            "rust_heap",
            "tasks"
        ]
    );
}

#[tokio::test]
async fn memory_history_reads_the_kept_samples_back_within_a_week() {
    let w = World::new();
    let s = snapshot();
    for hours in [30, 2, 1] {
        w.store
            .add_memory_sample(&Sample::new(
                Utc::now() - Duration::hours(hours),
                &s,
                Some(7),
            ))
            .unwrap();
    }
    let c = w.client();
    let day = c.get("/memory/history").await;
    assert_eq!(day.status, 200, "{}", day.text);
    assert_eq!(day["every_secs"], 900);
    let samples = day["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 2, "a day by default");
    assert_eq!(samples[0]["tasks"], 7);
    assert!(
        samples[0]["at"].as_str() < samples[1]["at"].as_str(),
        "oldest first"
    );
    assert_eq!(
        c.get("/memory/history?hours=48").await["samples"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(c.get("/memory/history?hours=0").await.status, 422);
    assert_eq!(c.get("/memory/history?hours=169").await.status, 422);
}
