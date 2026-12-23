//! Provider abstraction, typed errors and error-text sanitizing.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;

use nexus_protocol::SlotSpec;
use nexus_security::Secret;

use crate::contract::{ChatRequest, StreamEvent};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Everything an adapter needs for one call.
#[derive(Debug, Clone, Copy)]
pub struct ProviderCall<'a> {
    pub slot_id: &'a str,
    pub slot: &'a SlotSpec,
    /// Present only when the slot has a `key_ref`.
    pub secret: Option<&'a Secret>,
    pub request: &'a ChatRequest,
}

/// A model backend. Object safe so drivers from other crates (Sprint 2 CLI
/// harnesses) can be registered with [`crate::Router::register_adapter`].
pub trait ChatProvider: Send + Sync {
    /// Sends the request. Resolves once the response headers say the stream
    /// started; HTTP/connect failures surface here as [`ProviderError`].
    fn start<'a>(
        &'a self,
        call: ProviderCall<'a>,
    ) -> BoxFuture<'a, Result<Box<dyn EventStream>, ProviderError>>;
}

/// Pull-based event stream. Yields events in order, ends with
/// [`StreamEvent::Done`], then `None`.
pub trait EventStream: Send {
    fn next_event(&mut self) -> BoxFuture<'_, Option<Result<StreamEvent, ProviderError>>>;
}

/// Provider failures, classified for the circuit breaker. `detail` is
/// already sanitized (see [`sanitize`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProviderError {
    /// HTTP 429. `retry_after` in seconds when the provider sent one.
    #[error("rate limited (HTTP 429): {detail}")]
    RateLimited {
        retry_after: Option<u64>,
        detail: String,
    },
    /// HTTP 401/403.
    #[error("auth failed (HTTP {status}): {detail}")]
    Auth { status: u16, detail: String },
    /// 5xx, connect error, timeout, broken or truncated stream.
    #[error("transient failure{}: {detail}", fmt_status(*.status))]
    Transient { status: Option<u16>, detail: String },
    /// Any other 4xx: the request itself is bad for this slot.
    #[error("rejected{}: {detail}", fmt_status(*.status))]
    Rejected { status: Option<u16>, detail: String },
    /// The slot's CLI is not on this computer. Waiting does not fix it.
    #[error("not installed: {detail}")]
    NotInstalled { detail: String },
}

fn fmt_status(status: Option<u16>) -> String {
    status.map(|s| format!(" (HTTP {s})")).unwrap_or_default()
}

impl ProviderError {
    /// Stable reason literal used in `SLOT_SWITCH` payloads.
    pub fn reason(&self) -> &'static str {
        match self {
            Self::RateLimited { .. } => "rate_limited",
            Self::Auth { .. } => "auth",
            Self::Transient { .. } => "transient",
            Self::Rejected { .. } => "rejected",
            Self::NotInstalled { .. } => "not_installed",
        }
    }

    pub fn status(&self) -> Option<u16> {
        match self {
            Self::RateLimited { .. } => Some(429),
            Self::Auth { status, .. } => Some(*status),
            Self::Transient { status, .. } | Self::Rejected { status, .. } => *status,
            Self::NotInstalled { .. } => None,
        }
    }

    pub fn detail(&self) -> &str {
        match self {
            Self::RateLimited { detail, .. }
            | Self::Auth { detail, .. }
            | Self::Transient { detail, .. }
            | Self::Rejected { detail, .. }
            | Self::NotInstalled { detail } => detail,
        }
    }

    pub fn transient(detail: impl AsRef<str>, secret: Option<&Secret>) -> Self {
        Self::Transient {
            status: None,
            detail: sanitize(detail.as_ref(), secret),
        }
    }

    /// A CLI that failed to start: a missing binary is a setup problem, the
    /// rest (limits, permissions) may pass. `cwd` = where it was to run: when
    /// that folder is gone the system reports `NotFound` too.
    pub fn from_spawn(binary: &str, cwd: Option<&std::path::Path>, e: &std::io::Error) -> Self {
        let detail = format!("cannot spawn `{binary}`: {e}");
        if e.kind() == std::io::ErrorKind::NotFound && cwd.is_none_or(|d| d.is_dir()) {
            Self::NotInstalled {
                detail: sanitize(&detail, None),
            }
        } else {
            Self::transient(detail, None)
        }
    }

    /// Classifies a non-success HTTP response.
    pub fn from_status(
        status: u16,
        retry_after: Option<&str>,
        body: &str,
        secret: Option<&Secret>,
    ) -> Self {
        let detail = sanitize(body, secret);
        match status {
            429 => Self::RateLimited {
                retry_after: retry_after.and_then(parse_retry_after),
                detail,
            },
            401 | 403 => Self::Auth { status, detail },
            // 408 Request Timeout: the slot was slow, not the request bad.
            400..=499 if status != 408 => Self::Rejected {
                status: Some(status),
                detail,
            },
            _ => Self::Transient {
                status: Some(status),
                detail,
            },
        }
    }
}

/// `Retry-After` in delta-seconds.
// ponytail: the HTTP-date form is ignored (falls back to backoff); add it if a provider uses it.
pub fn parse_retry_after(v: &str) -> Option<u64> {
    v.trim().parse().ok()
}

/// Max chars of error detail persisted or logged.
pub const MAX_DETAIL_CHARS: usize = 300;

/// Makes provider error text safe to persist or log: removes the slot's
/// secret value, `Bearer` tokens and URL query strings, flattens newlines and
/// truncates to [`MAX_DETAIL_CHARS`]. Not the DLP redactor (later sprint).
pub fn sanitize(text: &str, secret: Option<&Secret>) -> String {
    let mut s = text.to_owned();
    if let Some(secret) = secret.filter(|s| !s.expose().is_empty()) {
        s = s.replace(secret.expose(), Secret::REDACTED);
        // The key as echoed inside a JSON string (`\\`, `\"` escaped).
        let json = serde_json::to_string(secret.expose()).unwrap_or_default();
        let escaped = json
            .get(1..json.len().saturating_sub(1))
            .unwrap_or_default();
        if !escaped.is_empty() && escaped != secret.expose() {
            s = s.replace(escaped, Secret::REDACTED);
        }
    }
    s = redact_after(&s, "bearer ", |c| c.is_whitespace() || "\"',;".contains(c));
    for scheme in ["http://", "https://"] {
        s = strip_query(&s, scheme);
    }
    let s: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    match s.char_indices().nth(MAX_DETAIL_CHARS) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s,
    }
}

/// Replaces the token after each case-insensitive `marker` up to `end`.
fn redact_after(s: &str, marker: &str, end: impl Fn(char) -> bool) -> String {
    let lower = s.to_ascii_lowercase();
    let mut out = String::with_capacity(s.len());
    let mut pos = 0;
    while let Some(i) = lower[pos..].find(marker) {
        let start = pos + i + marker.len();
        out.push_str(&s[pos..start]);
        let len = s[start..].find(&end).unwrap_or(s.len() - start);
        if len > 0 {
            out.push_str(Secret::REDACTED);
        }
        pos = start + len;
    }
    out.push_str(&s[pos..]);
    out
}

/// Drops `?query` (and `#fragment`) from every URL starting with `scheme`.
fn strip_query(s: &str, scheme: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pos = 0;
    while let Some(i) = s[pos..].find(scheme) {
        let start = pos + i;
        out.push_str(&s[pos..start]);
        let url_len = s[start..]
            .find(|c: char| c.is_whitespace() || "\"'<>)".contains(c))
            .unwrap_or(s.len() - start);
        let url = &s[start..start + url_len];
        out.push_str(url.find(['?', '#']).map_or(url, |q| &url[..q]));
        pos = start + url_len;
    }
    out.push_str(&s[pos..]);
    out
}

/// Bytes of an error response body read for the error detail.
pub const ERROR_BODY_LIMIT: usize = 4096;

/// Sends a request; a connect failure or non-success status becomes a
/// classified [`ProviderError`] (body capped at [`ERROR_BODY_LIMIT`],
/// `Retry-After` honored).
pub async fn send(
    rb: reqwest::RequestBuilder,
    secret: Option<&Secret>,
) -> Result<reqwest::Response, ProviderError> {
    let mut resp = rb
        .send()
        .await
        .map_err(|e| ProviderError::transient(describe_reqwest(e), secret))?;
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let retry_after = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let mut raw = Vec::new();
    while raw.len() < ERROR_BODY_LIMIT {
        match resp.chunk().await {
            Ok(Some(c)) => raw.extend_from_slice(&c),
            _ => break,
        }
    }
    raw.truncate(ERROR_BODY_LIMIT);
    Err(ProviderError::from_status(
        status.as_u16(),
        retry_after.as_deref(),
        &String::from_utf8_lossy(&raw),
        secret,
    ))
}

/// Max bytes an SSE event may buffer (unterminated line + pending `data`)
/// before the stream fails: a peer that never ends a line or an event would
/// otherwise grow memory without bound.
pub const MAX_SSE_EVENT_BYTES: usize = 4 * 1024 * 1024;

/// Server-sent-events framing: yields the joined `data:` payload of each event.
#[derive(Debug, Default)]
pub struct SseParser {
    buf: Vec<u8>,
    data: Option<String>,
}

impl SseParser {
    /// Feeds bytes; returns payloads of events completed by them.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(nl) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=nl).collect();
            let line = String::from_utf8_lossy(&line);
            self.line(line.trim_end_matches(['\n', '\r']), &mut out);
        }
        out
    }

    /// Bytes held for the event in progress: unterminated line + pending `data`.
    pub fn buffered(&self) -> usize {
        self.buf.len() + self.data.as_ref().map_or(0, String::len)
    }

    /// Fails once [`Self::buffered`] exceeds [`MAX_SSE_EVENT_BYTES`]; call after each push.
    pub fn check_size(&self, secret: Option<&Secret>) -> Result<(), ProviderError> {
        if self.buffered() > MAX_SSE_EVENT_BYTES {
            Err(ProviderError::transient(
                format!("sse event exceeds {MAX_SSE_EVENT_BYTES} bytes"),
                secret,
            ))
        } else {
            Ok(())
        }
    }

    /// Flushes an event not terminated by a blank line at end of stream.
    pub fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.buf);
        let mut out = Vec::new();
        self.line(
            String::from_utf8_lossy(&rest).trim_end_matches('\r'),
            &mut out,
        );
        self.line("", &mut out);
        out.pop()
    }

    fn line(&mut self, line: &str, out: &mut Vec<String>) {
        if line.is_empty() {
            out.extend(self.data.take());
        } else if let Some(v) = line.strip_prefix("data:") {
            let v = v.strip_prefix(' ').unwrap_or(v);
            match &mut self.data {
                Some(d) => {
                    d.push('\n');
                    d.push_str(v);
                }
                None => self.data = Some(v.to_owned()),
            }
        }
        // `event:`, `id:`, `retry:` and `:` comments carry nothing we need
        // (Anthropic repeats the event name as `type` in the data).
    }
}

/// Provider-specific half of an [`SseStream`].
pub trait SseHandler: Send {
    /// Handles one `data:` payload, queueing events in `out`. Returns `true`
    /// once the provider signalled the end (events after it are ignored).
    fn payload(
        &mut self,
        payload: &str,
        secret: Option<&Secret>,
        out: &mut VecDeque<StreamEvent>,
    ) -> Result<bool, ProviderError>;

    /// The body ended without that signal: queue the final events or fail.
    fn eof(
        &mut self,
        secret: Option<&Secret>,
        out: &mut VecDeque<StreamEvent>,
    ) -> Result<(), ProviderError>;
}

/// Drives an SSE response body through an [`SseHandler`]. Events queued
/// before an error are delivered first, then the error, then `None`.
pub struct SseStream<H> {
    resp: reqwest::Response,
    secret: Option<Secret>,
    sse: SseParser,
    pending: VecDeque<StreamEvent>,
    failed: Option<ProviderError>,
    finished: bool,
    handler: H,
}

impl<H: SseHandler> SseStream<H> {
    pub fn new(resp: reqwest::Response, secret: Option<Secret>, handler: H) -> Self {
        Self {
            resp,
            secret,
            sse: SseParser::default(),
            pending: VecDeque::new(),
            failed: None,
            finished: false,
            handler,
        }
    }

    fn feed(&mut self, payloads: Vec<String>) {
        for p in payloads {
            match self
                .handler
                .payload(&p, self.secret.as_ref(), &mut self.pending)
            {
                Ok(false) => {}
                Ok(true) => {
                    self.finished = true;
                    return;
                }
                Err(e) => {
                    self.finished = true;
                    self.failed = Some(e);
                    return;
                }
            }
        }
    }

    async fn next(&mut self) -> Option<Result<StreamEvent, ProviderError>> {
        loop {
            if let Some(e) = self.pending.pop_front() {
                return Some(Ok(e));
            }
            if let Some(e) = self.failed.take() {
                return Some(Err(e));
            }
            if self.finished {
                return None;
            }
            match self.resp.chunk().await {
                Ok(Some(bytes)) => {
                    let payloads = self.sse.push(&bytes);
                    self.feed(payloads);
                    if !self.finished
                        && let Err(e) = self.sse.check_size(self.secret.as_ref())
                    {
                        self.finished = true;
                        self.failed = Some(e);
                    }
                }
                Ok(None) => {
                    let payloads: Vec<String> = self.sse.finish().into_iter().collect();
                    self.feed(payloads);
                    if !self.finished {
                        self.finished = true;
                        if let Err(e) = self.handler.eof(self.secret.as_ref(), &mut self.pending) {
                            self.failed = Some(e);
                        }
                    }
                }
                Err(e) => {
                    self.finished = true;
                    self.failed = Some(ProviderError::transient(
                        describe_reqwest(e),
                        self.secret.as_ref(),
                    ));
                }
            }
        }
    }
}

impl<H: SseHandler> EventStream for SseStream<H> {
    fn next_event(&mut self) -> BoxFuture<'_, Option<Result<StreamEvent, ProviderError>>> {
        Box::pin(self.next())
    }
}

/// Formats an error and its sources without the request URL.
pub fn describe_reqwest(e: reqwest::Error) -> String {
    let e = e.without_url();
    let mut msg = e.to_string();
    let mut src = std::error::Error::source(&e);
    while let Some(s) = src {
        msg.push_str(": ");
        msg.push_str(&s.to_string());
        src = s.source();
    }
    if e.is_timeout() {
        msg.push_str(" (timeout)");
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_handles_split_lines_crlf_and_multiline_data() {
        let mut p = SseParser::default();
        assert!(p.push(b"data: {\"a\"").is_empty());
        assert_eq!(
            p.push(b":1}\r\n\r\n: comment\n\ndata: x\n"),
            vec!["{\"a\":1}"]
        );
        assert_eq!(p.push(b"data: y\n\nevent: e\ndata:[DONE]"), vec!["x\ny"]);
        assert_eq!(p.finish().as_deref(), Some("[DONE]"));
        assert_eq!(p.finish(), None);
    }

    #[test]
    fn sse_buffered_counts_line_and_pending_data() {
        let mut p = SseParser::default();
        assert!(p.push(b"data: abc\ndata: de").is_empty());
        // "abc" pending + "data: de" unterminated.
        assert_eq!(p.buffered(), 3 + 8);
        assert_eq!(p.push(b"\n\n"), vec!["abc\nde"]);
        assert_eq!(p.buffered(), 0);

        let mut p = SseParser::default();
        p.push(&vec![b'a'; MAX_SSE_EVENT_BYTES]);
        assert!(p.check_size(None).is_ok());
        p.push(b"a");
        let e = p.check_size(None).unwrap_err();
        assert_eq!(e.reason(), "transient");
        assert!(e.detail().contains("sse event exceeds"), "{e}");
    }

    #[test]
    fn classifies_status() {
        let k = |s, ra| ProviderError::from_status(s, ra, "b", None);
        assert_eq!(
            k(429, Some(" 7 ")),
            ProviderError::RateLimited {
                retry_after: Some(7),
                detail: "b".into()
            }
        );
        assert_eq!(
            k(429, Some("Wed, 21 Oct 2015 07:28:00 GMT")).reason(),
            "rate_limited"
        );
        assert_eq!(k(401, None).reason(), "auth");
        assert_eq!(k(403, None).status(), Some(403));
        assert_eq!(k(400, None).reason(), "rejected");
        assert_eq!(k(408, None).reason(), "transient");
        assert_eq!(k(408, None).status(), Some(408));
        assert_eq!(k(404, None).reason(), "rejected");
        assert_eq!(k(500, None).reason(), "transient");
        assert_eq!(k(529, None).status(), Some(529));
    }

    #[test]
    fn sanitize_removes_secrets_queries_and_truncates() {
        let key = Secret::new("sk-LEAKME");
        let s = sanitize(
            "auth Bearer abc.def failed for https://x.test/v1/chat?key=sk-LEAKME&a=1 \"k\":\"sk-LEAKME\"\nnext",
            Some(&key),
        );
        assert!(
            !s.contains("LEAKME") && !s.contains("abc.def") && !s.contains("a=1"),
            "{s}"
        );
        assert!(
            s.contains("https://x.test/v1/chat ") && !s.contains('\n'),
            "{s}"
        );
        assert!(s.contains("Bearer [REDACTED]"), "{s}");

        // A key with `\` and `"` echoed inside a JSON error body.
        let key = Secret::new(r#"sk-a\b"c"#);
        let s = sanitize(r#"{"error":"bad key sk-a\\b\"c"}"#, Some(&key));
        assert!(!s.contains("sk-a") && s.contains(Secret::REDACTED), "{s}");
        assert_eq!(sanitize("raw sk-a\\b\"c", Some(&key)), "raw [REDACTED]");

        let long = "é".repeat(MAX_DETAIL_CHARS + 50);
        assert_eq!(sanitize(&long, None).chars().count(), MAX_DETAIL_CHARS + 1);
        assert_eq!(sanitize("plain", None), "plain");
    }
}
