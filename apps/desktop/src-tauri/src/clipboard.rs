//! Clipboard helpers and in-memory last dictation state for the Tauri shell.
//!
//! - `clipboard_copy(text)`: copies text via `wl-copy` / `xclip` / `xsel`.
//! - `LastDictation`: keeps the latest finished dictated text in memory for tray `Copy last
//!   dictation`, falling back to `GET /dictation/history?limit=1` when empty.
//! - `receive`: inspects incoming `/events` payloads to update `LastDictation` and trigger
//!   auto-clipboard copy when `copy_to_clipboard == true` on a finished dictation.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Mutex;

use tauri::{AppHandle, Manager};

/// Maximum text length accepted for a single clipboard copy (256 KiB).
pub const MAX_BYTES: usize = 256 * 1024;

/// Scenes in which a dictation is actively starting, recording, or writing.
pub fn dictating(scene: &str) -> bool {
    matches!(scene, "starting" | "listening" | "writing")
}

/// Latest finished dictated text held in memory by the desktop shell.
#[derive(Default)]
pub struct LastDictation(Mutex<Option<String>>);

impl LastDictation {
    pub fn get(&self) -> Option<String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set(&self, text: String) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
    }
}

/// One message from `/events`, plus any finished dictation text to auto-copy.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Received {
    pub payload: String,
    pub clipboard: Option<String>,
}

/// Inspect one `/events` WebSocket message: update `LastDictation` on finished dictations
/// (`typed` / `clipboard`) and return `clipboard` when `copy_to_clipboard` is true.
pub fn receive(last: Option<&LastDictation>, message: &str) -> Received {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(message) else {
        return Received {
            payload: message.to_owned(),
            clipboard: None,
        };
    };
    if v.get("type").and_then(|t| t.as_str()) != Some("dictation") {
        return Received {
            payload: message.to_owned(),
            clipboard: None,
        };
    }
    let scene = v["dictation"]["scene"].as_str().unwrap_or_default();
    let finished = matches!(scene, "typed" | "clipboard");
    let text = v["dictation"]["text"]
        .as_str()
        .filter(|t| !t.trim().is_empty());
    let copy = v["dictation"]["copy_to_clipboard"]
        .as_bool()
        .unwrap_or(false);

    if finished && let Some(words) = text {
        if let Some(store) = last {
            store.set(words.to_owned());
        }
        if copy {
            return Received {
                payload: message.to_owned(),
                clipboard: Some(words.to_owned()),
            };
        }
    }
    Received {
        payload: message.to_owned(),
        clipboard: None,
    }
}

/// Ordered candidate clipboard commands for the active display session.
pub fn tool_candidates(wayland: bool, x11: bool) -> Vec<(&'static str, &'static [&'static str])> {
    let mut out: Vec<(&'static str, &'static [&'static str])> = Vec::new();
    if wayland || !x11 {
        out.push(("wl-copy", &[]));
    }
    if x11 || !wayland {
        out.push(("xclip", &["-selection", "clipboard"]));
        out.push(("xsel", &["--clipboard", "--input"]));
    }
    out
}

/// Pipe `text` to a clipboard CLI tool with stdout/stderr redirected to null so forked
/// selection holders (`wl-copy`, `xclip`) never block waiting for pipe EOF.
fn run_tool(program: &str, args: &[&str], text: &str) -> Result<(), String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| format!("{program} stdin: {e}"))?;
    }
    let status = child.wait().map_err(|e| format!("{program} wait: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} exited with {status}"))
    }
}

/// Copy non-empty text to the Linux clipboard via `wl-copy`, `xclip`, or `xsel`.
pub fn copy_text(text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("Nothing to copy.".into());
    }
    if text.len() > MAX_BYTES {
        return Err("The text is too long to copy.".into());
    }
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
    let mut errors = Vec::new();
    for (prog, args) in tool_candidates(wayland, x11) {
        match run_tool(prog, args, text) {
            Ok(()) => return Ok(()),
            Err(e) => errors.push(e),
        }
    }
    Err(format!(
        "Couldn't copy to clipboard ({})",
        errors.join("; ")
    ))
}

/// Tauri command: copy arbitrary non-empty text (e.g., from History) to the clipboard.
#[tauri::command]
pub fn clipboard_copy(text: String) -> Result<(), String> {
    copy_text(&text)
}

/// Best-effort background clipboard copy for finished dictation auto-copy and tray actions.
pub fn write_clipboard(text: &str) {
    if let Err(e) = copy_text(text) {
        eprintln!("ghost: clipboard: {e}");
    }
}

/// Parse the newest entry's text from a `GET /dictation/history?limit=1` JSON body.
fn latest_history_text(body: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    v.get("entries")?
        .as_array()?
        .first()?
        .get("text")?
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

/// Tray action: copy the latest dictated text (from memory, or fetched from
/// `GET /dictation/history?limit=1` if none has been seen in this session).
pub fn copy_last(app: &AppHandle) {
    if let Some(text) = app.try_state::<LastDictation>().and_then(|s| s.get()) {
        std::thread::spawn(move || write_clipboard(&text));
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let Ok(res) =
            crate::bridge::api_request("GET".into(), "/dictation/history?limit=1".into(), None)
                .await
        else {
            return;
        };
        if !(200..300).contains(&res.status) {
            return;
        }
        let Some(text) = latest_history_text(&res.body) else {
            return;
        };
        if let Some(store) = app.try_state::<LastDictation>() {
            store.set(text.clone());
        }
        let _ = tokio::task::spawn_blocking(move || write_clipboard(&text)).await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dictation_event(scene: &str, text: Option<&str>, copy: bool) -> String {
        serde_json::json!({
            "type": "dictation",
            "dictation": {
                "scene": scene,
                "key": true,
                "level": null,
                "text": text,
                "seconds": 1.0,
                "limit_secs": 600.0,
                "sentence": null,
                "copy_to_clipboard": copy,
            }
        })
        .to_string()
    }

    #[test]
    fn dictating_matches_only_active_scenes() {
        for s in ["starting", "listening", "writing"] {
            assert!(dictating(s), "{s}");
        }
        for s in ["", "typed", "clipboard", "nothing_heard", "stopped"] {
            assert!(!dictating(s), "{s}");
        }
    }

    #[test]
    fn receive_updates_last_dictation_and_auto_copies_when_flagged() {
        let last = LastDictation::default();

        // Previews never populate LastDictation or trigger clipboard copy.
        let r = receive(
            Some(&last),
            &dictation_event("listening", Some("hello"), true),
        );
        assert_eq!(r.clipboard, None);
        assert_eq!(last.get(), None);

        // Finished typed dictation without copy_to_clipboard updates LastDictation only.
        let r = receive(
            Some(&last),
            &dictation_event("typed", Some("Ship it."), false),
        );
        assert_eq!(r.clipboard, None);
        assert_eq!(last.get().as_deref(), Some("Ship it."));

        // Finished clipboard fallback with copy_to_clipboard updates LastDictation AND returns text.
        let r = receive(
            Some(&last),
            &dictation_event("clipboard", Some("Fallback words."), true),
        );
        assert_eq!(r.clipboard.as_deref(), Some("Fallback words."));
        assert_eq!(last.get().as_deref(), Some("Fallback words."));

        // Blank text or non-dictation events do not overwrite LastDictation.
        let r = receive(
            Some(&last),
            &dictation_event("clipboard", Some("   "), true),
        );
        assert_eq!(r.clipboard, None);
        assert_eq!(last.get().as_deref(), Some("Fallback words."));

        let status = r#"{"type":"status","status":{"phase":"passive"}}"#;
        assert_eq!(receive(Some(&last), status).clipboard, None);
        assert_eq!(last.get().as_deref(), Some("Fallback words."));
    }

    #[test]
    fn tool_candidates_respect_display_environment() {
        let wl_only: Vec<&str> = tool_candidates(true, false).iter().map(|t| t.0).collect();
        assert_eq!(wl_only, vec!["wl-copy"]);

        let x11_only: Vec<&str> = tool_candidates(false, true).iter().map(|t| t.0).collect();
        assert_eq!(x11_only, vec!["xclip", "xsel"]);

        let both: Vec<&str> = tool_candidates(true, true).iter().map(|t| t.0).collect();
        assert_eq!(both, vec!["wl-copy", "xclip", "xsel"]);

        let neither: Vec<&str> = tool_candidates(false, false).iter().map(|t| t.0).collect();
        assert_eq!(neither, vec!["wl-copy", "xclip", "xsel"]);
    }

    #[test]
    fn copy_text_rejects_empty_and_oversized() {
        assert!(copy_text("").is_err());
        assert!(copy_text("   \n\t ").is_err());
        assert!(copy_text(&"a".repeat(MAX_BYTES + 1)).is_err());
    }

    #[test]
    fn run_tool_pipes_stdin_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("clip.txt");
        let cmd = format!("cat > '{}'", out.display());
        run_tool("sh", &["-c", &cmd], "hello clipboard").unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "hello clipboard");
    }

    #[test]
    fn latest_history_text_extracts_first_non_empty_entry() {
        let body = r#"{"retention":"days7","entries":[{"id":"1","text":"Newest line."}]}"#;
        assert_eq!(latest_history_text(body).as_deref(), Some("Newest line."));
        assert_eq!(
            latest_history_text(r#"{"retention":"days7","entries":[]}"#),
            None
        );
        assert_eq!(latest_history_text("not json"), None);
    }
}
