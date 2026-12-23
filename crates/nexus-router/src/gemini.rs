//! Gemini adapter (`POST {base_url}/v1beta/models/{model}:streamGenerateContent?alt=sse`).
//! The key goes in the `x-goog-api-key` header, never in the URL.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

use nexus_protocol::Provider;
use nexus_security::Secret;
use serde_json::{Map, Value, json};

use crate::contract::{
    ChatRequest, Part, Reasoning, Role, Signature, StopReason, StreamEvent, ToolCall, Usage,
};
use crate::provider::{
    BoxFuture, ChatProvider, EventStream, ProviderCall, ProviderError, SseHandler, SseStream, send,
};

/// Used when the slot has no `base_url`.
pub const DEFAULT_BASE_URL: &str = "https://generativelanguage.googleapis.com";

pub struct Gemini {
    http: reqwest::Client,
}

impl Gemini {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }
}

/// The signature value when this provider issued it; foreign ones are dropped.
fn own(sig: &Option<Signature>) -> Option<&str> {
    sig.as_ref()
        .filter(|s| s.provider == Provider::Gemini)
        .map(|s| s.value.as_str())
}

fn signed(mut part: Value, sig: Option<&str>) -> Value {
    if let Some(sig) = sig {
        part["thoughtSignature"] = json!(sig);
    }
    part
}

fn model_parts(parts: &[Part]) -> Vec<Value> {
    let mut out = Vec::new();
    // A part-level text signature waiting for the Text it belongs to.
    let mut carried: Option<&str> = None;
    for p in parts {
        if let Some(sig) = carried.take() {
            if let Part::Text(t) = p {
                out.push(signed(json!({"text": t}), Some(sig)));
                continue;
            }
            out.push(signed(json!({"text": ""}), Some(sig)));
        }
        match p {
            Part::Reasoning(r) => match own(&r.signature) {
                Some(sig) if r.text.is_empty() && !r.redacted => carried = Some(sig),
                Some(sig) => out.push(signed(json!({"text": r.text, "thought": true}), Some(sig))),
                // Unsigned or foreign reasoning is not required back.
                None => {}
            },
            Part::Text(t) if !t.is_empty() => out.push(json!({"text": t})),
            Part::ToolCall(c) => out.push(signed(
                json!({"functionCall": {
                    "id": c.id,
                    "name": c.name,
                    // ponytail: non-object arguments (invalid OpenAI output) become `{}`.
                    "args": c.arguments_json().ok().filter(Value::is_object)
                        .unwrap_or_else(|| json!({})),
                }}),
                own(&c.signature),
            )),
            _ => {}
        }
    }
    if let Some(sig) = carried {
        out.push(signed(json!({"text": ""}), Some(sig)));
    }
    out
}

/// Request body for one call. Public for adapter tests.
pub fn request_body(req: &ChatRequest) -> Value {
    let mut contents = Vec::new();
    for m in &req.messages {
        let (role, parts) = match m.role {
            Role::User => {
                // Function responses first, answering the previous model turn.
                let mut parts: Vec<Value> = m
                    .parts
                    .iter()
                    .filter_map(|p| match p {
                        Part::ToolResult(r) => Some(json!({"functionResponse": {
                            "id": r.call_id,
                            "name": r.name,
                            // Must be an object; "error" is the documented failure key.
                            "response": {(if r.is_error { "error" } else { "result" }): r.content},
                        }})),
                        _ => None,
                    })
                    .collect();
                parts.extend(m.parts.iter().filter_map(|p| match p {
                    Part::Text(t) if !t.is_empty() => Some(json!({"text": t})),
                    _ => None,
                }));
                ("user", parts)
            }
            Role::Assistant => ("model", model_parts(&m.parts)),
        };
        if !parts.is_empty() {
            contents.push(json!({"role": role, "parts": parts}));
        }
    }
    let mut body = json!({"contents": contents});
    if let Some(system) = &req.system {
        let system = crate::contract::strip_system_boundary(system);
        body["systemInstruction"] = json!({"parts": [{"text": system}]});
    }
    if !req.tools.is_empty() {
        let decls: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    // Full JSON Schema; `parameters` takes only the OpenAPI subset.
                    "parametersJsonSchema": t.parameters,
                })
            })
            .collect();
        body["tools"] = json!([{"functionDeclarations": decls}]);
    }
    let mut gen_cfg = Map::new();
    if let Some(n) = req.max_tokens {
        gen_cfg.insert("maxOutputTokens".into(), json!(n));
    }
    if let Some(t) = req.temperature {
        gen_cfg.insert("temperature".into(), json!(t));
    }
    if !gen_cfg.is_empty() {
        body["generationConfig"] = Value::Object(gen_cfg);
    }
    body
}

impl ChatProvider for Gemini {
    fn start<'a>(
        &'a self,
        call: ProviderCall<'a>,
    ) -> BoxFuture<'a, Result<Box<dyn EventStream>, ProviderError>> {
        Box::pin(async move {
            let secret = call.secret.cloned();
            let base = call.slot.base_url.as_deref().unwrap_or(DEFAULT_BASE_URL);
            let url = format!(
                "{}/v1beta/models/{}:streamGenerateContent?alt=sse",
                base.trim_end_matches('/'),
                call.slot.model
            );
            let body = request_body(call.request);
            let mut rb = self
                .http
                .post(url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .header(reqwest::header::ACCEPT, "text/event-stream")
                .body(body.to_string());
            if let Some(s) = &secret {
                rb = rb.header("x-goog-api-key", s.expose());
            }
            let resp = send(rb, secret.as_ref()).await?;
            Ok(Box::new(SseStream::new(resp, secret, Handler::default())) as Box<dyn EventStream>)
        })
    }
}

/// Fallback uniqueness for synthesized call ids when a chunk has no `responseId`.
static NEXT_CALL: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
struct Handler {
    response_id: Option<String>,
    usage: Option<Usage>,
    finish: Option<String>,
    blocked: bool,
    calls: usize,
}

fn u(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

fn stop_reason(raw: &str, blocked: bool, tool_calls: bool) -> StopReason {
    if blocked {
        return StopReason::Refusal;
    }
    match raw {
        "STOP" if tool_calls => StopReason::ToolUse,
        "STOP" => StopReason::EndTurn,
        "MAX_TOKENS" => StopReason::MaxTokens,
        "SAFETY"
        | "RECITATION"
        | "BLOCKLIST"
        | "PROHIBITED_CONTENT"
        | "SPII"
        | "IMAGE_SAFETY"
        | "IMAGE_PROHIBITED_CONTENT"
        | "IMAGE_RECITATION" => StopReason::Refusal,
        _ => StopReason::Other,
    }
}

impl Handler {
    /// Stable, unique id for a `functionCall` the API sent without one:
    /// `gemini_<responseId>_<n>` (chars kept within `[A-Za-z0-9_-]`, which
    /// every provider accepts when the history fails over).
    fn synth_id(&self) -> String {
        let scope = match &self.response_id {
            Some(r) => r
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect(),
            None => format!("local{}", NEXT_CALL.fetch_add(1, Ordering::Relaxed)),
        };
        format!("gemini_{scope}_{}", self.calls)
    }
}

impl SseHandler for Handler {
    fn payload(
        &mut self,
        payload: &str,
        secret: Option<&Secret>,
        out: &mut VecDeque<StreamEvent>,
    ) -> Result<bool, ProviderError> {
        let v: Value = serde_json::from_str(payload)
            .map_err(|e| ProviderError::transient(format!("invalid stream chunk: {e}"), secret))?;
        if let Some(err) = v.get("error") {
            let detail = format!("stream error: {err}");
            return Err(
                match err["code"].as_u64().and_then(|c| u16::try_from(c).ok()) {
                    Some(code) => ProviderError::from_status(code, None, &detail, secret),
                    None => ProviderError::transient(detail, secret),
                },
            );
        }
        if let Some(id) = v["responseId"].as_str().filter(|s| !s.is_empty()) {
            self.response_id = Some(id.to_owned());
        }
        if let Some(r) = v["promptFeedback"]["blockReason"].as_str() {
            self.blocked = true;
            self.finish = Some(r.to_owned());
        }
        let m = &v["usageMetadata"];
        if m.is_object() {
            // promptTokenCount already includes cached content; thoughts are
            // counted apart from candidates (totalTokenCount sums them).
            let thoughts = u(&m["thoughtsTokenCount"]);
            self.usage = Some(Usage {
                input_tokens: u(&m["promptTokenCount"]) + u(&m["toolUsePromptTokenCount"]),
                output_tokens: u(&m["candidatesTokenCount"]) + thoughts,
                cache_read_tokens: u(&m["cachedContentTokenCount"]),
                cache_write_tokens: 0,
                reasoning_tokens: thoughts,
            });
        }
        let cand = &v["candidates"][0];
        for p in cand["content"]["parts"].as_array().into_iter().flatten() {
            let sig = p["thoughtSignature"].as_str().map(|s| Signature {
                provider: Provider::Gemini,
                value: s.to_owned(),
            });
            if let Some(fc) = p.get("functionCall") {
                let id = match fc["id"].as_str().filter(|s| !s.is_empty()) {
                    Some(id) => id.to_owned(),
                    None => self.synth_id(),
                };
                self.calls += 1;
                // ponytail: each functionCall part is taken as complete; the
                // docs describe no fragmented args for generateContent.
                out.push_back(StreamEvent::ToolCall(ToolCall {
                    id,
                    name: fc["name"].as_str().unwrap_or_default().to_owned(),
                    arguments: fc.get("args").map_or("{}".into(), Value::to_string),
                    signature: sig,
                }));
            } else if let Some(t) = p["text"].as_str() {
                if p["thought"] == true {
                    out.push_back(StreamEvent::Reasoning(Reasoning {
                        text: t.to_owned(),
                        signature: sig,
                        redacted: false,
                    }));
                } else {
                    if sig.is_some() {
                        // Contract carrier: empty Reasoning signing the next Text.
                        out.push_back(StreamEvent::Reasoning(Reasoning {
                            text: String::new(),
                            signature: sig,
                            redacted: false,
                        }));
                    }
                    if !t.is_empty() {
                        out.push_back(StreamEvent::TextDelta(t.to_owned()));
                    }
                }
            }
        }
        if let Some(f) = cand["finishReason"].as_str() {
            self.finish = Some(f.to_owned());
        }
        // No end marker on this API: the final chunk can still carry usage.
        Ok(false)
    }

    fn eof(
        &mut self,
        secret: Option<&Secret>,
        out: &mut VecDeque<StreamEvent>,
    ) -> Result<(), ProviderError> {
        let Some(raw) = self.finish.take() else {
            return Err(ProviderError::transient(
                "stream ended before a finishReason",
                secret,
            ));
        };
        if let Some(u) = self.usage.take() {
            out.push_back(StreamEvent::Usage(u));
        }
        out.push_back(StreamEvent::Done {
            reason: stop_reason(&raw, self.blocked, self.calls > 0),
            raw,
        });
        Ok(())
    }
}
