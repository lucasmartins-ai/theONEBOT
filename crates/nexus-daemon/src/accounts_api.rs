//! Master-only account management endpoints (CLI subscriptions, OS keyring API keys,
//! local model endpoints, click-only browser OAuth login, and Claude profile workspace sync).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::OpenOptions;
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::header::CACHE_CONTROL;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use nexus_harness::CliKind;
use nexus_protocol::os;
use nexus_protocol::{
    Accounts, Config, ConfigError, KeyRef, Provider, ProviderKind, Routing, SlotSpec, validate,
};
use nexus_security::Secret;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{mpsc, oneshot};

use crate::onboarding::{
    LoginState, build_cli_env, default_binary_for_driver, format_login_cmd, probe_cli_slot,
    reopen_slot_if_ready, resolve_slot_binary, supports_browser_login,
};
use crate::remote::require_master;
use crate::state::{DaemonState, now_secs};

static CONFIG_WRITE_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
static SYNC_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static LOGIN_SEQ: AtomicU64 = AtomicU64::new(1);
static LOGIN_SESSIONS: OnceLock<Mutex<HashMap<String, LoginSessionRecord>>> = OnceLock::new();

const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);
const LOGIN_PREWAIT: Duration = Duration::from_millis(2500);
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);
const LOCAL_DISCOVER_TIMEOUT: Duration = Duration::from_millis(1500);
const STRIPPED_API_KEY_ENVS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "XAI_API_KEY",
    "GROK_CODE_XAI_API_KEY",
];

fn write_lock() -> &'static tokio::sync::Mutex<()> {
    CONFIG_WRITE_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn sync_lock() -> &'static Mutex<()> {
    SYNC_LOCK.get_or_init(|| Mutex::new(()))
}

#[derive(Debug)]
struct LoginSessionRecord {
    generation: u64,
    status: &'static str,
    auth_url: Option<String>,
    device_code: Option<String>,
    error: Option<String>,
    cancel_tx: Option<oneshot::Sender<()>>,
}

fn login_sessions() -> &'static Mutex<HashMap<String, LoginSessionRecord>> {
    LOGIN_SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn no_store_json(status: StatusCode, body: Value) -> Response {
    (status, [(CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

fn err_resp(status: StatusCode, msg: impl Into<String>) -> Response {
    no_store_json(status, json!({ "error": msg.into() }))
}

#[derive(Debug, Serialize)]
pub struct AccountSummary {
    pub id: String,
    pub kind: ProviderKind,
    pub driver: Option<String>,
    pub provider: Option<Provider>,
    pub model: String,
    pub model_family: String,
    pub binary: Option<String>,
    pub profile_dir: Option<String>,
    pub base_url: Option<String>,
    pub key_ref: Option<String>,
    pub secret_configured: Option<bool>,
    pub quota_pool: String,
    pub weight: u32,
    pub max_concurrency: Option<u32>,
    pub daily_cap_usd: Option<f64>,
    pub window_5h_call_cap: Option<u64>,
    pub daily_call_cap: Option<u64>,
    pub roles: Vec<String>,
    pub removable: bool,
    pub login_cmd: Option<String>,
    pub supports_browser_login: bool,
    pub supports_project_sync: bool,
    pub trusted_workspaces: Option<usize>,
    pub linked_memories: Option<usize>,
    pub login_session: Option<LoginSessionView>,
    pub circuit_state: nexus_protocol::CircuitState,
    pub failure_streak: u32,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoginSessionView {
    pub status: &'static str,
    pub auth_url: Option<String>,
    pub device_code: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateAccountRequest {
    pub id: Option<String>,
    pub kind: ProviderKind,
    pub driver: Option<String>,
    pub binary: Option<String>,
    /// `"default"` | `"isolated"`
    pub profile_mode: Option<String>,
    pub profile_slug: Option<String>,
    pub profile_dir: Option<String>,
    pub share_from_default: Option<bool>,
    pub provider: Option<Provider>,
    pub model_family: Option<String>,
    pub model: Option<String>,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub quota_pool: Option<String>,
    pub weight: Option<u32>,
    pub max_concurrency: Option<u32>,
    pub daily_cap_usd: Option<f64>,
    pub window_5h_call_cap: Option<u64>,
    pub daily_call_cap: Option<u64>,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub make_primary: bool,
}

#[derive(Debug, Default, Deserialize)]
pub struct LoginAccountRequest {
    pub email: Option<String>,
    pub device_auth: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
pub struct SyncProjectsRequest {
    #[serde(default)]
    pub filter_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncProjectsSummary {
    pub trusted_workspaces: usize,
    pub linked_memories: usize,
    pub history_seeded: bool,
}

fn home_dir_path() -> Result<PathBuf, (StatusCode, String)> {
    os::home_var_os()
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "HOME directory is not set".to_owned(),
            )
        })
}

fn sanitize_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in raw.trim().chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            last_dash = false;
        } else if (lower == '-' || lower == '_' || lower.is_whitespace())
            && !last_dash
            && !out.is_empty()
        {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') || out.ends_with('_') {
        out.pop();
    }
    out
}

fn validate_slot_id(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if !(2..=64).contains(&s.len()) {
        return Err("account id must be between 2 and 64 characters".to_owned());
    }
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return Err("account id is empty".to_owned());
    };
    if !first.is_ascii_lowercase() && !first.is_ascii_digit() {
        return Err("account id must start with a lowercase letter or digit".to_owned());
    }
    if !chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
        return Err("account id may contain only [a-z0-9_-]".to_owned());
    }
    Ok(s.to_owned())
}

fn driver_prefix(driver: &str) -> &'static str {
    match driver {
        "claude-code" => "claude",
        "codex-cli" => "codex",
        "antigravity-cli" => "antigravity",
        "grok-build" => "grok",
        "gemini-cli" => "gemini",
        "hermes" => "hermes",
        _ => "cli",
    }
}

fn driver_default_family(driver: &str) -> &'static str {
    match driver {
        "claude-code" => "claude",
        "codex-cli" => "openai",
        "grok-build" => "xai",
        "antigravity-cli" | "gemini-cli" | "hermes" => "gemini",
        _ => "custom",
    }
}

fn provider_default_family(provider: Provider, base_url: Option<&str>) -> &'static str {
    match provider {
        Provider::Anthropic => "claude",
        Provider::Gemini => "gemini",
        Provider::OpenAiCompat => {
            let lower = base_url.unwrap_or_default().to_ascii_lowercase();
            if lower.contains("deepseek") {
                "deepseek"
            } else if lower.contains("groq") {
                "groq"
            } else if lower.contains("x.ai") {
                "xai"
            } else if lower.contains("127.0.0.1") || lower.contains("localhost") {
                "local"
            } else {
                "openai"
            }
        }
    }
}

fn provider_default_base_url(provider: Provider) -> Option<&'static str> {
    match provider {
        Provider::Anthropic => Some("https://api.anthropic.com"),
        Provider::Gemini => Some("https://generativelanguage.googleapis.com"),
        Provider::OpenAiCompat => Some("https://api.openai.com/v1"),
    }
}

fn generate_unique_slot_id(accounts: &Accounts, base_seed: &str) -> String {
    let base = {
        let s = sanitize_slug(base_seed);
        if s.len() >= 2 {
            s
        } else {
            "account".to_owned()
        }
    };
    if !accounts.slots.contains_key(&base) {
        return base;
    }
    for n in 2..1000 {
        let candidate = format!("{base}-{n}");
        if !accounts.slots.contains_key(&candidate) {
            return candidate;
        }
    }
    format!("{base}-{}", now_secs())
}

fn expand_tilde_with_home(home: &Path, raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

fn validate_no_parent_traversal(path: &Path) -> Result<(), String> {
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("profile_dir must not contain `..` path components".to_owned());
    }
    Ok(())
}

fn reject_symlink(path: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!("refusing symlink at `{}`", path.display()));
            }
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("stat `{}` failed: {e}", path.display())),
    }
}

fn reject_ancestors_under(anchor: &Path, target: &Path) -> Result<(), String> {
    let Ok(rel) = target.strip_prefix(anchor) else {
        return Ok(());
    };
    let mut cur = anchor.to_path_buf();
    for comp in rel.components() {
        cur.push(comp);
        reject_symlink(&cur)?;
    }
    Ok(())
}

fn ensure_dir_0700_under(anchor: Option<&Path>, dir: &Path) -> Result<(), String> {
    if let Some(base) = anchor {
        reject_symlink(base)?;
        reject_ancestors_under(base, dir)?;
    }
    let existed = reject_symlink(dir)?;
    if !existed {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("create directory `{}`: {e}", dir.display()))?;
    }
    if reject_symlink(dir)? && !dir.is_dir() {
        return Err(format!("`{}` exists and is not a directory", dir.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("chmod 0700 `{}`: {e}", dir.display()))?;
    }
    Ok(())
}

fn ensure_dir_0700(dir: &Path) -> Result<(), String> {
    ensure_dir_0700_under(None, dir)
}

fn create_file_exclusive_0600(target: &Path, bytes: &[u8]) -> Result<bool, String> {
    if let Some(parent) = target.parent() {
        ensure_dir_0700(parent)?;
    }
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let open_res = {
        #[cfg(windows)]
        {
            os::open_nofollow(&mut opts, target)
        }
        #[cfg(not(windows))]
        {
            opts.open(target)
        }
    };
    match open_res {
        Ok(mut f) => {
            f.write_all(bytes)
                .and_then(|()| f.sync_all())
                .map_err(|e| format!("write `{}`: {e}", target.display()))?;
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(format!("create `{}`: {e}", target.display())),
    }
}

fn write_bytes_atomic_0600(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = target
        .parent()
        .ok_or_else(|| format!("missing parent dir for `{}`", target.display()))?;
    ensure_dir_0700(parent)?;
    reject_symlink(target)?;

    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config");
    let seq = LOGIN_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{name}.tmp.{}.{seq}", std::process::id()));

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let write_res = (|| -> std::io::Result<()> {
        #[cfg(windows)]
        let mut f = os::open_nofollow(&mut opts, &tmp)?;
        #[cfg(not(windows))]
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("write `{}`: {e}", target.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    if let Err(e) = std::fs::rename(&tmp, target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("rename `{}`: {e}", target.display()));
    }
    Ok(())
}

pub fn validate_slot_url(raw: &str, require_loopback: bool) -> Result<String, String> {
    let u = raw.trim();
    if u.is_empty() {
        return Err("base_url is required".to_owned());
    }
    if u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("base_url must not contain whitespace or control characters".to_owned());
    }
    let rest = u
        .strip_prefix("http://")
        .or_else(|| u.strip_prefix("https://"))
        .ok_or_else(|| "base_url must start with http:// or https://".to_owned())?;
    let authority = rest.split('/').next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err("base_url has an empty host or disallowed credentials".to_owned());
    }

    let (host, port) = if let Some(after_open) = authority.strip_prefix('[') {
        let Some((ipv6_host, tail)) = after_open.split_once(']') else {
            return Err("invalid IPv6 host in base_url".to_owned());
        };
        if !tail.is_empty() && !tail.starts_with(':') {
            return Err("invalid port syntax after IPv6 host".to_owned());
        }
        let port = tail
            .strip_prefix(':')
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(80);
        (ipv6_host, port)
    } else if let Some((h, p)) = authority.split_once(':') {
        let port = p
            .parse::<u16>()
            .map_err(|_| "invalid port in base_url".to_owned())?;
        (h, port)
    } else {
        (authority, 80)
    };
    if host.is_empty() {
        return Err("base_url is missing a host".to_owned());
    }

    let lower_host = host.to_ascii_lowercase();
    if lower_host == "metadata.google.internal" || lower_host == "0.0.0.0" {
        return Err(format!("disallowed metadata/unspecified host `{host}`"));
    }
    if lower_host.starts_with("0x")
        || lower_host.chars().all(|c| c.is_ascii_digit())
        || (lower_host.split('.').count() <= 4
            && lower_host.split('.').all(|seg| {
                seg.starts_with("0x")
                    || (seg.len() > 1
                        && seg.starts_with('0')
                        && seg.chars().all(|c| c.is_ascii_digit()))
            }))
    {
        return Err(format!("non-standard numeric host `{host}` is not allowed"));
    }

    if let Ok(ip) = lower_host.parse::<IpAddr>() {
        check_ip_target(ip, require_loopback)?;
    } else {
        if require_loopback && lower_host != "localhost" {
            return Err(
                "local model base_url must point to localhost, 127.0.0.1 or [::1]".to_owned(),
            );
        }
        use std::net::ToSocketAddrs;
        if let Ok(addrs) = (lower_host.as_str(), port).to_socket_addrs() {
            for sa in addrs {
                check_ip_target(sa.ip(), require_loopback)?;
            }
        }
    }

    Ok(u.trim_end_matches('/').to_owned())
}

fn check_ip_target(ip: IpAddr, require_loopback: bool) -> Result<(), String> {
    match ip {
        IpAddr::V4(v4) => {
            if is_blocked_v4(v4) {
                return Err(format!("disallowed host IP `{v4}`"));
            }
            if require_loopback && !v4.is_loopback() {
                return Err(
                    "local model base_url must use a loopback address (127.0.0.1 or localhost)"
                        .to_owned(),
                );
            }
        }
        IpAddr::V6(v6) => {
            if is_blocked_v6(v6) {
                return Err(format!("disallowed host IPv6 `{v6}`"));
            }
            if require_loopback && !v6.is_loopback() {
                return Err(
                    "local model base_url must use a loopback address ([::1], 127.0.0.1 or localhost)"
                        .to_owned(),
                );
            }
        }
    }
    Ok(())
}

fn is_blocked_v4(v4: Ipv4Addr) -> bool {
    v4.is_unspecified() || v4.is_link_local()
}

fn is_blocked_v6(v6: Ipv6Addr) -> bool {
    v6.is_unspecified() || (v6.segments()[0] & 0xffc0) == 0xfe80
}

fn claude_project_slug(path_str: &str) -> String {
    path_str
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

fn is_syncable_workspace_path(home: &Path, p_str: &str) -> bool {
    if p_str.is_empty()
        || p_str.contains("--claude-worktrees-")
        || p_str.contains("/.claude-worktrees/")
        || p_str.contains("\\.claude-worktrees\\")
    {
        return false;
    }
    let p = Path::new(p_str);
    // Allow temp-rooted test homes (e.g. Linux `/tmp/.tmp...`), while still
    // skipping ad-hoc scratch workspaces outside the user's home directory.
    let under_home = p.starts_with(home);
    if !under_home && (p_str.starts_with("/tmp") || p_str.starts_with("/private/tmp")) {
        return false;
    }
    if !p.is_dir() {
        return false;
    }
    let rel = p.strip_prefix(home).unwrap_or(p);
    !rel.components()
        .any(|c| c.as_os_str().to_str().is_some_and(|s| s.starts_with('.')))
}

struct TrustedWorkspaceMeta {
    path: String,
    external_includes_approved: bool,
    external_includes_warned: bool,
}

fn sync_claude_profile_from_default(
    home: &Path,
    profile_dir: &Path,
    filter_paths: &[String],
) -> Result<SyncProjectsSummary, (StatusCode, String)> {
    let _sync_guard = sync_lock().lock().unwrap_or_else(|p| p.into_inner());
    let default_claude = home.join(".claude");
    if os::canonicalize(profile_dir).ok() == os::canonicalize(&default_claude).ok()
        && profile_dir == default_claude
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "cannot sync primary ~/.claude profile into itself".to_owned(),
        ));
    }
    ensure_dir_0700_under(Some(home), profile_dir).map_err(|e| (StatusCode::BAD_REQUEST, e))?;

    let dev_claude_json = home.join(".claude.json");
    let mut trusted_entries: Vec<TrustedWorkspaceMeta> = Vec::new();
    if dev_claude_json.is_file() {
        let raw = std::fs::read_to_string(&dev_claude_json).map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("read {}: {e}", dev_claude_json.display()),
            )
        })?;
        let parsed: Value = serde_json::from_str(&raw).map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("parse {}: {e}", dev_claude_json.display()),
            )
        })?;
        let filter_set: Option<BTreeSet<PathBuf>> = if filter_paths.is_empty() {
            None
        } else {
            Some(
                filter_paths
                    .iter()
                    .filter_map(|p| os::canonicalize(Path::new(p)).ok())
                    .collect(),
            )
        };
        if let Some(projs) = parsed.get("projects").and_then(Value::as_object) {
            for (path_key, meta) in projs {
                if meta.get("hasTrustDialogAccepted").and_then(Value::as_bool) != Some(true) {
                    continue;
                }
                if !is_syncable_workspace_path(home, path_key) {
                    continue;
                }
                if let Some(ref allow) = filter_set {
                    let Ok(canon) = os::canonicalize(Path::new(path_key)) else {
                        continue;
                    };
                    if !allow.contains(&canon) {
                        continue;
                    }
                }
                trusted_entries.push(TrustedWorkspaceMeta {
                    path: path_key.clone(),
                    external_includes_approved: meta
                        .get("hasClaudeMdExternalIncludesApproved")
                        .and_then(Value::as_bool)
                        == Some(true),
                    external_includes_warned: meta
                        .get("hasClaudeMdExternalIncludesWarningShown")
                        .and_then(Value::as_bool)
                        == Some(true),
                });
            }
        }
    }

    let dev_projects = default_claude.join("projects");
    let pm_projects = profile_dir.join("projects");
    ensure_dir_0700_under(Some(profile_dir), &pm_projects)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;

    let mut linked_memories = 0usize;
    let mut seen_slugs = BTreeSet::new();
    for tw in &trusted_entries {
        let slug = claude_project_slug(&tw.path);
        if !seen_slugs.insert(slug.clone()) {
            continue;
        }
        let dev_proj = dev_projects.join(&slug);
        let dev_mem = dev_proj.join("memory");
        if matches!(std::fs::symlink_metadata(&dev_proj), Ok(m) if m.file_type().is_symlink()) {
            continue;
        }
        if !matches!(
            std::fs::symlink_metadata(&dev_mem),
            Ok(m) if !m.file_type().is_symlink() && m.is_dir()
        ) {
            continue;
        }
        let target_proj = pm_projects.join(&slug);
        ensure_dir_0700_under(Some(&pm_projects), &target_proj)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        let target_mem = target_proj.join("memory");
        if link_memory_dir(&dev_mem, &target_mem) {
            linked_memories += 1;
        }
    }

    let mut history_seeded = false;
    let dev_history = default_claude.join("history.jsonl");
    let pm_history = profile_dir.join("history.jsonl");
    if matches!(
        std::fs::symlink_metadata(&dev_history),
        Ok(m) if !m.file_type().is_symlink() && m.is_file()
    ) && matches!(reject_symlink(&pm_history), Ok(false))
    {
        let bytes = std::fs::read(&dev_history).map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("read {}: {e}", dev_history.display()),
            )
        })?;
        history_seeded = create_file_exclusive_0600(&pm_history, &bytes)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    }

    let pm_claude_json = profile_dir.join(".claude.json");
    let mut pm_root: Value = match reject_symlink(&pm_claude_json) {
        Ok(true) => {
            let s = std::fs::read_to_string(&pm_claude_json).map_err(|e| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("read {}: {e}", pm_claude_json.display()),
                )
            })?;
            serde_json::from_str(&s).map_err(|e| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("parse {}: {e}", pm_claude_json.display()),
                )
            })?
        }
        Ok(false) => json!({ "projects": {} }),
        Err(e) => return Err((StatusCode::BAD_REQUEST, e)),
    };
    let Some(root_obj) = pm_root.as_object_mut() else {
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            "target .claude.json root is not a JSON object".to_owned(),
        ));
    };
    if !root_obj.get("projects").is_some_and(Value::is_object) {
        root_obj.insert("projects".to_owned(), json!({}));
    }
    let projects_obj = root_obj
        .get_mut("projects")
        .and_then(Value::as_object_mut)
        .expect("projects object created above");

    for tw in &trusted_entries {
        let entry = projects_obj
            .entry(tw.path.clone())
            .or_insert_with(|| json!({ "allowedTools": [] }));
        if let Some(obj) = entry.as_object_mut() {
            obj.insert("hasTrustDialogAccepted".to_owned(), Value::Bool(true));
            if tw.external_includes_approved {
                obj.insert(
                    "hasClaudeMdExternalIncludesApproved".to_owned(),
                    Value::Bool(true),
                );
            }
            if tw.external_includes_warned {
                obj.insert(
                    "hasClaudeMdExternalIncludesWarningShown".to_owned(),
                    Value::Bool(true),
                );
            }
        }
    }

    let serialized = serde_json::to_vec_pretty(&pm_root).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("serialize .claude.json: {e}"),
        )
    })?;
    write_bytes_atomic_0600(&pm_claude_json, &serialized)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;

    Ok(SyncProjectsSummary {
        trusted_workspaces: trusted_entries.len(),
        linked_memories,
        history_seeded,
    })
}

#[cfg(any(not(unix), test))]
const MAX_COPY_MEMORY_DEPTH: usize = 8;
#[cfg(any(not(unix), test))]
const MAX_COPY_MEMORY_FILES: usize = 512;
#[cfg(any(not(unix), test))]
const MAX_COPY_MEMORY_FILE_BYTES: u64 = 16 * 1024 * 1024;

#[cfg(any(not(unix), test))]
fn copy_memory_tree(src: &Path, dst: &Path, depth: usize, copied: &mut usize) -> bool {
    if depth > MAX_COPY_MEMORY_DEPTH {
        return false;
    }
    if !matches!(reject_symlink(src), Ok(true)) || reject_symlink(dst).is_err() {
        return false;
    }
    if std::fs::create_dir_all(dst).is_err() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(src) else {
        return false;
    };
    for entry in entries.flatten() {
        let src_path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&src_path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let dst_path = dst.join(entry.file_name());
        if meta.is_dir() {
            if !copy_memory_tree(&src_path, &dst_path, depth + 1, copied) {
                return false;
            }
        } else if meta.is_file() {
            if meta.len() > MAX_COPY_MEMORY_FILE_BYTES || *copied >= MAX_COPY_MEMORY_FILES {
                continue;
            }
            if reject_symlink(&dst_path).is_err() {
                continue;
            }
            if std::fs::copy(&src_path, &dst_path).is_ok() {
                *copied += 1;
            }
        }
    }
    true
}

#[cfg(any(not(unix), test))]
fn copy_memory_dir(src_mem: &Path, dst_mem: &Path) -> bool {
    let mut copied = 0usize;
    copy_memory_tree(src_mem, dst_mem, 0, &mut copied)
}

#[cfg(unix)]
fn link_memory_dir(src_mem: &Path, dst_mem: &Path) -> bool {
    match std::fs::symlink_metadata(dst_mem) {
        Ok(meta) if meta.file_type().is_symlink() => {
            if std::fs::read_link(dst_mem).ok().as_deref() == Some(src_mem) {
                return true;
            }
            if std::fs::remove_file(dst_mem).is_err() {
                return false;
            }
            std::os::unix::fs::symlink(src_mem, dst_mem).is_ok()
        }
        Ok(_) => false,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::os::unix::fs::symlink(src_mem, dst_mem).is_ok()
        }
        Err(_) => false,
    }
}

#[cfg(not(unix))]
fn link_memory_dir(src_mem: &Path, dst_mem: &Path) -> bool {
    copy_memory_dir(src_mem, dst_mem)
}

fn inspect_claude_profile_counts(home: &Path, profile_dir: &str) -> (Option<usize>, Option<usize>) {
    let dir = expand_tilde_with_home(home, profile_dir);
    if !dir.is_dir() {
        return (Some(0), Some(0));
    }
    let trusted = std::fs::read_to_string(dir.join(".claude.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| {
            v.get("projects").and_then(Value::as_object).map(|m| {
                m.values()
                    .filter(|entry| {
                        entry.get("hasTrustDialogAccepted").and_then(Value::as_bool) == Some(true)
                    })
                    .count()
            })
        })
        .unwrap_or(0);
    let memories = std::fs::read_dir(dir.join("projects"))
        .ok()
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter(|e| e.path().join("memory").exists())
                .count()
        })
        .unwrap_or(0);
    (Some(trusted), Some(memories))
}

fn build_no_proxy_client(timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|e| format!("http client build failed: {e}"))
}

struct FileSnapshot {
    path: PathBuf,
    prev_bytes: Option<Vec<u8>>,
}

impl FileSnapshot {
    fn capture(path: PathBuf) -> Result<Self, String> {
        let prev_bytes = if reject_symlink(&path)? {
            Some(std::fs::read(&path).map_err(|e| format!("read `{}`: {e}", path.display()))?)
        } else {
            None
        };
        Ok(Self { path, prev_bytes })
    }

    fn restore(&self) {
        match &self.prev_bytes {
            Some(bytes) => {
                let _ = write_bytes_atomic_0600(&self.path, bytes);
            }
            None => {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }
}

pub async fn http_list_accounts(State(st): State<DaemonState>, headers: HeaderMap) -> Response {
    if let Err(r) = require_master(&st, &headers) {
        return r;
    }
    let cfg = st.router.config();
    let health = st.ledger.all_slot_health().await.unwrap_or_default();
    let health_map: HashMap<&str, &nexus_ledger::SlotHealth> =
        health.iter().map(|h| (h.slot_id.as_str(), h)).collect();

    let key_refs: Vec<(String, KeyRef)> = cfg
        .accounts
        .slots
        .iter()
        .filter_map(|(id, spec)| spec.key_ref.clone().map(|kr| (id.clone(), kr)))
        .collect();
    let secrets_store = st.router.secrets().clone();
    let secret_status: HashMap<String, bool> = if key_refs.is_empty() {
        HashMap::new()
    } else {
        tokio::task::spawn_blocking(move || {
            key_refs
                .into_iter()
                .map(|(id, kr)| (id, secrets_store.get(&kr).is_ok()))
                .collect()
        })
        .await
        .unwrap_or_default()
    };

    let login_map: HashMap<String, LoginSessionView> = login_sessions()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .map(|(k, rec)| {
            (
                k.clone(),
                LoginSessionView {
                    status: rec.status,
                    auth_url: rec.auth_url.clone(),
                    device_code: rec.device_code.clone(),
                    error: rec.error.clone(),
                },
            )
        })
        .collect();

    let home = os::home_var_os().map(PathBuf::from);
    let total_slots = cfg.accounts.slots.len();
    let mut accounts = Vec::with_capacity(total_slots);

    for (id, spec) in &cfg.accounts.slots {
        let mut roles: Vec<String> = cfg
            .routing
            .roles
            .iter()
            .filter(|&(_, rs)| rs.chain.iter().any(|s| s == id))
            .map(|(role, _)| role.clone())
            .collect();
        roles.sort();

        let sole_in_any_role = cfg
            .routing
            .roles
            .values()
            .any(|rs| rs.chain.len() == 1 && rs.chain[0] == *id);

        let h = health_map.get(id.as_str()).copied();
        let login_cmd = (spec.kind == ProviderKind::CliSub)
            .then(|| {
                spec.driver
                    .as_deref()
                    .map(|drv| format_login_cmd(drv, spec.profile_dir.as_deref()))
            })
            .flatten();
        let browser_login = spec.kind == ProviderKind::CliSub
            && spec.driver.as_deref().is_some_and(supports_browser_login);
        let is_isolated_claude = spec.kind == ProviderKind::CliSub
            && spec.driver.as_deref() == Some("claude-code")
            && spec
                .profile_dir
                .as_deref()
                .is_some_and(|d| !d.trim().is_empty());
        let (trusted_workspaces, linked_memories) =
            match (is_isolated_claude, &home, &spec.profile_dir) {
                (true, Some(h_dir), Some(p_dir)) => inspect_claude_profile_counts(h_dir, p_dir),
                _ => (None, None),
            };

        accounts.push(AccountSummary {
            id: id.clone(),
            kind: spec.kind,
            driver: spec.driver.clone(),
            provider: spec.provider,
            model: spec.model.clone(),
            model_family: spec.model_family.clone(),
            binary: spec.binary.clone(),
            profile_dir: spec.profile_dir.clone(),
            base_url: spec.base_url.clone(),
            key_ref: spec.key_ref.as_ref().map(ToString::to_string),
            secret_configured: secret_status.get(id).copied(),
            quota_pool: spec.effective_quota_pool(id).to_owned(),
            weight: spec.effective_weight(),
            max_concurrency: spec.max_concurrency,
            daily_cap_usd: spec.daily_cap_usd,
            window_5h_call_cap: spec.window_5h_call_cap,
            daily_call_cap: spec.daily_call_cap,
            roles,
            removable: total_slots > 1 && !sole_in_any_role,
            login_cmd,
            supports_browser_login: browser_login,
            supports_project_sync: is_isolated_claude,
            trusted_workspaces,
            linked_memories,
            login_session: login_map.get(id).cloned(),
            circuit_state: h.map_or(nexus_protocol::CircuitState::Closed, |x| x.circuit_state),
            failure_streak: h.map_or(0, |x| {
                u32::try_from(x.failure_streak.max(0)).unwrap_or(u32::MAX)
            }),
            last_error: h.and_then(|x| x.last_error.clone()),
        });
    }

    let available_roles: Vec<String> = cfg.routing.roles.keys().cloned().collect();
    no_store_json(
        StatusCode::OK,
        json!({
            "accounts": accounts,
            "available_roles": available_roles,
        }),
    )
}

pub async fn http_create_account(
    State(st): State<DaemonState>,
    headers: HeaderMap,
    Json(req): Json<CreateAccountRequest>,
) -> Response {
    if let Err(r) = require_master(&st, &headers) {
        return r;
    }
    let home = match home_dir_path() {
        Ok(h) => h,
        Err((s, m)) => return err_resp(s, m),
    };
    create_account_with_home(&st, &home, req).await
}

fn load_effective_config_for_mutation(st: &DaemonState) -> Result<Config, String> {
    match Config::load(&st.config_dir) {
        Ok(disk) => Ok(disk),
        Err(ConfigError::NotFound { .. }) => Ok((*st.router.config()).clone()),
        Err(e) => Err(format!("existing config on disk could not be loaded: {e}")),
    }
}

fn allocate_unique_key_ref(
    accounts: &Accounts,
    secrets: &std::sync::Arc<dyn nexus_security::SecretStore>,
    slot_id: &str,
) -> Result<KeyRef, String> {
    for n in 1..=999usize {
        let raw = if n == 1 {
            format!("nexus:{slot_id}_api_key")
        } else {
            format!("nexus:{slot_id}_api_key_{n}")
        };
        let kr: KeyRef = raw
            .parse()
            .map_err(|e: nexus_protocol::InvalidKeyRef| e.to_string())?;
        let referenced = accounts
            .slots
            .values()
            .any(|s| s.key_ref.as_ref() == Some(&kr));
        if referenced || secrets.get(&kr).is_ok() {
            continue;
        }
        return Ok(kr);
    }
    Err(format!("exhausted keyring slot names for `{slot_id}`"))
}

pub async fn create_account_with_home(
    st: &DaemonState,
    home: &Path,
    req: CreateAccountRequest,
) -> Response {
    let st_owned = st.clone();
    let home_owned = home.to_path_buf();
    match tokio::spawn(async move { create_account_tx(&st_owned, &home_owned, req).await }).await {
        Ok(resp) => resp,
        Err(e) => err_resp(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("task aborted: {e}"),
        ),
    }
}

async fn create_account_tx(st: &DaemonState, home: &Path, req: CreateAccountRequest) -> Response {
    let _guard = write_lock().lock().await;
    let cur = match load_effective_config_for_mutation(st) {
        Ok(cfg) => cfg,
        Err(e) => return err_resp(StatusCode::CONFLICT, e),
    };
    let mut next_accounts: Accounts = cur.accounts;
    let mut next_routing: Routing = cur.routing;

    // Determine and validate slot ID.
    let slot_id = match req.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => match validate_slot_id(raw) {
            Ok(id) => {
                if next_accounts.slots.contains_key(&id) {
                    return err_resp(
                        StatusCode::CONFLICT,
                        format!("account `{id}` already exists"),
                    );
                }
                id
            }
            Err(e) => return err_resp(StatusCode::BAD_REQUEST, e),
        },
        None => {
            let seed = match req.kind {
                ProviderKind::CliSub => {
                    let drv = req.driver.as_deref().unwrap_or("claude-code");
                    let prefix = driver_prefix(drv);
                    if let Some(slug) = req
                        .profile_slug
                        .as_deref()
                        .map(sanitize_slug)
                        .filter(|s| !s.is_empty())
                    {
                        format!("{prefix}-{slug}")
                    } else {
                        format!("{prefix}-sub")
                    }
                }
                ProviderKind::HttpApi => {
                    let prov = req.provider.map(|p| p.as_str()).unwrap_or("api");
                    format!("{prov}-api")
                }
                ProviderKind::Local => {
                    let m = req.model.as_deref().unwrap_or("model");
                    format!("local-{}", sanitize_slug(m))
                }
            };
            generate_unique_slot_id(&next_accounts, &seed)
        }
    };

    // Validate requested roles against existing routing configuration.
    for role in &req.roles {
        if !next_routing.roles.contains_key(role) {
            return err_resp(
                StatusCode::BAD_REQUEST,
                format!("unknown routing role `{role}`"),
            );
        }
    }

    let mut stored_key_ref: Option<(KeyRef, Secret)> = None;
    let mut profile_to_sync: Option<PathBuf> = None;

    let spec = match req.kind {
        ProviderKind::CliSub => {
            let Some(driver) = req
                .driver
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty())
                .map(str::to_owned)
            else {
                return err_resp(StatusCode::BAD_REQUEST, "CLI account requires `driver`");
            };
            if CliKind::from_driver_key(&driver).is_none() {
                return err_resp(
                    StatusCode::BAD_REQUEST,
                    format!("unsupported CLI driver `{driver}`"),
                );
            }
            if req.api_key.as_deref().is_some_and(|k| !k.trim().is_empty()) {
                return err_resp(
                    StatusCode::BAD_REQUEST,
                    "CLI subscription accounts do not take an API key",
                );
            }
            let binary = req
                .binary
                .as_deref()
                .map(str::trim)
                .filter(|b| !b.is_empty())
                .map(str::to_owned)
                .or_else(|| default_binary_for_driver(&driver).map(str::to_owned));
            let model_family = req
                .model_family
                .as_deref()
                .map(str::trim)
                .filter(|f| !f.is_empty())
                .unwrap_or_else(|| driver_default_family(&driver))
                .to_owned();
            let model = req
                .model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .unwrap_or("default")
                .to_owned();

            let isolated = req.profile_mode.as_deref() == Some("isolated")
                || req
                    .profile_dir
                    .as_deref()
                    .is_some_and(|d| !d.trim().is_empty());

            let profile_dir = if isolated {
                let raw_dir = match req
                    .profile_dir
                    .as_deref()
                    .map(str::trim)
                    .filter(|d| !d.is_empty())
                {
                    Some(explicit) => explicit.to_owned(),
                    None => {
                        let base_slug = req
                            .profile_slug
                            .as_deref()
                            .map(sanitize_slug)
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| sanitize_slug(&slot_id));
                        let suffix = base_slug
                            .strip_prefix(&format!("{}-", driver_prefix(&driver)))
                            .unwrap_or(&base_slug);
                        let clean_suffix = if suffix.is_empty() { "extra" } else { suffix };
                        format!("~/.{}-{}", driver_prefix(&driver), clean_suffix)
                    }
                };
                let resolved = expand_tilde_with_home(home, &raw_dir);
                if let Err(e) = validate_no_parent_traversal(&resolved)
                    .and_then(|()| ensure_dir_0700_under(Some(home), &resolved))
                {
                    return err_resp(StatusCode::BAD_REQUEST, e);
                }
                if driver == "claude-code" && req.share_from_default.unwrap_or(false) {
                    profile_to_sync = Some(resolved);
                }
                Some(raw_dir)
            } else {
                None
            };

            let quota_pool = req
                .quota_pool
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    Some(if profile_dir.is_some() {
                        slot_id.clone()
                    } else {
                        driver.clone()
                    })
                });

            let extra_args = if driver == "claude-code" {
                vec![
                    "--strict-mcp-config".to_owned(),
                    "--settings".to_owned(),
                    r#"{"disableAllHooks":true}"#.to_owned(),
                ]
            } else {
                Vec::new()
            };

            SlotSpec {
                kind: ProviderKind::CliSub,
                model_family,
                model,
                driver: Some(driver),
                binary,
                provider: None,
                key_ref: None,
                base_url: None,
                max_concurrency: Some(req.max_concurrency.unwrap_or(2)),
                cooldown_default_sec: Some(1800),
                daily_cap_usd: None,
                profile_dir,
                extra_args,
                quota_pool,
                weight: Some(req.weight.unwrap_or(100)),
                window_5h_call_cap: req.window_5h_call_cap,
                daily_call_cap: req.daily_call_cap,
                daily_token_cap: None,
                cost_per_1m_in: None,
                cost_per_1m_out: None,
                env: BTreeMap::new(),
            }
        }
        ProviderKind::HttpApi => {
            let Some(provider) = req.provider else {
                return err_resp(
                    StatusCode::BAD_REQUEST,
                    "HTTP API account requires `provider` (anthropic, gemini, or openai-compat)",
                );
            };
            let Some(raw_key) = req
                .api_key
                .as_deref()
                .map(str::trim)
                .filter(|k| !k.is_empty())
            else {
                return err_resp(
                    StatusCode::BAD_REQUEST,
                    "HTTP API account requires `api_key`",
                );
            };
            if raw_key.chars().any(char::is_whitespace) {
                return err_resp(
                    StatusCode::BAD_REQUEST,
                    "api_key must not contain whitespace or newlines",
                );
            }
            let base_url = match req
                .base_url
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
            {
                Some(u) => match validate_slot_url(u, false) {
                    Ok(ok) => Some(ok),
                    Err(e) => return err_resp(StatusCode::BAD_REQUEST, e),
                },
                None => {
                    if provider == Provider::OpenAiCompat {
                        return err_resp(
                            StatusCode::BAD_REQUEST,
                            "openai-compat account requires `base_url`",
                        );
                    }
                    None
                }
            };
            let Some(model) = req
                .model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(str::to_owned)
            else {
                return err_resp(StatusCode::BAD_REQUEST, "HTTP API account requires `model`");
            };
            let model_family = req
                .model_family
                .as_deref()
                .map(str::trim)
                .filter(|f| !f.is_empty())
                .unwrap_or_else(|| provider_default_family(provider, base_url.as_deref()))
                .to_owned();
            let accounts_snap = next_accounts.clone();
            let secrets_ref = st.router.secrets().clone();
            let slot_id_copy = slot_id.clone();
            let key_ref = match tokio::task::spawn_blocking(move || {
                allocate_unique_key_ref(&accounts_snap, &secrets_ref, &slot_id_copy)
            })
            .await
            {
                Ok(Ok(kr)) => kr,
                Ok(Err(e)) => return err_resp(StatusCode::BAD_REQUEST, e),
                Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            };
            stored_key_ref = Some((key_ref.clone(), Secret::new(raw_key)));

            SlotSpec {
                kind: ProviderKind::HttpApi,
                model_family,
                model,
                driver: None,
                binary: None,
                provider: Some(provider),
                key_ref: Some(key_ref),
                base_url,
                max_concurrency: req.max_concurrency,
                cooldown_default_sec: Some(60),
                daily_cap_usd: req.daily_cap_usd,
                profile_dir: None,
                extra_args: Vec::new(),
                quota_pool: Some(
                    req.quota_pool
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("paid-api")
                        .to_owned(),
                ),
                weight: Some(req.weight.unwrap_or(100)),
                window_5h_call_cap: req.window_5h_call_cap,
                daily_call_cap: req.daily_call_cap,
                daily_token_cap: None,
                cost_per_1m_in: None,
                cost_per_1m_out: None,
                env: BTreeMap::new(),
            }
        }
        ProviderKind::Local => {
            if req.api_key.as_deref().is_some_and(|k| !k.trim().is_empty()) {
                return err_resp(
                    StatusCode::BAD_REQUEST,
                    "local model accounts do not take an API key",
                );
            }
            let Some(raw_url) = req
                .base_url
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
            else {
                return err_resp(StatusCode::BAD_REQUEST, "local account requires `base_url`");
            };
            let base_url = match validate_slot_url(raw_url, true) {
                Ok(ok) => ok,
                Err(e) => return err_resp(StatusCode::BAD_REQUEST, e),
            };
            let Some(model) = req
                .model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(str::to_owned)
            else {
                return err_resp(StatusCode::BAD_REQUEST, "local account requires `model`");
            };
            let provider = req.provider.unwrap_or(Provider::OpenAiCompat);
            let model_family = req
                .model_family
                .as_deref()
                .map(str::trim)
                .filter(|f| !f.is_empty())
                .unwrap_or("local")
                .to_owned();

            SlotSpec {
                kind: ProviderKind::Local,
                model_family,
                model,
                driver: None,
                binary: None,
                provider: Some(provider),
                key_ref: None,
                base_url: Some(base_url),
                max_concurrency: Some(req.max_concurrency.unwrap_or(1)),
                cooldown_default_sec: Some(30),
                daily_cap_usd: None,
                profile_dir: None,
                extra_args: Vec::new(),
                quota_pool: Some(
                    req.quota_pool
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("local")
                        .to_owned(),
                ),
                weight: Some(req.weight.unwrap_or(100)),
                window_5h_call_cap: None,
                daily_call_cap: None,
                daily_token_cap: None,
                cost_per_1m_in: None,
                cost_per_1m_out: None,
                env: BTreeMap::new(),
            }
        }
    };

    next_accounts.slots.insert(slot_id.clone(), spec);

    let mut routing_changed = false;
    for role in &req.roles {
        if let Some(rs) = next_routing.roles.get_mut(role)
            && !rs.chain.iter().any(|s| s == &slot_id)
        {
            if req.make_primary {
                rs.chain.insert(0, slot_id.clone());
            } else {
                rs.chain.push(slot_id.clone());
            }
            routing_changed = true;
        }
    }

    if let Err(problems) = validate(&next_accounts, &next_routing) {
        return err_resp(StatusCode::BAD_REQUEST, problems.join("; "));
    }

    let acc_toml = match toml::to_string_pretty(&next_accounts) {
        Ok(s) => s,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    let rt_toml = if routing_changed {
        match toml::to_string_pretty(&next_routing) {
            Ok(s) => Some(s),
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    } else {
        None
    };

    if let Some((ref kr, ref sec)) = stored_key_ref {
        let store = st.router.secrets().clone();
        let kr_c = kr.clone();
        let sec_c = sec.clone();
        let res = tokio::task::spawn_blocking(move || store.set(&kr_c, &sec_c)).await;
        match res {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                return err_resp(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("OS keychain store failed: {e}"),
                );
            }
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    }

    let acc_path = st.config_dir.join("accounts.local.toml");
    let rt_path = st.config_dir.join("routing.local.toml");
    let acc_snap = match FileSnapshot::capture(acc_path.clone()) {
        Ok(s) => s,
        Err(e) => {
            rollback_secret(st, stored_key_ref.as_ref().map(|(k, _)| k)).await;
            return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
        }
    };
    let rt_snap = if rt_toml.is_some() {
        match FileSnapshot::capture(rt_path.clone()) {
            Ok(s) => Some(s),
            Err(e) => {
                rollback_secret(st, stored_key_ref.as_ref().map(|(k, _)| k)).await;
                return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
            }
        }
    } else {
        None
    };

    let write_ok = write_bytes_atomic_0600(&acc_path, acc_toml.as_bytes()).and_then(|()| {
        if let Some(ref rt_str) = rt_toml {
            write_bytes_atomic_0600(&rt_path, rt_str.as_bytes())
        } else {
            Ok(())
        }
    });
    if let Err(e) = write_ok {
        acc_snap.restore();
        if let Some(rs) = rt_snap {
            rs.restore();
        }
        rollback_secret(st, stored_key_ref.as_ref().map(|(k, _)| k)).await;
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    }

    let reloaded = match Config::load(&st.config_dir) {
        Ok(cfg) => cfg,
        Err(e) => {
            acc_snap.restore();
            if let Some(rs) = rt_snap {
                rs.restore();
            }
            rollback_secret(st, stored_key_ref.as_ref().map(|(k, _)| k)).await;
            return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        }
    };

    if let Err(e) = st.router.reload_config(reloaded).await {
        acc_snap.restore();
        if let Some(rs) = rt_snap {
            rs.restore();
        }
        rollback_secret(st, stored_key_ref.as_ref().map(|(k, _)| k)).await;
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }

    let mut sync_summary = None;
    let mut sync_warning: Option<String> = None;
    if let Some(p_dir) = profile_to_sync {
        match sync_claude_profile_from_default(home, &p_dir, &[]) {
            Ok(summary) => sync_summary = Some(summary),
            Err((_code, msg)) => {
                tracing::warn!(slot = %slot_id, error = %msg, "profile created, initial project/memory sync failed");
                sync_warning = Some(msg);
            }
        }
    }

    crate::sessions::invalidate_workspace_cache();

    no_store_json(
        StatusCode::CREATED,
        json!({
            "ok": true,
            "id": slot_id,
            "kind": req.kind,
            "roles": req.roles,
            "synced": sync_summary,
            "sync_warning": sync_warning,
        }),
    )
}

async fn rollback_secret(st: &DaemonState, key_ref: Option<&KeyRef>) {
    if let Some(kr) = key_ref {
        let store = st.router.secrets().clone();
        let kr_c = kr.clone();
        let _ = tokio::task::spawn_blocking(move || store.delete(&kr_c)).await;
    }
}

pub async fn http_delete_account(
    State(st): State<DaemonState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if let Err(r) = require_master(&st, &headers) {
        return r;
    }
    match tokio::spawn(async move { delete_account_tx(&st, id).await }).await {
        Ok(resp) => resp,
        Err(e) => err_resp(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("task aborted: {e}"),
        ),
    }
}

async fn delete_account_tx(st: &DaemonState, id: String) -> Response {
    let _guard = write_lock().lock().await;
    let cur = match load_effective_config_for_mutation(st) {
        Ok(cfg) => cfg,
        Err(e) => return err_resp(StatusCode::CONFLICT, e),
    };
    let Some(removed_spec) = cur.accounts.slots.get(&id).cloned() else {
        return err_resp(StatusCode::NOT_FOUND, format!("unknown account `{id}`"));
    };
    if cur.accounts.slots.len() <= 1 {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "cannot remove the last configured account",
        );
    }

    let sole_roles: Vec<String> = cur
        .routing
        .roles
        .iter()
        .filter(|&(_, rs)| rs.chain.len() == 1 && rs.chain[0] == id)
        .map(|(role, _)| role.clone())
        .collect();
    if !sole_roles.is_empty() {
        return err_resp(
            StatusCode::CONFLICT,
            format!(
                "cannot remove `{id}`: it is the only account configured for role(s): {}",
                sole_roles.join(", ")
            ),
        );
    }

    let mut next_accounts = cur.accounts;
    next_accounts.slots.remove(&id);

    let mut next_routing = cur.routing;
    let mut routing_changed = false;
    for rs in next_routing.roles.values_mut() {
        let before = rs.chain.len();
        rs.chain.retain(|s| s != &id);
        if rs.chain.len() != before {
            routing_changed = true;
        }
    }

    if let Err(problems) = validate(&next_accounts, &next_routing) {
        return err_resp(StatusCode::BAD_REQUEST, problems.join("; "));
    }

    let acc_toml = match toml::to_string_pretty(&next_accounts) {
        Ok(s) => s,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    let rt_path = st.config_dir.join("routing.local.toml");
    let need_write_rt = routing_changed || rt_path.exists();
    let rt_toml = if need_write_rt {
        match toml::to_string_pretty(&next_routing) {
            Ok(s) => Some(s),
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    } else {
        None
    };

    let acc_path = st.config_dir.join("accounts.local.toml");
    let acc_snap = match FileSnapshot::capture(acc_path.clone()) {
        Ok(s) => s,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let rt_snap = if rt_toml.is_some() {
        match FileSnapshot::capture(rt_path.clone()) {
            Ok(s) => Some(s),
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        }
    } else {
        None
    };

    let write_ok = write_bytes_atomic_0600(&acc_path, acc_toml.as_bytes()).and_then(|()| {
        if let Some(ref rt_str) = rt_toml {
            write_bytes_atomic_0600(&rt_path, rt_str.as_bytes())
        } else {
            Ok(())
        }
    });
    if let Err(e) = write_ok {
        acc_snap.restore();
        if let Some(rs) = rt_snap {
            rs.restore();
        }
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    }

    let reloaded = match Config::load(&st.config_dir) {
        Ok(cfg) => cfg,
        Err(e) => {
            acc_snap.restore();
            if let Some(rs) = rt_snap {
                rs.restore();
            }
            return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        }
    };

    if let Err(e) = st.router.reload_config(reloaded).await {
        acc_snap.restore();
        if let Some(rs) = rt_snap {
            rs.restore();
        }
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }

    {
        let mut map = login_sessions().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(mut rec) = map.remove(&id)
            && let Some(tx) = rec.cancel_tx.take()
        {
            let _ = tx.send(());
        }
    }

    let mut keyring_warning: Option<String> = None;
    if let Some(kr) = removed_spec.key_ref {
        let shared = next_accounts
            .slots
            .values()
            .any(|s| s.key_ref.as_ref() == Some(&kr));
        if !shared {
            let store = st.router.secrets().clone();
            let kr_label = kr.to_string();
            match tokio::task::spawn_blocking(move || store.delete(&kr)).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    let msg = format!(
                        "removed `{id}`, but failed to delete key `{kr_label}` from OS keyring: {e}"
                    );
                    tracing::warn!(slot = %id, error = %e, "keyring secret cleanup failed");
                    keyring_warning = Some(msg);
                }
                Err(e) => {
                    let msg = format!("removed `{id}`, but keyring cleanup task failed: {e}");
                    tracing::warn!(slot = %id, error = %e, "keyring cleanup join failed");
                    keyring_warning = Some(msg);
                }
            }
        }
    }

    crate::sessions::invalidate_workspace_cache();
    no_store_json(
        StatusCode::OK,
        json!({ "ok": true, "deleted": id, "keyring_warning": keyring_warning }),
    )
}

pub async fn http_check_account(
    State(st): State<DaemonState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if let Err(r) = require_master(&st, &headers) {
        return r;
    }
    let cfg = st.router.config();
    let Some(spec) = cfg.accounts.slots.get(&id).cloned() else {
        return err_resp(StatusCode::NOT_FOUND, format!("unknown account `{id}`"));
    };

    match spec.kind {
        ProviderKind::CliSub => {
            let driver = spec.driver.as_deref().unwrap_or("");
            let probe = probe_cli_slot(
                driver,
                spec.binary.as_deref(),
                spec.profile_dir.as_deref(),
                &spec.env,
            )
            .await;
            let ok = probe.installed && probe.login != LoginState::LoggedOut;
            if probe.installed && probe.login == LoginState::LoggedIn {
                reopen_slot_if_ready(&st, &id).await;
            }
            no_store_json(
                StatusCode::OK,
                json!({
                    "id": id,
                    "kind": spec.kind,
                    "ok": ok,
                    "status": match (probe.installed, probe.login) {
                        (false, _) => "not_installed",
                        (true, LoginState::LoggedIn) => "ready",
                        (true, LoginState::LoggedOut) => "needs_login",
                        (true, LoginState::Unknown) => "unknown",
                    },
                    "installed": probe.installed,
                    "version": probe.version,
                    "login": probe.login,
                    "login_cmd": probe.login_cmd,
                    "supports_browser_login": probe.supports_browser_login,
                }),
            )
        }
        ProviderKind::HttpApi => {
            let Some(kr) = spec.key_ref.clone() else {
                return no_store_json(
                    StatusCode::OK,
                    json!({ "id": id, "kind": spec.kind, "ok": false, "status": "missing_secret" }),
                );
            };
            let store = st.router.secrets().clone();
            let secret = match tokio::task::spawn_blocking(move || store.get(&kr)).await {
                Ok(Ok(s)) => s,
                _ => {
                    return no_store_json(
                        StatusCode::OK,
                        json!({
                            "id": id,
                            "kind": spec.kind,
                            "ok": false,
                            "status": "missing_secret",
                            "detail": "API key not found in OS keyring"
                        }),
                    );
                }
            };
            let Some(provider) = spec.provider else {
                return no_store_json(
                    StatusCode::OK,
                    json!({ "id": id, "kind": spec.kind, "ok": false, "status": "invalid_config" }),
                );
            };
            let base = spec
                .base_url
                .as_deref()
                .or_else(|| provider_default_base_url(provider))
                .unwrap_or("https://api.openai.com/v1")
                .trim_end_matches('/');

            let client = match build_no_proxy_client(CHECK_TIMEOUT) {
                Ok(c) => c,
                Err(e) => {
                    return no_store_json(
                        StatusCode::OK,
                        json!({ "id": id, "kind": spec.kind, "ok": false, "status": "unreachable", "detail": e }),
                    );
                }
            };

            let req = match provider {
                Provider::Anthropic => {
                    let url = if base.ends_with("/v1") {
                        format!("{base}/models")
                    } else {
                        format!("{base}/v1/models")
                    };
                    client
                        .get(url)
                        .header("x-api-key", secret.expose())
                        .header("anthropic-version", "2023-06-01")
                }
                Provider::Gemini => {
                    let url = if base.ends_with("/v1beta") {
                        format!("{base}/models")
                    } else {
                        format!("{base}/v1beta/models")
                    };
                    client.get(url).header("x-goog-api-key", secret.expose())
                }
                Provider::OpenAiCompat => {
                    let url = format!("{base}/models");
                    client
                        .get(url)
                        .header("Authorization", format!("Bearer {}", secret.expose()))
                }
            };

            match req.send().await {
                Ok(resp) => {
                    let code = resp.status();
                    if code.is_success() {
                        reopen_slot_if_ready(&st, &id).await;
                        no_store_json(
                            StatusCode::OK,
                            json!({ "id": id, "kind": spec.kind, "ok": true, "status": "ready" }),
                        )
                    } else if code == StatusCode::UNAUTHORIZED || code == StatusCode::FORBIDDEN {
                        no_store_json(
                            StatusCode::OK,
                            json!({
                                "id": id,
                                "kind": spec.kind,
                                "ok": false,
                                "status": "auth_failed",
                                "http_status": code.as_u16()
                            }),
                        )
                    } else if code == StatusCode::NOT_FOUND {
                        no_store_json(
                            StatusCode::OK,
                            json!({
                                "id": id,
                                "kind": spec.kind,
                                "ok": true,
                                "status": "reachable",
                                "http_status": code.as_u16()
                            }),
                        )
                    } else {
                        let safe_err = redact_secret(&format!("HTTP {code}"), &secret);
                        no_store_json(
                            StatusCode::OK,
                            json!({
                                "id": id,
                                "kind": spec.kind,
                                "ok": false,
                                "status": "error",
                                "detail": safe_err
                            }),
                        )
                    }
                }
                Err(e) => {
                    let safe_err = redact_secret(&e.to_string(), &secret);
                    no_store_json(
                        StatusCode::OK,
                        json!({
                            "id": id,
                            "kind": spec.kind,
                            "ok": false,
                            "status": "unreachable",
                            "detail": safe_err
                        }),
                    )
                }
            }
        }
        ProviderKind::Local => {
            let base = spec
                .base_url
                .as_deref()
                .unwrap_or("http://127.0.0.1:11434/v1")
                .trim_end_matches('/');
            let client = match build_no_proxy_client(CHECK_TIMEOUT) {
                Ok(c) => c,
                Err(e) => {
                    return no_store_json(
                        StatusCode::OK,
                        json!({ "id": id, "kind": spec.kind, "ok": false, "status": "unreachable", "detail": e }),
                    );
                }
            };
            let models_url = format!("{base}/models");
            let first = client.get(&models_url).send().await;
            let (ok, models, detail) = match first {
                Ok(resp) if resp.status().is_success() => {
                    let val = read_json_body(resp).await;
                    (true, extract_openai_models(&val), None)
                }
                _ => {
                    let root = base.strip_suffix("/v1").unwrap_or(base);
                    match client.get(format!("{root}/api/tags")).send().await {
                        Ok(resp) if resp.status().is_success() => {
                            let val = read_json_body(resp).await;
                            (true, extract_ollama_models(&val), None)
                        }
                        Ok(resp) => (false, Vec::new(), Some(format!("HTTP {}", resp.status()))),
                        Err(e) => (false, Vec::new(), Some(e.to_string())),
                    }
                }
            };
            if ok {
                reopen_slot_if_ready(&st, &id).await;
            }
            no_store_json(
                StatusCode::OK,
                json!({
                    "id": id,
                    "kind": spec.kind,
                    "ok": ok,
                    "status": if ok { "ready" } else { "unreachable" },
                    "models": models,
                    "detail": detail,
                }),
            )
        }
    }
}

fn redact_secret(text: &str, secret: &Secret) -> String {
    let s = secret.expose();
    if s.is_empty() {
        text.to_owned()
    } else {
        text.replace(s, "[REDACTED]")
    }
}

async fn read_json_body(resp: reqwest::Response) -> Value {
    resp.bytes()
        .await
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null)
}

fn extract_openai_models(val: &Value) -> Vec<String> {
    val.get("data")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_owned))
                .take(32)
                .collect()
        })
        .unwrap_or_default()
}

fn extract_ollama_models(val: &Value) -> Vec<String> {
    val.get("models")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("name").and_then(Value::as_str).map(str::to_owned))
                .take(32)
                .collect()
        })
        .unwrap_or_default()
}

pub async fn http_discover_local(State(st): State<DaemonState>, headers: HeaderMap) -> Response {
    if let Err(r) = require_master(&st, &headers) {
        return r;
    }
    let Ok(client) = build_no_proxy_client(LOCAL_DISCOVER_TIMEOUT) else {
        return no_store_json(StatusCode::OK, json!({ "servers": [] }));
    };

    let (ollama, lmstudio) = tokio::join!(
        async {
            match client.get("http://127.0.0.1:11434/api/tags").send().await {
                Ok(r) if r.status().is_success() => {
                    let v = read_json_body(r).await;
                    (true, extract_ollama_models(&v))
                }
                _ => (false, Vec::new()),
            }
        },
        async {
            match client.get("http://127.0.0.1:1234/v1/models").send().await {
                Ok(r) if r.status().is_success() => {
                    let v = read_json_body(r).await;
                    (true, extract_openai_models(&v))
                }
                _ => (false, Vec::new()),
            }
        }
    );

    no_store_json(
        StatusCode::OK,
        json!({
            "servers": [
                {
                    "preset": "ollama",
                    "name": "Ollama",
                    "base_url": "http://127.0.0.1:11434/v1",
                    "reachable": ollama.0,
                    "models": ollama.1,
                },
                {
                    "preset": "lmstudio",
                    "name": "LM Studio",
                    "base_url": "http://127.0.0.1:1234/v1",
                    "reachable": lmstudio.0,
                    "models": lmstudio.1,
                }
            ]
        }),
    )
}

pub async fn http_sync_account_projects(
    State(st): State<DaemonState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<SyncProjectsRequest>>,
) -> Response {
    if let Err(r) = require_master(&st, &headers) {
        return r;
    }
    let home = match home_dir_path() {
        Ok(h) => h,
        Err((s, m)) => return err_resp(s, m),
    };
    let cfg = st.router.config();
    let Some(spec) = cfg.accounts.slots.get(&id).cloned() else {
        return err_resp(StatusCode::NOT_FOUND, format!("unknown account `{id}`"));
    };
    if spec.kind != ProviderKind::CliSub || spec.driver.as_deref() != Some("claude-code") {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "project & memory sync is supported only for Claude Code accounts",
        );
    }
    let Some(raw_profile) = spec
        .profile_dir
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
    else {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "only isolated Claude profiles can sync from the primary profile",
        );
    };
    let profile_path = expand_tilde_with_home(&home, raw_profile);
    if let Err(e) = validate_no_parent_traversal(&profile_path) {
        return err_resp(StatusCode::BAD_REQUEST, e);
    }
    let filter_paths = body.map(|b| b.0.filter_paths).unwrap_or_default();
    let summary = match tokio::task::spawn_blocking(move || {
        sync_claude_profile_from_default(&home, &profile_path, &filter_paths)
    })
    .await
    {
        Ok(Ok(s)) => s,
        Ok(Err((code, msg))) => return err_resp(code, msg),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };

    crate::sessions::invalidate_workspace_cache();
    no_store_json(
        StatusCode::OK,
        json!({
            "ok": true,
            "id": id,
            "trusted_workspaces": summary.trusted_workspaces,
            "linked_memories": summary.linked_memories,
            "history_seeded": summary.history_seeded,
        }),
    )
}

fn extract_https_url(line: &str) -> Option<String> {
    let idx = line.find("https://")?;
    let tail = &line[idx..];
    let url: String = tail
        .chars()
        .take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | '<' | '>' | ')' | ']'))
        .collect();
    (url.len() > "https://".len()).then_some(url)
}

fn extract_device_code(line: &str) -> Option<String> {
    for tok in line.split_whitespace() {
        let clean = tok.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
        if let Some((a, b)) = clean.split_once('-')
            && (4..=5).contains(&a.len())
            && (4..=5).contains(&b.len())
            && a.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            && b.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        {
            return Some(clean.to_owned());
        }
    }
    None
}

pub async fn http_login_account(
    State(st): State<DaemonState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<LoginAccountRequest>>,
) -> Response {
    if let Err(r) = require_master(&st, &headers) {
        return r;
    }
    let cfg = st.router.config();
    let Some(spec) = cfg.accounts.slots.get(&id).cloned() else {
        return err_resp(StatusCode::NOT_FOUND, format!("unknown account `{id}`"));
    };
    if spec.kind != ProviderKind::CliSub {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "only CLI subscription accounts support browser login",
        );
    }
    let driver = spec.driver.as_deref().unwrap_or("");
    let fallback_cmd = format_login_cmd(driver, spec.profile_dir.as_deref());
    if !supports_browser_login(driver) {
        return no_store_json(
            StatusCode::OK,
            json!({
                "started": false,
                "supports_browser_login": false,
                "login_cmd": fallback_cmd,
                "error": format!("CLI driver `{driver}` requires running `{fallback_cmd}` manually")
            }),
        );
    }
    let Some(bin_path) = resolve_slot_binary(driver, spec.binary.as_deref()) else {
        return err_resp(
            StatusCode::CONFLICT,
            format!("CLI binary for `{driver}` is not installed on this machine"),
        );
    };

    let req = body.map(|b| b.0).unwrap_or_default();
    let mut args: Vec<String> =
        match driver {
            "claude-code" => {
                let mut v = vec!["auth".into(), "login".into(), "--claudeai".into()];
                if let Some(email) = req.email.as_deref().map(str::trim).filter(|e| {
                    !e.is_empty() && !e.chars().any(char::is_whitespace) && e.contains('@')
                }) {
                    v.push("--email".into());
                    v.push(email.into());
                }
                v
            }
            "codex-cli" => {
                if req.device_auth.unwrap_or(false) {
                    vec!["login".into(), "--device-auth".into()]
                } else {
                    vec!["login".into()]
                }
            }
            "antigravity-cli" => vec!["login".into()],
            _ => Vec::new(),
        };

    let env_vars = build_cli_env(driver, spec.profile_dir.as_deref(), &spec.env);
    let mut cmd = tokio::process::Command::from(os::command(&bin_path));
    cmd.args(args.drain(..))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    for (k, v) in env_vars {
        cmd.env(k, v);
    }
    for key in STRIPPED_API_KEY_ENVS {
        cmd.env_remove(key);
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return err_resp(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to start CLI login: {e}"),
            );
        }
    };

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
    let generation = LOGIN_SEQ.fetch_add(1, Ordering::Relaxed);

    {
        let mut map = login_sessions().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(mut prev) = map.insert(
            id.clone(),
            LoginSessionRecord {
                generation,
                status: "running",
                auth_url: None,
                device_code: None,
                error: None,
                cancel_tx: Some(cancel_tx),
            },
        ) && let Some(prev_tx) = prev.cancel_tx.take()
        {
            let _ = prev_tx.send(());
        }
    }

    enum LoginLine {
        Url(String),
        Code(String),
        Finished { ok: bool, detail: Option<String> },
    }
    let (tx, mut rx) = mpsc::channel::<LoginLine>(16);
    let slot_id = id.clone();
    let st_clone = st.clone();

    tokio::spawn(async move {
        let mut tree = os::ProcessTree::adopt(child.id());
        let (line_tx, mut line_rx) = mpsc::channel::<String>(32);

        if let Some(out) = stdout {
            let ltx = line_tx.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(out).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    let _ = ltx.send(l).await;
                }
            });
        }
        if let Some(err) = stderr {
            let ltx = line_tx.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(err).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    let _ = ltx.send(l).await;
                }
            });
        }
        drop(line_tx);

        let mut last_lines: Vec<String> = Vec::new();
        let deadline = tokio::time::sleep(LOGIN_TIMEOUT);
        tokio::pin!(deadline);

        let mut early_outcome: Option<(bool, Option<String>)> = None;
        loop {
            tokio::select! {
                _ = &mut cancel_rx => {
                    tree.kill();
                    let _ = child.kill().await;
                    early_outcome = Some((false, Some("cancelled".to_owned())));
                    break;
                }
                _ = &mut deadline => {
                    tree.kill();
                    let _ = child.kill().await;
                    early_outcome = Some((false, Some("login timed out after 300s".to_owned())));
                    break;
                }
                maybe_line = line_rx.recv() => {
                    if let Some(line) = maybe_line {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            if last_lines.len() >= 6 {
                                last_lines.remove(0);
                            }
                            last_lines.push(trimmed.chars().take(200).collect());
                        }
                        if let Some(url) = extract_https_url(&line) {
                            {
                                let mut map = login_sessions().lock().unwrap_or_else(|p| p.into_inner());
                                if let Some(rec) = map.get_mut(&slot_id)
                                    && rec.generation == generation
                                {
                                    rec.auth_url = Some(url.clone());
                                }
                            }
                            let _ = tx.send(LoginLine::Url(url)).await;
                        }
                        if let Some(code) = extract_device_code(&line) {
                            {
                                let mut map = login_sessions().lock().unwrap_or_else(|p| p.into_inner());
                                if let Some(rec) = map.get_mut(&slot_id)
                                    && rec.generation == generation
                                {
                                    rec.device_code = Some(code.clone());
                                }
                            }
                            let _ = tx.send(LoginLine::Code(code)).await;
                        }
                    } else {
                        break;
                    }
                }
            }
        }

        let (ok, exit_detail) = if let Some(done) = early_outcome {
            done
        } else {
            tokio::select! {
                _ = &mut cancel_rx => {
                    tree.kill();
                    let _ = child.kill().await;
                    (false, Some("cancelled".to_owned()))
                }
                _ = &mut deadline => {
                    tree.kill();
                    let _ = child.kill().await;
                    (false, Some("login timed out after 300s".to_owned()))
                }
                status = child.wait() => {
                    let success = status.as_ref().is_ok_and(|s| s.success());
                    let detail = if success {
                        None
                    } else {
                        let raw = if !last_lines.is_empty() {
                            last_lines.join(" | ")
                        } else {
                            status
                                .map(|s| format!("login exited with {s}"))
                                .unwrap_or_else(|e| e.to_string())
                        };
                        Some(match st_clone.dlp.redact(&raw) {
                            Ok(r) => r.text,
                            Err(_) => "CLI login failed (diagnostic output suppressed by DLP)".to_owned(),
                        })
                    };
                    (success, detail)
                }
            }
        };

        tree.release();
        if ok {
            reopen_slot_if_ready(&st_clone, &slot_id).await;
        }
        {
            let mut map = login_sessions().lock().unwrap_or_else(|p| p.into_inner());
            if let Some(rec) = map.get_mut(&slot_id)
                && rec.generation == generation
            {
                rec.status = if ok { "succeeded" } else { "failed" };
                rec.error = exit_detail.clone();
                rec.cancel_tx = None;
            }
        }
        let _ = tx
            .send(LoginLine::Finished {
                ok,
                detail: exit_detail,
            })
            .await;
    });

    let mut auth_url: Option<String> = None;
    let mut device_code: Option<String> = None;
    let mut immediate_exit: Option<(bool, Option<String>)> = None;
    let wait_until = tokio::time::Instant::now() + LOGIN_PREWAIT;

    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(wait_until) => break,
            msg = rx.recv() => {
                match msg {
                    Some(LoginLine::Url(u)) => {
                        auth_url = Some(u);
                        break;
                    }
                    Some(LoginLine::Code(c)) => {
                        device_code = Some(c);
                    }
                    Some(LoginLine::Finished { ok, detail }) => {
                        immediate_exit = Some((ok, detail));
                        break;
                    }
                    None => break,
                }
            }
        }
    }

    if let Some((false, ref detail)) = immediate_exit
        && auth_url.is_none()
    {
        return no_store_json(
            StatusCode::OK,
            json!({
                "started": false,
                "supports_browser_login": true,
                "login_cmd": fallback_cmd,
                "error": detail.clone().unwrap_or_else(|| "CLI login exited before opening browser".to_owned()),
            }),
        );
    }

    no_store_json(
        StatusCode::OK,
        json!({
            "started": true,
            "completed": matches!(immediate_exit, Some((true, _))),
            "supports_browser_login": true,
            "auth_url": auth_url,
            "device_code": device_code,
            "login_cmd": fallback_cmd,
        }),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use nexus_harness::{WorktreeManager, register_cli_drivers};
    use nexus_ledger::Ledger;
    use nexus_memory::MemoryEngine;
    use nexus_orchestrator::{CronWatchdog, DagOrchestrator, SwarmRunner};
    use nexus_protocol::{MemoryConfig, PoliciesConfig, ProjectsConfig};
    use nexus_router::{RouteQuery, Router};
    use nexus_security::{DlpRedactor, MemoryStore, PolicyEngine, SecretStore};
    use tokio::sync::{broadcast, watch};

    async fn setup_test_app(
        accounts_toml: &str,
        routing_toml: &str,
    ) -> (
        tempfile::TempDir,
        DaemonState,
        axum::Router,
        Arc<MemoryStore>,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join("accounts.toml"), accounts_toml).unwrap();
        std::fs::write(cfg_dir.join("routing.toml"), routing_toml).unwrap();

        let cfg = Config::load(&cfg_dir).unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let store = Arc::new(MemoryStore::default());
        let mut router = Router::new(cfg, ledger.clone(), store.clone())
            .await
            .unwrap();
        register_cli_drivers(&mut router);
        let router = Arc::new(router);

        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("browser.ts"),
            &tmp.path().join("browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();
        let (_tx_shut, rx_shut) = watch::channel(false);
        let (outbound_tx, _) = broadcast::channel(16);
        let orch = DagOrchestrator::new(
            ledger.clone(),
            Arc::clone(&router),
            WorktreeManager::new(tmp.path().join("worktrees")),
            dlp.clone(),
        );
        let st = DaemonState {
            ledger,
            router,
            memory: MemoryEngine::new(
                nexus_ledger::Ledger::open(tmp.path().join("ledger.db"))
                    .await
                    .unwrap(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            dlp,
            watchdog: CronWatchdog::new(
                nexus_ledger::Ledger::open(tmp.path().join("ledger.db"))
                    .await
                    .unwrap(),
                Arc::new(
                    Router::new(
                        Config::load(&cfg_dir).unwrap(),
                        nexus_ledger::Ledger::open(tmp.path().join("ledger.db"))
                            .await
                            .unwrap(),
                        store.clone(),
                    )
                    .await
                    .unwrap(),
                ),
                DlpRedactor::new(policies.dlp.clone()),
            ),
            orchestrator: orch.clone(),
            swarm_runner: Arc::new(SwarmRunner::new(orch)),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            policies,
            ipc_token: Secret::new("ipc-secret"),
            dashboard_token: Secret::new("master-tok-123"),
            outbound_tx,
            shutdown: rx_shut,
        };
        let app = crate::http::build_http_router(st.clone());
        (tmp, st, app, store)
    }

    const BASE_ACCOUNTS: &str = r#"
[slots.primary-cli]
kind = "cli_sub"
driver = "claude-code"
model_family = "claude"
model = "default"
binary = "claude"
"#;

    const BASE_ROUTING: &str = r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0

[roles.chat]
strategy = "fast_reliable"
chain = ["primary-cli"]

[roles.coder]
strategy = "fast_reliable"
chain = ["primary-cli"]
"#;

    #[test]
    fn sync_claude_profile_copies_only_trusted_and_links_memory() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let dev_repo = home.join("work/alpha");
        let untrusted_repo = home.join("work/untrusted");
        std::fs::create_dir_all(&dev_repo).unwrap();
        std::fs::create_dir_all(&untrusted_repo).unwrap();

        let slug = claude_project_slug(&dev_repo.to_string_lossy());
        let dev_proj = home.join(".claude/projects").join(&slug);
        std::fs::create_dir_all(dev_proj.join("memory")).unwrap();
        std::fs::write(dev_proj.join("memory/MEMORY.md"), "# notes").unwrap();
        std::fs::write(dev_proj.join("abc.jsonl"), "{}").unwrap();
        std::fs::write(home.join(".claude/history.jsonl"), "{\"display\":\"hi\"}\n").unwrap();

        std::fs::write(
            home.join(".claude.json"),
            serde_json::to_string_pretty(&json!({
                "projects": {
                    dev_repo.to_string_lossy(): { "hasTrustDialogAccepted": true },
                    untrusted_repo.to_string_lossy(): { "hasTrustDialogAccepted": false },
                    "/tmp/scratch-should-skip": { "hasTrustDialogAccepted": true },
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let pm_dir = home.join(".claude-team");
        std::fs::create_dir_all(&pm_dir).unwrap();
        std::fs::write(
            pm_dir.join(".claude.json"),
            serde_json::to_string_pretty(&json!({
                "oauthAccount": { "emailAddress": "pm@example.com" },
                "projects": {}
            }))
            .unwrap(),
        )
        .unwrap();

        let summary = sync_claude_profile_from_default(home, &pm_dir, &[]).unwrap();
        assert_eq!(summary.trusted_workspaces, 1);
        assert_eq!(summary.linked_memories, 1);
        assert!(summary.history_seeded);

        let pm_json: Value =
            serde_json::from_str(&std::fs::read_to_string(pm_dir.join(".claude.json")).unwrap())
                .unwrap();
        assert_eq!(pm_json["oauthAccount"]["emailAddress"], "pm@example.com");
        assert_eq!(
            pm_json["projects"][dev_repo.to_string_lossy().as_ref()]["hasTrustDialogAccepted"],
            true
        );
        // External includes approval must NOT be granted unless explicitly true in primary profile.
        assert!(
            pm_json["projects"][dev_repo.to_string_lossy().as_ref()]
                .get("hasClaudeMdExternalIncludesApproved")
                .is_none()
        );
        assert!(
            pm_json["projects"]
                .get(untrusted_repo.to_string_lossy().as_ref())
                .is_none()
        );
        assert!(
            pm_json["projects"]
                .get("/tmp/scratch-should-skip")
                .is_none()
        );

        assert!(pm_dir.join("history.jsonl").is_file());
        assert!(
            !pm_dir
                .join("projects")
                .join(&slug)
                .join("abc.jsonl")
                .exists()
        );
        assert_eq!(
            std::fs::read_to_string(pm_dir.join("projects").join(&slug).join("memory/MEMORY.md"))
                .unwrap(),
            "# notes"
        );
    }

    #[test]
    fn copy_memory_dir_mirrors_nested_files_and_skips_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src_mem");
        let dst = tmp.path().join("dst_mem");
        std::fs::create_dir_all(src.join("nested")).unwrap();
        std::fs::write(src.join("MEMORY.md"), "# v1").unwrap();
        std::fs::write(src.join("nested/note.md"), "detail").unwrap();

        #[cfg(unix)]
        {
            let secret = tmp.path().join("secret.txt");
            std::fs::write(&secret, "do-not-copy").unwrap();
            std::os::unix::fs::symlink(&secret, src.join("link.txt")).unwrap();
        }

        assert!(copy_memory_dir(&src, &dst));
        assert_eq!(
            std::fs::read_to_string(dst.join("MEMORY.md")).unwrap(),
            "# v1"
        );
        assert_eq!(
            std::fs::read_to_string(dst.join("nested/note.md")).unwrap(),
            "detail"
        );
        #[cfg(unix)]
        assert!(!dst.join("link.txt").exists());

        std::fs::write(src.join("MEMORY.md"), "# v2").unwrap();
        assert!(copy_memory_dir(&src, &dst));
        assert_eq!(
            std::fs::read_to_string(dst.join("MEMORY.md")).unwrap(),
            "# v2"
        );
    }

    #[cfg(unix)]
    #[test]
    fn sync_workspace_filter_allows_tmp_only_when_inside_home() {
        let tmp_home = tempfile::tempdir_in("/tmp").unwrap();
        let inside_repo = tmp_home.path().join("work/alpha");
        let hidden_repo = tmp_home.path().join(".hidden/proj");
        std::fs::create_dir_all(&inside_repo).unwrap();
        std::fs::create_dir_all(&hidden_repo).unwrap();

        let outside_scratch = tempfile::tempdir_in("/tmp").unwrap();
        assert!(is_syncable_workspace_path(
            tmp_home.path(),
            &inside_repo.to_string_lossy()
        ));
        assert!(!is_syncable_workspace_path(
            tmp_home.path(),
            &hidden_repo.to_string_lossy()
        ));
        assert!(!is_syncable_workspace_path(
            tmp_home.path(),
            &outside_scratch.path().to_string_lossy()
        ));
    }

    #[test]
    fn url_validation_enforces_loopback_on_local_and_blocks_metadata() {
        assert_eq!(
            validate_slot_url("http://127.0.0.1:11434/v1/", true).unwrap(),
            "http://127.0.0.1:11434/v1"
        );
        assert!(validate_slot_url("https://api.example.com/v1", true).is_err());
        assert!(validate_slot_url("http://169.254.169.254/latest", false).is_err());
        assert!(validate_slot_url("http://0177.0.0.1:11434/v1", true).is_err());
        assert!(validate_slot_url("http://0x7f000001:11434/v1", true).is_err());
        assert!(validate_slot_url("http://user:pass@api.openai.com/v1", false).is_err());
        assert!(validate_slot_url("ftp://127.0.0.1/v1", false).is_err());
    }

    #[tokio::test]
    async fn api_creates_checks_hot_reloads_and_deletes_without_leaking_secrets() {
        let (_tmp, st, app, store) = setup_test_app(BASE_ACCOUNTS, BASE_ROUTING).await;
        let auth = "Bearer master-tok-123";

        let app_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let app_addr = app_listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(app_listener, app).await.unwrap() });
        let base = format!("http://{app_addr}");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        // Start mock OpenAI-compatible server returning /v1/models 200 OK or 401.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mock_app = axum::Router::new().route(
            "/v1/models",
            axum::routing::get(|headers: HeaderMap| async move {
                if headers.get("authorization").and_then(|v| v.to_str().ok())
                    == Some("Bearer tok-demo-secret-value-123")
                {
                    (
                        StatusCode::OK,
                        Json(json!({ "data": [{ "id": "mock-model" }] })),
                    )
                        .into_response()
                } else {
                    StatusCode::UNAUTHORIZED.into_response()
                }
            }),
        );
        tokio::spawn(async move { axum::serve(listener, mock_app).await.unwrap() });

        // 1. Create HTTP API slot -> secret lands in MemoryStore ONLY, never in accounts.local.toml.
        let body = json!({
            "id": "openai-custom",
            "kind": "http_api",
            "provider": "openai-compat",
            "model": "gpt-test",
            "base_url": format!("http://{addr}/v1"),
            "api_key": "tok-demo-secret-value-123",
            "roles": ["chat", "coder"],
            "make_primary": true
        });
        let resp = client
            .post(format!("{base}/api/v1/accounts"))
            .header("Authorization", auth)
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CREATED);

        let local_toml =
            std::fs::read_to_string(st.config_dir.join("accounts.local.toml")).unwrap();
        assert!(!local_toml.contains("tok-demo-secret-value-123"));
        assert!(local_toml.contains("nexus:openai-custom_api_key"));
        assert_eq!(
            store
                .get(&"nexus:openai-custom_api_key".parse().unwrap())
                .unwrap()
                .expose(),
            "tok-demo-secret-value-123"
        );
        assert!(
            st.router
                .config()
                .accounts
                .slots
                .contains_key("openai-custom")
        );
        assert_eq!(
            nexus_router::resolve_route(&st.router.config(), &RouteQuery::role("chat")).unwrap()[0]
                .slot_id,
            "openai-custom"
        );

        // 2. Reject SSRF metadata IP and non-loopback local URLs.
        let bad_meta = client
            .post(format!("{base}/api/v1/accounts"))
            .header("Authorization", auth)
            .header("Content-Type", "application/json")
            .body(
                json!({
                    "id": "meta-bad",
                    "kind": "http_api",
                    "provider": "openai-compat",
                    "model": "m",
                    "base_url": "http://169.254.169.254/latest",
                    "api_key": "tok-other-123",
                })
                .to_string(),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(bad_meta.status(), StatusCode::BAD_REQUEST);

        let bad_local = client
            .post(format!("{base}/api/v1/accounts"))
            .header("Authorization", auth)
            .header("Content-Type", "application/json")
            .body(
                json!({
                    "id": "local-bad",
                    "kind": "local",
                    "model": "qwen",
                    "base_url": "http://10.0.0.5:11434/v1",
                })
                .to_string(),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(bad_local.status(), StatusCode::BAD_REQUEST);

        // 3. GET /api/v1/accounts returns summary without any secret string.
        let list_resp = client
            .get(format!("{base}/api/v1/accounts"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap();
        assert_eq!(list_resp.status(), StatusCode::OK);
        let list_text = list_resp.text().await.unwrap();
        assert!(!list_text.contains("tok-demo-secret-value-123"));
        let list_val: Value = serde_json::from_str(&list_text).unwrap();
        assert_eq!(list_val["accounts"].as_array().unwrap().len(), 2);

        // 4. POST /api/v1/accounts/openai-custom/check hits Mock /v1/models and reports ready.
        let chk_resp = client
            .post(format!("{base}/api/v1/accounts/openai-custom/check"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap();
        assert_eq!(chk_resp.status(), StatusCode::OK);
        let chk_val = read_json_body(chk_resp).await;
        assert_eq!(chk_val["ok"], true);
        assert_eq!(chk_val["status"], "ready");

        // 5. Add a local slot, verify bad API key check gets auth_failed, and test 409 sole-role guard.
        let ok_local = client
            .post(format!("{base}/api/v1/accounts"))
            .header("Authorization", auth)
            .header("Content-Type", "application/json")
            .body(
                json!({
                    "id": "local-ollama",
                    "kind": "local",
                    "model": "qwen3:8b",
                    "base_url": "http://127.0.0.1:11434/v1",
                    "roles": ["chat"]
                })
                .to_string(),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(ok_local.status(), StatusCode::CREATED);

        // Overwrite secret with bad key -> check returns auth_failed (ok: false).
        store
            .set(
                &"nexus:openai-custom_api_key".parse().unwrap(),
                &Secret::new("tok-wrong-123"),
            )
            .unwrap();
        let bad_chk = client
            .post(format!("{base}/api/v1/accounts/openai-custom/check"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap();
        let bad_chk_val = read_json_body(bad_chk).await;
        assert_eq!(bad_chk_val["ok"], false);
        assert_eq!(bad_chk_val["status"], "auth_failed");

        // 6. DELETE removes openai-custom and deletes unshared keyring entry.
        let del_resp = client
            .delete(format!("{base}/api/v1/accounts/openai-custom"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap();
        assert_eq!(del_resp.status(), StatusCode::OK);
        assert!(
            !st.router
                .config()
                .accounts
                .slots
                .contains_key("openai-custom")
        );
        assert!(
            store
                .get(&"nexus:openai-custom_api_key".parse().unwrap())
                .is_err()
        );

        // 7. Attempting to delete primary-cli while it is the sole slot in `coder` returns 409.
        let conflict_resp = client
            .delete(format!("{base}/api/v1/accounts/primary-cli"))
            .header("Authorization", auth)
            .send()
            .await
            .unwrap();
        assert_eq!(conflict_resp.status(), StatusCode::CONFLICT);

        // 8. Non-master paired device gets 403 FORBIDDEN; unauthenticated gets 401.
        let pair_code = st.remote.issue_pair_code("tailscale").unwrap();
        let paired_tok = st.remote.redeem_pair_code(&pair_code, "phone").unwrap();
        let non_master = client
            .get(format!("{base}/api/v1/accounts"))
            .header("Authorization", format!("Bearer {paired_tok}"))
            .send()
            .await
            .unwrap();
        assert_eq!(non_master.status(), StatusCode::FORBIDDEN);

        let unauth = client
            .get(format!("{base}/api/v1/accounts"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn isolated_cli_account_creation_creates_profile_and_syncs_projects() {
        let (tmp, st, _app, _store) = setup_test_app(BASE_ACCOUNTS, BASE_ROUTING).await;
        let fake_home = tmp.path().join("fake_home");
        let repo = fake_home.join("work/sample-app");
        std::fs::create_dir_all(&repo).unwrap();
        let slug = claude_project_slug(&repo.to_string_lossy());
        let dev_mem = fake_home
            .join(".claude/projects")
            .join(&slug)
            .join("memory");
        std::fs::create_dir_all(&dev_mem).unwrap();
        std::fs::write(dev_mem.join("MEMORY.md"), "# dev mem").unwrap();
        std::fs::write(
            fake_home.join(".claude.json"),
            serde_json::to_string(&json!({
                "projects": { repo.to_string_lossy(): { "hasTrustDialogAccepted": true } }
            }))
            .unwrap(),
        )
        .unwrap();

        let resp = create_account_with_home(
            &st,
            &fake_home,
            CreateAccountRequest {
                id: None,
                kind: ProviderKind::CliSub,
                driver: Some("claude-code".to_owned()),
                binary: Some("claude".to_owned()),
                profile_mode: Some("isolated".to_owned()),
                profile_slug: Some("qa".to_owned()),
                profile_dir: None,
                share_from_default: Some(true),
                provider: None,
                model_family: None,
                model: None,
                base_url: None,
                api_key: None,
                quota_pool: None,
                weight: None,
                max_concurrency: None,
                daily_cap_usd: None,
                window_5h_call_cap: None,
                daily_call_cap: None,
                roles: vec!["chat".to_owned()],
                make_primary: false,
            },
        )
        .await;
        assert_eq!(resp.status(), StatusCode::CREATED);

        let cfg = st.router.config();
        let slot = &cfg.accounts.slots["claude-qa"];
        assert_eq!(slot.profile_dir.as_deref(), Some("~/.claude-qa"));
        let pm_json: Value = serde_json::from_str(
            &std::fs::read_to_string(fake_home.join(".claude-qa/.claude.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            pm_json["projects"][repo.to_string_lossy().as_ref()]["hasTrustDialogAccepted"],
            true
        );
        assert_eq!(
            std::fs::read_to_string(
                fake_home
                    .join(".claude-qa/projects")
                    .join(&slug)
                    .join("memory/MEMORY.md")
            )
            .unwrap(),
            "# dev mem"
        );
    }
}
