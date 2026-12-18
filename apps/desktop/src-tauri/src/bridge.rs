//! The window's way to the daemon: the WebView cannot open a Unix socket, so `api_request`
//! forwards one HTTP call over it, and `events_start` keeps a WebSocket to `/events` open
//! and re-emits every message as a Tauri event. Live dictation events update `LastDictation`,
//! trigger auto-clipboard copy when `copy_to_clipboard` is set, and update the tray icon and
//! menu.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper_util::client::legacy::Client;
use hyperlocal::{UnixClientExt, UnixConnector, Uri};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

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
    spawn_events(&app, &running);
    Ok(())
}

/// Open the `/events` WebSocket once per process.
pub fn spawn_events(app: &AppHandle, running: &EventsRunning) {
    if running.0.swap(true, Ordering::SeqCst) {
        return;
    }
    let flag = running.0.clone();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            match tokio::net::UnixStream::connect(socket_path()).await {
                Ok(stream) => {
                    eprintln!("ghost: connected to {}", socket_path().display());
                    match open_events(stream).await {
                        Ok(ws) => {
                            let last = app.try_state::<crate::clipboard::LastDictation>();
                            read_events(ws, last.as_deref(), |r| {
                                if let Some(text) = r.clipboard {
                                    std::thread::spawn(move || {
                                        crate::clipboard::write_clipboard(&text);
                                    });
                                }
                                let _ = app.emit("ghost://event", &r.payload);
                                update_tray(&app, &r.payload);
                            })
                            .await;
                            eprintln!("ghost: event stream closed");
                        }
                        Err(e) => eprintln!("ghost: websocket handshake failed: {e}"),
                    }
                }
                Err(e) => eprintln!("ghost: cannot reach {}: {e}", socket_path().display()),
            }
            crate::tray::show_dictation(&app, "");
            let _ = app.emit("ghost://closed", ());
            if !flag.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1500)).await;
        }
    });
}

/// Open the `/events` WebSocket over `stream`.
pub async fn open_events<S>(stream: S) -> Result<tokio_tungstenite::WebSocketStream<S>, String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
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
        .expect("a fixed request");
    tokio_tungstenite::client_async(req, stream)
        .await
        .map(|(ws, _)| ws)
        .map_err(|e| e.to_string())
}

/// Forward every text message until the connection ends, processing clipboard/last-dictation
/// state in the shell first.
pub async fn read_events<S>(
    mut ws: tokio_tungstenite::WebSocketStream<S>,
    last: Option<&crate::clipboard::LastDictation>,
    mut on: impl FnMut(crate::clipboard::Received),
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    while let Some(Ok(msg)) = ws.next().await {
        if let tokio_tungstenite::tungstenite::Message::Text(t) = msg {
            on(crate::clipboard::receive(last, &t));
        }
    }
}

/// Update tray icon, tooltip, and dictation menu items from live dictation events.
fn update_tray(app: &AppHandle, payload: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(payload) else {
        return;
    };
    if v.get("type").and_then(|t| t.as_str()) == Some("dictation") {
        crate::tray::show_dictation(app, v["dictation"]["scene"].as_str().unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;

    fn dictation(scene: &str, text: Option<&str>, copy: bool) -> String {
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

    async fn daemon(io: tokio::io::DuplexStream, messages: Vec<String>) {
        let mut ws = tokio_tungstenite::accept_async(io)
            .await
            .expect("the handshake");
        for m in messages {
            ws.send(Message::Text(m.into())).await.unwrap();
        }
        ws.close(None).await.unwrap();
    }

    #[tokio::test]
    async fn events_stream_updates_last_dictation_and_extracts_clipboard_copy() {
        let last = crate::clipboard::LastDictation::default();
        let (shell, far) = tokio::io::duplex(64 * 1024);
        let words = "Call the plumber before Friday.";
        let server = tokio::spawn(daemon(
            far,
            vec![
                r#"{"phase":"passive"}"#.to_owned(),
                dictation("starting", None, false),
                dictation("listening", Some("Call the plumber"), false),
                dictation("writing", None, false),
                dictation("clipboard", Some(words), true),
            ],
        ));
        let ws = open_events(shell).await.expect("connected");
        let mut sent = Vec::new();
        let mut copies = Vec::new();
        read_events(ws, Some(&last), |r| {
            if let Some(c) = r.clipboard {
                copies.push(c);
            }
            sent.push(r.payload);
        })
        .await;
        server.await.unwrap();
        assert_eq!(sent.len(), 5);
        assert_eq!(last.get().as_deref(), Some(words));
        assert_eq!(copies, vec![words.to_owned()]);
    }
}
