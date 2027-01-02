//! OpenAI Chat Completions adapter (`POST {base_url}/chat/completions`).
//! Covers OpenAI, DeepSeek, OpenRouter, Ollama, `mlx_lm.server` and llama.cpp.

use std::collections::{BTreeMap, VecDeque};

use nexus_security::Secret;
use serde_json::{Value, json};

use crate::contract::{ChatRequest, Part, Role, StopReason, StreamEvent, ToolCall, Usage};
pub use crate::provider::SseParser;
use crate::provider::{
    BoxFuture, ChatProvider, EventStream, ProviderCall, ProviderError, describe_reqwest, send,
};

pub struct OpenAiCompat {
    http: reqwest::Client,
}

impl OpenAiCompat {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }
}

/// Request body for one call. Public for adapter tests.
pub fn request_body(model: &str, req: &ChatRequest) -> Value {
    let mut messages = Vec::new();
    if let Some(system) = &req.system {
        let system = crate::contract::strip_system_boundary(system);
        messages.push(json!({"role": "system", "content": system}));
    }
    for m in &req.messages {
        let text: String = m
            .parts
            .iter()
            .filter_map(|p| match p {
                Part::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        match m.role {
            Role::User => {
                // Tool results first: they must directly follow the assistant tool_calls.
                for p in &m.parts {
                    if let Part::ToolResult(r) = p {
                        messages.push(json!({
                            "role": "tool",
                            "tool_call_id": r.call_id,
                            "content": r.content,
                        }));
                    }
                }
                if !text.is_empty() {
                    messages.push(json!({"role": "user", "content": text}));
                }
            }
            Role::Assistant => {
                let calls: Vec<Value> = m
                    .parts
                    .iter()
                    .filter_map(|p| match p {
                        Part::ToolCall(c) => Some(json!({
                            "id": c.id,
                            "type": "function",
                            "function": {"name": c.name, "arguments": c.arguments},
                        })),
                        _ => None,
                    })
                    .collect();
                let mut msg = json!({
                    "role": "assistant",
                    "content": if text.is_empty() { Value::Null } else { Value::String(text) },
                });
                if !calls.is_empty() {
                    msg["tool_calls"] = Value::Array(calls);
                }
                messages.push(msg);
            }
        }
    }
    let mut body = json!({
        "model": model,
        "messages": messages,
        "stream": true,
        "stream_options": {"include_usage": true},
    });
    if !req.tools.is_empty() {
        body["tools"] = req
            .tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.parameters,
                    },
                })
            })
            .collect();
    }
    // `max_tokens`, not `max_completion_tokens`: the compat servers this adapter
    // targets (DeepSeek, Ollama, llama.cpp, mlx_lm) read `max_tokens`.
    if let Some(n) = req.max_tokens {
        body["max_tokens"] = json!(n);
    }
    if let Some(t) = req.temperature {
        body["temperature"] = json!(t);
    }
    body
}

impl ChatProvider for OpenAiCompat {
    fn start<'a>(
        &'a self,
        call: ProviderCall<'a>,
    ) -> BoxFuture<'a, Result<Box<dyn EventStream>, ProviderError>> {
        Box::pin(async move {
            let secret = call.secret.cloned();
            let base = call
                .slot
                .base_url
                .as_deref()
                .ok_or_else(|| ProviderError::Rejected {
                    status: None,
                    detail: "slot has no base_url".into(),
                })?;
            let url = format!("{}/chat/completions", base.trim_end_matches('/'));
            let body = request_body(&call.slot.model, call.request);
            let mut rb = self
                .http
                .post(url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .header(reqwest::header::ACCEPT, "text/event-stream")
                .body(body.to_string());
            if let Some(s) = &secret {
                rb = rb.bearer_auth(s.expose());
            }
            let resp = send(rb, secret.as_ref()).await?;
            Ok(Box::new(OpenAiStream {
                resp,
                secret,
                sse: SseParser::default(),
                pending: VecDeque::new(),
                calls: BTreeMap::new(),
                finish: None,
                usage: None,
                finished: false,
            }) as Box<dyn EventStream>)
        })
    }
}

#[derive(Debug, Default)]
struct PartialCall {
    id: String,
    name: String,
    arguments: String,
}

struct OpenAiStream {
    resp: reqwest::Response,
    secret: Option<Secret>,
    sse: SseParser,
    pending: VecDeque<StreamEvent>,
    /// Tool-call fragments by `index`.
    calls: BTreeMap<u64, PartialCall>,
    finish: Option<String>,
    usage: Option<Usage>,
    finished: bool,
}

fn stop_reason(raw: &str) -> StopReason {
    match raw {
        "stop" => StopReason::EndTurn,
        "tool_calls" | "function_call" => StopReason::ToolUse,
        "length" => StopReason::MaxTokens,
        "content_filter" => StopReason::Refusal,
        _ => StopReason::Other,
    }
}

fn u(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

impl OpenAiStream {
    fn chunk(&mut self, payload: &str) -> Result<(), ProviderError> {
        if payload.trim() == "[DONE]" {
            self.complete();
            return Ok(());
        }
        let v: Value = serde_json::from_str(payload).map_err(|e| {
            ProviderError::transient(format!("invalid stream chunk: {e}"), self.secret.as_ref())
        })?;
        if let Some(err) = v.get("error") {
            return Err(ProviderError::transient(
                format!("stream error: {err}"),
                self.secret.as_ref(),
            ));
        }
        if let Some(us) = v.get("usage").filter(|u| !u.is_null()) {
            self.usage = Some(Usage {
                input_tokens: u(&us["prompt_tokens"]),
                output_tokens: u(&us["completion_tokens"]),
                cache_read_tokens: u(&us["prompt_tokens_details"]["cached_tokens"]),
                cache_write_tokens: 0,
                reasoning_tokens: u(&us["completion_tokens_details"]["reasoning_tokens"]),
            });
        }
        let Some(choice) = v["choices"].as_array().and_then(|c| c.first()) else {
            return Ok(()); // the final usage chunk has `choices: []`
        };
        let delta = &choice["delta"];
        if let Some(t) = delta["content"].as_str().filter(|t| !t.is_empty()) {
            self.pending.push_back(StreamEvent::TextDelta(t.to_owned()));
        }
        for tc in delta["tool_calls"].as_array().into_iter().flatten() {
            let index = tc["index"].as_u64().unwrap_or(0);
            let c = self.calls.entry(index).or_default();
            if let Some(id) = tc["id"].as_str().filter(|s| !s.is_empty()) {
                c.id = id.to_owned();
            }
            if let Some(name) = tc["function"]["name"]
                .as_str()
                .filter(|_| c.name.is_empty())
            {
                c.name = name.to_owned();
            }
            if let Some(a) = tc["function"]["arguments"].as_str() {
                c.arguments.push_str(a);
            }
        }
        if let Some(f) = choice["finish_reason"].as_str() {
            self.finish = Some(f.to_owned());
        }
        Ok(())
    }

    /// Emits accumulated tool calls, usage and `Done` (once).
    fn complete(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        for (index, c) in std::mem::take(&mut self.calls) {
            self.pending.push_back(StreamEvent::ToolCall(ToolCall {
                id: if c.id.is_empty() {
                    format!("call_{index}")
                } else {
                    c.id
                },
                name: c.name,
                arguments: c.arguments,
                signature: None,
            }));
        }
        if let Some(u) = self.usage.take() {
            self.pending.push_back(StreamEvent::Usage(u));
        }
        let raw = self.finish.take().unwrap_or_default();
        self.pending.push_back(StreamEvent::Done {
            reason: stop_reason(&raw),
            raw,
        });
    }

    async fn next(&mut self) -> Option<Result<StreamEvent, ProviderError>> {
        loop {
            if let Some(e) = self.pending.pop_front() {
                return Some(Ok(e));
            }
            if self.finished {
                return None;
            }
            match self.resp.chunk().await {
                Ok(Some(bytes)) => {
                    for payload in self.sse.push(&bytes) {
                        if let Err(e) = self.chunk(&payload) {
                            self.finished = true;
                            return Some(Err(e));
                        }
                    }
                    if let Err(e) = self.sse.check_size(self.secret.as_ref()) {
                        self.finished = true;
                        return Some(Err(e));
                    }
                }
                Ok(None) => {
                    if let Some(payload) = self.sse.finish()
                        && let Err(e) = self.chunk(&payload)
                    {
                        self.finished = true;
                        return Some(Err(e));
                    }
                    if self.finish.is_none() && !self.finished {
                        self.finished = true;
                        return Some(Err(ProviderError::transient(
                            "stream ended before a finish_reason",
                            None,
                        )));
                    }
                    self.complete();
                }
                Err(e) => {
                    self.finished = true;
                    return Some(Err(ProviderError::transient(
                        describe_reqwest(e),
                        self.secret.as_ref(),
                    )));
                }
            }
        }
    }
}

impl EventStream for OpenAiStream {
    fn next_event(&mut self) -> BoxFuture<'_, Option<Result<StreamEvent, ProviderError>>> {
        Box::pin(self.next())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{Message, ToolResult, ToolSpec};

    #[test]
    fn body_maps_roles_tools_and_results() {
        let call = ToolCall {
            id: "call_1".into(),
            name: "get".into(),
            arguments: "{not json".into(),
            signature: Some(crate::contract::Signature {
                provider: nexus_protocol::Provider::Gemini,
                value: "sig".into(),
            }),
        };
        let req = ChatRequest {
            system: Some("sys".into()),
            messages: vec![
                Message::user("hi"),
                Message {
                    role: Role::Assistant,
                    parts: vec![Part::ToolCall(call)],
                },
                Message {
                    role: Role::User,
                    parts: vec![
                        Part::Text("then?".into()),
                        Part::ToolResult(ToolResult {
                            call_id: "call_1".into(),
                            name: "get".into(),
                            content: "42".into(),
                            is_error: false,
                        }),
                    ],
                },
            ],
            tools: vec![ToolSpec {
                name: "get".into(),
                description: "d".into(),
                parameters: json!({"type": "object"}),
            }],
            max_tokens: Some(64),
            temperature: None,
            cli_session: None,
            audit_root: None,
            review_copy: false,
        };
        let b = request_body("m", &req);
        let roles: Vec<&str> = b["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["role"].as_str().unwrap())
            .collect();
        assert_eq!(roles, ["system", "user", "assistant", "tool", "user"]);
        assert_eq!(b["messages"][2]["content"], Value::Null);
        // Invalid argument JSON round-trips verbatim.
        assert_eq!(
            b["messages"][2]["tool_calls"][0]["function"]["arguments"],
            "{not json"
        );
        assert_eq!(b["messages"][3]["tool_call_id"], "call_1");
        assert_eq!(b["tools"][0]["function"]["parameters"]["type"], "object");
        assert_eq!(b["max_tokens"], 64);
        assert!(b.get("temperature").is_none());
        assert_eq!(b["stream_options"]["include_usage"], true);
    }
}
