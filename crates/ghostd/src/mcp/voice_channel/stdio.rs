//! `ghostd voice serve`: the stdio server a harness starts, with two tools, `say` and `ask`,
//! each forwarded to the running daemon over the voice socket. Nothing else is offered.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler, ServiceExt};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::client::{LinkError, VoiceLink};
use super::wire::{AskReply, Refusal};
use super::{
    ASK_FOR, CHOICE_MOST, CHOICES_MOST, QUESTION_MOST, SAY_FOR, SAY_MOST, check_question,
    check_text, default_socket_path,
};

pub const USAGE: &str = "usage: ghostd voice serve";

const INSTRUCTIONS: &str = "Ghost is the operator's voice on this computer. say speaks a short sentence to them out loud. ask speaks a question and waits for their spoken answer, up to ten minutes; the answer is theirs, in their words, or one of the choices you gave.";

/// A little longer than the daemon's own bounds, so the daemon's outcome arrives first.
const GRACE: Duration = Duration::from_secs(30);

/// The handler: the socket's path, and the connection once there is one.
#[derive(Clone)]
pub struct VoiceServer {
    socket: PathBuf,
    link: Arc<tokio::sync::Mutex<Option<Arc<VoiceLink>>>>,
    /// Cancelled when the harness's input ends: nobody is left to hear an answer.
    input_ended: CancellationToken,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SayArgs {
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AskArgs {
    question: String,
    #[serde(default)]
    choices: Vec<String>,
}

impl VoiceServer {
    pub fn new(socket: PathBuf) -> Self {
        Self {
            socket,
            link: Arc::default(),
            input_ended: CancellationToken::new(),
        }
    }

    /// The open connection, or a new one when there is none or the daemon closed it.
    async fn link(&self) -> Result<Arc<VoiceLink>, LinkError> {
        let mut held = self.link.lock().await;
        if let Some(link) = held.as_ref()
            && !link.is_closed()
        {
            return Ok(Arc::clone(link));
        }
        *held = None;
        let link = Arc::new(VoiceLink::connect(&self.socket).await?);
        *held = Some(Arc::clone(&link));
        Ok(link)
    }

    async fn say(&self, args: Map<String, Value>, cancel: &CancellationToken) -> CallToolResult {
        let Ok(SayArgs { text }) = serde_json::from_value(Value::Object(args)) else {
            return failed("say takes one field, text.");
        };
        let text = Zeroizing::new(text);
        if let Err(why) = check_text(&text, SAY_MOST, true) {
            return refused_locally(why);
        }
        let link = match self.link().await {
            Ok(l) => l,
            Err(e) => return link_failed(&e, false),
        };
        match tokio::time::timeout(SAY_FOR + GRACE, link.say(&text, cancel)).await {
            Ok(Ok(outcome)) => CallToolResult::structured(json!({"outcome": outcome.as_str()})),
            Ok(Err(LinkError::Cancelled)) => {
                CallToolResult::structured(json!({"outcome": "silenced"}))
            }
            Ok(Err(e)) => link_failed(&e, false),
            Err(_) => failed("Ghost didn't take it in time, so it may not have been said."),
        }
    }

    async fn ask(&self, args: Map<String, Value>, cancel: &CancellationToken) -> CallToolResult {
        let Ok(AskArgs { question, choices }) = serde_json::from_value(Value::Object(args)) else {
            return failed("ask takes question and, optionally, choices.");
        };
        let question = Zeroizing::new(question);
        let choices = Zeroizing::new(choices);
        if let Err(why) = check_question(&question, &choices[..]) {
            return refused_locally(why);
        }
        let link = match self.link().await {
            Ok(l) => l,
            Err(e) => return link_failed(&e, true),
        };
        // Past the daemon's own bound the question is withdrawn here too.
        let bound = CancellationToken::new();
        let ended = tokio::select! {
            r = link.ask(&question, &choices, &bound) => r,
            _ = cancel.cancelled() => { bound.cancel(); Err(LinkError::Cancelled) }
            // At once, not after the protocol library's drain: an answer would reach nobody.
            _ = self.input_ended.cancelled() => { bound.cancel(); Err(LinkError::Cancelled) }
            _ = tokio::time::sleep(ASK_FOR + GRACE) => { bound.cancel(); Ok(AskReply::TimedOut) }
        };
        match ended {
            Ok(AskReply::Answer { answer }) => {
                let answer = Zeroizing::new(answer.clone());
                CallToolResult::structured(json!({"answer": answer.as_str()}))
            }
            Ok(AskReply::Choice { choice, index }) => {
                CallToolResult::structured(json!({"choice": choice, "index": index}))
            }
            Ok(AskReply::Cancelled) | Err(LinkError::Cancelled) => {
                CallToolResult::structured(json!({"outcome": "cancelled"}))
            }
            Ok(AskReply::TimedOut) => CallToolResult::structured(json!({"outcome": "timed_out"})),
            Err(e) => link_failed(&e, true),
        }
    }
}

fn failed(sentence: &str) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(sentence.to_string())])
}

fn refused_locally(why: Refusal) -> CallToolResult {
    failed(match why {
        Refusal::TooLong => "That is longer than Ghost says. Keep it short.",
        _ => "Ghost can't say that: it is empty, has control characters, or repeats a choice.",
    })
}

fn link_failed(e: &LinkError, asking: bool) -> CallToolResult {
    let nothing = if asking {
        "nothing was asked"
    } else {
        "nothing was said"
    };
    failed(&match e {
        LinkError::NotRunning => format!("Ghost isn't running on this computer, so {nothing}."),
        LinkError::Refused(Refusal::Unavailable) => {
            format!("Ghost's voice isn't available right now, so {nothing}.")
        }
        LinkError::Refused(Refusal::Busy) => {
            format!("Ghost has too much waiting already, so {nothing}. Try again shortly.")
        }
        LinkError::Refused(Refusal::TooLong) => {
            "That is longer than Ghost says. Keep it short.".to_string()
        }
        LinkError::Refused(_) => format!("Ghost refused the request, so {nothing}."),
        LinkError::Unsafe(_) => {
            format!("Ghost's voice socket isn't private to this user, so {nothing}. Restart Ghost.")
        }
        LinkError::Disconnected => {
            format!("Ghost stopped before it answered; {nothing} that it confirmed.")
        }
        LinkError::Protocol => format!(
            "This ghostd and the running Ghost are different versions, so {nothing}. Restart Ghost."
        ),
        LinkError::Cancelled => format!("Cancelled, so {nothing}."),
    })
}

fn schema(props: Value, required: &[&str]) -> Arc<Map<String, Value>> {
    let Value::Object(map) = json!({
        "type": "object",
        "properties": props,
        "required": required,
        "additionalProperties": false,
    }) else {
        unreachable!("a JSON object")
    };
    Arc::new(map)
}

/// The two tools, and nothing else.
pub fn tools() -> Vec<Tool> {
    let not_read_only = || {
        ToolAnnotations::new()
            .read_only(false)
            .destructive(false)
            .open_world(false)
    };
    vec![
        Tool::new(
            "say",
            "Say a short sentence to the operator out loud, through Ghost. It is said now, or after the dictation they are recording. Returns spoken, deferred or silenced.",
            schema(
                json!({"text": {"type": "string", "maxLength": SAY_MOST, "description": "What to say, in plain words."}}),
                &["text"],
            ),
        )
        .annotate(not_read_only()),
        Tool::new(
            "ask",
            "Ask the operator a question out loud and wait for their spoken answer, up to ten minutes. With choices, the answer is one of them; otherwise it is their words. Returns answer, or choice and index, or outcome cancelled or timed_out.",
            schema(
                json!({
                    "question": {"type": "string", "maxLength": QUESTION_MOST, "description": "The question, as it should be said."},
                    "choices": {"type": "array", "maxItems": CHOICES_MOST, "items": {"type": "string", "maxLength": CHOICE_MOST}, "description": "Short answers the operator can say, if there are any."},
                }),
                &["question"],
            ),
        )
        .annotate(not_read_only()),
    ]
}

impl ServerHandler for VoiceServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "ghost-voice",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(tools()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let args = request.arguments.unwrap_or_default();
        let result = match request.name.as_ref() {
            "say" => self.say(args, &context.ct).await,
            "ask" => self.ask(args, &context.ct).await,
            _ => return Err(McpError::invalid_params("no such tool", None)),
        };
        Ok(result.into())
    }
}

/// Serve the two tools on `reader` and `writer` until the harness closes them. The daemon's
/// connection closes with it, which cancels whatever this channel had open.
pub async fn serve<R, W>(reader: R, writer: W, socket: PathBuf) -> Result<(), String>
where
    R: AsyncRead + Send + Unpin + 'static,
    W: AsyncWrite + Send + Unpin + 'static,
{
    let server = VoiceServer::new(socket);
    let held = Arc::clone(&server.link);
    let reader = Ending {
        inner: reader,
        ended: server.input_ended.clone(),
    };
    let running = server
        .serve((reader, writer))
        .await
        .map_err(|e| e.to_string())?;
    let _ = running.waiting().await;
    held.lock().await.take();
    Ok(())
}

/// The harness's input, saying when it ends (a read of nothing, or an error).
struct Ending<R> {
    inner: R,
    ended: CancellationToken,
}

impl<R: AsyncRead + Unpin> AsyncRead for Ending<R> {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let polled = std::pin::Pin::new(&mut self.inner).poll_read(cx, buf);
        match &polled {
            std::task::Poll::Ready(Ok(()))
                if buf.filled().len() == before && buf.remaining() > 0 =>
            {
                self.ended.cancel()
            }
            std::task::Poll::Ready(Err(_)) => self.ended.cancel(),
            _ => {}
        }
        polled
    }
}

/// `ghostd voice serve`.
pub async fn cli(args: &[String]) -> i32 {
    match args {
        [serve] if serve == "serve" => {
            match self::serve(
                tokio::io::stdin(),
                tokio::io::stdout(),
                default_socket_path(),
            )
            .await
            {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("ghostd voice serve: {e}");
                    1
                }
            }
        }
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}
