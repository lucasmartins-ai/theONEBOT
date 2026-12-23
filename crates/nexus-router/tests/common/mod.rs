//! In-process mock OpenAI-compatible servers and router fixtures.
//! Reuse: `mod common;` in a test file, then `Mock::start(|req| ...)`.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use nexus_ledger::{Ledger, NewTask};
use nexus_protocol::{Config, TaskStatus};
use nexus_router::Router;
use nexus_security::{MemoryStore, Secret, SecretStore};
use serde_json::{Value, json};
use tempfile::TempDir;

/// What the mock received.
#[derive(Debug, Clone)]
pub struct Captured {
    /// Path and query, e.g. `/v1/chat/completions` or `/v1beta/models/x:streamGenerateContent?alt=sse`.
    pub uri: String,
    pub headers: HeaderMap,
    pub authorization: Option<String>,
    pub body: Value,
}

pub struct Mock {
    /// `http://127.0.0.1:<port>/v1`, usable as a slot `base_url`.
    pub base_url: String,
    pub requests: Arc<Mutex<Vec<Captured>>>,
}

impl Mock {
    /// Answers every request (any method and path) on `127.0.0.1:0` inside the
    /// test runtime; `reply` can branch on `uri`, headers or body.
    pub async fn start(reply: impl Fn(&Captured) -> Response + Send + Sync + 'static) -> Self {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        let reply = Arc::new(reply);
        let app =
            axum::Router::new().fallback(move |uri: Uri, headers: HeaderMap, body: String| {
                let seen = seen.clone();
                let reply = reply.clone();
                async move {
                    let captured = Captured {
                        uri: uri.to_string(),
                        headers: headers.clone(),
                        authorization: headers
                            .get(header::AUTHORIZATION)
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned),
                        body: serde_json::from_str(&body).unwrap_or(Value::Null),
                    };
                    let resp = reply(&captured);
                    seen.lock().unwrap().push(captured);
                    resp
                }
            });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            base_url: format!("http://{addr}/v1"),
            requests,
        }
    }

    pub fn requests(&self) -> Vec<Captured> {
        self.requests.lock().unwrap().clone()
    }
}

/// An SSE body: one `data:` event per chunk, then `data: [DONE]`.
pub fn sse(chunks: &[Value]) -> Response {
    let mut body: String = chunks.iter().map(|c| format!("data: {c}\n\n")).collect();
    body.push_str("data: [DONE]\n\n");
    ([(header::CONTENT_TYPE, "text/event-stream")], body).into_response()
}

pub fn delta(d: Value) -> Value {
    json!({"choices": [{"index": 0, "delta": d, "finish_reason": null}]})
}

pub fn finish(reason: &str) -> Value {
    json!({"choices": [{"index": 0, "delta": {}, "finish_reason": reason}]})
}

pub fn usage(input: u64, output: u64) -> Value {
    json!({"choices": [], "usage": {"prompt_tokens": input, "completion_tokens": output, "total_tokens": input + output}})
}

/// A complete streamed text reply with usage.
pub fn text_reply(parts: &[&str], input: u64, output: u64) -> Response {
    let mut chunks = vec![delta(json!({"role": "assistant", "content": ""}))];
    chunks.extend(parts.iter().map(|p| delta(json!({"content": p}))));
    chunks.push(finish("stop"));
    chunks.push(usage(input, output));
    sse(&chunks)
}

pub fn status(code: u16, headers: &[(&'static str, &str)], body: impl Into<String>) -> Response {
    let mut resp = (StatusCode::from_u16(code).unwrap(), body.into()).into_response();
    for (k, v) in headers {
        resp.headers_mut().insert(*k, v.parse().unwrap());
    }
    resp
}

/// An `openai-compat` local slot table (no key) or http_api slot (with key_ref).
pub fn slot(id: &str, base_url: &str, key_ref: Option<&str>) -> String {
    match key_ref {
        None => format!(
            "[slots.{id}]\nkind = \"local\"\nprovider = \"openai-compat\"\nmodel_family = \"local\"\n\
             model = \"model-{id}\"\nbase_url = \"{base_url}\"\n"
        ),
        Some(k) => format!(
            "[slots.{id}]\nkind = \"http_api\"\nprovider = \"openai-compat\"\nmodel_family = \"fam-{id}\"\n\
             model = \"model-{id}\"\nbase_url = \"{base_url}\"\nkey_ref = \"{k}\"\n"
        ),
    }
}

pub fn config(accounts: &str, chain: &[&str]) -> Config {
    let routing = format!(
        "[global]\nmax_delegation_depth = 2\nmax_review_rounds = 3\ndefault_task_budget_usd = 2.0\n\
         [roles.triage]\nstrategy = \"cheapest_healthy\"\nchain = {chain:?}\n"
    );
    let accounts = toml::from_str(accounts).unwrap();
    let routing = toml::from_str(&routing).unwrap();
    nexus_protocol::validate(&accounts, &routing).unwrap();
    Config {
        accounts,
        routing,
        accounts_path: PathBuf::new(),
        routing_path: PathBuf::new(),
    }
}

pub const NOW: i64 = 1_800_000_000;

pub struct Fixture {
    pub dir: TempDir,
    pub router: Router,
    pub secrets: Arc<MemoryStore>,
}

impl Fixture {
    pub fn db_path(&self) -> PathBuf {
        self.dir.path().join("ledger.db")
    }
}

/// Router over a fresh ledger with tasks `t1` and `t2`, a fixed clock at
/// [`NOW`] and the given secrets in a [`MemoryStore`].
pub async fn fixture(config: Config, secrets: &[(&str, &str)]) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::open(dir.path().join("ledger.db")).await.unwrap();
    for id in ["t1", "t2"] {
        ledger
            .insert_task(&NewTask {
                task_id: id,
                root_task_id: id,
                parent_task_id: None,
                role: "triage",
                objective: "test",
                status: TaskStatus::Running,
                sensitivity: nexus_protocol::Sensitivity::Standard,
            })
            .await
            .unwrap();
    }
    let store = Arc::new(MemoryStore::default());
    for (k, v) in secrets {
        store.set(&k.parse().unwrap(), &Secret::new(*v)).unwrap();
    }
    let mut router = Router::new(config, ledger, store.clone()).await.unwrap();
    router.set_clock(|| NOW);
    Fixture {
        dir,
        router,
        secrets: store,
    }
}

impl Mock {
    /// `http://127.0.0.1:<port>` (no `/v1`): Anthropic and Gemini paths carry their own version.
    pub fn origin(&self) -> String {
        self.base_url.trim_end_matches("/v1").to_owned()
    }
}

/// An `http_api` slot for any provider, with an explicit `base_url`.
pub fn api_slot(id: &str, provider: &str, base_url: &str, key_ref: &str) -> String {
    format!(
        "[slots.{id}]\nkind = \"http_api\"\nprovider = \"{provider}\"\nmodel_family = \"fam-{id}\"\n\
         model = \"model-{id}\"\nbase_url = \"{base_url}\"\nkey_ref = \"{key_ref}\"\n"
    )
}

// ---- Anthropic Messages streaming ----

/// Named SSE events (`event: <type>` + `data:`), as the Messages API sends them.
pub fn anthropic_sse(events: &[Value]) -> Response {
    let body: String = events
        .iter()
        .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
        .collect();
    ([(header::CONTENT_TYPE, "text/event-stream")], body).into_response()
}

pub fn a_message_start(input: u64, cache_write: u64, cache_read: u64) -> Value {
    json!({"type": "message_start", "message": {
        "id": "msg_1", "type": "message", "role": "assistant", "content": [],
        "model": "m", "stop_reason": null,
        "usage": {"input_tokens": input, "cache_creation_input_tokens": cache_write,
                  "cache_read_input_tokens": cache_read, "output_tokens": 1}}})
}

pub fn a_block_start(index: u64, block: Value) -> Value {
    json!({"type": "content_block_start", "index": index, "content_block": block})
}

pub fn a_delta(index: u64, delta: Value) -> Value {
    json!({"type": "content_block_delta", "index": index, "delta": delta})
}

pub fn a_block_stop(index: u64) -> Value {
    json!({"type": "content_block_stop", "index": index})
}

pub fn a_message_delta(stop_reason: &str, output: u64) -> Value {
    json!({"type": "message_delta", "delta": {"stop_reason": stop_reason, "stop_sequence": null},
           "usage": {"output_tokens": output}})
}

pub fn a_message_stop() -> Value {
    json!({"type": "message_stop"})
}

/// A complete streamed text reply.
pub fn anthropic_text_reply(parts: &[&str], input: u64, output: u64) -> Response {
    let mut ev = vec![
        a_message_start(input, 0, 0),
        a_block_start(0, json!({"type": "text", "text": ""})),
        json!({"type": "ping"}),
    ];
    ev.extend(
        parts
            .iter()
            .map(|p| a_delta(0, json!({"type": "text_delta", "text": p}))),
    );
    ev.extend([
        a_block_stop(0),
        a_message_delta("end_turn", output),
        a_message_stop(),
    ]);
    anthropic_sse(&ev)
}

// ---- Gemini streamGenerateContent?alt=sse ----

/// One `data:` event per chunk, no `[DONE]` (Gemini just closes the body).
pub fn gemini_sse(chunks: &[Value]) -> Response {
    let body: String = chunks
        .iter()
        .map(|c| format!("data: {c}\r\n\r\n"))
        .collect();
    ([(header::CONTENT_TYPE, "text/event-stream")], body).into_response()
}

/// A chunk with the given model parts and optional finish reason.
pub fn g_chunk(parts: Value, finish: Option<&str>) -> Value {
    let mut c = json!({"candidates": [{"content": {"role": "model", "parts": parts}, "index": 0}],
                       "responseId": "resp-1", "modelVersion": "gemini-test"});
    if let Some(f) = finish {
        c["candidates"][0]["finishReason"] = json!(f);
    }
    c
}

pub fn g_usage(prompt: u64, candidates: u64) -> Value {
    json!({"promptTokenCount": prompt, "candidatesTokenCount": candidates,
           "totalTokenCount": prompt + candidates})
}

/// A complete streamed text reply; every chunk carries running usage.
pub fn gemini_text_reply(parts: &[&str], prompt: u64, candidates: u64) -> Response {
    let n = parts.len();
    let chunks: Vec<Value> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let last = i + 1 == n;
            let mut c = g_chunk(json!([{"text": p}]), last.then_some("STOP"));
            c["usageMetadata"] = g_usage(prompt, if last { candidates } else { 1 });
            c
        })
        .collect();
    gemini_sse(&chunks)
}
