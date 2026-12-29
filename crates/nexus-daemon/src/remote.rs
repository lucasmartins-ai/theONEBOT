//! Remote access from a phone: Tailscale Serve (recommended), one-time device
//! pairing and an opt-in LAN listener (fallback, plain HTTP, less safe).
//!
//! Rules this module keeps:
//! - The tailscale CLI runs only from an explicit dashboard click, with a fixed
//!   argument list built here (no shell, nothing from the request body).
//! - Serve changes are additive: other handlers on the node are never touched,
//!   `serve reset` and `funnel` are never called, and "disable" removes only
//!   the mounts this module recorded as its own.
//! - Admin routes need the master dashboard token. This is a guard rail, not a
//!   hard boundary: a phone session can open a terminal (as before this module).
//! - The LAN listener binds one private (RFC 1918) address, is not persisted
//!   across restarts, accepts only LAN-paired device tokens and refuses the
//!   terminal, screen and admin routes.

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path as FsPath, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::ipc::{constant_time_eq, generate_ipc_token};
use crate::state::{DaemonState, now_secs};

pub const AUTH_MOUNT: &str = "/api/v1/auth/tailscale";
const PAIR_CODE_TTL: Duration = Duration::from_secs(5 * 60);
const DEVICE_TTL_SECS: i64 = 90 * 24 * 3600;
/// LAN tokens travel in clear text: keep them short-lived.
const LAN_DEVICE_TTL_SECS: i64 = 7 * 24 * 3600;
const MAX_PAIR_CODES: usize = 8;
const MAX_DEVICES: usize = 32;
const CLI_TIMEOUT: Duration = Duration::from_secs(20);
const WHOIS_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEVICE_TOKEN_PREFIX: &str = "pdev_";
const TAILSCALE_ADMIN_DNS_URL: &str = "https://login.tailscale.com/admin/dns";

/// Verified peer identity returned by `tailscale whois --json <ip>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhoisPeer {
    pub login_name: String,
    pub addresses: Vec<IpAddr>,
}

/// Parses `tailscale whois --json <ip>` output into an authoritative user login
/// and the node's assigned tailnet IPs. Rejects tagged (non-user) nodes and
/// missing/empty identities so callers fail closed.
pub fn parse_tailscale_whois(raw: &str) -> Result<WhoisPeer, String> {
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("invalid whois json: {e}"))?;
    let has_tags_or_invalid = match v.get("Node").and_then(|node| node.get("Tags")) {
        None | Some(Value::Null) => false,
        Some(Value::Array(tags)) => !tags.is_empty(),
        Some(_) => true,
    };
    if has_tags_or_invalid {
        return Err("tagged tailscale node cannot authenticate as user".to_owned());
    }
    let login_name = v["UserProfile"]["LoginName"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "whois missing UserProfile.LoginName".to_owned())?
        .to_owned();
    let addresses: Vec<IpAddr> = v["Node"]["Addresses"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.as_str())
        .filter_map(|cidr| {
            let (ip_str, prefix) = match cidr.split_once('/') {
                Some((ip, p)) => (ip.trim(), Some(p.trim())),
                None => (cidr.trim(), None),
            };
            let ip = ip_str.parse::<IpAddr>().ok()?.to_canonical();
            match (ip, prefix) {
                (IpAddr::V4(_), None | Some("32")) => Some(ip),
                (IpAddr::V6(_), None | Some("128")) => Some(ip),
                _ => None,
            }
        })
        .collect();
    if addresses.is_empty() {
        return Err("whois missing Node.Addresses".to_owned());
    }
    Ok(WhoisPeer {
        login_name,
        addresses,
    })
}

// ---------------------------------------------------------------------------
// `tailscale status --json` / `tailscale serve status --json` parsers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TailscaleStatus {
    /// `Running`, `NeedsLogin`, `Stopped`, `NoState`, ...
    pub backend_state: String,
    pub logged_in: bool,
    /// MagicDNS name without the trailing dot (`device.tailnet.ts.net`).
    pub dns_name: Option<String>,
    /// Login of the user that owns this node (identity for auto-login).
    pub login_name: Option<String>,
    pub magic_dns: bool,
    /// HTTPS certificates are enabled for the tailnet (`CertDomains` non-empty).
    pub https_enabled: bool,
    /// Pending interactive login URL, when the node needs a login.
    pub auth_url: Option<String>,
}

pub fn parse_tailscale_status(raw: &str) -> Result<TailscaleStatus, String> {
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("invalid status json: {e}"))?;
    let backend_state = v["BackendState"].as_str().unwrap_or("NoState").to_owned();
    let me = &v["Self"];
    let dns_name = me["DNSName"]
        .as_str()
        .map(|s| s.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let login_name = me["UserID"].as_u64().and_then(|id| {
        v["User"][id.to_string()]["LoginName"]
            .as_str()
            .map(str::to_owned)
            .filter(|s| !s.is_empty())
    });
    let magic_dns = v["CurrentTailnet"]["MagicDNSEnabled"]
        .as_bool()
        .unwrap_or(dns_name.is_some());
    let https_enabled = v["CertDomains"]
        .as_array()
        .is_some_and(|a| a.iter().any(|d| d.as_str().is_some_and(|s| !s.is_empty())));
    let auth_url = v["AuthURL"]
        .as_str()
        .filter(|s| s.starts_with("https://"))
        .map(str::to_owned);
    Ok(TailscaleStatus {
        logged_in: backend_state == "Running",
        backend_state,
        dns_name,
        login_name,
        magic_dns,
        https_enabled,
        auth_url,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServeHandler {
    pub path: String,
    /// Proxy target URL, or `file`/`text` for static handlers.
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServePort {
    pub port: u16,
    pub https: bool,
    pub funnel: bool,
    pub handlers: Vec<ServeHandler>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ServeStatus {
    pub ports: Vec<ServePort>,
}

pub fn parse_serve_status(raw: &str) -> Result<ServeStatus, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(ServeStatus::default());
    }
    let v: Value =
        serde_json::from_str(raw).map_err(|e| format!("invalid serve status json: {e}"))?;
    let mut ports: BTreeMap<u16, ServePort> = BTreeMap::new();
    let entry = |ports: &mut BTreeMap<u16, ServePort>, port: u16| {
        ports.entry(port).or_insert(ServePort {
            port,
            https: false,
            funnel: false,
            handlers: Vec::new(),
        });
    };
    if let Some(tcp) = v["TCP"].as_object() {
        for (port, cfg) in tcp {
            let Ok(p) = port.parse::<u16>() else { continue };
            entry(&mut ports, p);
            if let Some(sp) = ports.get_mut(&p) {
                sp.https = cfg["HTTPS"].as_bool().unwrap_or(false);
            }
        }
    }
    if let Some(web) = v["Web"].as_object() {
        for (host_port, cfg) in web {
            let Some(p) = host_port
                .rsplit_once(':')
                .and_then(|(_, p)| p.parse::<u16>().ok())
            else {
                continue;
            };
            entry(&mut ports, p);
            let Some(handlers) = cfg["Handlers"].as_object() else {
                continue;
            };
            if let Some(sp) = ports.get_mut(&p) {
                for (path, h) in handlers {
                    let target = h["Proxy"].as_str().map(str::to_owned).unwrap_or_else(|| {
                        if h.get("Path").is_some() {
                            "file"
                        } else {
                            "text"
                        }
                        .to_owned()
                    });
                    sp.handlers.push(ServeHandler {
                        path: path.clone(),
                        target,
                    });
                }
                sp.handlers.sort_by(|a, b| a.path.cmp(&b.path));
            }
        }
    }
    if let Some(funnel) = v["AllowFunnel"].as_object() {
        for (host_port, on) in funnel {
            let Some(p) = host_port
                .rsplit_once(':')
                .and_then(|(_, p)| p.parse::<u16>().ok())
            else {
                continue;
            };
            if on.as_bool().unwrap_or(false) {
                entry(&mut ports, p);
                if let Some(sp) = ports.get_mut(&p) {
                    sp.funnel = true;
                }
            }
        }
    }
    Ok(ServeStatus {
        ports: ports.into_values().collect(),
    })
}

fn daemon_origins(daemon_port: u16) -> [String; 2] {
    [
        format!("http://127.0.0.1:{daemon_port}"),
        format!("http://localhost:{daemon_port}"),
    ]
}

fn proxies_to_daemon(target: &str, daemon_port: u16) -> bool {
    let t = target.trim_end_matches('/');
    daemon_origins(daemon_port).iter().any(|o| t == o)
}

/// Where the dashboard is (or would be) published on this node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServePlan {
    /// HTTPS port on the tailnet.
    pub port: u16,
    /// The root handler already proxies to the daemon.
    pub root_ready: bool,
    /// The identity mount already points at the daemon with the current secret.
    pub auth_ready: bool,
    /// Tailscale Funnel (public internet) is on for this port.
    pub funnel: bool,
    /// The port also serves handlers that are not ours.
    pub shared_port: bool,
    /// Another handler already owns the identity mount path on this port; we
    /// leave it alone (QR pairing still works, auto-login does not).
    pub auth_foreign: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    NoFreePort,
}

/// Picks the tailnet HTTPS port for the dashboard without touching anything
/// that is not ours: an existing daemon mount wins, then 443 if free, then the
/// daemon's own port if free.
pub fn plan_serve(
    serve: &ServeStatus,
    daemon_port: u16,
    proxy_secret: &str,
) -> Result<ServePlan, PlanError> {
    let auth_target = format!("http://127.0.0.1:{daemon_port}{AUTH_MOUNT}/{proxy_secret}");
    let auth_prefixes = daemon_origins(daemon_port).map(|o| format!("{o}{AUTH_MOUNT}/"));
    let describe = |sp: &ServePort| {
        let root_ready = sp
            .handlers
            .iter()
            .any(|h| h.path == "/" && proxies_to_daemon(&h.target, daemon_port));
        let auth_ready = sp.handlers.iter().any(|h| {
            h.path == AUTH_MOUNT && constant_time_eq(h.target.as_bytes(), auth_target.as_bytes())
        });
        let shared_port = sp.handlers.iter().any(|h| {
            !(h.path == "/" && proxies_to_daemon(&h.target, daemon_port)) && h.path != AUTH_MOUNT
        });
        // An identity mount aimed at this daemon (older secret) is re-pointed;
        // one aimed anywhere else belongs to someone else.
        let auth_foreign = !auth_ready
            && sp.handlers.iter().any(|h| {
                h.path == AUTH_MOUNT
                    && !auth_prefixes
                        .iter()
                        .any(|p| h.target.starts_with(p.as_str()))
            });
        ServePlan {
            port: sp.port,
            root_ready,
            auth_ready,
            funnel: sp.funnel,
            shared_port,
            auth_foreign,
        }
    };
    if let Some(sp) = serve.ports.iter().find(|sp| {
        sp.handlers
            .iter()
            .any(|h| h.path == "/" && proxies_to_daemon(&h.target, daemon_port))
    }) {
        return Ok(describe(sp));
    }
    for candidate in [443, daemon_port] {
        match serve.ports.iter().find(|sp| sp.port == candidate) {
            None => {
                return Ok(ServePlan {
                    port: candidate,
                    root_ready: false,
                    auth_ready: false,
                    funnel: false,
                    shared_port: false,
                    auth_foreign: false,
                });
            }
            // An HTTPS port with handlers but no "/" can host our root without
            // displacing anything; a different "/" handler, a raw TCP forward
            // or Funnel means it is taken.
            Some(sp) if sp.https && !sp.handlers.iter().any(|h| h.path == "/") && !sp.funnel => {
                return Ok(describe(sp));
            }
            Some(_) => {}
        }
    }
    Err(PlanError::NoFreePort)
}

/// Fixed argument lists for `tailscale serve`; nothing comes from a request.
pub fn enable_commands(plan: &ServePlan, daemon_port: u16, proxy_secret: &str) -> Vec<Vec<String>> {
    let https = format!("--https={}", plan.port);
    let mut cmds = Vec::new();
    if !plan.root_ready {
        cmds.push(vec![
            "serve".to_owned(),
            "--bg".to_owned(),
            https.clone(),
            format!("http://127.0.0.1:{daemon_port}"),
        ]);
    }
    if !plan.auth_ready && !plan.auth_foreign {
        cmds.push(vec![
            "serve".to_owned(),
            "--bg".to_owned(),
            https,
            format!("--set-path={AUTH_MOUNT}"),
            format!("http://127.0.0.1:{daemon_port}{AUTH_MOUNT}/{proxy_secret}"),
        ]);
    }
    cmds
}

/// Serve mounts this module added, recorded so "disable" never removes a
/// mount someone configured by hand.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedServe {
    pub port: u16,
    pub root: bool,
    pub auth: bool,
}

/// What enabling `plan` adds, merged with what we already owned on that port.
pub fn owned_after_enable(plan: &ServePlan, before: Option<&OwnedServe>) -> OwnedServe {
    let prev = before.filter(|o| o.port == plan.port);
    OwnedServe {
        port: plan.port,
        root: !plan.root_ready || prev.is_some_and(|o| o.root),
        auth: (!plan.auth_ready && !plan.auth_foreign) || prev.is_some_and(|o| o.auth),
    }
}

/// Removes only the mounts we own that still point at this daemon (someone
/// may have replaced one by hand since), one path at a time.
pub fn disable_commands(
    owned: &OwnedServe,
    serve: &ServeStatus,
    daemon_port: u16,
) -> Vec<Vec<String>> {
    let handlers: &[ServeHandler] = serve
        .ports
        .iter()
        .find(|p| p.port == owned.port)
        .map(|p| p.handlers.as_slice())
        .unwrap_or(&[]);
    let auth_prefixes = daemon_origins(daemon_port).map(|o| format!("{o}{AUTH_MOUNT}/"));
    let still_root = handlers
        .iter()
        .any(|h| h.path == "/" && proxies_to_daemon(&h.target, daemon_port));
    let still_auth = handlers.iter().any(|h| {
        h.path == AUTH_MOUNT
            && auth_prefixes
                .iter()
                .any(|p| h.target.starts_with(p.as_str()))
    });
    let https = format!("--https={}", owned.port);
    let mut cmds = Vec::new();
    if owned.auth && still_auth {
        cmds.push(vec![
            "serve".to_owned(),
            https.clone(),
            format!("--set-path={AUTH_MOUNT}"),
            "off".to_owned(),
        ]);
    }
    if owned.root && still_root {
        cmds.push(vec![
            "serve".to_owned(),
            https,
            "--set-path=/".to_owned(),
            "off".to_owned(),
        ]);
    }
    cmds
}

pub fn public_url(dns_name: &str, port: u16) -> String {
    if port == 443 {
        format!("https://{dns_name}")
    } else {
        format!("https://{dns_name}:{port}")
    }
}

/// Finds the first `https://login.tailscale.com/...` style URL the CLI printed
/// (consent page to enable HTTPS, or a login URL).
pub fn extract_consent_url(output: &str) -> Option<String> {
    output
        .split_whitespace()
        .find(|w| {
            w.starts_with("https://login.tailscale.com/")
                || w.starts_with("https://controlplane.tailscale.com/")
        })
        .map(|w| w.trim_end_matches(['.', ',', ')', '"', '\'']).to_owned())
}

// ---------------------------------------------------------------------------
// tailscale CLI runner (fixed paths, fixed args, null stdin, timeout)
// ---------------------------------------------------------------------------

fn tailscale_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path).filter(|d| d.is_absolute()) {
            out.push(dir.join(if cfg!(windows) {
                "tailscale.exe"
            } else {
                "tailscale"
            }));
        }
    }
    if cfg!(target_os = "macos") {
        out.push(PathBuf::from(
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        ));
        out.push(PathBuf::from("/opt/homebrew/bin/tailscale"));
        out.push(PathBuf::from("/usr/local/bin/tailscale"));
    } else if cfg!(windows) {
        out.push(PathBuf::from(r"C:\Program Files\Tailscale\tailscale.exe"));
    } else {
        out.push(PathBuf::from("/usr/bin/tailscale"));
        out.push(PathBuf::from("/usr/local/bin/tailscale"));
        out.push(PathBuf::from("/usr/sbin/tailscale"));
    }
    out
}

pub fn find_tailscale() -> Option<PathBuf> {
    tailscale_candidates().into_iter().find(|p| p.is_file())
}

pub struct CliOutput {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

async fn run_cli(bin: &FsPath, args: &[String]) -> Result<CliOutput, String> {
    run_cli_with_timeout(bin, args, CLI_TIMEOUT).await
}

async fn run_cli_with_timeout(
    bin: &FsPath,
    args: &[String],
    timeout: Duration,
) -> Result<CliOutput, String> {
    let mut cmd = tokio::process::Command::from(nexus_protocol::os::command(bin));
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let child = cmd
        .spawn()
        .map_err(|e| format!("cannot start tailscale: {e}"))?;
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(out)) => Ok(CliOutput {
            ok: out.status.success(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            timed_out: false,
        }),
        Ok(Err(e)) => Err(format!("tailscale failed: {e}")),
        // The child is killed on drop; a blocked consent prompt ends here.
        Err(_) => Ok(CliOutput {
            ok: false,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: true,
        }),
    }
}

// ---------------------------------------------------------------------------
// Persisted remote-access state (runtime/remote-access.json, 0600)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct RemoteFile {
    #[serde(default)]
    proxy_secret: Option<String>,
    #[serde(default)]
    allowed_users: Vec<String>,
    #[serde(default)]
    allowed_hosts: Vec<String>,
    #[serde(default)]
    devices: Vec<PairedDevice>,
    #[serde(default)]
    serve_owned: Option<OwnedServe>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PairedDevice {
    id: String,
    label: String,
    /// Hex SHA-256 of the device bearer token; the token itself is never stored.
    token_sha256: String,
    created_at: i64,
    expires_at: i64,
    via: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceInfo {
    pub id: String,
    pub label: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub via: String,
}

struct LanHandle {
    addr: SocketAddr,
    generation: u64,
    stop: tokio::sync::oneshot::Sender<()>,
    /// Set on disable: every open LAN connection fails on its next read/write.
    kill: Arc<AtomicBool>,
}

struct PairCode {
    expires: Instant,
    via: &'static str,
}

type WhoisResolver = Arc<dyn Fn(IpAddr) -> Result<WhoisPeer, String> + Send + Sync>;

struct Inner {
    path: Option<PathBuf>,
    file: RwLock<RemoteFile>,
    pair_codes: Mutex<HashMap<String, PairCode>>,
    lan: Mutex<Option<LanHandle>>,
    lan_generation: AtomicU64,
    /// Serializes tailscale serve changes (enable/disable).
    serve_lock: tokio::sync::Mutex<()>,
    /// Optional test override for `tailscale whois --json <ip>` lookups.
    whois_override: Option<WhoisResolver>,
}

/// Runtime remote-access state shared by the HTTP handlers.
#[derive(Clone)]
pub struct RemoteAccess {
    inner: Arc<Inner>,
}

fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

impl RemoteAccess {
    /// State that is never written to disk (tests).
    pub fn in_memory() -> Self {
        Self::with(None, RemoteFile::default(), None)
    }

    /// In-memory state with a deterministic `whois` verifier (tests only).
    #[cfg(test)]
    pub fn in_memory_with_whois<F>(resolver: F) -> Self
    where
        F: Fn(IpAddr) -> Result<WhoisPeer, String> + Send + Sync + 'static,
    {
        Self::with(None, RemoteFile::default(), Some(Arc::new(resolver)))
    }

    /// Loads `path` when present; a missing or malformed file starts empty.
    pub fn load(path: PathBuf) -> Self {
        let file = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<RemoteFile>(&raw).ok())
            .unwrap_or_default();
        // The LAN listener is not persisted, so neither are its devices.
        let mut file = file;
        file.devices.retain(|d| d.via != "lan");
        Self::with(Some(path), file, None)
    }

    fn with(
        path: Option<PathBuf>,
        file: RemoteFile,
        whois_override: Option<WhoisResolver>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                path,
                file: RwLock::new(file),
                pair_codes: Mutex::new(HashMap::new()),
                lan: Mutex::new(None),
                lan_generation: AtomicU64::new(0),
                serve_lock: tokio::sync::Mutex::new(()),
                whois_override,
            }),
        }
    }

    /// Verifies `peer_ip` against the local Tailscale daemon (`tailscale whois --json <ip>`),
    /// ensuring the IP belongs to a real user node on this tailnet and returning its authoritative
    /// `LoginName`. Fails closed on any CLI error, timeout, parse failure, or IP mismatch.
    pub async fn whois_peer(&self, peer_ip: IpAddr) -> Result<WhoisPeer, String> {
        let peer_ip = peer_ip.to_canonical();
        let peer = if let Some(resolver) = &self.inner.whois_override {
            resolver(peer_ip)?
        } else {
            let bin = find_tailscale().ok_or_else(|| "tailscale binary not found".to_owned())?;
            let out = run_cli_with_timeout(
                &bin,
                &["whois".to_owned(), "--json".to_owned(), peer_ip.to_string()],
                WHOIS_TIMEOUT,
            )
            .await?;
            if out.timed_out {
                return Err("tailscale whois timed out".to_owned());
            }
            if !out.ok {
                return Err("tailscale whois peer not found".to_owned());
            }
            parse_tailscale_whois(&out.stdout)?
        };
        if !peer.addresses.iter().any(|a| a.to_canonical() == peer_ip) {
            return Err("whois peer addresses do not match forwarded ip".to_owned());
        }
        Ok(peer)
    }

    fn persist(&self, file: &RemoteFile) -> Result<(), String> {
        let Some(path) = &self.inner.path else {
            return Ok(());
        };
        let body = serde_json::to_vec_pretty(file).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        write_private(&tmp, &body).map_err(|e| format!("cannot write remote access file: {e}"))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("cannot save remote access file: {e}"))?;
        // Make the rename itself durable (a revoked device must stay revoked).
        #[cfg(unix)]
        if let Some(dir) = path.parent()
            && let Ok(d) = std::fs::File::open(dir)
        {
            let _ = d.sync_all();
        }
        Ok(())
    }

    fn update<T>(&self, f: impl FnOnce(&mut RemoteFile) -> T) -> Result<T, String> {
        let mut guard = self
            .inner
            .file
            .write()
            .map_err(|_| "remote access state poisoned".to_owned())?;
        let mut next = guard.clone();
        let out = f(&mut next);
        self.persist(&next)?;
        *guard = next;
        Ok(out)
    }

    pub fn proxy_secret(&self) -> Option<String> {
        self.inner.file.read().ok()?.proxy_secret.clone()
    }

    pub fn allowed_users(&self) -> Vec<String> {
        self.inner
            .file
            .read()
            .map(|f| f.allowed_users.clone())
            .unwrap_or_default()
    }

    pub fn serve_owned(&self) -> Option<OwnedServe> {
        self.inner.file.read().ok()?.serve_owned.clone()
    }

    pub fn set_serve_owned(&self, owned: Option<OwnedServe>) -> Result<(), String> {
        self.update(move |f| f.serve_owned = owned)
    }

    pub fn allowed_hosts(&self) -> Vec<String> {
        self.inner
            .file
            .read()
            .map(|f| f.allowed_hosts.clone())
            .unwrap_or_default()
    }

    /// Records the Tailscale identity and host allowed to auto-login, and the
    /// proxy secret mounted in `tailscale serve`.
    pub fn record_tailscale(
        &self,
        secret: &str,
        user: Option<&str>,
        host: &str,
    ) -> Result<(), String> {
        let secret = secret.to_owned();
        let user = user.map(|u| u.trim().to_ascii_lowercase());
        let host = host.trim().to_ascii_lowercase();
        self.update(move |f| {
            f.proxy_secret = Some(secret);
            if let Some(u) = user
                && !f.allowed_users.iter().any(|x| x.eq_ignore_ascii_case(&u))
            {
                f.allowed_users.push(u);
            }
            if !f
                .allowed_hosts
                .iter()
                .any(|x| x.eq_ignore_ascii_case(&host))
            {
                f.allowed_hosts.push(host);
            }
        })
    }

    // --- pairing codes (single use, 5 minutes) ---

    pub fn issue_pair_code(&self, via: &'static str) -> Result<String, String> {
        let now = Instant::now();
        let mut codes = self
            .inner
            .pair_codes
            .lock()
            .map_err(|_| "pairing store poisoned".to_owned())?;
        codes.retain(|_, c| c.expires > now);
        while codes.len() >= MAX_PAIR_CODES {
            let oldest = codes
                .iter()
                .min_by_key(|(_, c)| c.expires)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    codes.remove(&k);
                }
                None => break,
            }
        }
        let code = generate_ipc_token().expose().to_owned();
        codes.insert(
            code.clone(),
            PairCode {
                expires: now + PAIR_CODE_TTL,
                via,
            },
        );
        Ok(code)
    }

    /// Consumes a pairing code and returns a new device bearer token.
    ///
    /// No failure lockout on purpose: codes carry ~244 random bits, so guessing
    /// is hopeless, and a global lockout would let anyone block real pairing.
    pub fn redeem_pair_code(&self, code: &str, label: &str) -> Result<String, &'static str> {
        let now = Instant::now();
        let via = {
            let Ok(mut codes) = self.inner.pair_codes.lock() else {
                return Err("pairing store poisoned");
            };
            codes.retain(|_, c| c.expires > now);
            let key = codes
                .keys()
                .find(|k| constant_time_eq(k.as_bytes(), code.trim().as_bytes()))
                .cloned();
            match key.and_then(|k| codes.remove(&k)) {
                Some(c) => c.via,
                None => return Err("pairing code invalid or expired"),
            }
        };
        let token = format!("{DEVICE_TOKEN_PREFIX}{}", generate_ipc_token().expose());
        let label: String = label
            .chars()
            .filter(|c| !c.is_control())
            .take(60)
            .collect::<String>()
            .trim()
            .to_owned();
        let device = PairedDevice {
            id: uuid::Uuid::new_v4().simple().to_string()[..12].to_owned(),
            label: if label.is_empty() {
                "Phone".to_owned()
            } else {
                label
            },
            token_sha256: sha256_hex(&token),
            created_at: now_secs(),
            expires_at: now_secs()
                + if via == "lan" {
                    LAN_DEVICE_TTL_SECS
                } else {
                    DEVICE_TTL_SECS
                },
            via: via.to_owned(),
        };
        self.update(move |f| {
            let now = now_secs();
            f.devices.retain(|d| d.expires_at > now);
            while f.devices.len() >= MAX_DEVICES {
                f.devices.remove(0);
            }
            f.devices.push(device);
        })
        .map_err(|_| "cannot save paired device")?;
        Ok(token)
    }

    pub fn verify_device(&self, token: &str) -> bool {
        self.device_via(token).is_some()
    }

    /// The channel (`tailscale` or `lan`) a valid device token was paired on.
    pub fn device_via(&self, token: &str) -> Option<String> {
        if !token.starts_with(DEVICE_TOKEN_PREFIX) {
            return None;
        }
        let digest = sha256_hex(token);
        let now = now_secs();
        let f = self.inner.file.read().ok()?;
        f.devices
            .iter()
            .find(|d| {
                d.expires_at > now && constant_time_eq(d.token_sha256.as_bytes(), digest.as_bytes())
            })
            .map(|d| d.via.clone())
    }

    /// Drops every LAN-paired device (when Wi-Fi access is turned off).
    pub fn revoke_lan_devices(&self) -> Result<usize, String> {
        self.update(|f| {
            let before = f.devices.len();
            f.devices.retain(|d| d.via != "lan");
            before - f.devices.len()
        })
    }

    pub fn devices(&self) -> Vec<DeviceInfo> {
        let now = now_secs();
        self.inner
            .file
            .read()
            .map(|f| {
                f.devices
                    .iter()
                    .filter(|d| d.expires_at > now)
                    .map(|d| DeviceInfo {
                        id: d.id.clone(),
                        label: d.label.clone(),
                        created_at: d.created_at,
                        expires_at: d.expires_at,
                        via: d.via.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn revoke_device(&self, id: &str) -> Result<bool, String> {
        self.update(|f| {
            let before = f.devices.len();
            f.devices.retain(|d| d.id != id);
            before != f.devices.len()
        })
    }

    pub fn lan_addr(&self) -> Option<SocketAddr> {
        self.inner.lan.lock().ok()?.as_ref().map(|h| h.addr)
    }
}

#[cfg(unix)]
fn write_private(path: &FsPath, body: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let _ = std::fs::remove_file(path);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(body)?;
    f.sync_all()
}

/// No mode bits here: the file inherits the ACL of the user's profile, which is
/// per user. A new file, so a symlink left in its place is never written through.
#[cfg(not(unix))]
fn write_private(path: &FsPath, body: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let _ = std::fs::remove_file(path);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    f.write_all(body)?;
    f.sync_all()
}

// ---------------------------------------------------------------------------
// HTTP handlers
// ---------------------------------------------------------------------------

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
}

/// Admin routes need the persistent master token: phone sessions can use the
/// dashboard but not change how it is exposed.
#[allow(clippy::result_large_err)] // an axum Response, built once on the error path
pub(crate) fn require_master(st: &DaemonState, headers: &HeaderMap) -> Result<(), Response> {
    let ok = bearer(headers)
        .is_some_and(|t| constant_time_eq(t.as_bytes(), st.dashboard_token.expose().as_bytes()));
    if ok {
        Ok(())
    } else {
        Err((
            StatusCode::FORBIDDEN,
            Json(json!({"error": "only the computer running theONEBOT can change remote access"})),
        )
            .into_response())
    }
}

pub fn daemon_port(st: &DaemonState) -> u16 {
    st.policies
        .network
        .bind_addr
        .parse::<SocketAddr>()
        .map(|a| a.port())
        .unwrap_or(4747)
}

/// Proxy secret in effect: `policies.toml` wins, then the runtime file.
pub fn effective_proxy_secret(st: &DaemonState) -> Option<String> {
    st.policies
        .network
        .tailscale_proxy_secret
        .clone()
        .or_else(|| st.remote.proxy_secret())
        .map(|s| s.trim().to_owned())
        .filter(|s| s.len() >= 32 && s.bytes().all(|b| (0x21..=0x7e).contains(&b)))
}

/// `policies.toml` is authoritative when it lists users (so removing a user
/// there revokes them); otherwise the identity recorded at enable time.
pub fn effective_allowed_users(st: &DaemonState) -> Vec<String> {
    let policy = &st.policies.network.tailscale_allowed_users;
    if policy.is_empty() {
        st.remote.allowed_users()
    } else {
        policy.clone()
    }
}

pub fn effective_allowed_hosts(st: &DaemonState) -> Vec<String> {
    let policy = &st.policies.network.tailscale_allowed_hosts;
    if policy.is_empty() {
        st.remote.allowed_hosts()
    } else {
        policy.clone()
    }
}

struct Probe {
    installed: bool,
    status: Option<TailscaleStatus>,
    serve: Option<ServeStatus>,
    error: Option<String>,
}

async fn probe_tailscale() -> (Option<PathBuf>, Probe) {
    let Some(bin) = find_tailscale() else {
        return (
            None,
            Probe {
                installed: false,
                status: None,
                serve: None,
                error: None,
            },
        );
    };
    let mut probe = Probe {
        installed: true,
        status: None,
        serve: None,
        error: None,
    };
    match run_cli(&bin, &["status".to_owned(), "--json".to_owned()]).await {
        // `status --json` exits non-zero when logged out but still prints JSON.
        Ok(out) if !out.stdout.trim().is_empty() => match parse_tailscale_status(&out.stdout) {
            Ok(s) => probe.status = Some(s),
            Err(e) => probe.error = Some(e),
        },
        Ok(out) if out.timed_out => probe.error = Some("tailscale did not answer".to_owned()),
        Ok(out) => {
            probe.error = Some(
                out.stderr
                    .lines()
                    .next()
                    .unwrap_or("tailscale is not running")
                    .chars()
                    .take(200)
                    .collect(),
            );
        }
        Err(e) => probe.error = Some(e),
    }
    if probe.status.as_ref().is_some_and(|s| s.logged_in) {
        match run_cli(
            &bin,
            &["serve".to_owned(), "status".to_owned(), "--json".to_owned()],
        )
        .await
        {
            Ok(out) if out.ok => match parse_serve_status(&out.stdout) {
                Ok(s) => probe.serve = Some(s),
                Err(e) => probe.error = Some(e),
            },
            // Unknown config is never treated as empty: we could pick a busy port.
            Ok(out) if out.timed_out => {
                probe.error = Some("tailscale serve did not answer".to_owned())
            }
            Ok(out) => {
                probe.error = Some(
                    out.stderr
                        .lines()
                        .next()
                        .unwrap_or("cannot read tailscale serve config")
                        .chars()
                        .take(200)
                        .collect(),
                );
            }
            Err(e) => probe.error = Some(e),
        }
    }
    (Some(bin), probe)
}

fn remote_status_json(st: &DaemonState, probe: &Probe) -> Value {
    let port = daemon_port(st);
    let secret = effective_proxy_secret(st).unwrap_or_default();
    let plan = probe
        .serve
        .as_ref()
        .and_then(|s| plan_serve(s, port, &secret).ok());
    let enabled = plan.as_ref().is_some_and(|p| p.root_ready);
    let url = match (&probe.status, &plan) {
        (Some(s), Some(p)) if p.root_ready => s.dns_name.as_deref().map(|d| public_url(d, p.port)),
        _ => None,
    };
    let auto_login = enabled
        && plan.as_ref().is_some_and(|p| p.auth_ready)
        && !effective_allowed_users(st).is_empty();
    let ts = probe.status.as_ref();
    json!({
        "tailscale": {
            "installed": probe.installed,
            "running": ts.is_some(),
            "logged_in": ts.is_some_and(|s| s.logged_in),
            "backend_state": ts.map(|s| s.backend_state.clone()),
            "login_url": ts.and_then(|s| s.auth_url.clone()),
            "magic_dns": ts.is_some_and(|s| s.magic_dns),
            "https_enabled": ts.is_some_and(|s| s.https_enabled),
            "https_admin_url": TAILSCALE_ADMIN_DNS_URL,
            "dns_name": ts.and_then(|s| s.dns_name.clone()),
            "serve_enabled": enabled,
            "serve_managed": st.remote.serve_owned().is_some_and(|o| o.root || o.auth),
            "serve_port": plan.as_ref().map(|p| p.port),
            "funnel_warning": plan.as_ref().is_some_and(|p| p.funnel),
            "no_free_port": probe.serve.is_some() && plan.is_none(),
            "auto_login": auto_login,
            "url": url,
            "error": probe.error,
        },
        "lan": {
            "enabled": st.remote.lan_addr().is_some(),
            "url": st.remote.lan_addr().map(|a| format!("http://{a}")),
            "candidate_ip": lan_ip().map(|ip| ip.to_string()),
        },
        "devices": st.remote.devices(),
        "daemon_port": port,
    })
}

pub async fn http_status(State(st): State<DaemonState>, headers: HeaderMap) -> Response {
    if let Err(r) = require_master(&st, &headers) {
        return r;
    }
    let (_, probe) = probe_tailscale().await;
    (
        [(CACHE_CONTROL, "no-store")],
        Json(remote_status_json(&st, &probe)),
    )
        .into_response()
}

fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({"error": msg.into()}))).into_response()
}

pub async fn http_tailscale_enable(State(st): State<DaemonState>, headers: HeaderMap) -> Response {
    if let Err(r) = require_master(&st, &headers) {
        return r;
    }
    let _serve_guard = st.remote.inner.serve_lock.lock().await;
    let (bin, probe) = probe_tailscale().await;
    let Some(bin) = bin else {
        return err(
            StatusCode::CONFLICT,
            "Tailscale is not installed on this computer",
        );
    };
    let Some(status) = probe.status.clone().filter(|s| s.logged_in) else {
        return err(StatusCode::CONFLICT, "Open Tailscale and sign in first");
    };
    if !status.https_enabled {
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "HTTPS certificates are off for your tailnet",
                "action_url": TAILSCALE_ADMIN_DNS_URL,
            })),
        )
            .into_response();
    }
    let Some(dns_name) = status.dns_name.clone() else {
        return err(StatusCode::CONFLICT, "MagicDNS is off for your tailnet");
    };
    let port = daemon_port(&st);
    let secret = effective_proxy_secret(&st)
        .unwrap_or_else(|| format!("tsproxy_{}", generate_ipc_token().expose()));
    let Some(serve) = probe.serve.clone() else {
        return err(
            StatusCode::BAD_GATEWAY,
            probe
                .error
                .clone()
                .unwrap_or_else(|| "Could not read the Tailscale Serve config".to_owned()),
        );
    };
    let plan = match plan_serve(&serve, port, &secret) {
        Ok(p) => p,
        Err(PlanError::NoFreePort) => {
            return err(
                StatusCode::CONFLICT,
                format!("Ports 443 and {port} are already used by other Tailscale Serve apps"),
            );
        }
    };
    if plan.funnel {
        return err(
            StatusCode::CONFLICT,
            "Tailscale Funnel (public internet) is on for this port. Turn it off before using it for theONEBOT.",
        );
    }
    let host = if plan.port == 443 {
        dns_name.clone()
    } else {
        format!("{dns_name}:{}", plan.port)
    };
    // Persist the identity first so the auth mount works as soon as it exists.
    if let Err(e) = st
        .remote
        .record_tailscale(&secret, status.login_name.as_deref(), &host)
    {
        return err(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    // Record ownership before any mount can exist, so "disable" can remove it
    // even after a crash mid-way; disable re-checks each target first.
    let owned = owned_after_enable(&plan, st.remote.serve_owned().as_ref());
    if let Err(e) = st.remote.set_serve_owned(Some(owned)) {
        return err(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    for args in enable_commands(&plan, port, &secret) {
        match run_cli(&bin, &args).await {
            Ok(out) if out.ok => {}
            Ok(out) => {
                let text = format!("{}\n{}", out.stdout, out.stderr);
                let consent = extract_consent_url(&text);
                let msg = if out.timed_out || consent.is_some() {
                    "Tailscale needs your confirmation in the browser".to_owned()
                } else {
                    text.lines()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("tailscale serve failed")
                        .chars()
                        .take(200)
                        .collect()
                };
                return (
                    StatusCode::BAD_GATEWAY,
                    Json(json!({"error": msg, "action_url": consent})),
                )
                    .into_response();
            }
            Err(e) => return err(StatusCode::BAD_GATEWAY, e),
        }
    }
    tracing::info!(port = plan.port, "remote access: tailscale serve enabled");
    let (_, probe) = probe_tailscale().await;
    Json(remote_status_json(&st, &probe)).into_response()
}

pub async fn http_tailscale_disable(State(st): State<DaemonState>, headers: HeaderMap) -> Response {
    if let Err(r) = require_master(&st, &headers) {
        return r;
    }
    let _serve_guard = st.remote.inner.serve_lock.lock().await;
    let Some(bin) = find_tailscale() else {
        return err(
            StatusCode::CONFLICT,
            "Tailscale is not installed on this computer",
        );
    };
    let Some(owned) = st.remote.serve_owned().filter(|o| o.root || o.auth) else {
        return err(
            StatusCode::CONFLICT,
            "This access was set up outside theONEBOT; turn it off with `tailscale serve`",
        );
    };
    let (_, probe) = probe_tailscale().await;
    let Some(serve) = probe.serve else {
        return err(
            StatusCode::BAD_GATEWAY,
            probe
                .error
                .unwrap_or_else(|| "Could not read the Tailscale Serve config".to_owned()),
        );
    };
    for args in disable_commands(&owned, &serve, daemon_port(&st)) {
        match run_cli(&bin, &args).await {
            Ok(out) if out.ok => {}
            Ok(out) => {
                let msg: String = if out.timed_out {
                    "tailscale did not answer".to_owned()
                } else {
                    format!("{}\n{}", out.stdout, out.stderr)
                        .lines()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("tailscale serve failed")
                        .chars()
                        .take(200)
                        .collect()
                };
                return err(StatusCode::BAD_GATEWAY, msg);
            }
            Err(e) => return err(StatusCode::BAD_GATEWAY, e),
        }
    }
    if let Err(e) = st.remote.set_serve_owned(None) {
        return err(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    tracing::info!(port = owned.port, "remote access: tailscale serve disabled");
    let (_, probe) = probe_tailscale().await;
    Json(remote_status_json(&st, &probe)).into_response()
}

#[derive(Deserialize)]
pub struct PairReq {
    /// `tailscale` or `lan`: picks which base URL the QR points at.
    via: String,
}

fn qr_svg(data: &str) -> Option<String> {
    let code = qrcode::QrCode::new(data.as_bytes()).ok()?;
    Some(
        code.render::<qrcode::render::svg::Color<'_>>()
            .min_dimensions(240, 240)
            .dark_color(qrcode::render::svg::Color("#000000"))
            .light_color(qrcode::render::svg::Color("#ffffff"))
            .quiet_zone(true)
            .build(),
    )
}

/// Mints a single-use pairing code and returns the link + QR for the phone.
pub async fn http_pair(
    State(st): State<DaemonState>,
    headers: HeaderMap,
    Json(body): Json<PairReq>,
) -> Response {
    if let Err(r) = require_master(&st, &headers) {
        return r;
    }
    let (base, via) = match body.via.as_str() {
        "lan" => match st.remote.lan_addr() {
            Some(a) => (format!("http://{a}"), "lan"),
            None => return err(StatusCode::CONFLICT, "Turn on Wi-Fi access first"),
        },
        "tailscale" => {
            let (_, probe) = probe_tailscale().await;
            let port = daemon_port(&st);
            let secret = effective_proxy_secret(&st).unwrap_or_default();
            let url = probe
                .serve
                .as_ref()
                .and_then(|s| plan_serve(s, port, &secret).ok())
                .filter(|p| p.root_ready && !p.funnel)
                .and_then(|p| {
                    probe
                        .status
                        .as_ref()
                        .and_then(|s| s.dns_name.as_deref().map(|d| public_url(d, p.port)))
                });
            match url {
                Some(u) => (u, "tailscale"),
                None => return err(StatusCode::CONFLICT, "Turn on Tailscale access first"),
            }
        }
        _ => return err(StatusCode::BAD_REQUEST, "via must be `tailscale` or `lan`"),
    };
    let code = match st.remote.issue_pair_code(via) {
        Ok(c) => c,
        Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let link = format!("{base}/#pair={code}");
    (
        [(CACHE_CONTROL, "no-store")],
        Json(json!({
            "url": base,
            "link": link,
            "qr_svg": qr_svg(&link),
            "expires_in": PAIR_CODE_TTL.as_secs(),
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
pub struct RedeemReq {
    code: String,
    #[serde(default)]
    label: String,
}

/// Public: exchanges a pairing code (from the QR) for a device token.
pub async fn http_redeem(
    State(st): State<DaemonState>,
    headers: HeaderMap,
    Json(body): Json<RedeemReq>,
) -> Response {
    // Custom header forces a CORS preflight, so other sites cannot post here.
    let has_header = headers
        .get("x-theonebot-auth")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("pair"));
    if !has_header {
        return err(StatusCode::FORBIDDEN, "missing auth header");
    }
    if let Some(site) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok())
        && !site.eq_ignore_ascii_case("same-origin")
    {
        return err(StatusCode::FORBIDDEN, "cross-site request rejected");
    }
    match st.remote.redeem_pair_code(&body.code, &body.label) {
        Ok(token) => (
            StatusCode::OK,
            [(CACHE_CONTROL, "no-store")],
            Json(json!({"token": token, "via": "pair"})),
        )
            .into_response(),
        Err(e) => err(StatusCode::UNAUTHORIZED, e),
    }
}

pub async fn http_revoke_device(
    State(st): State<DaemonState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = require_master(&st, &headers) {
        return r;
    }
    match st.remote.revoke_device(&id) {
        Ok(true) => Json(json!({"ok": true, "devices": st.remote.devices()})).into_response(),
        Ok(false) => err(StatusCode::NOT_FOUND, "device not found"),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

// ---------------------------------------------------------------------------
// LAN listener (opt-in fallback)
// ---------------------------------------------------------------------------

pub fn is_private_lan(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
}

/// The address the OS would use for outbound traffic, if it is a private LAN
/// address. A UDP `connect` sends no packets.
pub fn lan_ip() -> Option<Ipv4Addr> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("192.0.2.1:80").ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if is_private_lan(v4) => Some(v4),
        _ => None,
    }
}

/// Paths a LAN client may never reach, whatever token it holds: admin and
/// identity routes, the terminal, screen capture and direct code/send routes.
pub fn lan_blocked_path(path: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "/api/v1/auth/tailscale",
        "/api/v1/remote",
        "/api/v1/onboarding",
        "/api/v1/accounts",
        "/api/v1/pty",
        "/api/v1/pc/",
        "/api/v1/tasks/code",
        "/api/v1/sessions/external",
        "/api/v1/swarms",
        "/api/v1/whatsapp/",
        "/api/v1/health/heal",
    ];
    let p = path.to_ascii_lowercase();
    PREFIXES.iter().any(|x| p.starts_with(x))
        || (p.starts_with("/api/v1/projects/") && p.trim_end_matches('/').ends_with("/swarms"))
        || (p.starts_with("/api/v1/tasks/") && p.trim_end_matches('/').ends_with("/pty"))
        || p == "/send"
        || p == "/health"
}

/// Things that keep running on their own. Over plain HTTP they may be read, not created
/// or changed: whoever captured the traffic would leave something behind.
fn lan_read_only_path(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    ["triggers", "crons", "bots", "goals", "learnings", "ideas"]
        .iter()
        .any(|x| p.strip_prefix("/api/v1/").is_some_and(|r| r.starts_with(x)))
        || (p.starts_with("/api/v1/threads/") && p.trim_end_matches('/').ends_with("/grants"))
}

/// Marks a request that came in through the LAN listener.
#[derive(Debug, Clone, Copy)]
pub struct ViaWifi;

/// Guard for the LAN listener. Every API call needs a LAN-paired device token
/// (or a stream ticket minted with one); the master token and Tailscale
/// sessions are refused because they would travel in clear text.
async fn lan_guard(State(st): State<DaemonState>, mut req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let read = matches!(
        *req.method(),
        axum::http::Method::GET | axum::http::Method::HEAD
    );
    // PATCH on a chat sets how much it may do on its own.
    let settings = *req.method() == axum::http::Method::PATCH;
    if lan_blocked_path(path) || settings || (!read && lan_read_only_path(path)) {
        return err(StatusCode::FORBIDDEN, "not available over Wi-Fi access");
    }
    if path.starts_with("/api/") && path != "/api/v1/auth/pair" {
        let ticket = req
            .uri()
            .query()
            .is_some_and(|q| q.split('&').any(|kv| kv.starts_with("ticket=")));
        match bearer(req.headers()) {
            Some(tok) if st.remote.device_via(tok).as_deref() == Some("lan") => {}
            Some(_) => {
                return err(
                    StatusCode::FORBIDDEN,
                    "Wi-Fi access accepts only devices paired over Wi-Fi",
                );
            }
            // Stream tickets only authenticate the read-only SSE event stream, never other API routes.
            None if read && ticket && path == "/api/v1/stream" => {}
            None => return err(StatusCode::UNAUTHORIZED, "pair this device first"),
        }
    }
    req.extensions_mut().insert(ViaWifi);
    next.run(req).await
}

/// The API as the LAN listener serves it.
pub(crate) fn lan_router(st: &DaemonState) -> axum::Router {
    crate::http::build_http_router(st.clone())
        .layer(middleware::from_fn_with_state(st.clone(), lan_guard))
}

/// TCP stream that fails every read/write once Wi-Fi access is turned off, so
/// open SSE streams close at their next keep-alive instead of living on.
struct KillableStream {
    inner: tokio::net::TcpStream,
    kill: Arc<AtomicBool>,
}

fn killed() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::ConnectionAborted,
        "Wi-Fi access turned off",
    )
}

impl tokio::io::AsyncRead for KillableStream {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        if self.kill.load(Ordering::Acquire) {
            return std::task::Poll::Ready(Err(killed()));
        }
        std::pin::Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl tokio::io::AsyncWrite for KillableStream {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        if self.kill.load(Ordering::Acquire) {
            return std::task::Poll::Ready(Err(killed()));
        }
        std::pin::Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        if self.kill.load(Ordering::Acquire) {
            return std::task::Poll::Ready(Err(killed()));
        }
        std::pin::Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

struct KillableListener {
    inner: tokio::net::TcpListener,
    kill: Arc<AtomicBool>,
}

impl axum::serve::Listener for KillableListener {
    type Io = KillableStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            match self.inner.accept().await {
                Ok((stream, addr)) => {
                    return (
                        KillableStream {
                            inner: stream,
                            kill: self.kill.clone(),
                        },
                        addr,
                    );
                }
                // Transient accept errors (EMFILE, aborted handshakes).
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.inner.local_addr()
    }
}

pub async fn http_lan_enable(State(st): State<DaemonState>, headers: HeaderMap) -> Response {
    if let Err(r) = require_master(&st, &headers) {
        return r;
    }
    if let Some(addr) = st.remote.lan_addr() {
        return Json(json!({"enabled": true, "url": format!("http://{addr}")})).into_response();
    }
    let Some(ip) = lan_ip() else {
        return err(StatusCode::CONFLICT, "No private Wi-Fi/LAN address found");
    };
    let addr = SocketAddr::new(IpAddr::V4(ip), daemon_port(&st));
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            return err(
                StatusCode::CONFLICT,
                format!("cannot listen on {addr}: {e}"),
            );
        }
    };
    let kill = Arc::new(AtomicBool::new(false));
    let generation = st
        .remote
        .inner
        .lan_generation
        .fetch_add(1, Ordering::AcqRel)
        + 1;
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let router = lan_router(&st);
    let mut shutdown = st.shutdown.clone();
    let remote = st.remote.clone();
    let listener = KillableListener {
        inner: listener,
        kill: kill.clone(),
    };
    let task_kill = kill.clone();
    if let Ok(mut g) = st.remote.inner.lan.lock() {
        *g = Some(LanHandle {
            addr,
            generation,
            stop: stop_tx,
            kill,
        });
    }
    tokio::spawn(async move {
        let res = axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                tokio::select! {
                    _ = stop_rx => {}
                    _ = shutdown.changed() => {}
                }
            })
            .await;
        task_kill.store(true, Ordering::Release);
        if let Err(e) = res {
            tracing::warn!(error = %e, "LAN listener stopped");
        }
        // Clear only our own handle, never a newer listener's.
        if let Ok(mut g) = remote.inner.lan.lock()
            && g.as_ref().is_some_and(|h| h.generation == generation)
        {
            *g = None;
        }
    });
    tracing::warn!(%addr, "remote access: LAN listener on (plain HTTP, paired devices only)");
    Json(json!({"enabled": true, "url": format!("http://{addr}")})).into_response()
}

pub async fn http_lan_disable(State(st): State<DaemonState>, headers: HeaderMap) -> Response {
    if let Err(r) = require_master(&st, &headers) {
        return r;
    }
    let handle = st.remote.inner.lan.lock().ok().and_then(|mut g| g.take());
    if let Some(h) = handle {
        h.kill.store(true, Ordering::Release);
        let _ = h.stop.send(());
        tracing::info!(addr = %h.addr, "remote access: LAN listener off");
    }
    // Tokens that travelled in clear text stop working with the listener.
    if let Err(e) = st.remote.revoke_lan_devices() {
        return err(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    Json(json!({"enabled": false, "devices": st.remote.devices()})).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS_RUNNING: &str = include_str!("../tests/fixtures/tailscale/status_running.json");
    const STATUS_LOGGED_OUT: &str =
        include_str!("../tests/fixtures/tailscale/status_needs_login.json");
    const STATUS_NO_HTTPS: &str = include_str!("../tests/fixtures/tailscale/status_no_https.json");
    const SERVE_EMPTY: &str = include_str!("../tests/fixtures/tailscale/serve_empty.json");
    const SERVE_SHARED: &str = include_str!("../tests/fixtures/tailscale/serve_shared_443.json");
    const SERVE_OURS: &str = include_str!("../tests/fixtures/tailscale/serve_ours_4747.json");

    const SECRET: &str = "tsproxy_0123456789abcdef0123456789abcdef";

    #[test]
    fn parses_running_status() {
        let s = parse_tailscale_status(STATUS_RUNNING).unwrap();
        assert!(s.logged_in);
        assert_eq!(s.backend_state, "Running");
        assert_eq!(
            s.dns_name.as_deref(),
            Some("my-laptop.example-tailnet.ts.net")
        );
        assert_eq!(s.login_name.as_deref(), Some("owner@example.com"));
        assert!(s.magic_dns);
        assert!(s.https_enabled);
        assert_eq!(s.auth_url, None);
    }

    #[test]
    fn parses_logged_out_status() {
        let s = parse_tailscale_status(STATUS_LOGGED_OUT).unwrap();
        assert!(!s.logged_in);
        assert_eq!(s.backend_state, "NeedsLogin");
        assert_eq!(s.login_name, None);
        assert!(!s.https_enabled);
        assert_eq!(
            s.auth_url.as_deref(),
            Some("https://login.tailscale.com/a/0123abcd")
        );
    }

    #[test]
    fn detects_https_certificates_off() {
        let s = parse_tailscale_status(STATUS_NO_HTTPS).unwrap();
        assert!(s.logged_in);
        assert!(!s.https_enabled);
    }

    #[test]
    fn rejects_garbage_status() {
        assert!(parse_tailscale_status("not json").is_err());
    }

    #[test]
    fn empty_serve_plans_port_443() {
        let serve = parse_serve_status(SERVE_EMPTY).unwrap();
        assert!(serve.ports.is_empty());
        let plan = plan_serve(&serve, 4747, SECRET).unwrap();
        assert_eq!(plan.port, 443);
        assert!(!plan.root_ready && !plan.auth_ready && !plan.shared_port);
        let cmds = enable_commands(&plan, 4747, SECRET);
        assert_eq!(
            cmds[0],
            ["serve", "--bg", "--https=443", "http://127.0.0.1:4747"]
        );
        assert_eq!(
            cmds[1],
            [
                "serve",
                "--bg",
                "--https=443",
                "--set-path=/api/v1/auth/tailscale",
                "http://127.0.0.1:4747/api/v1/auth/tailscale/tsproxy_0123456789abcdef0123456789abcdef"
            ]
        );
        let owned = owned_after_enable(&plan, None);
        assert_eq!(
            owned,
            OwnedServe {
                port: 443,
                root: true,
                auth: true
            }
        );
        // Nothing mounted yet: nothing to remove.
        assert!(disable_commands(&owned, &serve, 4747).is_empty());
        let live = parse_serve_status(&format!(
            r#"{{"TCP":{{"443":{{"HTTPS":true}}}},"Web":{{"h.example.ts.net:443":{{"Handlers":{{
              "/":{{"Proxy":"http://127.0.0.1:4747"}},
              "/api/v1/auth/tailscale":{{"Proxy":"http://127.0.0.1:4747/api/v1/auth/tailscale/{SECRET}"}}}}}}}}}}"#
        ))
        .unwrap();
        assert_eq!(
            disable_commands(&owned, &live, 4747),
            vec![
                vec![
                    "serve",
                    "--https=443",
                    "--set-path=/api/v1/auth/tailscale",
                    "off"
                ],
                vec!["serve", "--https=443", "--set-path=/", "off"],
            ]
        );
        // Someone re-pointed "/" by hand: we leave it.
        let replaced = parse_serve_status(
            r#"{"TCP":{"443":{"HTTPS":true}},"Web":{"h.example.ts.net:443":{"Handlers":{
              "/":{"Proxy":"http://127.0.0.1:3000"}}}}}"#,
        )
        .unwrap();
        assert!(disable_commands(&owned, &replaced, 4747).is_empty());
    }

    #[test]
    fn tcp_forward_and_foreign_auth_mount_are_left_alone() {
        // 443 is a raw TCP forward: not an HTTPS serve port we can share.
        let raw = r#"{"TCP":{"443":{"TCPForward":"127.0.0.1:2222"}}}"#;
        let plan = plan_serve(&parse_serve_status(raw).unwrap(), 4747, SECRET).unwrap();
        assert_eq!(plan.port, 4747);
        // 443 has another app's identity mount but no root: we add only "/".
        let raw = r#"{"TCP":{"443":{"HTTPS":true}},
          "Web":{"h.example.ts.net:443":{"Handlers":{"/api/v1/auth/tailscale":{"Proxy":"http://127.0.0.1:9000/login"}}}}}"#;
        let plan = plan_serve(&parse_serve_status(raw).unwrap(), 4747, SECRET).unwrap();
        assert_eq!(plan.port, 443);
        assert!(plan.auth_foreign && !plan.auth_ready);
        let cmds = enable_commands(&plan, 4747, SECRET);
        assert_eq!(
            cmds,
            vec![vec![
                "serve",
                "--bg",
                "--https=443",
                "http://127.0.0.1:4747"
            ]]
        );
        let owned = owned_after_enable(&plan, None);
        assert!(
            owned.root && !owned.auth,
            "never remove the other app's mount"
        );
    }

    #[test]
    fn foreign_443_falls_back_to_daemon_port_and_flags_funnel() {
        let serve = parse_serve_status(SERVE_SHARED).unwrap();
        let p443 = serve.ports.iter().find(|p| p.port == 443).unwrap();
        assert!(p443.funnel);
        assert_eq!(p443.handlers[0].target, "http://127.0.0.1:3000");
        let plan = plan_serve(&serve, 4747, SECRET).unwrap();
        assert_eq!(plan.port, 4747);
        assert!(!plan.funnel);
    }

    #[test]
    fn existing_mount_is_reused_and_disabled_narrowly() {
        let serve = parse_serve_status(SERVE_OURS).unwrap();
        let plan = plan_serve(&serve, 4747, SECRET).unwrap();
        assert_eq!(plan.port, 4747);
        assert!(plan.root_ready);
        assert!(plan.auth_ready);
        assert!(plan.shared_port, "the /docs handler is not ours");
        assert!(enable_commands(&plan, 4747, SECRET).is_empty());
        // Set up by hand: nothing is ours, so "disable" removes nothing.
        let owned = owned_after_enable(&plan, None);
        assert!(!owned.root && !owned.auth);
        assert!(disable_commands(&owned, &serve, 4747).is_empty());
        // Our own mount with an older secret is re-pointed, and then ours.
        let other = plan_serve(&serve, 4747, "tsproxy_ffffffffffffffffffffffffffffffff").unwrap();
        assert!(!other.auth_ready && !other.auth_foreign);
        assert_eq!(enable_commands(&other, 4747, SECRET).len(), 1);
        assert!(owned_after_enable(&other, None).auth);
    }

    #[test]
    fn no_free_port_when_both_taken() {
        let raw = r#"{"TCP":{"443":{"HTTPS":true},"4747":{"HTTPS":true}},
          "Web":{"h.example.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:3000"}}},
                 "h.example.ts.net:4747":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:9000"}}}}}"#;
        let serve = parse_serve_status(raw).unwrap();
        assert_eq!(plan_serve(&serve, 4747, SECRET), Err(PlanError::NoFreePort));
    }

    #[test]
    fn consent_url_is_extracted() {
        let out =
            "To enable HTTPS, visit:\n\n    https://login.tailscale.com/f/serve?node=abc123\n";
        assert_eq!(
            extract_consent_url(out).as_deref(),
            Some("https://login.tailscale.com/f/serve?node=abc123")
        );
        assert_eq!(extract_consent_url("all good"), None);
    }

    #[test]
    fn public_url_omits_default_port() {
        assert_eq!(public_url("a.b.ts.net", 443), "https://a.b.ts.net");
        assert_eq!(public_url("a.b.ts.net", 4747), "https://a.b.ts.net:4747");
    }

    #[test]
    fn pairing_code_is_single_use_and_device_token_verifies() {
        let ra = RemoteAccess::in_memory();
        let code = ra.issue_pair_code("lan").unwrap();
        let token = ra.redeem_pair_code(&code, "My phone").unwrap();
        assert!(token.starts_with(DEVICE_TOKEN_PREFIX));
        assert!(ra.verify_device(&token));
        assert!(!ra.verify_device("pdev_wrong"));
        assert!(ra.redeem_pair_code(&code, "again").is_err());
        let devices = ra.devices();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].label, "My phone");
        assert!(ra.revoke_device(&devices[0].id).unwrap());
        assert!(!ra.verify_device(&token));
    }

    #[test]
    fn junk_codes_cannot_block_real_pairing() {
        let ra = RemoteAccess::in_memory();
        for _ in 0..50 {
            assert_eq!(
                ra.redeem_pair_code("nope", ""),
                Err("pairing code invalid or expired")
            );
        }
        let code = ra.issue_pair_code("lan").unwrap();
        assert!(ra.redeem_pair_code(&code, "").is_ok());
    }

    #[test]
    fn lan_devices_are_short_lived_and_dropped_with_the_listener() {
        let ra = RemoteAccess::in_memory();
        let lan = ra
            .redeem_pair_code(&ra.issue_pair_code("lan").unwrap(), "")
            .unwrap();
        let ts = ra
            .redeem_pair_code(&ra.issue_pair_code("tailscale").unwrap(), "")
            .unwrap();
        assert_eq!(ra.device_via(&lan).as_deref(), Some("lan"));
        assert_eq!(ra.device_via(&ts).as_deref(), Some("tailscale"));
        let d = ra.devices();
        let lan_d = d.iter().find(|x| x.via == "lan").unwrap();
        assert!(lan_d.expires_at - lan_d.created_at <= LAN_DEVICE_TTL_SECS);
        assert_eq!(ra.revoke_lan_devices().unwrap(), 1);
        assert!(!ra.verify_device(&lan));
        assert!(ra.verify_device(&ts));
    }

    #[test]
    fn devices_persist_hashed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("remote-access.json");
        let ra = RemoteAccess::load(path.clone());
        let code = ra.issue_pair_code("tailscale").unwrap();
        let token = ra.redeem_pair_code(&code, "Tablet").unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains(&token), "token must not be stored in clear");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let again = RemoteAccess::load(path);
        assert!(again.verify_device(&token));
    }

    #[test]
    fn lan_rules() {
        assert!(is_private_lan(Ipv4Addr::new(192, 168, 1, 20)));
        assert!(is_private_lan(Ipv4Addr::new(10, 0, 0, 5)));
        assert!(is_private_lan(Ipv4Addr::new(172, 20, 0, 5)));
        assert!(!is_private_lan(Ipv4Addr::new(172, 32, 0, 5)));
        assert!(!is_private_lan(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(!is_private_lan(Ipv4Addr::new(8, 8, 8, 8)));
        assert!(lan_blocked_path("/api/v1/remote/status"));
        assert!(lan_blocked_path("/api/v1/accounts"));
        assert!(lan_blocked_path("/api/v1/accounts/x/login"));
        assert!(lan_blocked_path("/api/v1/auth/tailscale/x"));
        assert!(lan_blocked_path("/api/v1/pty/spawn"));
        assert!(lan_blocked_path("/api/v1/tasks/abc/pty"));
        assert!(lan_blocked_path("/API/V1/PC/screenshot"));
        assert!(lan_blocked_path("/api/v1/tasks/code"));
        assert!(lan_blocked_path("/api/v1/sessions/external/send"));
        assert!(lan_blocked_path("/api/v1/sessions/external"));
        assert!(lan_blocked_path("/api/v1/swarms"));
        assert!(lan_blocked_path("/api/v1/swarms/swm_1/resume"));
        assert!(lan_blocked_path("/api/v1/projects/proj_a/swarms"));
        assert!(lan_blocked_path("/API/V1/Projects/proj_a/Swarms/"));
        assert!(lan_blocked_path("/health"));
        assert!(!lan_blocked_path("/api/v1/threads"));
        assert!(!lan_blocked_path("/api/v1/tasks/abc/events"));
        assert!(lan_read_only_path("/api/v1/triggers"));
        assert!(lan_read_only_path("/API/v1/Bots/x/run"));
        assert!(lan_read_only_path("/api/v1/threads/abc/grants/"));
        assert!(!lan_read_only_path("/api/v1/threads/abc/message"));
        assert!(!lan_read_only_path("/api/v1/approvals/abc"));
    }

    #[test]
    fn qr_renders_svg() {
        let svg = qr_svg("https://my-laptop.example-tailnet.ts.net/#pair=abc").unwrap();
        assert!(svg.starts_with("<?xml") || svg.starts_with("<svg"));
        assert!(svg.contains("</svg>"));
    }

    #[test]
    fn parse_tailscale_whois_validates_user_addresses_and_rejects_tags() {
        let valid = r#"{
            "Node": {
                "Addresses": ["100.91.100.83/32", "fd7a:115c:a1e0::9e4f:6454/128"]
            },
            "UserProfile": {
                "LoginName": "owner@example.com"
            }
        }"#;
        let peer = parse_tailscale_whois(valid).unwrap();
        assert_eq!(peer.login_name, "owner@example.com");
        assert!(peer.addresses.contains(&"100.91.100.83".parse().unwrap()));

        let tagged = r#"{
            "Node": {
                "Tags": ["tag:server"],
                "Addresses": ["100.91.100.83/32"]
            },
            "UserProfile": {
                "LoginName": "tagged-devices"
            }
        }"#;
        assert!(parse_tailscale_whois(tagged).is_err());

        let malformed_tags = r#"{
            "Node": {
                "Tags": "tag:bot",
                "Addresses": ["100.91.100.83/32"]
            },
            "UserProfile": {
                "LoginName": "owner@example.com"
            }
        }"#;
        assert!(parse_tailscale_whois(malformed_tags).is_err());

        let missing_login = r#"{"Node": {"Addresses": ["100.91.100.83/32"]}, "UserProfile": {}}"#;
        assert!(parse_tailscale_whois(missing_login).is_err());

        let missing_addrs = r#"{"Node": {}, "UserProfile": {"LoginName": "owner@example.com"}}"#;
        assert!(parse_tailscale_whois(missing_addrs).is_err());

        let non_host_cidr = r#"{"Node": {"Addresses": ["0.0.0.0/0"]}, "UserProfile": {"LoginName": "owner@example.com"}}"#;
        assert!(parse_tailscale_whois(non_host_cidr).is_err());

        assert!(parse_tailscale_whois("not json").is_err());
    }
}
