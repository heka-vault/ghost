//! The Messages API path (the port of `packages/voice/tests/test_llm.py`'s client tests):
//! which address a call goes to, that keys never show, the system-prompt cache marker, the
//! one client per connection, every tool call of a reply, and a reply cut off at the
//! output cap. Nothing leaves the machine: a local server streams recorded replies.

use crate::common::anthropic::{events as reply, text as text_block, tool};
use crate::common::*;
use ghost_core::connection::Protocol;
use ghost_llm::{
    CUT_OFF_NOTE, Context, Event, FinishReason, LLM_MAX_TOKENS, LlmError, Message, Options,
    ToolSchema, Tools, Usage, shared, with_system_breakpoint,
};
use serde_json::{Map, Value, json};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn context() -> Context {
    let mut ctx = Context::new("You are Ghost.").user("What needs my sign-off?");
    ctx.push(Message::assistant("Three."));
    ctx.push(Message::user("And the first one?"));
    ctx
}

fn tools() -> Tools {
    Tools::new(vec![ToolSchema::new("get_issue", "d", json!({}), vec![])])
}

fn options() -> Options {
    Options::default()
}

/// Cache markers in a request: on the system blocks and on message content blocks.
fn markers(params: &Value) -> usize {
    let mut n = params["system"]
        .as_array()
        .map(|b| {
            b.iter()
                .filter(|x| x.get("cache_control").is_some())
                .count()
        })
        .unwrap_or(0);
    for m in params["messages"].as_array().unwrap() {
        if let Some(blocks) = m["content"].as_array() {
            n += blocks
                .iter()
                .filter(|x| x.get("cache_control").is_some())
                .count();
        }
    }
    n
}

// --- where a call goes, and that keys never show ----------------------------------------

#[tokio::test]
async fn test_keys_never_show_and_refusals_redact_first_line() {
    let body = json!({"type": "error", "error": {"type": "authentication_error",
        "message": format!("invalid x-api-key {KEY} for this request")}});
    let server = refusing(401, &body.to_string()).await;
    let m = model(anthropic_target(&server.uri()));
    assert!(!format!("{m:?}").contains(KEY));
    assert!(format!("{m:?}").contains("claude-sonnet-5-5"));
    let err = first_error(m.stream(context(), &tools(), &options())).await;
    let shown = format!("{err} {err:?}");
    assert!(!shown.contains(KEY), "{shown}");
    assert!(shown.starts_with("HTTP 401: invalid x-api-key [password] for this request"));
    let p = m.probe("Say hi.", 16, None).await;
    let error = p.error.expect("the probe reports the refusal");
    assert!(
        !error.contains(KEY) && error.starts_with("HTTP 401"),
        "{error}"
    );
    assert_eq!(p.ttft, None);

    // Non-JSON refusal keeps only the first line, redacted.
    let multiline = format!(
        "Upstream refused the key {KEY}\nTraceback (most recent call last):\n  secret stack"
    );
    let server = refusing(502, &multiline).await;
    let err =
        first_error(model(anthropic_target(&server.uri())).stream(context(), &tools(), &options()))
            .await;
    assert_eq!(
        err,
        LlmError::Status {
            status: 502,
            detail: "Upstream refused the key [password]".into()
        }
    );
    assert!(!err.to_string().contains("stack"));
}

#[tokio::test]
async fn test_anthropic_client_pooling_url_and_headers() {
    // One shared HTTP client per (endpoint, api_key) pair.
    let pooled = anthropic_target("http://localhost:1");
    let a = shared(&pooled).unwrap();
    let b = shared(&pooled).unwrap();
    assert!(std::sync::Arc::ptr_eq(&a, &b));
    let other = anthropic_target("http://localhost:2");
    assert!(!std::sync::Arc::ptr_eq(&a, &shared(&other).unwrap()));
    let mut different_key = pooled.clone();
    different_key.api_key = zeroize::Zeroizing::new("sk-other-9876543210".into());
    assert!(!std::sync::Arc::ptr_eq(
        &a,
        &shared(&different_key).unwrap()
    ));

    // Reaches the target's own /v1/messages address (never ANTHROPIC_BASE_URL from env)
    // and sends x-api-key / Authorization according to provider and key presence.
    let server = serving([
        fixture("anthropic", "plain"),
        fixture("anthropic", "plain"),
        fixture("anthropic", "plain"),
    ])
    .await;
    let mut t = anthropic_target(&server.uri());
    t.headers = vec![("X-Title".into(), "Ghost".into())];
    events(model(t.clone()).stream(context(), &tools(), &options())).await;
    t.provider = "openrouter".into();
    events(model(t.clone()).stream(context(), &tools(), &options())).await;
    t.api_key = Default::default();
    events(model(t).stream(context(), &tools(), &options())).await;
    let reqs = requests(&server).await;
    assert_eq!(reqs.len(), 3);
    assert_eq!(reqs[0].url.path(), "/v1/messages");
    let header = |i: usize, name: &str| {
        reqs[i]
            .headers
            .get(name)
            .map(|v| v.to_str().unwrap().to_string())
    };
    assert_eq!(header(0, "x-api-key").as_deref(), Some(KEY));
    assert_eq!(
        header(0, "anthropic-version").as_deref(),
        Some("2023-06-01")
    );
    assert_eq!(
        header(0, "anthropic-beta").as_deref(),
        Some("interleaved-thinking-2025-05-14")
    );
    assert_eq!(header(0, "x-title").as_deref(), Some("Ghost"));
    assert_eq!(header(0, "authorization"), None); // Anthropic itself: the key header only
    assert_eq!(header(1, "x-api-key").as_deref(), Some(KEY));
    assert_eq!(header(1, "authorization"), Some(format!("Bearer {KEY}"))); // a proxy, OpenRouter
    assert_eq!(header(2, "x-api-key"), None); // no key: nothing sent for one
    assert_eq!(header(2, "authorization"), None);
}

#[tokio::test]
async fn test_stream_api_errors_and_unreachable_hosts() {
    let stream = sse(
        "message_start",
        &json!({"type": "message_start", "message": {"model": "m", "usage": {"input_tokens": 1}}}),
    ) + &sse(
        "error",
        &json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}),
    );
    let server = serving([stream]).await;
    let err =
        first_error(model(anthropic_target(&server.uri())).stream(context(), &tools(), &options()))
            .await;
    assert_eq!(
        err,
        LlmError::Api {
            kind: "overloaded_error".into(),
            message: "Overloaded".into()
        }
    );

    let m = model(anthropic_target("http://127.0.0.1:9")); // nothing listens on 9
    let err = first_error(m.stream(context(), &tools(), &options())).await;
    assert!(
        matches!(&err, LlmError::Unreachable { host, kind: "ConnectError" } if host == "http://127.0.0.1:9"),
        "{err:?}"
    );
}

// --- the system-prompt cache marker and request shaping --------------------------------

#[test]
fn test_anthropic_request_body_shaping_and_cache_markers() {
    const _: () = assert!(LLM_MAX_TOKENS >= 1500);
    assert_eq!(Options::default().max_tokens, LLM_MAX_TOKENS);

    let params =
        model(anthropic_target("http://localhost:1")).body(&context(), &tools(), &options());
    assert_eq!(
        params["system"],
        json!([{"type": "text", "text": "You are Ghost.", "cache_control": {"type": "ephemeral"}}])
    );
    // Pipecat's own two markers stay on the last two user messages: three of four.
    assert_eq!(markers(&params), 3);
    assert_eq!(params["tools"][0]["name"], "get_issue"); // tools render before system: cached too
    assert_eq!(params["thinking"], json!({"type": "between_tools"}));
    assert_eq!(params["max_tokens"], 2000);
    assert_eq!(params["stream"], true);
    assert_eq!(params["model"], "claude-sonnet-5-5");

    // Without system marker, system stays a string and only the two message markers remain.
    let no_sys = Options {
        cache_system: false,
        effort: None,
        ..Options::default()
    };
    let params = model(anthropic_target("http://localhost:1")).body(&context(), &tools(), &no_sys);
    assert_eq!(params["system"], "You are Ghost.");
    assert_eq!(markers(&params), 2);

    // with_system_breakpoint leaves empty, block-array, and absent system shapes untouched.
    let mut empty: Map<String, Value> = Map::new();
    empty.insert("system".into(), json!(""));
    with_system_breakpoint(&mut empty);
    assert_eq!(empty["system"], json!(""));
    let blocks = json!([{"type": "text", "text": "x"}]);
    let mut given: Map<String, Value> = Map::new();
    given.insert("system".into(), blocks.clone());
    with_system_breakpoint(&mut given);
    assert_eq!(given["system"], blocks);
    let mut none: Map<String, Value> = Map::new();
    with_system_breakpoint(&mut none);
    assert!(none.get("system").is_none());

    // A trailing assistant turn gets a "." user turn on models without assistant prefill.
    let mut ctx = Context::new("S").user("Q");
    ctx.push(Message::assistant("A"));
    let params = model(anthropic_target("http://localhost:1")).body(&ctx, &tools(), &options());
    let last = params["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(last["role"], "user");
    assert_eq!(last["content"][0]["text"], ".");
    let mut prefill = anthropic_target("http://localhost:1");
    prefill.model = "claude-sonnet-4-5".into();
    let params = model(prefill).body(&ctx, &tools(), &options());
    assert_eq!(params["messages"].as_array().unwrap().len(), 2);
}

// --- every tool call of a reply, and a reply cut off at the output cap --------------------

#[tokio::test]
async fn test_tool_call_streaming_announcements_and_recordings() {
    // Every tool call in a reply is announced as its block opens (after preceding words,
    // before ToolCall) and delivered whole.
    let server = serving([
        reply(
            &[
                text_block("Checking."),
                tool("list_issues", &[r#"{"repo": "#, r#""ghost"}"#], "t1"),
                tool("list_issues", &[r#"{"repo": "ecosystem"}"#], "t2"),
                tool("issue_read", &[], "t3"),
            ],
            "tool_use",
        ),
        fixture("anthropic", "one_tool_call"),
        fixture("anthropic", "two_tool_calls"),
    ])
    .await;
    let m = model(anthropic_target(&server.uri()));
    let evs = events(m.stream(context(), &tools(), &options())).await;
    let starting: Vec<&str> = evs
        .iter()
        .filter_map(|e| match e {
            Event::ToolStarting(n) => Some(n.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(starting, vec!["list_issues", "list_issues", "issue_read"]);
    let text_at = evs
        .iter()
        .position(|e| matches!(e, Event::Text(_)))
        .unwrap();
    let first_start = evs
        .iter()
        .position(|e| matches!(e, Event::ToolStarting(_)))
        .unwrap();
    let first_call = evs
        .iter()
        .position(|e| matches!(e, Event::ToolCall(_)))
        .unwrap();
    assert!(
        text_at < first_start && first_start < first_call,
        "{:?}",
        kinds(&evs)
    );
    let calls: Vec<(String, String, Value)> = tool_calls(&evs)
        .into_iter()
        .map(|(id, name, args)| (id, name, Value::Object(args)))
        .collect();
    assert_eq!(
        calls,
        vec![
            ("t1".into(), "list_issues".into(), json!({"repo": "ghost"})),
            (
                "t2".into(),
                "list_issues".into(),
                json!({"repo": "ecosystem"})
            ),
            ("t3".into(), "issue_read".into(), json!({})),
        ]
    );
    assert_eq!(text(&evs), "Checking.");
    assert_eq!(evs.last(), Some(&Event::Finished(FinishReason::ToolUse)));
    assert!(cut_offs(&evs).is_empty());

    // Recorded single and double tool call fixtures.
    let evs = events(m.stream(context(), &tools(), &options())).await;
    let calls = tool_calls(&evs);
    assert_eq!(calls.len(), 1);
    assert_eq!(
        (calls[0].0.as_str(), calls[0].1.as_str()),
        ("t1", "issue_read")
    );
    assert_eq!(calls[0].2["n"], 8);

    let evs = events(m.stream(context(), &tools(), &options())).await;
    let calls = tool_calls(&evs);
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].2["repo"], "ghost");
    assert_eq!(calls[1].2["repo"], "infra");
    assert_eq!(text(&evs), "Checking.");
}

#[tokio::test]
async fn test_plain_reply_and_cache_usage_accounting() {
    let server = serving([
        fixture("anthropic", "plain"),
        fixture("anthropic", "usage_cache_reads"),
    ])
    .await;
    let m = model(anthropic_target(&server.uri()));
    let evs = events(m.stream(context(), &tools(), &options())).await;
    assert!(tool_calls(&evs).is_empty());
    assert_eq!(text(&evs), "Three open.");
    assert!(cut_offs(&evs).is_empty());
    assert_eq!(kinds(&evs), vec!["Text", "Text", "Usage", "Finished"]);
    assert_eq!(evs.last(), Some(&Event::Finished(FinishReason::End)));

    let evs = events(m.stream(context(), &tools(), &options())).await;
    let usage = evs.iter().find_map(|e| match e {
        Event::Usage(u) => Some(u.clone()),
        _ => None,
    });
    assert_eq!(
        usage,
        Some(Usage {
            input_tokens: 12,
            output_tokens: 7, // the final count, not message_start's 1 added to it
            cache_read_tokens: Some(2900),
            cache_write_tokens: Some(0),
            reasoning_tokens: None,
        })
    );
}

#[tokio::test]
async fn test_cut_off_redos_limits_and_text_only_cuts() {
    let partial = sse(
        "message_start",
        &json!({"type": "message_start", "message": {"model": "m", "usage": {"input_tokens": 1, "output_tokens": 1}}}),
    ) + &sse(
        "content_block_start",
        &json!({"type": "content_block_start", "index": 0,
            "content_block": {"type": "tool_use", "id": "t1", "name": "change", "input": {}}}),
    ) + &sse(
        "content_block_delta",
        &json!({"type": "content_block_delta", "index": 0,
            "delta": {"type": "input_json_delta", "partial_json": "{\"n\": "}}),
    );
    let cut = {
        reply(
            &[
                tool("change", &[r#"{"n": 1}"#], "t1"),
                tool("change", &[r#"{"n": "#], "t2"),
            ],
            "max_tokens",
        )
    };
    let complete = |args| reply(&[tool("change", &[args], "t1")], "tool_use");
    check_cutoffs(
        Protocol::Anthropic,
        context(),
        tools(),
        complete(r#"{"op": "comment", "n": 390}"#),
        partial,
        complete(r#"{"n": 1}"#),
        cut,
    )
    .await;
}

#[tokio::test]
async fn a_redo_preserves_text_before_the_cut_call_in_the_assistant_turn() {
    let whole_n1 = || reply(&[tool("change", &[r#"{"n": 1}"#], "t1")], "tool_use");
    let cut_with_text = reply(
        &[text_block("On it."), tool("change", &[r#"{"n": "#], "t1")],
        "max_tokens",
    );
    let cut_plain = || reply(&[tool("change", &[r#"{"n": "#], "t1")], "max_tokens");
    let server = serving([cut_with_text, whole_n1(), cut_plain(), whole_n1()]).await;
    let m = model(anthropic_target(&server.uri()));
    let first = events(m.stream(context(), &tools(), &options())).await;
    assert_eq!(kinds(&first).iter().filter(|k| **k == "Redo").count(), 1);
    assert!(said(&first).is_empty());
    let second = events(m.stream(context(), &tools(), &options())).await;
    assert_eq!(kinds(&second).iter().filter(|k| **k == "Redo").count(), 1);
    assert!(said(&second).is_empty());
    assert_eq!(tool_calls(&second).len(), 1);
    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 4);
    let messages = sent[1]["messages"].as_array().unwrap();
    let n = messages.len();
    assert_eq!(messages[n - 2]["role"], "assistant");
    assert_eq!(messages[n - 2]["content"], "On it.");
    assert_eq!(messages[n - 1]["content"][0]["text"], CUT_OFF_NOTE);
}

// --- the interface and cache warming ----------------------------------------------------

#[tokio::test]
async fn test_probe_and_complete_interface() {
    let server = serving([fixture("anthropic", "plain"), fixture("anthropic", "plain")]).await;
    let m = model(anthropic_target(&server.uri()));
    let p = m.probe("Say hi.", 16, None).await;
    assert_eq!(p.error, None);
    assert_eq!(p.text, "Three open.");
    assert_eq!(p.model, "claude-sonnet-5-5");
    let (ttft, total) = (p.ttft.unwrap(), p.total.unwrap());
    assert!(ttft <= total);
    let p = m.probe("Say hi.", 16, Some("between_tools")).await;
    assert_eq!(p.error, None);
    let sent = bodies(&server).await;
    assert_eq!(sent[0]["max_tokens"], 16);
    assert_eq!(sent[0]["stream"], true);
    assert!(sent[0].get("thinking").is_none() && sent[0].get("system").is_none());
    assert_eq!(
        sent[0]["messages"],
        json!([{"role": "user", "content": "Say hi."}])
    );
    assert_eq!(sent[1]["thinking"], json!({"type": "between_tools"}));

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "msg_1", "type": "message", "role": "assistant", "model": "claude-sonnet-5-5",
            "content": [{"type": "text", "text": "Hi "}, {"type": "text", "text": "there."}],
            "stop_reason": "end_turn", "usage": {"input_tokens": 5, "output_tokens": 3}
        })))
        .mount(&server)
        .await;
    let m = model(anthropic_target(&server.uri()));
    assert_eq!(
        m.complete("Be brief.", "Hello?", 64).await.unwrap(),
        "Hi there."
    );
    let sent = bodies(&server).await;
    assert_eq!(sent[0]["system"], "Be brief.");
    assert_eq!(sent[0]["max_tokens"], 64);
    assert_eq!(
        sent[0]["messages"],
        json!([{"role": "user", "content": "Hello?"}])
    );
    assert!(sent[0].get("stream").is_none());
    assert_eq!(m.protocol(), Protocol::Anthropic);
}

#[tokio::test]
async fn test_cache_warming_prefix_and_one_token_fallback() {
    // At wake Ghost sends the same tools, system prompt and thinking setting with
    // `max_tokens: 0`, not streamed: the provider writes the cache and answers nothing.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "type": "message", "content": [], "stop_reason": "max_tokens",
            "usage": {"input_tokens": 3, "output_tokens": 0,
                      "cache_creation_input_tokens": 9000, "cache_read_input_tokens": 0}
        })))
        .mount(&server)
        .await;
    let m = model(anthropic_target(&server.uri()));
    let opts = Options {
        thinking: Some("between_tools".into()),
        cache_system: true,
        effort: None,
        ..Options::default()
    };
    let usage = m.warm(&context(), &tools(), &opts).await.unwrap();
    assert_eq!(usage.cache_write_tokens, Some(9000));
    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 1);
    let body = &sent[0];
    let turn = m.body(&context(), &tools(), &opts);
    assert_eq!(body["max_tokens"], 0);
    assert_eq!(body["stream"], false);
    assert_eq!(body["tools"], turn["tools"]);
    assert_eq!(body["system"], turn["system"]);
    assert_eq!(body["thinking"], turn["thinking"]);
    let msgs = body["messages"].as_array().unwrap();
    let last = msgs.last().unwrap();
    assert_eq!(last["role"], "user");
    assert!(
        last["content"]
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b.get("cache_control").is_none()),
        "{last}"
    );

    // A provider that refuses max_tokens: 0 is retried with max_tokens: 1.
    let fallback = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(Replies0Then1)
        .mount(&fallback)
        .await;
    let m = model(anthropic_target(&fallback.uri()));
    let usage = m.warm(&context(), &tools(), &options()).await.unwrap();
    assert_eq!(usage.cache_write_tokens, Some(10));
    let sent = bodies(&fallback).await;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0]["max_tokens"], 0);
    assert_eq!(sent[1]["max_tokens"], 1);
}

struct Replies0Then1;

impl wiremock::Respond for Replies0Then1 {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        if body["max_tokens"] == 0 {
            ResponseTemplate::new(400).set_body_json(json!({
                "error": {"type": "invalid_request_error", "message": "max_tokens: must be at least 1"}
            }))
        } else {
            ResponseTemplate::new(200).set_body_json(json!({
                "type": "message", "content": [{"type": "text", "text": "."}],
                "stop_reason": "max_tokens",
                "usage": {"input_tokens": 3, "output_tokens": 1,
                          "cache_creation_input_tokens": 10, "cache_read_input_tokens": 0}
            }))
        }
    }
}
