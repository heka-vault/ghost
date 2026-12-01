//! The window's way to the daemon: the WebView cannot open a Unix socket, so `api_request`
//! forwards one HTTP call over it, and `events_start` keeps a WebSocket to `/events` open
//! and re-emits every message as a Tauri event. The tray's tooltip follows the phase.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper_util::client::legacy::Client;
use hyperlocal::{UnixClientExt, UnixConnector, Uri};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

pub fn socket_path() -> std::path::PathBuf {
    ghost_api::server::default_socket_path()
}

#[derive(Serialize)]
pub struct ApiResponse {
    pub status: u16,
    pub body: String,
}

/// One HTTP request to the daemon over the socket. Errors are strings for the frontend.
#[tauri::command]
pub async fn api_request(
    method: String,
    path: String,
    body: Option<String>,
) -> Result<ApiResponse, String> {
    let client: Client<UnixConnector, Full<Bytes>> = Client::unix();
    let uri: hyper::Uri = Uri::new(socket_path(), &path).into();
    let req = hyper::Request::builder()
        .method(method.as_str())
        .uri(uri)
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(body.unwrap_or_default())))
        .map_err(|e| e.to_string())?;
    let res = client.request(req).await.map_err(|e| {
        eprintln!("ghost: {method} {path}: {e}");
        format!("ghostd not reachable: {e}")
    })?;
    let status = res.status().as_u16();
    let bytes = res
        .into_body()
        .collect()
        .await
        .map_err(|e| e.to_string())?
        .to_bytes();
    Ok(ApiResponse {
        status,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    })
}

pub struct EventsRunning(pub Arc<AtomicBool>);

/// Keep the /events WebSocket open; emit `ghost://event` per message, `ghost://closed` on
/// disconnect, and retry until the app exits. Idempotent: a second call is a no-op.
#[tauri::command]
pub async fn events_start(app: AppHandle, running: State<'_, EventsRunning>) -> Result<(), String> {
    if running.0.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let flag = running.0.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            match tokio::net::UnixStream::connect(socket_path()).await {
                Ok(stream) => {
                    eprintln!("ghost: connected to {}", socket_path().display());
                    let req = hyper::Request::builder()
                        .uri("ws://ghost/events")
                        .header("Host", "ghost")
                        .header("Connection", "Upgrade")
                        .header("Upgrade", "websocket")
                        .header("Sec-WebSocket-Version", "13")
                        .header(
                            "Sec-WebSocket-Key",
                            tokio_tungstenite::tungstenite::handshake::client::generate_key(),
                        )
                        .body(())
                        .unwrap();
                    match tokio_tungstenite::client_async(req, stream).await {
                        Ok((mut ws, _)) => {
                            while let Some(Ok(msg)) = ws.next().await {
                                if let tokio_tungstenite::tungstenite::Message::Text(t) = msg {
                                    let _ = app.emit("ghost://event", t.to_string());
                                    update_tray(&app, &t);
                                }
                            }
                            eprintln!("ghost: event stream closed");
                        }
                        Err(e) => eprintln!("ghost: websocket handshake failed: {e}"),
                    }
                }
                Err(e) => eprintln!("ghost: cannot reach {}: {e}", socket_path().display()),
            }
            let _ = app.emit("ghost://closed", ());
            if !flag.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1500)).await;
        }
    });
    Ok(())
}

/// Whether an event is a dictation starting into Ghost's own window.
fn dictation_opens_window(v: &serde_json::Value) -> bool {
    v.get("type").and_then(|t| t.as_str()) == Some("dictation")
        && v.get("dictation").is_some_and(|d| {
            d.get("into").and_then(|i| i.as_str()) == Some("ghost")
                && d.get("scene").and_then(|s| s.as_str()) == Some("starting")
        })
}

/// Tray tooltip follows the daemon's phase; cheap to parse here rather than round-trip.
fn update_tray(app: &AppHandle, payload: &str) {
    let v: serde_json::Value = match serde_json::from_str(payload) {
        Ok(v) => v,
        Err(_) => return,
    };
    // "Ghost, open the app" (ADR 0059): the window comes to the operator's workspace.
    if v.get("type").and_then(|t| t.as_str()) == Some("show_app") {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || crate::tray::show_window(&handle));
        return;
    }
    // A dictation into Ghost's own window (ADR 0077 as amended 2026-12-01): the window
    // comes forward as it starts, the same way. Only the scene and where it goes are read.
    if dictation_opens_window(&v) {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || crate::tray::show_window(&handle));
        return;
    }
    if v.get("type").and_then(|t| t.as_str()) == Some("dictation") {
        return; // about fifteen a second while recording: nothing here for the tray
    }
    let phase = v
        .get("phase")
        .or_else(|| v.get("status").and_then(|s| s.get("phase")))
        .and_then(|p| p.as_str());
    // ADR 0057: a status says whether the microphone is open; the tray shows it.
    // The first message is a bare Status; later ones are `{type: "status", status}`.
    let status = v.get("status").unwrap_or(&v);
    if let Some(off) = status.get("not_listening") {
        crate::tray::show_listening(app, !off.is_null());
    }
    // The mark's state in the tray: the phase, and amber while a change waits for a yes.
    let pending = status.get("pending").map(|p| !p.is_null());
    if phase.is_some() || pending.is_some() {
        crate::tray::show_phase(app, phase, pending);
    }
    let quiet = crate::tray::NOT_LISTENING.load(std::sync::atomic::Ordering::SeqCst);
    if let (Some(phase), Some(tray)) = (phase, app.tray_by_id("main")) {
        let label = match phase {
            "passive" if quiet => "Ghost: not listening (mic off)",
            "passive" => "Ghost: waiting for \"Hey Ghost\"",
            "listening" => "Ghost: listening",
            "thinking" => "Ghost: thinking",
            "speaking" => "Ghost: speaking",
            "starting" => "Ghost: starting",
            other => other,
        };
        let _ = tray.set_tooltip(Some(label));
    }
}

#[cfg(test)]
mod tests {
    use super::dictation_opens_window;
    use serde_json::json;

    #[test]
    fn only_a_dictation_starting_into_ghosts_window_brings_it_forward() {
        let view = |scene: &str, into: &str| json!({"type": "dictation", "dictation": {"scene": scene, "into": into}});
        assert!(dictation_opens_window(&view("starting", "ghost")));
        assert!(!dictation_opens_window(&view("listening", "ghost")));
        assert!(!dictation_opens_window(&view("starting", "cursor")));
        // An older daemon's view names no place: where the cursor is.
        assert!(!dictation_opens_window(
            &json!({"type": "dictation", "dictation": {"scene": "starting"}})
        ));
        assert!(!dictation_opens_window(
            &json!({"type": "status", "into": "ghost", "scene": "starting"})
        ));
    }
}
