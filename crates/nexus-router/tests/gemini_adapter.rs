mod common;

use common::*;
use nexus_protocol::Provider;
use nexus_router::gemini::Gemini;
use nexus_router::{
    ChatProvider, ChatRequest, ChatResponse, EventStream, Message, Part, ProviderCall,
    ProviderError, Reasoning, Role, Signature, StopReason, StreamEvent, ToolCall, ToolResult,
    ToolSpec, Usage,
};
use nexus_security::Secret;
use serde_json::json;

const KEY: &str = "AIza-gemini-test-key";
const URI: &str = "/v1beta/models/model-s:streamGenerateContent?alt=sse";

async fn run(mock: &Mock, req: &ChatRequest) -> Result<Vec<StreamEvent>, ProviderError> {
    let cfg = config(&api_slot("s", "gemini", &mock.origin(), "nexus:g"), &["s"]);
    let secret = Secret::new(KEY);
    let mut stream: Box<dyn EventStream> = Gemini::new(reqwest::Client::new())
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

fn gsig(v: &str) -> Option<Signature> {
    Some(Signature {
        provider: Provider::Gemini,
        value: v.into(),
    })
}

#[tokio::test]
async fn streams_text_with_key_in_header_only() {
    let mock = Mock::start(|_| gemini_text_reply(&["Hel", "lo"], 7, 2)).await;
    let req = ChatRequest {
        system: Some("be brief".into()),
        messages: vec![Message::user("hi")],
        tools: vec![ToolSpec {
            name: "get_weather".into(),
            description: "Current weather".into(),
            parameters: json!({"type": "object", "additionalProperties": false}),
        }],
        max_tokens: Some(50),
        temperature: Some(0.5),
        cli_session: None,
        audit_root: None,
        review_copy: false,
    };
    let events = run(&mock, &req).await.unwrap();
    assert_eq!(
        events,
        vec![
            StreamEvent::TextDelta("Hel".into()),
            StreamEvent::TextDelta("lo".into()),
            StreamEvent::Usage(Usage {
                input_tokens: 7,
                output_tokens: 2,
                ..Usage::default()
            }),
            StreamEvent::Done {
                reason: StopReason::EndTurn,
                raw: "STOP".into()
            },
        ]
    );
    let r = &mock.requests()[0];
    assert_eq!(r.uri, URI);
    assert!(!r.uri.contains(KEY) && !r.uri.contains("key="));
    assert_eq!(r.headers["x-goog-api-key"], KEY);
    assert_eq!(r.authorization, None);
    assert_eq!(r.headers["content-type"], "application/json");
    assert_eq!(
        r.body,
        json!({
            "contents": [{"role": "user", "parts": [{"text": "hi"}]}],
            "systemInstruction": {"parts": [{"text": "be brief"}]},
            "tools": [{"functionDeclarations": [{
                "name": "get_weather",
                "description": "Current weather",
                "parametersJsonSchema": {"type": "object", "additionalProperties": false},
            }]}],
            "generationConfig": {"maxOutputTokens": 50, "temperature": 0.5},
        })
    );
}

#[tokio::test]
async fn function_call_without_id_gets_stable_id_and_round_trips() {
    let mock = Mock::start(|_| {
        let mut last = g_chunk(json!([]), Some("STOP"));
        last["usageMetadata"] = json!({"promptTokenCount": 100, "cachedContentTokenCount": 60,
            "candidatesTokenCount": 10, "thoughtsTokenCount": 5, "toolUsePromptTokenCount": 3,
            "totalTokenCount": 118});
        gemini_sse(&[
            g_chunk(
                json!([{"text": "thinking about it", "thought": true}]),
                None,
            ),
            g_chunk(
                json!([{"functionCall": {"name": "get_weather", "args": {"city": "Paris"}},
                        "thoughtSignature": "FC-SIG"},
                       {"functionCall": {"name": "get_time", "args": {}}}]),
                None,
            ),
            g_chunk(
                json!([{"functionCall": {"id": "server-id", "name": "get_date"}}]),
                None,
            ),
            last,
        ])
    })
    .await;
    let events = run(&mock, &ask()).await.unwrap();
    let r = ChatResponse::from_events(&events);
    let calls: Vec<ToolCall> = r.tool_calls().cloned().collect();
    let ids: Vec<&str> = calls.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["gemini_resp-1_0", "gemini_resp-1_1", "server-id"]);
    assert_eq!(calls[0].arguments_json().unwrap(), json!({"city": "Paris"}));
    assert_eq!(calls[0].signature, gsig("FC-SIG"));
    assert_eq!(calls[1].signature, None);
    assert_eq!(calls[2].arguments, "{}");
    assert_eq!(
        r.parts[0],
        Part::Reasoning(Reasoning {
            text: "thinking about it".into(),
            signature: None,
            redacted: false
        })
    );
    // promptTokenCount already includes cached; thoughts are added to output.
    assert_eq!(
        r.usage,
        Some(Usage {
            input_tokens: 103,
            output_tokens: 15,
            cache_read_tokens: 60,
            cache_write_tokens: 0,
            reasoning_tokens: 5,
        })
    );
    // STOP with tool calls present means ToolUse.
    assert_eq!(r.stop, Some((StopReason::ToolUse, "STOP".into())));

    // The next turn: each functionResponse resolves to its call by id and name.
    let mut history = vec![Message::user("hi"), r.into_message()];
    history.push(Message {
        role: Role::User,
        parts: vec![
            Part::Text("thanks".into()),
            Part::ToolResult(ToolResult {
                call_id: calls[0].id.clone(),
                name: "get_weather".into(),
                content: "sunny".into(),
                is_error: false,
            }),
            Part::ToolResult(ToolResult {
                call_id: calls[1].id.clone(),
                name: "get_time".into(),
                content: "clock broken".into(),
                is_error: true,
            }),
        ],
    });
    let next = Mock::start(|_| gemini_text_reply(&["done"], 1, 1)).await;
    run(
        &next,
        &ChatRequest {
            messages: history,
            ..ChatRequest::default()
        },
    )
    .await
    .unwrap();
    let body = &next.requests()[0].body;
    assert_eq!(
        body["contents"][1],
        json!({"role": "model", "parts": [
            {"functionCall": {"id": "gemini_resp-1_0", "name": "get_weather", "args": {"city": "Paris"}},
             "thoughtSignature": "FC-SIG"},
            {"functionCall": {"id": "gemini_resp-1_1", "name": "get_time", "args": {}}},
            {"functionCall": {"id": "server-id", "name": "get_date", "args": {}}},
        ]})
    );
    assert_eq!(
        body["contents"][2],
        json!({"role": "user", "parts": [
            {"functionResponse": {"id": "gemini_resp-1_0", "name": "get_weather",
                                  "response": {"result": "sunny"}}},
            {"functionResponse": {"id": "gemini_resp-1_1", "name": "get_time",
                                  "response": {"error": "clock broken"}}},
            {"text": "thanks"},
        ]})
    );
}

#[tokio::test]
async fn text_thought_signature_round_trip() {
    // Signature on the first text chunk, and on a trailing empty text part.
    let mock = Mock::start(|_| {
        gemini_sse(&[
            g_chunk(
                json!([{"text": "Hello", "thoughtSignature": "T-SIG"}]),
                None,
            ),
            g_chunk(json!([{"text": " world"}]), None),
            g_chunk(
                json!([{"text": "", "thoughtSignature": "END-SIG"}]),
                Some("STOP"),
            ),
        ])
    })
    .await;
    let events = run(&mock, &ask()).await.unwrap();
    let carrier = |v: &str| {
        Part::Reasoning(Reasoning {
            text: String::new(),
            signature: gsig(v),
            redacted: false,
        })
    };
    let r = ChatResponse::from_events(&events);
    assert_eq!(
        r.parts,
        vec![
            carrier("T-SIG"),
            Part::Text("Hello world".into()),
            carrier("END-SIG")
        ]
    );
    assert_eq!(r.usage, None);

    let next = Mock::start(|_| gemini_text_reply(&["ok"], 1, 1)).await;
    let mut messages = vec![Message::user("hi"), r.into_message()];
    messages.push(Message::user("more"));
    run(
        &next,
        &ChatRequest {
            messages,
            ..ChatRequest::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        next.requests()[0].body["contents"][1]["parts"],
        json!([
            {"text": "Hello world", "thoughtSignature": "T-SIG"},
            {"text": "", "thoughtSignature": "END-SIG"},
        ])
    );
}

#[tokio::test]
async fn foreign_signatures_are_dropped() {
    let mock = Mock::start(|_| gemini_text_reply(&["ok"], 1, 1)).await;
    let anth = |v: &str| {
        Some(Signature {
            provider: Provider::Anthropic,
            value: v.into(),
        })
    };
    let req = ChatRequest {
        messages: vec![
            Message::user("q"),
            Message {
                role: Role::Assistant,
                parts: vec![
                    Part::Reasoning(Reasoning {
                        text: "claude thinking".into(),
                        signature: anth("ANTH-SIG"),
                        redacted: false,
                    }),
                    Part::Reasoning(Reasoning {
                        text: String::new(),
                        signature: anth("ANTH-REDACTED"),
                        redacted: true,
                    }),
                    Part::Reasoning(Reasoning {
                        text: "own thought".into(),
                        signature: gsig("OWN"),
                        redacted: false,
                    }),
                    Part::Text("answer".into()),
                    Part::ToolCall(ToolCall {
                        id: "toolu_9".into(),
                        name: "f".into(),
                        arguments: "{\"a\":1}".into(),
                        signature: anth("ANTH-FC"),
                    }),
                ],
            },
        ],
        ..ChatRequest::default()
    };
    run(&mock, &req).await.unwrap();
    let body = &mock.requests()[0].body;
    assert!(!body.to_string().contains("ANTH"), "{body}");
    assert_eq!(
        body["contents"][1]["parts"],
        json!([
            {"text": "own thought", "thought": true, "thoughtSignature": "OWN"},
            {"text": "answer"},
            {"functionCall": {"id": "toolu_9", "name": "f", "args": {"a": 1}}},
        ])
    );
}

#[tokio::test]
async fn maps_finish_reasons() {
    for (raw, want) in [
        ("STOP", StopReason::EndTurn),
        ("MAX_TOKENS", StopReason::MaxTokens),
        ("SAFETY", StopReason::Refusal),
        ("RECITATION", StopReason::Refusal),
        ("PROHIBITED_CONTENT", StopReason::Refusal),
        ("MALFORMED_FUNCTION_CALL", StopReason::Other),
        ("OTHER", StopReason::Other),
    ] {
        let mock =
            Mock::start(move |_| gemini_sse(&[g_chunk(json!([{"text": "x"}]), Some(raw))])).await;
        let events = run(&mock, &ask()).await.unwrap();
        assert_eq!(
            events.last(),
            Some(&StreamEvent::Done {
                reason: want,
                raw: raw.into()
            })
        );
    }
    // A blocked prompt has no candidates, only promptFeedback.
    let mock = Mock::start(|_| {
        gemini_sse(&[json!({"promptFeedback": {"blockReason": "SAFETY"},
                             "usageMetadata": {"promptTokenCount": 4, "totalTokenCount": 4}})])
    })
    .await;
    let events = run(&mock, &ask()).await.unwrap();
    assert_eq!(
        events,
        vec![
            StreamEvent::Usage(Usage {
                input_tokens: 4,
                ..Usage::default()
            }),
            StreamEvent::Done {
                reason: StopReason::Refusal,
                raw: "SAFETY".into()
            }
        ]
    );
}

#[tokio::test]
async fn errors_are_classified() {
    let err_body = |code: u16, status: &str| {
        json!({"error": {"code": code, "message": "m", "status": status}}).to_string()
    };
    let mock = Mock::start(move |_| status(401, &[], err_body(401, "UNAUTHENTICATED"))).await;
    assert!(matches!(
        run(&mock, &ask()).await.unwrap_err(),
        ProviderError::Auth { status: 401, .. }
    ));
    // No retry delay is documented in the 429 body: only Retry-After counts.
    let mock = Mock::start(move |_| {
        status(
            429,
            &[("retry-after", "9")],
            err_body(429, "RESOURCE_EXHAUSTED"),
        )
    })
    .await;
    assert!(matches!(
        run(&mock, &ask()).await.unwrap_err(),
        ProviderError::RateLimited {
            retry_after: Some(9),
            ..
        }
    ));
    // Error object inside the stream, before any content.
    let mock = Mock::start(|_| {
        gemini_sse(&[
            json!({"error": {"code": 503, "message": "overloaded", "status": "UNAVAILABLE"}}),
        ])
    })
    .await;
    assert!(matches!(
        run(&mock, &ask()).await.unwrap_err(),
        ProviderError::Transient {
            status: Some(503),
            ..
        }
    ));
    // Body closed without a finishReason.
    let mock = Mock::start(|_| gemini_sse(&[g_chunk(json!([{"text": "cut"}]), None)])).await;
    let err = run(&mock, &ask()).await.unwrap_err();
    assert_eq!(err.reason(), "transient");

    // Error after content: the text is delivered first, then Transient.
    let mock = Mock::start(|_| {
        gemini_sse(&[
            g_chunk(json!([{"text": "part"}]), None),
            json!({"error": {"code": 503, "message": "overloaded", "status": "UNAVAILABLE"}}),
        ])
    })
    .await;
    let cfg = config(&api_slot("s", "gemini", &mock.origin(), "nexus:g"), &["s"]);
    let req = ask();
    let mut stream = Gemini::new(reqwest::Client::new())
        .start(ProviderCall {
            slot_id: "s",
            slot: &cfg.accounts.slots["s"],
            secret: None,
            request: &req,
        })
        .await
        .unwrap();
    assert_eq!(
        stream.next_event().await.unwrap().unwrap(),
        StreamEvent::TextDelta("part".into())
    );
    assert!(matches!(
        stream.next_event().await.unwrap().unwrap_err(),
        ProviderError::Transient {
            status: Some(503),
            ..
        }
    ));
    assert!(stream.next_event().await.is_none());
}
