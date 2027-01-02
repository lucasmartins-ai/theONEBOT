//! First-run checklist: which coding CLIs are installed and signed in.
//!
//! Sign-in state comes only from each vendor's own status command. Credential
//! files are never read; a CLI without a status command reports `unknown`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::Json;
use axum::http::header::CACHE_CONTROL;
use axum::response::{IntoResponse, Response};
use nexus_harness::CliKind;
use nexus_protocol::os::{self, expand_tilde};
use serde::Serialize;
use serde_json::{Value, json};

const PROBE_TIMEOUT: Duration = Duration::from_secs(8);

const STRIPPED_API_KEY_ENVS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "XAI_API_KEY",
    "GROK_CODE_XAI_API_KEY",
];

#[derive(Clone, Debug, Serialize)]
pub struct CliSlotProbe {
    pub installed: bool,
    pub binary_path: Option<String>,
    pub version: Option<String>,
    pub login: LoginState,
    pub login_cmd: String,
    pub supports_browser_login: bool,
}

pub fn default_binary_for_driver(driver: &str) -> Option<&'static str> {
    match driver {
        "claude-code" => Some("claude"),
        "codex-cli" => Some("codex"),
        "antigravity-cli" => Some("agy"),
        "grok-build" => Some("grok"),
        "gemini-cli" => Some("gemini"),
        "hermes" => Some("hermes"),
        _ => None,
    }
}

pub fn supports_browser_login(driver: &str) -> bool {
    matches!(driver, "claude-code" | "codex-cli" | "antigravity-cli")
}

pub fn build_cli_env(
    driver: &str,
    profile_dir: Option<&str>,
    extra_env: &BTreeMap<String, String>,
) -> Vec<(String, String)> {
    let mut env = Vec::new();
    if let Some(dir) = profile_dir.map(str::trim).filter(|d| !d.is_empty())
        && let Some(kind) = CliKind::from_driver_key(driver)
    {
        env.push((kind.profile_env_var().to_owned(), expand_tilde(dir)));
    }
    for (k, v) in extra_env {
        env.push((k.clone(), expand_tilde(v)));
    }
    env
}

pub fn resolve_slot_binary(driver: &str, configured_binary: Option<&str>) -> Option<PathBuf> {
    let bin = configured_binary
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .or_else(|| default_binary_for_driver(driver))?;
    if bin.contains('/') || bin.contains('\\') {
        let p = PathBuf::from(expand_tilde(bin));
        p.is_file().then_some(p)
    } else {
        find_binary(bin)
    }
}

pub fn format_login_cmd(driver: &str, profile_dir: Option<&str>) -> String {
    let base = match driver {
        "claude-code" => "claude auth login",
        "codex-cli" => "codex login",
        "antigravity-cli" => "agy login",
        "grok-build" => "grok",
        "gemini-cli" => "gemini",
        other => other,
    };
    if let Some(dir) = profile_dir.map(str::trim).filter(|d| !d.is_empty())
        && let Some(kind) = CliKind::from_driver_key(driver)
    {
        let escaped = dir.replace('\'', "'\\''");
        return format!("{}='{}' {}", kind.profile_env_var(), escaped, base);
    }
    base.to_owned()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginState {
    LoggedIn,
    LoggedOut,
    Unknown,
}

struct CliSpec {
    id: &'static str,
    /// `driver` of this CLI's slots in `accounts.toml`.
    driver: &'static str,
    name: &'static str,
    bin: &'static str,
    docs_url: &'static str,
    install_unix: &'static str,
    install_windows: &'static str,
    login_cmd: &'static str,
    /// Vendor status command, when the CLI has one.
    status_args: Option<&'static [&'static str]>,
}

const CLIS: &[CliSpec] = &[
    CliSpec {
        id: "claude-code",
        driver: "claude-code",
        name: "Claude Code",
        bin: "claude",
        docs_url: "https://code.claude.com/docs/en/setup",
        install_unix: "curl -fsSL https://claude.ai/install.sh | bash",
        install_windows: "irm https://claude.ai/install.ps1 | iex",
        login_cmd: "claude",
        status_args: Some(&["auth", "status", "--json"]),
    },
    CliSpec {
        id: "codex-cli",
        driver: "codex-cli",
        name: "Codex",
        bin: "codex",
        docs_url: "https://github.com/openai/codex",
        install_unix: "npm install -g @openai/codex",
        install_windows: "npm install -g @openai/codex",
        login_cmd: "codex login",
        status_args: Some(&["login", "status"]),
    },
    CliSpec {
        id: "antigravity",
        driver: "antigravity-cli",
        name: "Antigravity (agy)",
        bin: "agy",
        docs_url: "https://antigravity.google/docs/cli/install",
        install_unix: "curl -fsSL https://antigravity.google/cli/install.sh | bash",
        install_windows: "irm https://antigravity.google/cli/install.ps1 -OutFile install.ps1; powershell -ExecutionPolicy Bypass -File .\\install.ps1; del install.ps1",
        login_cmd: "agy login",
        status_args: Some(&["login", "--status"]),
    },
    CliSpec {
        id: "grok-build",
        driver: "grok-build",
        name: "Grok Build",
        bin: "grok",
        docs_url: "https://docs.grok.com/build/overview",
        install_unix: "curl -fsSL https://x.ai/cli/unified/install.sh | bash",
        install_windows: "irm https://x.ai/cli/unified/install.ps1 | iex",
        login_cmd: "grok",
        status_args: None,
    },
];

/// Interprets a vendor status command. Only a yes/no leaves this function:
/// account names and emails in the output are dropped.
pub fn interpret_login(id: &str, exit_ok: bool, stdout: &str) -> LoginState {
    match id {
        "claude-code" => serde_json::from_str::<Value>(stdout.trim())
            .ok()
            .and_then(|v| v["loggedIn"].as_bool())
            .map_or(
                if exit_ok {
                    LoginState::Unknown
                } else {
                    LoginState::LoggedOut
                },
                |b| {
                    if b {
                        LoginState::LoggedIn
                    } else {
                        LoginState::LoggedOut
                    }
                },
            ),
        "codex-cli" => {
            let lower = stdout.to_ascii_lowercase();
            if lower.contains("not logged in") {
                LoginState::LoggedOut
            } else if lower.contains("logged in") {
                LoginState::LoggedIn
            } else {
                LoginState::Unknown
            }
        }
        // `agy login --status` exits 0 when signed in and 1 when not.
        "antigravity" => {
            if exit_ok {
                LoginState::LoggedIn
            } else {
                LoginState::LoggedOut
            }
        }
        _ => LoginState::Unknown,
    }
}

/// PATH plus the usual per-user install dirs, because a daemon started by
/// launchd/systemd gets a thin PATH.
#[cfg(not(windows))]
fn search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| {
            std::env::split_paths(&p)
                .filter(|d| d.is_absolute())
                .collect()
        })
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        for rel in [
            ".local/bin",
            ".bun/bin",
            ".npm-global/bin",
            ".cargo/bin",
            "bin",
        ] {
            dirs.push(home.join(rel));
        }
    }
    for d in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
        dirs.push(PathBuf::from(d));
    }
    dirs
}

/// The same lookup the drivers use, so what is listed here is what a chat starts.
#[cfg(windows)]
pub fn find_binary(name: &str) -> Option<PathBuf> {
    os::find_program(name)
}

#[cfg(not(windows))]
pub fn find_binary(name: &str) -> Option<PathBuf> {
    search_dirs()
        .into_iter()
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

async fn run_with_env(
    bin: &Path,
    args: &[&str],
    env: &[(String, String)],
    remove_env: &[&str],
) -> Option<(bool, String)> {
    let mut cmd = tokio::process::Command::from(os::command(bin));
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    for (key, val) in env {
        cmd.env(key, val);
    }
    for key in remove_env {
        cmd.env_remove(key);
    }
    let child = cmd.spawn().ok()?;
    let mut tree = os::ProcessTree::adopt(child.id());
    let out = tokio::time::timeout(PROBE_TIMEOUT, child.wait_with_output())
        .await
        .ok()?
        .ok()?;
    tree.release();
    Some((
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    ))
}

async fn run(bin: &Path, args: &[&str]) -> Option<(bool, String)> {
    run_with_env(bin, args, &[], &[]).await
}

pub async fn probe_cli_slot(
    driver: &str,
    binary: Option<&str>,
    profile_dir: Option<&str>,
    extra_env: &BTreeMap<String, String>,
) -> CliSlotProbe {
    let login_cmd = format_login_cmd(driver, profile_dir);
    let browser_login = supports_browser_login(driver);
    let Some(path) = resolve_slot_binary(driver, binary) else {
        return CliSlotProbe {
            installed: false,
            binary_path: None,
            version: None,
            login: LoginState::Unknown,
            login_cmd,
            supports_browser_login: browser_login,
        };
    };

    let spec = CLIS.iter().find(|c| c.driver == driver);
    let env = build_cli_env(driver, profile_dir, extra_env);
    let (version_out, login) = tokio::join!(run_with_env(&path, &["--version"], &[], &[]), async {
        let Some(spec) = spec else {
            return LoginState::Unknown;
        };
        match spec.status_args {
            Some(args) => match run_with_env(&path, args, &env, STRIPPED_API_KEY_ENVS).await {
                Some((ok, out)) => interpret_login(spec.id, ok, &out),
                None => LoginState::Unknown,
            },
            None => LoginState::Unknown,
        }
    });

    CliSlotProbe {
        installed: !matches!(version_out, Some((false, _))),
        binary_path: Some(path.display().to_string()),
        version: version_out.and_then(|(_, out)| first_version_line(&out)),
        login,
        login_cmd,
        supports_browser_login: browser_login,
    }
}

pub async fn reopen_slot_if_ready(st: &crate::state::DaemonState, slot_id: &str) {
    if let Err(e) = st
        .ledger
        .reopen_slot(slot_id, crate::state::now_secs())
        .await
    {
        tracing::warn!(slot = %slot_id, error = %e, "could not reopen slot after sign-in");
    }
}

fn first_version_line(s: &str) -> Option<String> {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.chars().take(60).collect())
}

async fn probe(spec: &CliSpec) -> Value {
    let install = if cfg!(windows) {
        spec.install_windows
    } else {
        spec.install_unix
    };
    let base = json!({
        "id": spec.id,
        "name": spec.name,
        "binary": spec.bin,
        "docs_url": spec.docs_url,
        "install_cmd": install,
        "login_cmd": spec.login_cmd,
    });
    let Some(path) = find_binary(spec.bin) else {
        let mut v = base;
        v["installed"] = json!(false);
        v["login"] = json!(LoginState::Unknown);
        return v;
    };
    let (version, login) = tokio::join!(run(&path, &["--version"]), async {
        match spec.status_args {
            Some(args) => match run(&path, args).await {
                Some((ok, out)) => interpret_login(spec.id, ok, &out),
                None => LoginState::Unknown,
            },
            None => LoginState::Unknown,
        }
    });
    let mut v = base;
    // A program that runs and fails here is a broken install: installing it
    // again is the fix. A slow one (`None`) gets the benefit of the doubt.
    v["installed"] = json!(!matches!(version, Some((false, _))));
    v["version"] = json!(version.and_then(|(_, out)| first_version_line(&out)));
    v["login"] = json!(login);
    v
}

pub async fn http_status(
    axum::extract::State(st): axum::extract::State<crate::state::DaemonState>,
    headers: axum::http::HeaderMap,
) -> Response {
    // Spawns several CLIs per call: only the computer itself may ask.
    if let Err(r) = crate::remote::require_master(&st, &headers) {
        return r;
    }
    let results = futures_join_all(CLIS.iter().map(probe).collect()).await;
    reopen_slots(&st, &results).await;
    (
        [(CACHE_CONTROL, "no-store")],
        Json(json!({ "clis": results, "os": std::env::consts::OS })),
    )
        .into_response()
}

/// A chat sent before signing in opens the slot's circuit for an hour. The
/// user signs in and checks again: let that slot be tried now. A CLI that
/// cannot report its login gets the try too, one failed call at worst. Slots
/// with their own profile or environment are left alone: the status is about
/// the default account.
async fn reopen_slots(st: &crate::state::DaemonState, results: &[Value]) {
    for (cli, status) in CLIS.iter().zip(results) {
        if status["installed"] != json!(true) || status["login"] == json!(LoginState::LoggedOut) {
            continue;
        }
        for (slot_id, spec) in &st.router.config().accounts.slots {
            if spec.driver.as_deref() != Some(cli.driver)
                || spec.profile_dir.is_some()
                || !spec.env.is_empty()
            {
                continue;
            }
            if let Err(e) = st
                .ledger
                .reopen_slot(slot_id, crate::state::now_secs())
                .await
            {
                tracing::warn!(slot = %slot_id, error = %e, "could not reopen slot after sign-in");
            }
        }
    }
}

async fn futures_join_all(
    futs: Vec<impl std::future::Future<Output = Value> + Send + 'static>,
) -> Vec<Value> {
    let handles: Vec<_> = futs.into_iter().map(tokio::spawn).collect();
    let mut out = Vec::with_capacity(handles.len());
    for h in handles {
        out.push(h.await.unwrap_or(Value::Null));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_status_json() {
        let on = r#"{"loggedIn":true,"authMethod":"claude.ai","email":"owner@example.com"}"#;
        assert_eq!(
            interpret_login("claude-code", true, on),
            LoginState::LoggedIn
        );
        let off = r#"{"loggedIn":false}"#;
        assert_eq!(
            interpret_login("claude-code", false, off),
            LoginState::LoggedOut
        );
        assert_eq!(
            interpret_login("claude-code", false, ""),
            LoginState::LoggedOut
        );
        assert_eq!(
            interpret_login("claude-code", true, "weird"),
            LoginState::Unknown
        );
    }

    #[test]
    fn codex_status_text() {
        assert_eq!(
            interpret_login("codex-cli", true, "Logged in using ChatGPT\n"),
            LoginState::LoggedIn
        );
        assert_eq!(
            interpret_login("codex-cli", false, "Not logged in\n"),
            LoginState::LoggedOut
        );
        assert_eq!(interpret_login("codex-cli", true, ""), LoginState::Unknown);
    }

    #[test]
    fn agy_exit_code_and_grok_unknown() {
        assert_eq!(
            interpret_login("antigravity", true, ""),
            LoginState::LoggedIn
        );
        assert_eq!(
            interpret_login("antigravity", false, ""),
            LoginState::LoggedOut
        );
        assert_eq!(
            interpret_login("grok-build", true, "x"),
            LoginState::Unknown
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn broken_install_counts_as_not_installed() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        for (name, body, installed) in [
            ("fine", "echo 1.2.3", true),
            ("broken", "echo 'missing vendor binary' >&2; exit 1", false),
        ] {
            let bin = dir.path().join(name);
            std::fs::write(&bin, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            // An absolute name makes `find_binary` return it as is.
            let spec = CliSpec {
                bin: Box::leak(bin.display().to_string().into_boxed_str()),
                status_args: None,
                ..CLIS[3]
            };
            assert_eq!(probe(&spec).await["installed"], json!(installed), "{name}");
        }
    }

    #[test]
    fn version_line_is_trimmed() {
        assert_eq!(
            first_version_line("\n  2.1.0 (Claude Code)\nextra").as_deref(),
            Some("2.1.0 (Claude Code)")
        );
        assert_eq!(first_version_line(""), None);
    }
}
