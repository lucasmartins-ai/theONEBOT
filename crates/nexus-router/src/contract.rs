//! Provider-neutral chat + tool-calling contract.
//!
//! One shape for Anthropic Messages, OpenAI Chat Completions and Gemini
//! `generateContent`; each adapter maps to and from its wire format.

use nexus_protocol::Provider;
use serde::{Deserialize, Serialize};

/// A model request. The model name comes from the slot, not from here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatRequest {
    /// Anthropic `system`, OpenAI first `system` message, Gemini `systemInstruction`.
    pub system: Option<String>,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f32>,
    /// Lets a CLI that keeps sessions (Claude Code) continue the previous
    /// step's conversation and receive only the new messages, so the history
    /// is read from cache. Every other backend ignores it (P1b).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_session: Option<CliSession>,
    /// Internal only. A resolved project root, never accepted from a wire request.
    #[serde(skip)]
    pub audit_root: Option<std::path::PathBuf>,
    /// Internal only. `audit_root` is a throwaway copy: the reviewer may write
    /// there, so it can run tests and builds. The rest stays read-only.
    #[serde(skip)]
    pub review_copy: bool,
}

/// Session hint for one model call of an agent loop. See [`CliSession::plan`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliSession {
    /// Fresh for every call. A slot that can't resume starts a new session
    /// named [`cli_session_uuid`]`(start_key, slot_id)`, unique per slot.
    pub start_key: String,
    /// The session the previous call left, if any.
    pub resume: Option<CliSessionResume>,
    /// Working directory for the CLI, so these sessions are filed apart from
    /// the user's own project sessions.
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliSessionResume {
    pub slot_id: String,
    pub session_id: String,
    /// How many request messages that session already holds; its next turn is
    /// the assistant reply at this index.
    pub messages: usize,
}

/// What a session-capable CLI does with a [`CliSession`] on a given slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliSessionPlan {
    /// `--resume <session_id>`, sending only `messages[from..]`.
    Resume { session_id: String, from: usize },
    /// `--session-id <session_id>`, sending every message.
    Start { session_id: String },
}

impl CliSession {
    /// Resume only when the session lives on this slot, the message at
    /// `resume.messages` is the assistant reply it produced, and everything
    /// after it is new user input. Anything else starts a new session.
    pub fn plan(&self, slot_id: &str, messages: &[Message]) -> CliSessionPlan {
        if let Some(r) = &self.resume
            && r.slot_id == slot_id
            && r.messages > 0
            && messages
                .get(r.messages)
                .is_some_and(|m| m.role == Role::Assistant)
            && messages.len() > r.messages + 1
            && messages[r.messages + 1..]
                .iter()
                .all(|m| m.role == Role::User)
        {
            return CliSessionPlan::Resume {
                session_id: r.session_id.clone(),
                from: r.messages + 1,
            };
        }
        CliSessionPlan::Start {
            session_id: cli_session_uuid(&self.start_key, slot_id),
        }
    }
}

/// Deterministic UUID (v4 layout) for `(start_key, slot_id)`, so the caller
/// can tell which session a slot started without the CLI reporting it.
pub fn cli_session_uuid(start_key: &str, slot_id: &str) -> String {
    use std::hash::{Hash as _, Hasher as _};
    let half = |salt: u8| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (salt, start_key, slot_id).hash(&mut h);
        h.finish()
    };
    let mut b = [0u8; 16];
    b[..8].copy_from_slice(&half(1).to_be_bytes());
    b[8..].copy_from_slice(&half(2).to_be_bytes());
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// Line that separates the static, cacheable part of a system prompt from the
/// per-turn part. Claude Code (`--system-prompt-file`, v2.1.275+) gives the
/// text above it its own cache breakpoint; every other backend gets the
/// marker stripped. Measured 11/12/2026: with the marker the second call read
/// 25k of 31k system tokens from cache, without it only the CLI's own 2.5k.
pub const SYSTEM_DYNAMIC_BOUNDARY: &str = "__SYSTEM_PROMPT_DYNAMIC_BOUNDARY__";

/// Splits a system prompt at the first [`SYSTEM_DYNAMIC_BOUNDARY`] line into
/// `(static, dynamic)`, both trimmed. Without the marker, returns `(system, None)`.
pub fn split_system_boundary(system: &str) -> (&str, Option<&str>) {
    let mut offset = 0usize;
    for line in system.split_inclusive('\n') {
        if line.trim() == SYSTEM_DYNAMIC_BOUNDARY {
            let head = system[..offset].trim_end();
            let tail = system[offset + line.len()..].trim_start();
            return (head, Some(tail));
        }
        offset += line.len();
    }
    (system, None)
}

/// The system prompt without its [`SYSTEM_DYNAMIC_BOUNDARY`] line, for
/// backends that have no use for it. Only the first marker line (the one the
/// compiler inserts) is removed; a later one quoted in memory stays as text.
pub fn strip_system_boundary(system: &str) -> std::borrow::Cow<'_, str> {
    match split_system_boundary(system) {
        (_, None) => std::borrow::Cow::Borrowed(system),
        ("", Some(tail)) => std::borrow::Cow::Owned(tail.to_owned()),
        (head, Some("")) => std::borrow::Cow::Owned(head.to_owned()),
        (head, Some(tail)) => std::borrow::Cow::Owned(format!("{head}\n\n{tail}")),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Also carries tool results (Anthropic/Gemini style); the OpenAI adapter
    /// turns each [`Part::ToolResult`] into its own `role: "tool"` message.
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub parts: Vec<Part>,
}

impl Message {
    pub fn user(text: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            parts: vec![Part::Text(text.into())],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Text(String),
    /// Model reasoning that some providers require to be sent back verbatim.
    Reasoning(Reasoning),
    ToolCall(ToolCall),
    ToolResult(ToolResult),
}

/// An opaque token a provider requires back verbatim (Anthropic thinking
/// `signature` / `redacted_thinking.data`, Gemini `thoughtSignature`).
///
/// Rule for adapters: send it only when `provider` is the adapter's own
/// provider; drop foreign ones (after a failover the same history may reach
/// another provider, which would reject a signature it did not issue).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    pub provider: Provider,
    pub value: String,
}

/// Model reasoning: Anthropic `thinking` (`text` + signature) or
/// `redacted_thinking` (`redacted = true`, `data` in the signature); Gemini
/// `thought: true` parts. A Reasoning with empty `text`, `redacted = false`
/// and a signature carries a Gemini part-level `thoughtSignature` that
/// belongs to the immediately following [`Part::Text`].
/// Adapters for formats without reasoning (OpenAI Chat Completions) drop it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reasoning {
    pub text: String,
    pub signature: Option<Signature>,
    pub redacted: bool,
}

/// A complete tool call. Adapters accumulate streamed fragments internally.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    /// Provider id (`toolu_…`, `call_…`, Gemini `functionCall.id`). Adapters
    /// synthesize one when the wire has none.
    pub id: String,
    pub name: String,
    /// Arguments as raw JSON text, kept verbatim: OpenAI may emit invalid JSON
    /// and that must survive the round trip. Parse with [`ToolCall::arguments_json`].
    pub arguments: String,
    /// Gemini `thoughtSignature` attached to the `functionCall` part.
    pub signature: Option<Signature>,
}

impl ToolCall {
    pub fn arguments_json(&self) -> serde_json::Result<serde_json::Value> {
        serde_json::from_str(&self.arguments)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolResult {
    pub call_id: String,
    /// Required by Gemini `functionResponse.name`.
    pub name: String,
    pub content: String,
    pub is_error: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON Schema of the arguments object.
    pub parameters: serde_json::Value,
}

/// Token totals for one call. Adapters normalize so that `input_tokens`
/// includes cached input and `output_tokens` includes reasoning; the
/// breakdown fields are subsets of those totals.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub reasoning_tokens: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
    StopSequence,
    /// Safety/content filter or explicit refusal.
    Refusal,
    /// Anything else; the raw value is in [`StreamEvent::Done::raw`].
    Other,
}

/// What an adapter yields, in order. `Usage` (zero or more; the last one
/// wins, values are totals) always precedes the single final `Done`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamEvent {
    TextDelta(String),
    Reasoning(Reasoning),
    ToolCall(ToolCall),
    Usage(Usage),
    Done { reason: StopReason, raw: String },
}

/// A stream folded into one assistant turn.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatResponse {
    pub parts: Vec<Part>,
    pub usage: Option<Usage>,
    pub stop: Option<(StopReason, String)>,
}

impl ChatResponse {
    pub fn push(&mut self, event: &StreamEvent) {
        match event {
            StreamEvent::TextDelta(t) => match self.parts.last_mut() {
                Some(Part::Text(s)) => s.push_str(t),
                _ => self.parts.push(Part::Text(t.clone())),
            },
            StreamEvent::Reasoning(r) => self.parts.push(Part::Reasoning(r.clone())),
            StreamEvent::ToolCall(c) => self.parts.push(Part::ToolCall(c.clone())),
            StreamEvent::Usage(u) => self.usage = Some(*u),
            StreamEvent::Done { reason, raw } => self.stop = Some((*reason, raw.clone())),
        }
    }

    pub fn from_events<'a>(events: impl IntoIterator<Item = &'a StreamEvent>) -> Self {
        let mut r = Self::default();
        events.into_iter().for_each(|e| r.push(e));
        r
    }

    /// All text parts concatenated.
    pub fn text(&self) -> String {
        self.parts
            .iter()
            .filter_map(|p| match p {
                Part::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect()
    }

    pub fn tool_calls(&self) -> impl Iterator<Item = &ToolCall> {
        self.parts.iter().filter_map(|p| match p {
            Part::ToolCall(c) => Some(c),
            _ => None,
        })
    }

    /// The assistant message to append to the history for the next turn.
    pub fn into_message(self) -> Message {
        Message {
            role: Role::Assistant,
            parts: self.parts,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_session_plan_resumes_only_on_a_clean_delta() {
        let u = |t: &str| Message::user(t);
        let a = |t: &str| Message {
            role: Role::Assistant,
            parts: vec![Part::Text(t.into())],
        };
        let resume = |slot: &str, n: usize| CliSession {
            start_key: "k2".into(),
            resume: Some(CliSessionResume {
                slot_id: slot.into(),
                session_id: "sid".into(),
                messages: n,
            }),
            cwd: None,
        };
        let msgs = vec![u("pedido"), a("passo"), u("resultado")];
        assert_eq!(
            resume("claude", 1).plan("claude", &msgs),
            CliSessionPlan::Resume {
                session_id: "sid".into(),
                from: 2
            }
        );
        let fresh = CliSessionPlan::Start {
            session_id: cli_session_uuid("k2", "claude"),
        };
        // Another slot, nothing new, compaction shifted the reply, or no hint.
        assert_eq!(resume("grok", 1).plan("claude", &msgs), fresh);
        assert_eq!(resume("claude", 1).plan("claude", &msgs[..2]), fresh);
        assert_eq!(resume("claude", 2).plan("claude", &msgs), fresh);
        assert_eq!(resume("claude", 0).plan("claude", &msgs), fresh);
        let none = CliSession {
            start_key: "k2".into(),
            ..CliSession::default()
        };
        assert_eq!(none.plan("claude", &msgs), fresh);
        // UUIDs: stable, per slot, valid v4 layout.
        let id = cli_session_uuid("k", "s1");
        assert_eq!(id, cli_session_uuid("k", "s1"));
        assert_ne!(id, cli_session_uuid("k", "s2"));
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
    }

    #[test]
    fn splits_and_strips_system_boundary() {
        let sys = format!("persona\ncatalog\n{SYSTEM_DYNAMIC_BOUNDARY}\n## Memory\nfact");
        assert_eq!(
            split_system_boundary(&sys),
            ("persona\ncatalog", Some("## Memory\nfact"))
        );
        assert_eq!(
            strip_system_boundary(&sys),
            "persona\ncatalog\n\n## Memory\nfact"
        );
        assert_eq!(split_system_boundary("plain"), ("plain", None));
        assert_eq!(strip_system_boundary("plain"), "plain");
        // Marker only counts as a whole line, never inside prose.
        let inline = format!("see {SYSTEM_DYNAMIC_BOUNDARY} here");
        assert_eq!(split_system_boundary(&inline), (inline.as_str(), None));
        let quoted = format!("a\n{SYSTEM_DYNAMIC_BOUNDARY}\nb\n{SYSTEM_DYNAMIC_BOUNDARY}\nc");
        assert_eq!(
            strip_system_boundary(&quoted),
            format!("a\n\nb\n{SYSTEM_DYNAMIC_BOUNDARY}\nc")
        );
        let trailing = format!("static\n{SYSTEM_DYNAMIC_BOUNDARY}");
        assert_eq!(split_system_boundary(&trailing), ("static", Some("")));
    }

    #[test]
    fn aggregates_stream() {
        let call = ToolCall {
            id: "c1".into(),
            name: "f".into(),
            arguments: "{\"a\":1}".into(),
            signature: None,
        };
        let r = ChatResponse::from_events(&[
            StreamEvent::TextDelta("Hel".into()),
            StreamEvent::TextDelta("lo".into()),
            StreamEvent::ToolCall(call.clone()),
            StreamEvent::Usage(Usage {
                input_tokens: 1,
                ..Usage::default()
            }),
            StreamEvent::Done {
                reason: StopReason::ToolUse,
                raw: "tool_calls".into(),
            },
        ]);
        assert_eq!(r.text(), "Hello");
        assert_eq!(r.tool_calls().collect::<Vec<_>>(), vec![&call]);
        assert_eq!(r.usage.unwrap().input_tokens, 1);
        assert_eq!(r.stop, Some((StopReason::ToolUse, "tool_calls".into())));
        assert_eq!(call.arguments_json().unwrap()["a"], 1);
        assert_eq!(r.into_message().role, Role::Assistant);
    }
}
