mod common;

use common::*;
use nexus_protocol::Provider;
use nexus_router::anthropic::{API_VERSION, Anthropic, DEFAULT_MAX_TOKENS};
use nexus_router::{
    ChatProvider, ChatRequest, ChatResponse, EventStream, Message, Part, ProviderCall,
    ProviderError, Reasoning, Role, Signature, StopReason, StreamEvent, ToolCall, ToolResult,
    ToolSpec, Usage,
};
use nexus_security::Secret;
use serde_json::json;

const KEY: &str = "sk-ant-test";

async fn run(mock: &Mock, req: &ChatRequest) -> Result<Vec<StreamEvent>, ProviderError> {
    let cfg = config(
        &api_slot("s", "anthropic", &mock.origin(), "nexus:a"),
        &["s"],
    );
    let secret = Secret::new(KEY);
    let mut stream: Box<dyn EventStream> = Anthropic::new(reqwest::Client::new())
        .start(ProviderCall {
            slot_id: "s",
            slot: &cfg.accounts.slots["s"],
            secret: Some(&secret),
            request: req,
        })
        .await?;
    let mut events = Vec::new();
    while let Some(ev) = stream.next_event().await {
        events.push(ev?);
    }
    Ok(events)
}

fn ask() -> ChatRequest {
    ChatRequest {
        messages: vec![Message::user("hi")],
        ..ChatRequest::default()
    }
}

fn sig(provider: Provider, value: &str) -> Option<Signature> {
    Some(Signature {
        provider,
        value: value.into(),
    })
}

#[tokio::test]
async fn streams_text_and_sends_required_headers() {
    let mock = Mock::start(|_| anthropic_text_reply(&["Hel", "lo"], 9, 2)).await;
    let events = run(&mock, &ask()).await.unwrap();
    assert_eq!(
        events,
        vec![
            StreamEvent::TextDelta("Hel".into()),
            StreamEvent::TextDelta("lo".into()),
            StreamEvent::Usage(Usage {
                input_tokens: 9,
                output_tokens: 2,
                ..Usage::default()
            }),
            StreamEvent::Done {
                reason: StopReason::EndTurn,
                raw: "end_turn".into()
            },
        ]
    );
    let r = &mock.requests()[0];
    assert_eq!(r.uri, "/v1/messages");
    assert_eq!(r.headers["x-api-key"], KEY);
    assert_eq!(r.authorization, None);
    assert_eq!(r.headers["anthropic-version"], API_VERSION);
    assert_eq!(r.headers["content-type"], "application/json");
    assert_eq!(r.body["model"], "model-s");
    assert_eq!(r.body["stream"], true);
    assert_eq!(r.body["max_tokens"], DEFAULT_MAX_TOKENS);
    assert!(r.body.get("system").is_none() && r.body.get("tools").is_none());
}

#[tokio::test]
async fn fragmented_tool_input_thinking_and_cache_usage() {
    let mock = Mock::start(|_| {
        anthropic_sse(&[
            a_message_start(10, 100, 1000),
            a_block_start(
                0,
                json!({"type": "thinking", "thinking": "", "signature": ""}),
            ),
            a_delta(0, json!({"type": "thinking_delta", "thinking": "Need "})),
            a_delta(0, json!({"type": "thinking_delta", "thinking": "weather."})),
            a_delta(0, json!({"type": "signature_delta", "signature": "SIG-A"})),
            a_block_stop(0),
            a_block_start(
                1,
                json!({"type": "redacted_thinking", "data": "REDACTED-DATA"}),
            ),
            a_block_stop(1),
            a_block_start(
                2,
                json!({"type": "tool_use", "id": "toolu_1", "name": "get_weather", "input": {}}),
            ),
            a_delta(2, json!({"type": "input_json_delta", "partial_json": ""})),
            a_delta(
                2,
                json!({"type": "input_json_delta", "partial_json": "{\"city\": \"Pa"}),
            ),
            json!({"type": "ping"}),
            a_delta(
                2,
                json!({"type": "input_json_delta", "partial_json": "ris\"}"}),
            ),
            a_block_stop(2),
            json!({"type": "some_future_event"}),
            a_message_delta("tool_use", 42),
            a_message_stop(),
        ])
    })
    .await;
    let req = ChatRequest {
        system: Some("be brief".into()),
        messages: vec![Message::user("weather?")],
        tools: vec![ToolSpec {
            name: "get_weather".into(),
            description: "Current weather".into(),
            parameters: json!({"type": "object"}),
        }],
        max_tokens: Some(64),
        temperature: Some(0.2),
        cli_session: None,
        audit_root: None,
        review_copy: false,
    };
    let events = run(&mock, &req).await.unwrap();
    let r = ChatResponse::from_events(&events);
    let calls: Vec<_> = r.tool_calls().collect();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].id, "toolu_1");
    assert_eq!(calls[0].arguments_json().unwrap(), json!({"city": "Paris"}));
    assert_eq!(
        r.parts[0],
        Part::Reasoning(Reasoning {
            text: "Need weather.".into(),
            signature: sig(Provider::Anthropic, "SIG-A"),
            redacted: false,
        })
    );
    assert_eq!(
        r.parts[1],
        Part::Reasoning(Reasoning {
            text: String::new(),
            signature: sig(Provider::Anthropic, "REDACTED-DATA"),
            redacted: true,
        })
    );
    // input_tokens includes cache writes and reads; Usage comes right before Done.
    assert_eq!(
        r.usage,
        Some(Usage {
            input_tokens: 1110,
            output_tokens: 42,
            cache_read_tokens: 1000,
            cache_write_tokens: 100,
            reasoning_tokens: 0,
        })
    );
    assert!(matches!(events[events.len() - 2], StreamEvent::Usage(_)));
    assert_eq!(r.stop, Some((StopReason::ToolUse, "tool_use".into())));

    let body = &mock.requests()[0].body;
    assert_eq!(body["system"], "be brief");
    assert_eq!(body["max_tokens"], 64);
    assert!(
        body.get("temperature").is_none(),
        "rejected by {API_VERSION}"
    );
    assert_eq!(body["tools"][0]["input_schema"]["type"], "object");
}

#[tokio::test]
async fn follow_up_request_wire_format_and_signature_hygiene() {
    let mock = Mock::start(|_| anthropic_text_reply(&["ok"], 1, 1)).await;
    let call = ToolCall {
        id: "toolu_1".into(),
        name: "get_weather".into(),
        arguments: "{\"city\":\"Paris\"}".into(),
        signature: sig(Provider::Gemini, "GEMINI-FC-SIG"),
    };
    let req = ChatRequest {
        messages: vec![
            Message::user("weather?"),
            Message {
                role: Role::Assistant,
                parts: vec![
                    Part::Reasoning(Reasoning {
                        text: "Need weather.".into(),
                        signature: sig(Provider::Anthropic, "SIG-A"),
                        redacted: false,
                    }),
                    Part::Reasoning(Reasoning {
                        text: String::new(),
                        signature: sig(Provider::Anthropic, "REDACTED-DATA"),
                        redacted: true,
                    }),
                    // Foreign or unsigned reasoning must not reach Anthropic.
                    Part::Reasoning(Reasoning {
                        text: "gemini thought".into(),
                        signature: sig(Provider::Gemini, "GEMINI-SIG"),
                        redacted: false,
                    }),
                    Part::Reasoning(Reasoning {
                        text: "openai-ish".into(),
                        signature: None,
                        redacted: false,
                    }),
                    Part::Text("Checking.".into()),
                    Part::ToolCall(call),
                ],
            },
            Message {
                role: Role::User,
                parts: vec![
                    Part::Text("and hurry".into()),
                    Part::ToolResult(ToolResult {
                        call_id: "toolu_1".into(),
                        name: "get_weather".into(),
                        content: "sunny".into(),
                        is_error: false,
                    }),
                    Part::ToolResult(ToolResult {
                        call_id: "toolu_2".into(),
                        name: "get_time".into(),
                        content: "boom".into(),
                        is_error: true,
                    }),
                ],
            },
        ],
        ..ChatRequest::default()
    };
    run(&mock, &req).await.unwrap();
    let body = &mock.requests()[0].body;
    assert_eq!(
        body["messages"],
        json!([
            {"role": "user", "content": [{"type": "text", "text": "weather?"}]},
            {"role": "assistant", "content": [
                {"type": "thinking", "thinking": "Need weather.", "signature": "SIG-A"},
                {"type": "redacted_thinking", "data": "REDACTED-DATA"},
                {"type": "text", "text": "Checking."},
                {"type": "tool_use", "id": "toolu_1", "name": "get_weather", "input": {"city": "Paris"}},
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "toolu_1", "content": "sunny", "is_error": false},
                {"type": "tool_result", "tool_use_id": "toolu_2", "content": "boom", "is_error": true},
                {"type": "text", "text": "and hurry"},
            ]},
        ])
    );
    assert!(!body.to_string().contains("GEMINI"));
}

#[tokio::test]
async fn maps_every_stop_reason() {
    for (raw, want) in [
        ("end_turn", StopReason::EndTurn),
        ("tool_use", StopReason::ToolUse),
        ("max_tokens", StopReason::MaxTokens),
        ("stop_sequence", StopReason::StopSequence),
        ("refusal", StopReason::Refusal),
        ("pause_turn", StopReason::Other),
        ("model_context_window_exceeded", StopReason::Other),
    ] {
        let mock = Mock::start(move |_| {
            anthropic_sse(&[
                a_message_start(1, 0, 0),
                a_message_delta(raw, 1),
                a_message_stop(),
            ])
        })
        .await;
        let events = run(&mock, &ask()).await.unwrap();
        assert_eq!(
            events.last(),
            Some(&StreamEvent::Done {
                reason: want,
                raw: raw.into()
            }),
            "{raw}"
        );
    }
}

#[tokio::test]
async fn stream_and_http_errors_are_classified() {
    // Mid-stream `error` event after some text: text first, then Transient.
    let mock = Mock::start(|_| {
        anthropic_sse(&[
            a_message_start(1, 0, 0),
            a_block_start(0, json!({"type": "text", "text": ""})),
            a_delta(0, json!({"type": "text_delta", "text": "part"})),
            json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}),
        ])
    })
    .await;
    let cfg = config(
        &api_slot("s", "anthropic", &mock.origin(), "nexus:a"),
        &["s"],
    );
    let secret = Secret::new(KEY);
    let req = ask();
    let mut stream = Anthropic::new(reqwest::Client::new())
        .start(ProviderCall {
            slot_id: "s",
            slot: &cfg.accounts.slots["s"],
            secret: Some(&secret),
            request: &req,
        })
        .await
        .unwrap();
    assert_eq!(
        stream.next_event().await.unwrap().unwrap(),
        StreamEvent::TextDelta("part".into())
    );
    let err = stream.next_event().await.unwrap().unwrap_err();
    assert!(
        matches!(&err, ProviderError::Transient { status: Some(529), detail } if detail.contains("overloaded_error")),
        "{err:?}"
    );
    assert!(stream.next_event().await.is_none());

    // An error event before any content surfaces as the first event (failover-able).
    let mock = Mock::start(|_| {
        anthropic_sse(&[
            a_message_start(1, 0, 0),
            json!({"type": "error", "error": {"type": "rate_limit_error", "message": "slow"}}),
        ])
    })
    .await;
    let err = run(&mock, &ask()).await.unwrap_err();
    assert_eq!(err.reason(), "rate_limited");

    // Truncated stream: no message_stop.
    let mock = Mock::start(|_| anthropic_sse(&[a_message_start(1, 0, 0)])).await;
    assert_eq!(run(&mock, &ask()).await.unwrap_err().reason(), "transient");

    let mock = Mock::start(|_| {
        status(
            401,
            &[],
            r#"{"type":"error","error":{"type":"authentication_error"}}"#,
        )
    })
    .await;
    assert!(matches!(
        run(&mock, &ask()).await.unwrap_err(),
        ProviderError::Auth { status: 401, .. }
    ));

    let mock = Mock::start(|_| status(429, &[("retry-after", "12")], "{}")).await;
    assert!(matches!(
        run(&mock, &ask()).await.unwrap_err(),
        ProviderError::RateLimited {
            retry_after: Some(12),
            ..
        }
    ));

    let mock = Mock::start(|_| status(529, &[], "overloaded")).await;
    assert_eq!(run(&mock, &ask()).await.unwrap_err().reason(), "transient");
}

#[test]
fn boundary_splits_system_into_cached_static_block() {
    let req = ChatRequest {
        system: Some(format!(
            "persona\n{}\n## Memory\nfact",
            nexus_router::SYSTEM_DYNAMIC_BOUNDARY
        )),
        messages: vec![Message {
            role: Role::User,
            parts: vec![Part::Text("hi".into())],
        }],
        ..ChatRequest::default()
    };
    let body = nexus_router::anthropic::request_body("m", &req);
    assert_eq!(
        body["system"],
        json!([
            {"type": "text", "text": "persona", "cache_control": {"type": "ephemeral"}},
            {"type": "text", "text": "## Memory\nfact"},
        ])
    );
    let plain = ChatRequest {
        system: Some("be brief".into()),
        ..req
    };
    assert_eq!(
        nexus_router::anthropic::request_body("m", &plain)["system"],
        "be brief"
    );
}
