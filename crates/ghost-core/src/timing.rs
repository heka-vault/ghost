//! The kinds of record in `latency.jsonl` (#197). A turn's record (`voice`, `text`,
//! `opening`, `system`, and the realtime voice's own exchanges) is what the latency log
//! was made for; beside them are the records of what happens outside a turn: the
//! daemon's start, each wake, each dictation and each run with nobody there. Numbers,
//! counts and Ghost's own fixed names only, never words.
//!
//! Every reader that reads turns asks [`is_turn`] first, so the other kinds never land in a
//! turn's median.

use serde_json::Value;

// What each kind holds (all durations in milliseconds, `_ms`):
//
// - `startup`: `api_ms`, `models_ms`, `listening_ms` (null when the passive listener did
//   not run within a minute: listening off, file wake, no microphone), `model_tries`,
//   `wake_mode`, and `loads`, one `{ms, bytes}` per part by Ghost's own name
//   (`onnxruntime`, `parakeet`, `kokoro`, `kokoro_windowed`, `smart_turn`, `wake`).
// - `wake`: `via` (`detector` or `transcript`), `woke`; for the detector `model` (`hey` or
//   `address`), `score`, `threshold`, `weak`, `checks`, `check_ms`, `check_final_ms`,
//   `decide_ms`, `read_ms`, `match_ms`; then `session_ms` and `first_sound_ms`, from the
//   hit (or the match) to the session open and to Ghost's voice.
// - `dictation`: `origin`, `outcome`, `reason`, `first_frame_ms`, `mic_ms`, `open_ms`,
//   `recorded_secs`, `pieces`, `pieces_read_ms`, `piece_read_max_ms`, `last_read_ms`,
//   `last_queue_ms`, `tidy` and `tidy_ms`, `deliver_ms`, `wait_ms`, `chars` (a count).
// - `run`: `ended`, `asked`, `duration_ms`, `model_calls`, `tool_calls`, `retries`,
//   `set_aside` (a count), `notified`.

/// The daemon's start: from the process's start to the API, the speech models and the
/// passive listener, with each model's load.
pub const STARTUP: &str = "startup";
/// A wake: the detector's hit (or the transcript's match), Parakeet's check, the session
/// opening and Ghost's first sound; a hit the check refused is one too.
pub const WAKE: &str = "wake";
/// A dictation that recorded and was read.
pub const DICTATION: &str = "dictation";
/// A run with nobody there (ADR 0047), scheduled or asked.
pub const RUN: &str = "run";

/// The kinds that are not a turn's, in the order `ghostd latency` lists them.
pub const OTHER_KINDS: [&str; 4] = [STARTUP, WAKE, DICTATION, RUN];

/// A record's `kind`, when it has one.
pub fn kind(record: &Value) -> Option<&str> {
    record.get("kind").and_then(Value::as_str)
}

/// Whether a record is one the turn readers read: anything but [`OTHER_KINDS`], so the
/// records written before #197, and the realtime voice's, are read as they always were.
pub fn is_turn(record: &Value) -> bool {
    !kind(record).is_some_and(|k| OTHER_KINDS.contains(&k))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_the_new_kinds_are_not_turns() {
        for k in ["voice", "text", "opening", "system", "realtime"] {
            assert!(is_turn(&json!({"kind": k})), "{k}");
        }
        assert!(
            is_turn(&json!({"turn": 1})),
            "a record with no kind is read as before"
        );
        for k in OTHER_KINDS {
            assert!(!is_turn(&json!({"kind": k})), "{k}");
        }
    }
}
