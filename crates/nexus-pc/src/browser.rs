//! Dual-track browser automation controller:
//!
//! 1. **Track 1 — Authenticated Browser (`ExtensionBridgeClient`):**
//!    Talks directly to the existing local Chrome extension bridge
//!    (an optional extension bridge at `http://127.0.0.1:8765`, `X-Bridge-Token`
//!    from `~/.antigravity/bridge.token`) for logged-in platforms (LinkedIn, X,
//!    Instagram, Upwork, Threads, Gmail). Never duplicates cookies or launches
//!    Playwright against authenticated sessions.
//!
//! 2. **Track 2 — Isolated Public Web (`PublicBrowserSidecar`):**
//!    Lazy-spawns `sidecars/browser-ts/server.ts` (Bun + Playwright) over a
//!    mode `0600` Unix Domain Socket with a 256-bit ephemeral token and a
//!    5-minute idle auto-shutdown (0 MB RAM when idle). Enforces strict SSRF
//!    protection (public `http://`/`https://` hosts only; blocks loopback,
//!    RFC1918 private networks, link-local metadata IPs).

use std::net::IpAddr;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use nexus_protocol::AutonomyMode;
#[cfg(unix)]
use nexus_protocol::new_id;
use nexus_security::{DlpRedactor, PolicyDecision, PolicyEngine, Secret};
use reqwest::{Client, Url, redirect};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[cfg(unix)]
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
#[cfg(unix)]
use tokio::net::UnixStream;
use tokio::process::Child;
#[cfg(unix)]
use tokio::process::Command;
use tokio::sync::Mutex;

use crate::{PcError, Result};

const DEFAULT_BRIDGE_URL: &str = "http://127.0.0.1:8765";
const BRIDGE_TIMEOUT_SECS: u64 = 12;
#[cfg(unix)]
const SIDECAR_CALL_TIMEOUT_SECS: u64 = 45;
const BLOCKED_SCHEMES: &[&str] = &[
    "chrome",
    "chrome-extension",
    "devtools",
    "file",
    "javascript",
    "data",
    "about",
];
const AUTHENTICATED_DOMAINS: &[&str] = &[
    "linkedin.com",
    "x.com",
    "twitter.com",
    "instagram.com",
    "threads.net",
    "threads.com",
    "upwork.com",
    "mail.google.com",
    "web.whatsapp.com",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserTrack {
    Authenticated,
    PublicIsolated,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum BrowserAction {
    /// Read-only DOM/A11y tree snapshot via the authenticated extension bridge.
    ObserveAuthenticated {
        domain: Option<String>,
        modal_only: bool,
    },
    /// Read-only tab list on the authenticated extension bridge.
    ListAuthenticatedTabs,
    /// Tier 2 mutating action dispatched to the authenticated extension bridge.
    AuthenticatedCommand { action_name: String, payload: Value },
    /// Tier 1 isolated public web text extraction (lazy-spawn Bun/Playwright).
    PublicFetchText { url: String },
    /// Tier 1 isolated public web link extraction.
    PublicExtractLinks { url: String },
    /// Tier 1 isolated public web interactive multi-step sequence (Playwright).
    PublicActSteps { url: String, steps: Vec<Value> },
}

#[derive(Debug, Clone, Serialize)]
pub struct BrowserCommandResult {
    pub track: BrowserTrack,
    pub data: Value,
    pub redacted_matches: usize,
}

/// Validates that `raw_url` is a public `http://` or `https://` URL and does
/// not target loopback, RFC1918 private space, link-local/metadata IPs, or
/// `.local` hostnames (SSRF guard for Track 2 isolated browser).
pub fn validate_public_url(raw_url: &str) -> Result<Url> {
    let url = Url::parse(raw_url.trim())
        .map_err(|e| PcError::InvalidInput(format!("invalid url `{raw_url}`: {e}")))?;
    match url.scheme() {
        "http" | "https" => {}
        other => {
            return Err(PcError::PolicyDenied(format!(
                "blocked URL scheme `{other}`"
            )));
        }
    }
    let Some(host) = url.host_str() else {
        return Err(PcError::InvalidInput("URL missing host".into()));
    };
    let lower = host.to_ascii_lowercase();
    let trimmed_host = lower.trim_end_matches('.');
    if trimmed_host.is_empty()
        || trimmed_host == "localhost"
        || trimmed_host.ends_with(".localhost")
        || trimmed_host.ends_with(".local")
        || trimmed_host.ends_with(".internal")
    {
        return Err(PcError::PolicyDenied(format!(
            "SSRF guard blocked private/local host `{host}`"
        )));
    }
    // Strip IPv6 brackets if present before parsing as IpAddr.
    let bare = trimmed_host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>()
        && is_private_or_special_ip(ip)
    {
        return Err(PcError::PolicyDenied(format!(
            "SSRF guard blocked non-public IP `{ip}`"
        )));
    }
    Ok(url)
}

fn is_private_or_special_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            a == 0
                || v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || v4.is_multicast()
                || (a == 100 && (64..=127).contains(&b)) // CGNAT / Tailscale 100.64.0.0/10
                || (a == 192 && b == 0 && (c == 0 || c == 2))
                || (a == 192 && b == 88 && c == 99)
                || (a == 198 && (b == 18 || b == 19))
                || (a == 198 && b == 51 && c == 100)
                || (a == 203 && b == 0 && c == 113)
                || a >= 224
        }
        IpAddr::V6(v6) => {
            let seg = v6.segments();
            let first_six_zero = seg[0..6].iter().all(|&s| s == 0);
            let is_v4_translated =
                seg[0] == 0 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0 && seg[4] == 0xffff && seg[5] == 0;
            let is_nat64 = seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2..6].iter().all(|&s| s == 0);
            let is_nat64_local = seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2] == 0x0001;
            let embedded_v4_private = |hi: u16, lo: u16| {
                let ip4 = std::net::Ipv4Addr::new(
                    (hi >> 8) as u8,
                    (hi & 0xff) as u8,
                    (lo >> 8) as u8,
                    (lo & 0xff) as u8,
                );
                is_private_or_special_ip(IpAddr::V4(ip4))
            };
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || is_nat64_local // 64:ff9b:1::/48 NAT64 local-use (RFC 8215)
                || (seg[0] & 0xfe00) == 0xfc00 // fc00::/7 unique local
                || (seg[0] & 0xffc0) == 0xfe80 // fe80::/10 link-local
                || (seg[0] & 0xffc0) == 0xfec0 // fec0::/10 deprecated site-local
                || (seg[0] == 0x0100 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0) // 0100::/64 discard
                || (seg[0] == 0x2001
                    && (seg[1] == 0x0000 // 2001::/32 Teredo
                        || (seg[1] == 0x0002 && seg[2] == 0x0000) // 2001:2::/48 benchmarking
                        || (seg[1] & 0xfff0) == 0x0010 // 2001:10::/28 ORCHID
                        || (seg[1] & 0xfff0) == 0x0020 // 2001:20::/28 ORCHIDv2
                        || seg[1] == 0x0db8)) // 2001:db8::/32 docs
                || (seg[0] == 0x3fff && (seg[1] & 0xf000) == 0x0000) // 3fff::/20 docs (RFC 9637)
                || seg[0] == 0x5f00 // 5f00::/16 SRv6 internal SIDs (RFC 9602)
                || (seg[0] == 0x2002 && embedded_v4_private(seg[1], seg[2])) // 6to4
                || ((first_six_zero || is_v4_translated || is_nat64)
                    && embedded_v4_private(seg[6], seg[7]))
                || v6
                    .to_ipv4_mapped()
                    .is_some_and(|v4| is_private_or_special_ip(IpAddr::V4(v4)))
        }
    }
}

/// Suggests which browser track a URL belongs to: logged-in social/work sites
/// go to Track 1 (extension bridge), everything else to Track 2 (isolated).
pub fn classify_url_track(raw_url: &str) -> BrowserTrack {
    if let Ok(u) = Url::parse(raw_url)
        && let Some(host) = u.host_str()
    {
        let h = host.to_ascii_lowercase();
        if AUTHENTICATED_DOMAINS
            .iter()
            .any(|d| h == *d || h.ends_with(&format!(".{d}")))
        {
            return BrowserTrack::Authenticated;
        }
    }
    BrowserTrack::PublicIsolated
}

/// Track 1 client talking to the local Chrome extension bridge (`127.0.0.1:8765`).
#[derive(Clone)]
pub struct ExtensionBridgeClient {
    base_url: Url,
    token_path: PathBuf,
    http: Client,
    policy: PolicyEngine,
    dlp: DlpRedactor,
}

impl ExtensionBridgeClient {
    pub fn new(
        base_url: Option<&str>,
        token_path: Option<PathBuf>,
        policy: PolicyEngine,
        dlp: DlpRedactor,
    ) -> Result<Self> {
        let raw = base_url.unwrap_or(DEFAULT_BRIDGE_URL);
        let parsed = Url::parse(raw)
            .map_err(|e| PcError::InvalidInput(format!("invalid bridge url `{raw}`: {e}")))?;
        let is_loopback = matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        if parsed.scheme() != "http" || !is_loopback {
            return Err(PcError::PolicyDenied(format!(
                "extension bridge must be loopback http (got `{raw}`)"
            )));
        }

        let token_path = token_path.unwrap_or_else(|| {
            let home = nexus_protocol::os::home_var().unwrap_or_else(|_| ".".into());
            PathBuf::from(home).join(".antigravity/bridge.token")
        });

        let http = Client::builder()
            .redirect(redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(BRIDGE_TIMEOUT_SECS))
            .build()
            .map_err(|e| PcError::Http(e.to_string()))?;

        Ok(Self {
            base_url: parsed,
            token_path,
            http,
            policy,
            dlp,
        })
    }

    fn load_token(&self) -> Option<String> {
        std::fs::read_to_string(&self.token_path)
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    }

    /// Read-only `GET /status` health check against the Chrome extension bridge.
    pub async fn status(&self) -> Result<Value> {
        let url = self
            .base_url
            .join("/status")
            .map_err(|e| PcError::Http(e.to_string()))?;
        let mut req = self.http.get(url);
        if let Some(tok) = self.load_token() {
            req = req.header("X-Bridge-Token", tok);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| PcError::Http(format!("extension bridge unreachable: {e}")))?;
        let code = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| PcError::Http(e.to_string()))?;
        if !code.is_success() {
            return Err(PcError::Http(format!(
                "bridge /status HTTP {code}: {}",
                self.dlp.redact(&text)?.text
            )));
        }
        let redacted = self.dlp.redact(&text)?;
        serde_json::from_str(&redacted.text)
            .map_err(|e| PcError::Http(format!("invalid json: {e}")))
    }

    /// Sends a policy-gated command to `POST /api/command` on the Chrome bridge.
    pub async fn command(
        &self,
        action_name: &str,
        mut payload: Value,
        autonomy: AutonomyMode,
    ) -> Result<BrowserCommandResult> {
        let is_read_only = matches!(
            action_name,
            "OBSERVE_STRUCTURE" | "LIST_TABS" | "GET_ALL_TABS" | "GET_PAGE_INFO"
        );
        let tool_name = if is_read_only {
            "browser.navigate_isolated"
        } else {
            "pc.input_control"
        };

        // Defense in depth: block forbidden URL schemes locally before forwarding.
        if let Some(target_url) = payload.get("url").and_then(Value::as_str) {
            let parsed = Url::parse(target_url.trim()).map_err(|e| {
                PcError::InvalidInput(format!("invalid target url `{target_url}`: {e}"))
            })?;
            if BLOCKED_SCHEMES.contains(&parsed.scheme()) {
                return Err(PcError::PolicyDenied(format!(
                    "blocked URL scheme `{}`",
                    parsed.scheme()
                )));
            }
        }

        match self.policy.evaluate(tool_name, action_name, autonomy) {
            PolicyDecision::Allow { .. } => {}
            PolicyDecision::RequireApproval { reason, .. } => {
                return Err(PcError::ApprovalRequired {
                    tool: tool_name.to_owned(),
                    reason,
                });
            }
            PolicyDecision::Deny { reason } => return Err(PcError::PolicyDenied(reason)),
        }

        if let Some(obj) = payload.as_object_mut() {
            obj.insert("action".into(), Value::String(action_name.to_owned()));
        } else {
            payload = json!({ "action": action_name });
        }

        let body = serde_json::to_string(&payload)
            .map_err(|e| PcError::InvalidInput(format!("serialize payload: {e}")))?;
        let url = self
            .base_url
            .join("/api/command")
            .map_err(|e| PcError::Http(e.to_string()))?;
        let mut req = self
            .http
            .post(url)
            .header("Content-Type", "application/json")
            .body(body);
        if let Some(tok) = self.load_token() {
            req = req.header("X-Bridge-Token", tok);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| PcError::Http(format!("bridge command failed: {e}")))?;
        let code = resp.status();
        let raw_text = resp
            .text()
            .await
            .map_err(|e| PcError::Http(e.to_string()))?;
        if !code.is_success() {
            return Err(PcError::Http(format!(
                "bridge /api/command HTTP {code}: {}",
                self.dlp.redact(&raw_text)?.text
            )));
        }

        let redacted = self.dlp.redact(&raw_text)?;
        let data: Value =
            serde_json::from_str(&redacted.text).unwrap_or(Value::String(redacted.text));
        Ok(BrowserCommandResult {
            track: BrowserTrack::Authenticated,
            data,
            redacted_matches: redacted.redactions,
        })
    }
}

#[cfg_attr(not(unix), allow(dead_code))]
struct RunningSidecar {
    child: Child,
    token: Secret,
}

/// Track 2 lazy-spawn client for `sidecars/browser-ts/server.ts` (Bun + Playwright).
/// Consumes 0 MB RAM while idle; auto-shuts down after 5 minutes of inactivity.
#[derive(Clone)]
#[cfg_attr(not(unix), allow(dead_code))]
pub struct PublicBrowserSidecar {
    script_path: PathBuf,
    socket_path: PathBuf,
    artifacts_dir: Option<PathBuf>,
    bun_bin: String,
    policy: PolicyEngine,
    dlp: DlpRedactor,
    proc: Arc<Mutex<Option<RunningSidecar>>>,
}

impl PublicBrowserSidecar {
    pub fn new(
        script_path: PathBuf,
        socket_path: PathBuf,
        policy: PolicyEngine,
        dlp: DlpRedactor,
    ) -> Self {
        Self {
            script_path,
            socket_path,
            artifacts_dir: None,
            bun_bin: "bun".to_owned(),
            policy,
            dlp,
            proc: Arc::new(Mutex::new(None)),
        }
    }

    pub fn with_artifacts_dir(mut self, dir: PathBuf) -> Self {
        self.artifacts_dir = Some(dir);
        self
    }

    pub async fn is_running(&self) -> bool {
        let mut guard = self.proc.lock().await;
        if let Some(ref mut running) = *guard {
            match running.child.try_wait() {
                Ok(None) => return true,
                _ => {
                    *guard = None;
                }
            }
        }
        false
    }

    pub async fn shutdown(&self) {
        let mut guard = self.proc.lock().await;
        if let Some(mut running) = guard.take() {
            let _ = running.child.kill().await;
        }
        let _ = tokio::fs::remove_file(&self.socket_path).await;
    }

    #[cfg(unix)]
    async fn ensure_started(&self) -> Result<Secret> {
        let mut guard = self.proc.lock().await;
        if let Some(ref mut running) = *guard {
            if running.child.try_wait().ok().flatten().is_none() && self.socket_path.exists() {
                return Ok(running.token.clone());
            }
            *guard = None;
        }

        if !self.script_path.is_file() {
            return Err(PcError::InvalidInput(format!(
                "browser sidecar script missing at `{}`",
                self.script_path.display()
            )));
        }
        if let Some(parent) = self.socket_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let _ = tokio::fs::remove_file(&self.socket_path).await;

        let token = Secret::new(format!("{}{}", new_id("btok"), new_id("btok")));
        let mut cmd = Command::new(&self.bun_bin);
        cmd.arg("run")
            .arg(&self.script_path)
            .env("NEXUS_BROWSER_SOCKET", &self.socket_path)
            .env("NEXUS_BROWSER_TOKEN", token.expose())
            .env("NEXUS_BROWSER_IDLE_SECS", "300")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        if let Some(ref dir) = self.artifacts_dir {
            cmd.env("NEXUS_BROWSER_ARTIFACTS_DIR", dir);
        }
        for k in [
            "ANTHROPIC_API_KEY",
            "OPENAI_API_KEY",
            "CODEX_API_KEY",
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
        ] {
            cmd.env_remove(k);
        }
        let child = cmd.spawn()?;
        *guard = Some(RunningSidecar {
            child,
            token: token.clone(),
        });

        // Hold async Mutex across readiness wait so concurrent cold-start calls
        // serialize cleanly instead of killing each other's newly spawned sidecar.
        for _ in 0..60 {
            if self.socket_path.exists() && UnixStream::connect(&self.socket_path).await.is_ok() {
                return Ok(token);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if let Some(mut failed) = guard.take() {
            let _ = failed.child.kill().await;
        }
        Err(PcError::Http(format!(
            "public browser sidecar did not bind `{}` in time",
            self.socket_path.display()
        )))
    }

    /// Calls `method` (`fetch_text` / `extract_links` / `act_steps`) on the lazy-spawned
    /// Playwright sidecar after validating `url` against SSRF and PolicyEngine.
    pub async fn call(
        &self,
        method: &str,
        raw_url: &str,
        autonomy: AutonomyMode,
    ) -> Result<BrowserCommandResult> {
        self.call_with_params(method, raw_url, None, autonomy).await
    }

    /// Calls `method` with optional extra JSON parameters (e.g. `steps` for `act_steps`).
    pub async fn call_with_params(
        &self,
        method: &str,
        raw_url: &str,
        extra_steps: Option<Vec<Value>>,
        autonomy: AutonomyMode,
    ) -> Result<BrowserCommandResult> {
        let parsed = validate_public_url(raw_url)?;
        match self
            .policy
            .evaluate("browser.navigate_isolated", parsed.as_str(), autonomy)
        {
            PolicyDecision::Allow { .. } => {}
            PolicyDecision::RequireApproval { reason, .. } => {
                return Err(PcError::ApprovalRequired {
                    tool: "browser.navigate_isolated".into(),
                    reason,
                });
            }
            PolicyDecision::Deny { reason } => return Err(PcError::PolicyDenied(reason)),
        }
        self.call_sidecar(method, parsed, extra_steps).await
    }

    #[cfg(not(unix))]
    async fn call_sidecar(
        &self,
        _method: &str,
        _url: Url,
        _steps: Option<Vec<Value>>,
    ) -> Result<BrowserCommandResult> {
        Err(PcError::InvalidInput(
            "the isolated public browser is not available on Windows yet".into(),
        ))
    }

    #[cfg(unix)]
    async fn call_sidecar(
        &self,
        method: &str,
        parsed: Url,
        extra_steps: Option<Vec<Value>>,
    ) -> Result<BrowserCommandResult> {
        use tokio::io::AsyncReadExt;

        let token = self.ensure_started().await?;
        let req_id = new_id("breq");
        let mut params = json!({
            "token": token.expose(),
            "url": parsed.as_str(),
        });
        if let Some(steps) = extra_steps {
            params["steps"] = Value::Array(steps);
        }
        let frame = json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "method": method,
            "params": params
        })
        .to_string();

        let rpc_fut = async {
            let stream = UnixStream::connect(&self.socket_path).await?;
            let (rh, mut wh) = stream.into_split();
            wh.write_all(frame.as_bytes()).await?;
            wh.write_all(b"\n").await?;
            wh.flush().await?;
            let mut reader = BufReader::new(rh.take(256 * 1024));
            let mut line = String::new();
            reader.read_line(&mut line).await?;
            Ok::<_, std::io::Error>(line)
        };

        let raw_line =
            tokio::time::timeout(Duration::from_secs(SIDECAR_CALL_TIMEOUT_SECS), rpc_fut)
                .await
                .map_err(|_| PcError::Timeout(SIDECAR_CALL_TIMEOUT_SECS))??;

        let redacted = self.dlp.redact(&raw_line)?;
        let parsed_resp: Value = serde_json::from_str(&redacted.text)
            .map_err(|e| PcError::Http(format!("invalid sidecar json: {e}")))?;
        if let Some(err) = parsed_resp.get("error") {
            return Err(PcError::Http(format!("sidecar error: {err}")));
        }

        Ok(BrowserCommandResult {
            track: BrowserTrack::PublicIsolated,
            data: parsed_resp.get("result").cloned().unwrap_or(Value::Null),
            redacted_matches: redacted.redactions,
        })
    }
}

/// Unified dual-track router dispatching authenticated actions to Track 1 and
/// public web actions to Track 2.
#[derive(Clone)]
pub struct BrowserRouter {
    pub extension: ExtensionBridgeClient,
    pub public: PublicBrowserSidecar,
}

impl BrowserRouter {
    pub fn new(
        extension_url: Option<&str>,
        extension_token_path: Option<PathBuf>,
        sidecar_script: &Path,
        sidecar_socket: &Path,
        policy: PolicyEngine,
        dlp: DlpRedactor,
    ) -> Result<Self> {
        Ok(Self {
            extension: ExtensionBridgeClient::new(
                extension_url,
                extension_token_path,
                policy.clone(),
                dlp.clone(),
            )?,
            public: PublicBrowserSidecar::new(
                sidecar_script.to_path_buf(),
                sidecar_socket.to_path_buf(),
                policy,
                dlp,
            ),
        })
    }

    pub async fn execute(
        &self,
        action: BrowserAction,
        autonomy: AutonomyMode,
    ) -> Result<BrowserCommandResult> {
        match action {
            BrowserAction::ObserveAuthenticated { domain, modal_only } => {
                let mut payload = json!({ "modalOnly": modal_only });
                if let Some(d) = domain {
                    payload["domain"] = Value::String(d);
                }
                self.extension
                    .command("OBSERVE_STRUCTURE", payload, autonomy)
                    .await
            }
            BrowserAction::ListAuthenticatedTabs => {
                self.extension
                    .command("GET_ALL_TABS", json!({}), autonomy)
                    .await
            }
            BrowserAction::AuthenticatedCommand {
                action_name,
                payload,
            } => {
                self.extension
                    .command(&action_name, payload, autonomy)
                    .await
            }
            BrowserAction::PublicFetchText { url } => {
                self.public.call("fetch_text", &url, autonomy).await
            }
            BrowserAction::PublicExtractLinks { url } => {
                self.public.call("extract_links", &url, autonomy).await
            }
            BrowserAction::PublicActSteps { url, steps } => {
                self.public
                    .call_with_params("act_steps", &url, Some(steps), autonomy)
                    .await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_protocol::PoliciesConfig;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn ssrf_and_track_classification() {
        assert!(validate_public_url("https://example.com/docs").is_ok());
        assert!(validate_public_url("http://127.0.0.1:4747/api/v1/slots").is_err());
        assert!(validate_public_url("http://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_public_url("http://192.168.1.1/admin").is_err());
        assert!(validate_public_url("http://100.64.0.1/").is_err());
        assert!(validate_public_url("http://0.0.0.1/").is_err());
        assert!(validate_public_url("http://[::1]:8765/status").is_err());
        assert!(validate_public_url("http://localhost.:8765/status").is_err());
        assert!(validate_public_url("http://[::ffff:169.254.169.254]/latest").is_err());
        assert!(validate_public_url("http://[64:ff9b::127.0.0.1]/").is_err());
        assert!(validate_public_url("http://[64:ff9b:1::8.8.8.8]/").is_err());
        assert!(validate_public_url("http://[fec0::1]/").is_err());
        assert!(validate_public_url("http://[2001::1]/").is_err());
        assert!(validate_public_url("http://[5f00::1]/").is_err());
        assert!(validate_public_url("http://[2002:7f00:0001::1]/").is_err());
        assert!(validate_public_url("file:///etc/passwd").is_err());

        assert_eq!(
            classify_url_track("https://www.linkedin.com/feed/"),
            BrowserTrack::Authenticated
        );
        assert_eq!(
            classify_url_track("https://x.com/home"),
            BrowserTrack::Authenticated
        );
        assert_eq!(
            classify_url_track("https://docs.rs/tokio"),
            BrowserTrack::PublicIsolated
        );
    }

    #[tokio::test]
    async fn extension_bridge_sends_token_gates_tier2_and_redacts_response() {
        let tmp = tempfile::tempdir().unwrap();
        let tok_file = tmp.path().join("bridge.token");
        std::fs::write(&tok_file, "test-bridge-tok-123\n").unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut s, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = s.read(&mut buf).await.unwrap();
                let req_str = String::from_utf8_lossy(&buf[..n]).to_string();
                assert!(
                    req_str.contains("x-bridge-token: test-bridge-tok-123")
                        || req_str.contains("X-Bridge-Token: test-bridge-tok-123"),
                    "missing bridge token header: {req_str}"
                );
                let body = if req_str.starts_with("GET /status") {
                    r#"{"ok":true,"ws_clients":1}"#
                } else {
                    concat!(r#"{"ok":true,"dom":"OPENAI_API_KEY=sk-"#, r#"proj-abc1234567890xyz"}"#)
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                s.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let policies = PoliciesConfig::default();
        let client = ExtensionBridgeClient::new(
            Some(&format!("http://{addr}")),
            Some(tok_file),
            PolicyEngine::new(policies.clone()),
            DlpRedactor::new(policies.dlp),
        )
        .unwrap();

        // Rejects non-loopback bridge URL.
        assert!(
            ExtensionBridgeClient::new(
                Some("http://10.0.0.5:8765"),
                None,
                PolicyEngine::new(PoliciesConfig::default()),
                DlpRedactor::new(PoliciesConfig::default().dlp),
            )
            .is_err()
        );

        let st = client.status().await.unwrap();
        assert_eq!(st["ws_clients"], json!(1));

        // Mutating action requires Tier 2 approval in Balanced mode (never hits server).
        let err = client
            .command(
                "AUTOMATE_CLICK",
                json!({"target": "e1"}),
                AutonomyMode::Balanced,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PcError::ApprovalRequired { .. }), "{err:?}");

        // Read-only observe succeeds and DLP redacts leaked secret in DOM.
        let obs = client
            .command("OBSERVE_STRUCTURE", json!({}), AutonomyMode::Balanced)
            .await
            .unwrap();
        let dom = obs.data["dom"].as_str().unwrap();
        assert!(!dom.contains("abc1234567890"), "{dom}");
        assert!(obs.redacted_matches >= 1);

        srv.await.unwrap();
    }
}
