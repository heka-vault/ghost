//! The Chat Completions path (the port of `packages/voice/tests/test_llm_openai.py`):
//! tool calls translated both ways, every call of a reply delivered however the server
//! streams them, and a reply cut off at the output cap handled as on the Messages API
//! path. A local server streams recorded replies; nothing leaves the machine.

use std::collections::HashMap;

use crate::common::openai::{call, chunk, cut_reply, reply};
use crate::common::*;
use ghost_core::connection::{ModelConnection, Protocol, REASONING_HEADROOM};
use ghost_llm::{Context, Event, FinishReason, LlmError, Model, Options, ToolSchema, Tools, Usage};
use serde_json::{Value, json};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn tools() -> Tools {
    Tools::new(vec![ToolSchema::new(
        "github_list_issues",
        "List issues",
        json!({"repo": {"type": "string"}}),
        vec!["repo".into()],
    )])
}

fn context() -> Context {
    Context::new("You are Ghost.").user("What's open in ghost and infra?")
}

fn options() -> Options {
    Options::default()
}

/// A model from the connection the environment describes, pointed at `base_url`.
fn connected(env: &[(&str, &str)], base_url: &str) -> Model {
    let env: HashMap<String, String> = env
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    let mut t = ModelConnection::from_env(&env).target(&env);
    t.base_url = base_url.into();
    model(t)
}

// --- translation ----------------------------------------------------------------------------

#[tokio::test]
async fn test_openai_request_translation_and_tool_round_trip() {
    let ok = reply(&[
        chunk(Some("Three."), None, None),
        chunk(None, None, Some("stop")),
    ]);
    let server = serving([ok.clone(), ok]).await;
    let m = model(openai_target(&server.uri()));
    events(m.stream(context(), &tools(), &options())).await;

    // The context keeps Pipecat's universal shape; the assistant's call and the tool's
    // answer are written as Chat Completions messages on the next request.
    let history = vec![
        json!({"role": "user", "content": "What's open in ghost?"}),
        json!({"role": "assistant", "tool_calls": [{"id": "call_1", "type": "function",
            "function": {"name": "github_list_issues", "arguments": "{\"repo\": \"ghost\"}"}}]}),
        json!({"role": "tool", "tool_call_id": "call_1", "content": "{\"count\": 3}"}),
    ];
    let ctx = Context::from_json("You are Ghost.", &history).unwrap();
    let evs = events(m.stream(ctx, &tools(), &options())).await;
    assert_eq!(text(&evs), "Three.");

    let reqs = requests(&server).await;
    assert_eq!(reqs[0].url.path(), "/chat/completions");
    assert_eq!(
        reqs[0]
            .headers
            .get("authorization")
            .map(|v| v.to_str().unwrap()),
        Some(format!("Bearer {KEY}").as_str())
    );
    let all = bodies(&server).await;
    let req = &all[0];
    assert_eq!(req["model"], "test-model");
    assert_eq!(req["stream"], true);
    assert_eq!(req["stream_options"], json!({"include_usage": true}));
    assert_eq!(req["max_tokens"], 2000);
    assert_eq!(
        req["messages"][0],
        json!({"role": "system", "content": "You are Ghost."})
    );
    assert_eq!(req["tools"][0]["type"], "function");
    assert_eq!(req["tools"][0]["function"]["name"], "github_list_issues");
    assert_eq!(
        req["tools"][0]["function"]["parameters"]["required"],
        json!(["repo"])
    );
    assert!(req.get("thinking").is_none() && req.get("system").is_none());

    let sent = &all[1]["messages"];
    assert_eq!(
        sent[2]["tool_calls"][0]["function"]["name"],
        "github_list_issues"
    );
    assert_eq!(
        sent[2]["tool_calls"][0]["function"]["arguments"],
        "{\"repo\":\"ghost\"}"
    );
    assert_eq!(
        sent[3],
        json!({"role": "tool", "tool_call_id": "call_1", "content": "{\"count\": 3}"})
    );
}

// --- every tool call of a reply -------------------------------------------------------------

#[tokio::test]
async fn test_openai_streamed_and_one_chunk_tool_calls_run() {
    let streamed = reply(&[
        chunk(Some("Checking."), None, None),
        chunk(
            None,
            Some(vec![call(
                0,
                Some("call_a"),
                Some("github_list_issues"),
                Some(""),
            )]),
            None,
        ),
        chunk(
            None,
            Some(vec![call(0, None, None, Some(r#"{"repo": "#))]),
            None,
        ),
        chunk(
            None,
            Some(vec![call(0, None, None, Some(r#""ghost"}"#))]),
            None,
        ),
        chunk(
            None,
            Some(vec![call(
                1,
                Some("call_b"),
                Some("github_list_issues"),
                Some(r#"{"repo": "infra"}"#),
            )]),
            None,
        ),
        chunk(None, None, Some("tool_calls")),
    ]);
    let server = serving([
        streamed,
        fixture("openai", "one_chunk_tool_calls"),
        fixture("openai", "two_tool_calls"),
        fixture("openai", "one_tool_call"),
    ])
    .await;
    let m = model(openai_target(&server.uri()));

    let evs = events(m.stream(context(), &tools(), &options())).await;
    let calls: Vec<(String, String, Value)> = tool_calls(&evs)
        .into_iter()
        .map(|(id, name, args)| (id, name, Value::Object(args)))
        .collect();
    assert_eq!(
        calls,
        vec![
            (
                "call_a".into(),
                "github_list_issues".into(),
                json!({"repo": "ghost"})
            ),
            (
                "call_b".into(),
                "github_list_issues".into(),
                json!({"repo": "infra"})
            ),
        ]
    );
    assert_eq!(text(&evs), "Checking.");
    assert_eq!(evs.last(), Some(&Event::Finished(FinishReason::ToolUse)));

    // Ollama sends a reply's calls whole in one chunk; recorded two- and one-call fixtures too.
    let evs = events(m.stream(context(), &tools(), &options())).await;
    let args: Vec<Value> = tool_calls(&evs)
        .into_iter()
        .map(|c| Value::Object(c.2))
        .collect();
    assert_eq!(
        args,
        vec![json!({"repo": "ghost"}), json!({"repo": "infra"})]
    );
    assert_eq!(tool_calls(&evs)[1].0, "call_b");

    let evs = events(m.stream(context(), &tools(), &options())).await;
    assert_eq!(tool_calls(&evs).len(), 2);

    let evs = events(m.stream(context(), &tools(), &options())).await;
    assert_eq!(tool_calls(&evs).len(), 1);
    assert_eq!(tool_calls(&evs)[0].2["repo"], "ghost");
}

#[tokio::test]
async fn test_openai_tool_call_edge_cases_ids_repeated_names_and_bad_json() {
    let no_ids = reply(&[
        chunk(
            None,
            Some(vec![call(
                0,
                None,
                Some("github_list_issues"),
                Some(r#"{"repo": "ghost"}"#),
            )]),
            None,
        ),
        chunk(None, None, Some("tool_calls")),
    ]);
    let repeated_name = reply(&[
        chunk(
            None,
            Some(vec![call(
                0,
                Some("c"),
                Some("github_list_issues"),
                Some(r#"{"repo": "#),
            )]),
            None,
        ),
        chunk(
            None,
            Some(vec![call(
                0,
                None,
                Some("github_list_issues"),
                Some(r#""ghost"}"#),
            )]),
            None,
        ),
        chunk(None, None, Some("tool_calls")),
    ]);
    let bad_json = reply(&[
        chunk(
            None,
            Some(vec![call(
                0,
                Some("a"),
                Some("github_list_issues"),
                Some("not json"),
            )]),
            None,
        ),
        chunk(
            None,
            Some(vec![call(
                1,
                Some("b"),
                Some("github_list_issues"),
                Some(r#"{"repo": "ghost"}"#),
            )]),
            None,
        ),
        chunk(None, None, Some("tool_calls")),
    ]);
    let server = serving([no_ids, repeated_name, bad_json]).await;
    let m = model(openai_target(&server.uri()));

    // Missing call id gets a stable synthetic id.
    let evs = events(m.stream(context(), &tools(), &options())).await;
    let calls = tool_calls(&evs);
    assert_eq!(calls.len(), 1);
    assert_eq!(
        (calls[0].0.as_str(), calls[0].1.as_str()),
        ("call_0", "github_list_issues")
    );
    assert_eq!(calls[0].2["repo"], "ghost");

    // Repeated tool name in subsequent chunks is not doubled.
    let evs = events(m.stream(context(), &tools(), &options())).await;
    let calls = tool_calls(&evs);
    assert_eq!(
        (calls[0].0.as_str(), calls[0].1.as_str()),
        ("c", "github_list_issues")
    );
    assert_eq!(calls[0].2["repo"], "ghost");

    // Malformed arguments drop only that call without flagging cut-off.
    let evs = events(m.stream(context(), &tools(), &options())).await;
    assert_eq!(tool_calls(&evs).len(), 1);
    assert_eq!(tool_calls(&evs)[0].0, "b");
    assert!(cut_offs(&evs).is_empty());
}

#[tokio::test]
async fn test_openai_plain_reply_and_cached_usage() {
    let server = serving([
        fixture("openai", "plain"),
        fixture("openai", "usage_cached"),
    ])
    .await;
    let m = model(openai_target(&server.uri()));

    let evs = events(m.stream(context(), &tools(), &options())).await;
    assert!(tool_calls(&evs).is_empty());
    assert_eq!(text(&evs), "Three open.");
    assert!(cut_offs(&evs).is_empty());
    assert_eq!(evs.last(), Some(&Event::Finished(FinishReason::End)));

    let evs = events(m.stream(context(), &tools(), &options())).await;
    let usage = evs.iter().find_map(|e| match e {
        Event::Usage(u) => Some(u.clone()),
        _ => None,
    });
    assert_eq!(
        usage,
        Some(Usage {
            input_tokens: 3000,
            output_tokens: 12,
            cache_read_tokens: Some(2816),
            cache_write_tokens: None,
            reasoning_tokens: Some(0),
        })
    );
}

// --- a reply cut off at the output cap ------------------------------------------------------

#[tokio::test]
async fn test_openai_cut_off_redos_truncation_and_text_flags() {
    let partial = chunk(
        None,
        Some(vec![call(0, Some("t1"), Some("change"), Some(r#"{"n": "#))]),
        None,
    );
    let complete = |args| {
        reply(&[
            chunk(
                None,
                Some(vec![call(0, Some("t1"), Some("change"), Some(args))]),
                None,
            ),
            chunk(None, None, Some("tool_calls")),
        ])
    };
    check_cutoffs(
        Protocol::Openai,
        context(),
        tools(),
        complete(r#"{"op": "comment", "n": 390}"#),
        partial,
        complete(r#"{"n": 1}"#),
        cut_reply(),
    )
    .await;
}

#[tokio::test]
async fn test_openai_stream_error_and_key_redacted_refusal() {
    let server = serving([format!(
        "data: {}\n\n",
        json!({"error": {"message": "model 'x' not found", "type": "invalid_request_error"}})
    )])
    .await;
    let err =
        first_error(model(openai_target(&server.uri())).stream(context(), &tools(), &options()))
            .await;
    assert_eq!(
        err,
        LlmError::Api {
            kind: "invalid_request_error".into(),
            message: "model 'x' not found".into()
        }
    );

    let body = json!({"error": {"message": format!("Incorrect API key provided: {KEY}"), "type": "invalid_request_error"}});
    let server = refusing(401, &body.to_string()).await;
    let err =
        first_error(model(openai_target(&server.uri())).stream(context(), &tools(), &options()))
            .await;
    assert_eq!(
        err.to_string(),
        "HTTP 401: Incorrect API key provided: [password]"
    );
}

// --- the interface ----------------------------------------------------------------------

#[tokio::test]
async fn test_provider_cap_fields_and_reasoning_effort() {
    let cases = [
        ("ollama", "qwen3:8b", None, "max_tokens", 2000),
        ("openai", "gpt-4.1", None, "max_completion_tokens", 2000),
        (
            "openai",
            "gpt-5.5",
            Some("none"),
            "max_completion_tokens",
            2000 + REASONING_HEADROOM,
        ),
    ];
    let server = serving(cases.map(|_| fixture("openai", "plain"))).await;
    for (provider, model_id, ..) in cases {
        let mut env = vec![
            ("GHOST_LLM_PROVIDER", provider),
            ("GHOST_LLM_MODEL", model_id),
        ];
        if provider == "openai" {
            env.push(("OPENAI_API_KEY", "s"));
        }
        let m = connected(&env, &server.uri());
        assert_eq!(m.protocol(), Protocol::Openai);
        assert_eq!(m.target().model, model_id);
        events(m.stream(context(), &tools(), &options())).await;
    }
    let sent = requests(&server).await;
    assert_eq!(sent.len(), cases.len());
    for (req, (provider, model_id, effort, cap_field, cap_value)) in sent.iter().zip(cases) {
        assert_eq!(req.url.path(), "/chat/completions", "{model_id}");
        assert_eq!(
            req.headers.contains_key("authorization"),
            provider == "openai",
            "{model_id}"
        );
        let body: Value = serde_json::from_slice(&req.body).unwrap();
        assert_eq!(body["model"], model_id);
        assert_eq!(body[cap_field], cap_value, "{model_id}");
        for field in ["max_tokens", "max_completion_tokens"] {
            assert_eq!(
                body.get(field).is_some(),
                field == cap_field,
                "{model_id} {field}"
            );
        }
        assert_eq!(
            body.get("reasoning_effort").and_then(Value::as_str),
            effort,
            "{model_id}"
        );
    }
}

#[tokio::test]
async fn test_openai_complete_and_probe_interface() {
    // Reasoning model carries effort and headroom on both complete() and probe().
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "Hi."}, "finish_reason": "stop"}]
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(Replies::new([fixture("openai", "plain")]))
        .mount(&server)
        .await;
    let m = connected(
        &[
            ("GHOST_LLM_PROVIDER", "openai"),
            ("GHOST_LLM_MODEL", "o4-mini"),
            ("OPENAI_API_KEY", "k"),
        ],
        &server.uri(),
    );
    assert_eq!(m.complete("Be brief.", "Hello?", 16).await.unwrap(), "Hi.");
    let p = m.probe("Say hi.", 16, None).await;
    assert_eq!(p.error, None);
    let sent = bodies(&server).await;
    for req in &sent {
        assert_eq!(req["reasoning_effort"], "low");
        assert_eq!(req["max_completion_tokens"], 16 + REASONING_HEADROOM);
        assert!(req.get("max_tokens").is_none());
    }
    assert_eq!(
        sent[0]["messages"],
        json!([{"role": "system", "content": "Be brief."}, {"role": "user", "content": "Hello?"}])
    );
    assert!(sent[0].get("stream").is_none());
    assert_eq!(sent[1]["stream"], true);

    // Non-reasoning probe times the first token and returns full text.
    let probe_server = serving([reply(&[
        chunk(Some("Hello"), None, None),
        chunk(Some(" there."), None, None),
        chunk(None, None, Some("stop")),
    ])])
    .await;
    let ollama = connected(
        &[
            ("GHOST_LLM_PROVIDER", "ollama"),
            ("GHOST_LLM_MODEL", "qwen3:8b"),
        ],
        &probe_server.uri(),
    );
    let p = ollama.probe("Say hi.", 16, None).await;
    assert_eq!(p.error, None);
    assert_eq!(p.text, "Hello there.");
    assert_eq!(p.model, "test-model");
    assert!(p.ttft.unwrap() <= p.total.unwrap());
    let req = &bodies(&probe_server).await[0];
    assert_eq!(req["max_tokens"], 16);
    assert_eq!(
        req["messages"],
        json!([{"role": "user", "content": "Say hi."}])
    );
}
