//! Anthropic Messages adapter (`POST {base_url}/v1/messages`, streaming).

use std::collections::{HashMap, VecDeque};

use nexus_protocol::Provider;
use nexus_security::Secret;
use serde_json::{Value, json};

use crate::contract::{
    ChatRequest, Part, Reasoning, Role, Signature, StopReason, StreamEvent, ToolCall, Usage,
};
use crate::provider::{
    BoxFuture, ChatProvider, EventStream, ProviderCall, ProviderError, SseHandler, SseStream, send,
};

/// Used when the slot has no `base_url`.
pub const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
/// `anthropic-version` header. `2026-10-21` rejects `temperature` with a
/// 400, so [`ChatRequest::temperature`] is never sent to this provider.
pub const API_VERSION: &str = "2026-10-21";
/// `max_tokens` is mandatory on this API; sent when the request has none.
pub const DEFAULT_MAX_TOKENS: u32 = 4096;

pub struct Anthropic {
    http: reqwest::Client,
}

impl Anthropic {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }
}

/// The signature value when this provider issued it; foreign ones are dropped.
fn own(sig: &Option<Signature>) -> Option<&str> {
    sig.as_ref()
        .filter(|s| s.provider == Provider::Anthropic)
        .map(|s| s.value.as_str())
}

/// Request body for one call. Public for adapter tests.
pub fn request_body(model: &str, req: &ChatRequest) -> Value {
    let mut messages = Vec::new();
    for m in &req.messages {
        let mut content = Vec::new();
        match m.role {
            Role::User => {
                // Tool results first: they must open the user turn that follows tool_use.
                for p in &m.parts {
                    if let Part::ToolResult(r) = p {
                        content.push(json!({
                            "type": "tool_result",
                            "tool_use_id": r.call_id,
                            "content": r.content,
                            "is_error": r.is_error,
                        }));
                    }
                }
                for p in &m.parts {
                    if let Part::Text(t) = p
                        && !t.is_empty()
                    {
                        content.push(json!({"type": "text", "text": t}));
                    }
                }
            }
            Role::Assistant => {
                for p in &m.parts {
                    match p {
                        Part::Reasoning(r) => match own(&r.signature) {
                            Some(data) if r.redacted => {
                                content.push(json!({"type": "redacted_thinking", "data": data}))
                            }
                            Some(sig) => content.push(json!({
                                "type": "thinking",
                                "thinking": r.text,
                                "signature": sig,
                            })),
                            None => {}
                        },
                        Part::Text(t) if !t.is_empty() => {
                            content.push(json!({"type": "text", "text": t}))
                        }
                        Part::ToolCall(c) => content.push(json!({
                            "type": "tool_use",
                            "id": c.id,
                            "name": c.name,
                            // ponytail: arguments that are not a JSON object (invalid
                            // OpenAI output) become `{}`; the API only accepts objects.
                            "input": c.arguments_json().ok().filter(Value::is_object)
                                .unwrap_or_else(|| json!({})),
                        })),
                        _ => {}
                    }
                }
            }
        }
        if !content.is_empty() {
            let role = match m.role {
                Role::User => "user",
                Role::Assistant => "assistant",
            };
            messages.push(json!({"role": role, "content": content}));
        }
    }
    let mut body = json!({
        "model": model,
        "max_tokens": req.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS),
        "messages": messages,
        "stream": true,
    });
    if let Some(system) = &req.system {
        // A boundary marker splits the system into a cached static block and
        // a per-turn block, so the static prefix is read from cache.
        body["system"] = match crate::contract::split_system_boundary(system) {
            (head, Some(tail)) if !head.is_empty() => {
                let mut blocks = vec![json!({
                    "type": "text",
                    "text": head,
                    "cache_control": {"type": "ephemeral"},
                })];
                if !tail.is_empty() {
                    blocks.push(json!({"type": "text", "text": tail}));
                }
                json!(blocks)
            }
            _ => json!(crate::contract::strip_system_boundary(system)),
        };
    }
    if !req.tools.is_empty() {
        body["tools"] = req
            .tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.parameters,
                })
            })
            .collect();
    }
    body
}

impl ChatProvider for Anthropic {
    fn start<'a>(
        &'a self,
        call: ProviderCall<'a>,
    ) -> BoxFuture<'a, Result<Box<dyn EventStream>, ProviderError>> {
        Box::pin(async move {
            let secret = call.secret.cloned();
            let base = call.slot.base_url.as_deref().unwrap_or(DEFAULT_BASE_URL);
            let url = format!("{}/v1/messages", base.trim_end_matches('/'));
            let body = request_body(&call.slot.model, call.request);
            let mut rb = self
                .http
                .post(url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .header(reqwest::header::ACCEPT, "text/event-stream")
                .header("anthropic-version", API_VERSION)
                .body(body.to_string());
            if let Some(s) = &secret {
                rb = rb.header("x-api-key", s.expose());
            }
            let resp = send(rb, secret.as_ref()).await?;
            Ok(Box::new(SseStream::new(resp, secret, Handler::default())) as Box<dyn EventStream>)
        })
    }
}

enum Block {
    Text,
    Thinking {
        text: String,
        signature: String,
    },
    Tool {
        id: String,
        name: String,
        args: String,
    },
    Other,
}

/// Raw `usage` counters, merged field-wise from `message_start` and the
/// cumulative `message_delta` values.
#[derive(Default)]
struct RawUsage {
    input: u64,
    cache_write: u64,
    cache_read: u64,
    output: u64,
}

impl RawUsage {
    fn merge(&mut self, v: &Value) {
        for (key, slot) in [
            ("input_tokens", &mut self.input),
            ("cache_creation_input_tokens", &mut self.cache_write),
            ("cache_read_input_tokens", &mut self.cache_read),
            ("output_tokens", &mut self.output),
        ] {
            if let Some(n) = v[key].as_u64() {
                *slot = n;
            }
        }
    }

    /// `input_tokens` excludes cached input on this API; the contract includes it.
    fn normalized(&self) -> Usage {
        Usage {
            input_tokens: self.input + self.cache_write + self.cache_read,
            output_tokens: self.output,
            cache_read_tokens: self.cache_read,
            cache_write_tokens: self.cache_write,
            // Thinking is billed inside `output_tokens` with no separate count.
            reasoning_tokens: 0,
        }
    }
}

#[derive(Default)]
struct Handler {
    blocks: HashMap<u64, Block>,
    usage: RawUsage,
    stop: Option<String>,
}

fn stop_reason(raw: &str) -> StopReason {
    match raw {
        "end_turn" => StopReason::EndTurn,
        "tool_use" => StopReason::ToolUse,
        "max_tokens" => StopReason::MaxTokens,
        "stop_sequence" => StopReason::StopSequence,
        "refusal" => StopReason::Refusal,
        _ => StopReason::Other, // pause_turn, model_context_window_exceeded, …
    }
}

/// HTTP status an `error.type` corresponds to, for [`ProviderError::from_status`].
fn error_status(kind: &str) -> u16 {
    match kind {
        "invalid_request_error" => 400,
        "authentication_error" => 401,
        "billing_error" => 402,
        "permission_error" => 403,
        "not_found_error" => 404,
        "request_too_large" => 413,
        "rate_limit_error" => 429,
        "timeout_error" => 504,
        "overloaded_error" => 529,
        _ => 500, // api_error and unknown types: transient
    }
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

impl SseHandler for Handler {
    fn payload(
        &mut self,
        payload: &str,
        secret: Option<&Secret>,
        out: &mut VecDeque<StreamEvent>,
    ) -> Result<bool, ProviderError> {
        let v: Value = serde_json::from_str(payload)
            .map_err(|e| ProviderError::transient(format!("invalid stream event: {e}"), secret))?;
        let index = v["index"].as_u64().unwrap_or(0);
        match v["type"].as_str().unwrap_or_default() {
            "message_start" => self.usage.merge(&v["message"]["usage"]),
            "content_block_start" => {
                let b = &v["content_block"];
                let block = match b["type"].as_str().unwrap_or_default() {
                    "text" => {
                        if let Some(t) = b["text"].as_str().filter(|t| !t.is_empty()) {
                            out.push_back(StreamEvent::TextDelta(t.to_owned()));
                        }
                        Block::Text
                    }
                    "thinking" => Block::Thinking {
                        text: s(&b["thinking"]),
                        signature: s(&b["signature"]),
                    },
                    // Arrives whole, with no deltas.
                    "redacted_thinking" => {
                        out.push_back(StreamEvent::Reasoning(Reasoning {
                            text: String::new(),
                            signature: Some(Signature {
                                provider: Provider::Anthropic,
                                value: s(&b["data"]),
                            }),
                            redacted: true,
                        }));
                        Block::Other
                    }
                    "tool_use" => Block::Tool {
                        id: s(&b["id"]),
                        name: s(&b["name"]),
                        args: String::new(),
                    },
                    _ => Block::Other,
                };
                self.blocks.insert(index, block);
            }
            "content_block_delta" => {
                let d = &v["delta"];
                match (self.blocks.get_mut(&index), d["type"].as_str()) {
                    (Some(Block::Text), Some("text_delta")) => {
                        if let Some(t) = d["text"].as_str().filter(|t| !t.is_empty()) {
                            out.push_back(StreamEvent::TextDelta(t.to_owned()));
                        }
                    }
                    (Some(Block::Thinking { text, .. }), Some("thinking_delta")) => {
                        text.push_str(d["thinking"].as_str().unwrap_or_default())
                    }
                    (Some(Block::Thinking { signature, .. }), Some("signature_delta")) => {
                        signature.push_str(d["signature"].as_str().unwrap_or_default())
                    }
                    (Some(Block::Tool { args, .. }), Some("input_json_delta")) => {
                        args.push_str(d["partial_json"].as_str().unwrap_or_default())
                    }
                    _ => {}
                }
            }
            "content_block_stop" => match self.blocks.remove(&index) {
                Some(Block::Thinking { text, signature }) => {
                    out.push_back(StreamEvent::Reasoning(Reasoning {
                        text,
                        signature: (!signature.is_empty()).then_some(Signature {
                            provider: Provider::Anthropic,
                            value: signature,
                        }),
                        redacted: false,
                    }))
                }
                Some(Block::Tool { id, name, args }) => {
                    out.push_back(StreamEvent::ToolCall(ToolCall {
                        id,
                        name,
                        // No deltas at all means a call without arguments.
                        arguments: if args.is_empty() { "{}".into() } else { args },
                        signature: None,
                    }))
                }
                _ => {}
            },
            "message_delta" => {
                if let Some(r) = v["delta"]["stop_reason"].as_str() {
                    self.stop = Some(r.to_owned());
                }
                self.usage.merge(&v["usage"]);
            }
            "message_stop" => {
                // Usage only here, right before Done: an early Usage would make
                // an `error` event that follows count as mid-stream.
                out.push_back(StreamEvent::Usage(self.usage.normalized()));
                let raw = self.stop.take().unwrap_or_default();
                out.push_back(StreamEvent::Done {
                    reason: stop_reason(&raw),
                    raw,
                });
                return Ok(true);
            }
            "error" => {
                let err = &v["error"];
                return Err(ProviderError::from_status(
                    error_status(err["type"].as_str().unwrap_or_default()),
                    None,
                    &format!("stream error: {err}"),
                    secret,
                ));
            }
            _ => {} // ping and event types added later
        }
        Ok(false)
    }

    fn eof(
        &mut self,
        secret: Option<&Secret>,
        _out: &mut VecDeque<StreamEvent>,
    ) -> Result<(), ProviderError> {
        Err(ProviderError::transient(
            "stream ended before message_stop",
            secret,
        ))
    }
}
