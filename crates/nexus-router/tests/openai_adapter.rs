mod common;

use common::*;
use nexus_router::openai::OpenAiCompat;
use nexus_router::{
    ChatProvider, ChatRequest, ChatResponse, EventStream, Message, ProviderCall, ProviderError,
    StopReason, StreamEvent, ToolSpec, Usage,
};
use nexus_security::Secret;
use serde_json::json;

async fn run(
    base_url: &str,
    secret: Option<&Secret>,
    req: &ChatRequest,
) -> Result<Vec<StreamEvent>, ProviderError> {
    let cfg = config(&slot("s", base_url, None), &["s"]);
    let spec = &cfg.accounts.slots["s"];
    let adapter = OpenAiCompat::new(reqwest::Client::new());
    let mut stream: Box<dyn EventStream> = adapter
        .start(ProviderCall {
            slot_id: "s",
            slot: spec,
            secret,
            request: req,
        })
        .await?;
    let mut events = Vec::new();
    while let Some(ev) = stream.next_event().await {
        events.push(ev?);
    }
    Ok(events)
}

fn request() -> ChatRequest {
    ChatRequest {
        system: Some("be brief".into()),
        messages: vec![Message::user("weather in Paris?")],
        tools: vec![ToolSpec {
            name: "get_weather".into(),
            description: "Current weather".into(),
            parameters: json!({"type": "object", "properties": {"city": {"type": "string"}}}),
        }],
        max_tokens: Some(100),
        temperature: Some(0.0),
        cli_session: None,
        audit_root: None,
        review_copy: false,
    }
}

#[tokio::test]
async fn streams_text_and_usage_without_auth_header() {
    let mock = Mock::start(|_| text_reply(&["Hel", "lo", "!"], 11, 3)).await;
    let events = run(&mock.base_url, None, &request()).await.unwrap();
    assert_eq!(
        events,
        vec![
            StreamEvent::TextDelta("Hel".into()),
            StreamEvent::TextDelta("lo".into()),
            StreamEvent::TextDelta("!".into()),
            StreamEvent::Usage(Usage {
                input_tokens: 11,
                output_tokens: 3,
                ..Usage::default()
            }),
            StreamEvent::Done {
                reason: StopReason::EndTurn,
                raw: "stop".into()
            },
        ]
    );

    let reqs = mock.requests();
    assert_eq!(reqs.len(), 1);
    let r = &reqs[0];
    assert_eq!(r.uri, "/v1/chat/completions");
    assert_eq!(r.headers["content-type"], "application/json");
    assert_eq!(r.authorization, None);
    assert_eq!(r.body["model"], "model-s");
    assert_eq!(r.body["stream"], true);
    assert_eq!(r.body["stream_options"]["include_usage"], true);
    assert_eq!(
        r.body["messages"][0],
        json!({"role": "system", "content": "be brief"})
    );
    assert_eq!(
        r.body["messages"][1],
        json!({"role": "user", "content": "weather in Paris?"})
    );
    assert_eq!(r.body["tools"][0]["type"], "function");
    assert_eq!(r.body["tools"][0]["function"]["name"], "get_weather");
    assert_eq!(
        r.body["tools"][0]["function"]["parameters"]["properties"]["city"]["type"],
        "string"
    );
    assert_eq!(r.body["max_tokens"], 100);
    assert_eq!(r.body["temperature"], 0.0);
}

#[tokio::test]
async fn fragmented_tool_calls_become_complete_calls_with_bearer() {
    let mock = Mock::start(|_| {
        sse(&[
            delta(json!({"role": "assistant", "content": null, "tool_calls": [
                {"index": 0, "id": "call_a", "type": "function", "function": {"name": "get_weather", "arguments": ""}}
            ]})),
            delta(json!({"tool_calls": [{"index": 0, "function": {"arguments": "{\"ci"}}]})),
            delta(json!({"tool_calls": [{"index": 1, "id": "call_b", "type": "function", "function": {"name": "get_time", "arguments": "{}"}}]})),
            delta(json!({"tool_calls": [{"index": 0, "function": {"arguments": "ty\":\"Pa"}}]})),
            delta(json!({"tool_calls": [{"index": 0, "function": {"arguments": "ris\"}"}}]})),
            finish("tool_calls"),
            json!({"choices": [], "usage": {"prompt_tokens": 50, "completion_tokens": 20,
                "prompt_tokens_details": {"cached_tokens": 30},
                "completion_tokens_details": {"reasoning_tokens": 5}}}),
        ])
    })
    .await;
    let key = Secret::new("sk-test-123");
    let events = run(&mock.base_url, Some(&key), &request()).await.unwrap();
    let r = ChatResponse::from_events(&events);
    let calls: Vec<_> = r.tool_calls().collect();
    assert_eq!(calls.len(), 2);
    assert_eq!(
        (calls[0].id.as_str(), calls[0].name.as_str()),
        ("call_a", "get_weather")
    );
    assert_eq!(calls[0].arguments_json().unwrap(), json!({"city": "Paris"}));
    assert_eq!(
        (calls[1].id.as_str(), calls[1].arguments.as_str()),
        ("call_b", "{}")
    );
    assert_eq!(r.stop, Some((StopReason::ToolUse, "tool_calls".into())));
    assert_eq!(
        r.usage,
        Some(Usage {
            input_tokens: 50,
            output_tokens: 20,
            cache_read_tokens: 30,
            cache_write_tokens: 0,
            reasoning_tokens: 5,
        })
    );
    // Exactly one event per complete call, no partial ones.
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, StreamEvent::ToolCall(_)))
            .count(),
        2
    );
    assert_eq!(
        mock.requests()[0].authorization.as_deref(),
        Some("Bearer sk-test-123")
    );
}

#[tokio::test]
async fn classifies_http_errors_and_truncated_streams() {
    let mock = Mock::start(
        |r| match r.body["messages"][1]["content"].as_str().unwrap() {
            "429" => status(429, &[("retry-after", "17")], "slow down"),
            "401" => status(401, &[], "bad key"),
            "400" => status(400, &[], "bad request"),
            "503" => status(503, &[], "overloaded"),
            _ => status(
                200,
                &[("content-type", "text/event-stream")],
                format!("data: {}\n\n", delta(json!({"content": "partial"}))),
            ),
        },
    )
    .await;
    let ask = |text: &str| ChatRequest {
        messages: vec![Message::user(text)],
        ..request()
    };
    let err = |text: &'static str| {
        let url = mock.base_url.clone();
        let req = ask(text);
        async move { run(&url, None, &req).await.unwrap_err() }
    };
    assert_eq!(
        err("429").await,
        ProviderError::RateLimited {
            retry_after: Some(17),
            detail: "slow down".into()
        }
    );
    assert_eq!(err("401").await.reason(), "auth");
    assert_eq!(err("400").await.reason(), "rejected");
    assert_eq!(err("503").await.status(), Some(503));
    // Body cut before finish_reason: a Transient error after the text event.
    let e = err("cut").await;
    assert_eq!(e.reason(), "transient", "{e}");

    // Nothing listening: connect error is Transient.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead = format!("http://{}/v1", listener.local_addr().unwrap());
    drop(listener);
    assert_eq!(
        run(&dead, None, &request()).await.unwrap_err().reason(),
        "transient"
    );
}

#[tokio::test]
async fn read_timeout_bounds_wait_for_headers() {
    // A server that accepts the connection and never answers.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let app = axum::Router::new().fallback(std::future::pending::<String>);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let cfg = config(&slot("s", &base, None), &["s"]);
    let http = reqwest::Client::builder()
        .read_timeout(std::time::Duration::from_millis(100))
        .build()
        .unwrap();
    let started = std::time::Instant::now();
    let err = OpenAiCompat::new(http)
        .start(ProviderCall {
            slot_id: "s",
            slot: &cfg.accounts.slots["s"],
            secret: None,
            request: &request(),
        })
        .await
        .err()
        .unwrap();
    assert_eq!(err.reason(), "transient", "{err}");
    assert!(err.detail().contains("timeout"), "{err}");
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}
