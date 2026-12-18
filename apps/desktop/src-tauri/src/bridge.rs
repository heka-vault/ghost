//! The window's way to the daemon: the WebView cannot open a Unix socket, so `api_request`
//! forwards one HTTP call over it, and `events_start` keeps a WebSocket to `/events` open
//! and re-emits every message as a Tauri event. The tray's tooltip follows the phase. In the
//! shell a dictation's finished note is taken out of its event into the tray's draft
//! (`crate::draft`) first, so no window is sent its words.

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
/// disconnect, and retry until the app exits. Idempotent: a second call is a no-op. The
/// shell starts it itself (`spawn_events`), so a window's call only finds it running.
#[tauri::command]
pub async fn events_start(app: AppHandle, running: State<'_, EventsRunning>) -> Result<(), String> {
    spawn_events(&app, &running);
    Ok(())
}

/// The connection, once per process. In the shell (the process holding the draft) it is the
/// composer's, whether or not a window is open or loaded: a finished note goes into the draft
/// (`crate::draft`) and leaves the event before any window gets it.
pub fn spawn_events(app: &AppHandle, running: &EventsRunning) {
    if running.0.swap(true, Ordering::SeqCst) {
        return;
    }
    let flag = running.0.clone();
    let app = app.clone();
    // The floating process has its own connection and no draft.
    let composer = app.try_state::<crate::draft::Drafts>().is_some();
    tauri::async_runtime::spawn(async move {
        loop {
            match tokio::net::UnixStream::connect(socket_path()).await {
                Ok(stream) => {
                    eprintln!("ghost: connected to {}", socket_path().display());
                    match open_events(stream, composer).await {
                        Ok(ws) => {
                            let drafts = app.try_state::<crate::draft::Drafts>();
                            read_events(ws, drafts.as_deref(), |r| {
                                for c in r.changes {
                                    crate::draft::tell(&app, c);
                                }
                                if let Some(text) = r.clipboard {
                                    let _ = app.run_on_main_thread(move || {
                                        crate::draft::write_clipboard(&text);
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
            crate::draft::connection_closed(&app);
            let _ = app.emit("ghost://closed", ());
            if !flag.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1500)).await;
        }
    });
}

/// The `/events` WebSocket over `stream`, as the composer's (`X-Ghost-Composer: 1`) or not.
pub async fn open_events<S>(
    stream: S,
    composer: bool,
) -> Result<tokio_tungstenite::WebSocketStream<S>, String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let req = hyper::Request::builder()
        .uri("ws://ghost/events")
        .header("Host", "ghost")
        .header("X-Ghost-Composer", if composer { "1" } else { "0" })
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

/// Every text message until the connection ends, taken in by the shell (`draft::receive`:
/// the note into `drafts`, its words out of the message) and handed to `on`.
pub async fn read_events<S>(
    mut ws: tokio_tungstenite::WebSocketStream<S>,
    drafts: Option<&crate::draft::Drafts>,
    mut on: impl FnMut(crate::draft::Received),
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    while let Some(Ok(msg)) = ws.next().await {
        if let tokio_tungstenite::tungstenite::Message::Text(t) = msg {
            on(crate::draft::receive(drafts, &t));
        }
    }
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
    // A dictation never brings the window forward (the operator, 2026-12-01: it opened on the
    // monitor they were working on; the floating view is where it shows). About fifteen of
    // these a second while recording. Only the scene affects the menu.
    if v.get("type").and_then(|t| t.as_str()) == Some("dictation") {
        crate::tray::show_dictation(app, v["dictation"]["scene"].as_str().unwrap_or_default());
        return;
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
    use super::*;
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

    fn dictation(scene: &str, text: Option<&str>) -> String {
        serde_json::json!({ "type": "dictation", "dictation": {
            "scene": scene, "key": false, "level": null, "text": text, "into": "ghost",
            "seconds": 1.0, "limit_secs": 600.0, "sentence": null,
        }})
        .to_string()
    }

    /// A daemon's `/events` in memory: the header it was opened with, then `messages`, then
    /// the end of the connection. The handshake's callback has tungstenite's own error type.
    #[allow(clippy::result_large_err)]
    async fn daemon(io: tokio::io::DuplexStream, messages: Vec<String>) -> Option<String> {
        let mut composer = None;
        let mut ws = tokio_tungstenite::accept_hdr_async(io, |req: &Request, res: Response| {
            composer = req
                .headers()
                .get("x-ghost-composer")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            Ok(res)
        })
        .await
        .expect("the handshake");
        for m in messages {
            ws.send(Message::Text(m.into())).await.unwrap();
        }
        ws.close(None).await.unwrap();
        composer
    }

    #[tokio::test]
    async fn the_shells_connection_takes_a_finished_note_once_with_no_window_open() {
        // No Tauri app and no window at all: the shell's draft and the connection's own code.
        let drafts = crate::draft::Drafts::default();
        let (shell, far) = tokio::io::duplex(64 * 1024);
        let words = "Call the plumber before Friday.";
        let server = tokio::spawn(daemon(
            far,
            vec![
                r#"{"phase":"passive"}"#.to_owned(),
                dictation("starting", None),
                dictation("listening", Some("Call the plumber")),
                dictation("writing", Some("Call the plumber before")),
                dictation("draft", Some(words)),
                r#"{"type":"status","status":{"phase":"passive"}}"#.to_owned(),
            ],
        ));
        let ws = open_events(shell, true).await.expect("connected");
        let mut sent = Vec::new();
        let mut changes = Vec::new();
        read_events(ws, Some(&drafts), |r| {
            changes.extend(r.changes);
            sent.push(r.payload);
        })
        .await;
        assert_eq!(
            server.await.unwrap().as_deref(),
            Some("1"),
            "the composer's"
        );
        assert_eq!(drafts.snapshot().text, words, "the note, once");
        assert_eq!(sent.len(), 6, "every message is passed on");
        let last_dictation: serde_json::Value = serde_json::from_str(&sent[4]).unwrap();
        assert_eq!(last_dictation["dictation"]["scene"], "draft");
        assert!(last_dictation["dictation"]["text"].is_null());
        assert!(
            sent.iter().all(|p| !p.contains(words)),
            "no window is sent the note's words"
        );
        // Recording, the note, and the end of recording: three changes, none with words.
        assert_eq!(
            changes
                .iter()
                .map(|c| (c.revision, c.has_text, c.recording))
                .collect::<Vec<_>>(),
            vec![(0, false, true), (1, true, true), (1, true, false)]
        );

        // A second connection (the daemon restarted) replays nothing: the note stays once.
        let (shell, far) = tokio::io::duplex(64 * 1024);
        let server = tokio::spawn(daemon(far, vec![r#"{"phase":"passive"}"#.to_owned()]));
        let ws = open_events(shell, true).await.expect("connected");
        read_events(ws, Some(&drafts), |_| {}).await;
        server.await.unwrap();
        assert_eq!(drafts.snapshot().text, words);
    }

    #[tokio::test]
    async fn the_floating_process_is_not_the_composer_and_keeps_no_note() {
        let (shell, far) = tokio::io::duplex(64 * 1024);
        let server = tokio::spawn(daemon(far, vec![dictation("draft", None)]));
        let ws = open_events(shell, false).await.expect("connected");
        let mut sent = Vec::new();
        read_events(ws, None, |r| sent.push(r)).await;
        assert_eq!(server.await.unwrap().as_deref(), Some("0"));
        assert_eq!(sent.len(), 1);
        assert!(sent[0].changes.is_empty());
    }
}
