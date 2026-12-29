//! Typed `accounts.toml` and `routing.toml` (ARCHITECTURE §2.4).

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::{ProviderKind, UnknownVariant};

literal_enum! {
    /// HTTP wire protocol of a slot. DeepSeek, OpenRouter, OpenAI, MLX and
    /// Ollama are all `openai-compat` with a `base_url`.
    Provider {
        Anthropic => "anthropic",
        Gemini => "gemini",
        OpenAiCompat => "openai-compat",
    }
}

literal_enum! {
    /// `[roles.<role>].strategy`.
    Strategy {
        CheapestHealthy => "cheapest_healthy",
        SubscriptionFirst => "subscription_first",
        DifferentFamilyThanAuthor => "different_family_than_author",
        FastReliable => "fast_reliable",
        RoundRobin => "round_robin",
        LeastRecentlyUsed => "least_recently_used",
        DiluteQuota => "dilute_quota",
    }
}

/// Reference to a secret in the OS credential store, written `"<service>:<account>"`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct KeyRef {
    service: String,
    account: String,
}

/// A `key_ref` string that is not `"<service>:<account>"` with both parts non-empty.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid key_ref {0:?}: expected \"<service>:<account>\"")]
pub struct InvalidKeyRef(pub String);

impl KeyRef {
    pub fn service(&self) -> &str {
        &self.service
    }

    pub fn account(&self) -> &str {
        &self.account
    }
}

impl FromStr for KeyRef {
    type Err = InvalidKeyRef;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.split_once(':') {
            Some((service, account)) if !service.is_empty() && !account.is_empty() => Ok(Self {
                service: service.to_owned(),
                account: account.to_owned(),
            }),
            _ => Err(InvalidKeyRef(s.to_owned())),
        }
    }
}

impl TryFrom<String> for KeyRef {
    type Error = InvalidKeyRef;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl fmt::Display for KeyRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.service, self.account)
    }
}

impl Serialize for KeyRef {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// One `[slots.<slot_id>]` table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotSpec {
    pub kind: ProviderKind,
    pub model_family: String,
    pub model: String,
    pub driver: Option<String>,
    pub binary: Option<String>,
    pub provider: Option<Provider>,
    pub key_ref: Option<KeyRef>,
    /// Required for `openai-compat`; for `anthropic`/`gemini` the adapter
    /// defaults to the official endpoint when absent.
    pub base_url: Option<String>,
    pub max_concurrency: Option<u32>,
    pub cooldown_default_sec: Option<u64>,
    pub daily_cap_usd: Option<f64>,
    /// Optional profile/config directory for multi-account CLI subscriptions
    /// (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `GEMINI_CLI_HOME`).
    pub profile_dir: Option<String>,
    /// Optional extra CLI flags appended to the driver's default command.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_args: Vec<String>,
    /// Logical upstream subscription / billing pool shared across slots
    /// (e.g. `"antigravity"`, `"claude-cli"`, `"codex-cli"`, `"local"`).
    /// Used by `dilute_quota` to spread load across independent plan limits.
    #[serde(default)]
    pub quota_pool: Option<String>,
    /// Relative traffic share weight for `dilute_quota` (defaults to 100).
    #[serde(default)]
    pub weight: Option<u32>,
    /// Soft rolling 5-hour call cap before deprioritizing this slot in favor of other pools.
    #[serde(default)]
    pub window_5h_call_cap: Option<u64>,
    /// Soft rolling 24-hour call cap before deprioritizing this slot.
    #[serde(default)]
    pub daily_call_cap: Option<u64>,
    /// Soft rolling 24-hour token cap (in + out) before deprioritizing this slot.
    #[serde(default)]
    pub daily_token_cap: Option<u64>,
    /// Optional USD cost per 1M input tokens (used for `http_api` spend tracking & `daily_cap_usd`).
    #[serde(default)]
    pub cost_per_1m_in: Option<f64>,
    /// Optional USD cost per 1M output tokens (used for `http_api` spend tracking & `daily_cap_usd`).
    #[serde(default)]
    pub cost_per_1m_out: Option<f64>,
    /// Optional extra environment variables injected into the CLI child process.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

impl SlotSpec {
    /// Effective quota pool identifier: explicit `quota_pool`, else CLI driver
    /// or HTTP provider, else the slot id itself.
    pub fn effective_quota_pool<'a>(&'a self, slot_id: &'a str) -> &'a str {
        if let Some(pool) = self
            .quota_pool
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return pool;
        }
        if let Some(drv) = self
            .driver
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return drv;
        }
        if let Some(prov) = self.provider {
            return prov.as_str();
        }
        slot_id
    }

    pub fn effective_weight(&self) -> u32 {
        self.weight.unwrap_or(100).max(1)
    }

    pub fn estimate_cost_usd(&self, tokens_in: u64, tokens_out: u64) -> f64 {
        let in_rate = self.cost_per_1m_in.unwrap_or(0.0).max(0.0);
        let out_rate = self.cost_per_1m_out.unwrap_or(0.0).max(0.0);
        (tokens_in as f64 / 1_000_000.0) * in_rate + (tokens_out as f64 / 1_000_000.0) * out_rate
    }
}

/// `accounts.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Accounts {
    pub slots: BTreeMap<String, SlotSpec>,
}

/// `[global]` in `routing.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlobalRouting {
    pub max_delegation_depth: u32,
    pub max_review_rounds: u32,
    pub default_task_budget_usd: f64,
}

/// One `[roles.<role>]` table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleSpec {
    pub strategy: Strategy,
    /// Ordered slot ids.
    pub chain: Vec<String>,
}

/// `routing.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Routing {
    pub global: GlobalRouting,
    pub roles: BTreeMap<String, RoleSpec>,
}

/// `[memory]` section of `memory.toml`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryConfig {
    pub vault_path: Option<String>,
    pub hermes_memories_dir: Option<String>,
    #[serde(default = "default_max_context_chars")]
    pub max_context_chars: usize,
    #[serde(default = "default_compaction_trigger_messages")]
    pub compaction_trigger_messages: usize,
    #[serde(default = "default_compaction_role")]
    pub compaction_role: String,
    #[serde(default = "default_recall_limit")]
    pub recall_limit: usize,
}

fn default_max_context_chars() -> usize {
    24_000
}

fn default_compaction_trigger_messages() -> usize {
    16
}

fn default_compaction_role() -> String {
    "triage".to_owned()
}

fn default_recall_limit() -> usize {
    5
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            vault_path: None,
            hermes_memories_dir: None,
            max_context_chars: default_max_context_chars(),
            compaction_trigger_messages: default_compaction_trigger_messages(),
            compaction_role: default_compaction_role(),
            recall_limit: default_recall_limit(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct MemoryFile {
    memory: MemoryConfig,
}

impl MemoryConfig {
    /// Loads `memory.{local,plain,example}.toml` when present, else returns defaults.
    pub fn load_optional(config_dir: &Path) -> Result<Self, ConfigError> {
        match load_file::<MemoryFile>(config_dir, "memory") {
            Ok((f, _)) => Ok(f.memory),
            Err(ConfigError::NotFound { .. }) => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }
}

/// `[tiers]` in `policies.toml`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TiersConfig {
    #[serde(default)]
    pub tier0_auto: Vec<String>,
    #[serde(default)]
    pub tier1_sandbox: Vec<String>,
    #[serde(default)]
    pub tier2_require_approval: Vec<String>,
}

impl Default for TiersConfig {
    fn default() -> Self {
        Self {
            tier0_auto: [
                "fs.read",
                "fs.search",
                "fs.list",
                "git.status",
                "git.diff",
                "pc.screenshot",
                "pc.sysinfo",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            tier1_sandbox: [
                "fs.write_worktree",
                "cli.run_tests",
                "shell.exec_safe",
                "browser.navigate_isolated",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            tier2_require_approval: [
                "git.push",
                "git.merge_main",
                "shell.exec_outside_worktree",
                "pc.input_control",
                "whatsapp.send_external",
                "fs.delete_recursive",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
        }
    }
}

/// `[dlp]` in `policies.toml`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DlpConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub block_on_private_key: bool,
    #[serde(default = "default_redact_patterns")]
    pub redact_patterns: Vec<String>,
}

fn default_true() -> bool {
    true
}

fn default_redact_patterns() -> Vec<String> {
    ["env_secrets", "bearer_jwt", "aws_keys", "credit_cards"]
        .into_iter()
        .map(String::from)
        .collect()
}

impl Default for DlpConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            block_on_private_key: true,
            redact_patterns: default_redact_patterns(),
        }
    }
}

/// `[network]` in `policies.toml`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkConfig {
    #[serde(default = "default_bind_addr")]
    pub bind_addr: String,
    /// Optional allowlist of Tailscale user logins (e.g. `["user@example.com"]`)
    /// permitted to bootstrap a dashboard session via `POST /api/v1/auth/tailscale`
    /// when requests arrive through a private `tailscale serve` proxy.
    /// Empty by default (disabled).
    #[serde(default)]
    pub tailscale_allowed_users: Vec<String>,
    /// Optional allowlist of Tailscale HTTPS hosts (e.g. `["host.ts.net:4747"]`).
    /// When non-empty, `X-Forwarded-Host` / `Host` must match an allowed entry.
    #[serde(default)]
    pub tailscale_allowed_hosts: Vec<String>,
    /// Required high-entropy secret (>= 32 chars) mounted exclusively in the
    /// private `tailscale serve` proxy target (`/api/v1/auth/tailscale/<secret>`)
    /// so loopback callers cannot spoof `Tailscale-User-Login` headers.
    #[serde(default)]
    pub tailscale_proxy_secret: Option<String>,
}

fn default_bind_addr() -> String {
    "127.0.0.1:4747".to_owned()
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            bind_addr: default_bind_addr(),
            tailscale_allowed_users: Vec::new(),
            tailscale_allowed_hosts: Vec::new(),
            tailscale_proxy_secret: None,
        }
    }
}

/// Typed `policies.toml`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PoliciesConfig {
    #[serde(default)]
    pub tiers: TiersConfig,
    #[serde(default)]
    pub dlp: DlpConfig,
    #[serde(default)]
    pub network: NetworkConfig,
}

impl PoliciesConfig {
    /// Loads `policies.{local,plain,example}.toml` when present, else defaults.
    pub fn load_optional(config_dir: &Path) -> Result<Self, ConfigError> {
        match load_file::<Self>(config_dir, "policies") {
            Ok((p, _)) => Ok(p),
            Err(ConfigError::NotFound { .. }) => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }
}

/// One `[projects.<id>]` entry in `projects.toml`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSpec {
    pub repo_path: String,
    pub test_cmd: Option<String>,
    pub lint_cmd: Option<String>,
    /// Optional per-role slot chain overrides for this project.
    #[serde(default)]
    pub role_overrides: BTreeMap<String, Vec<String>>,
}

/// Typed `projects.toml`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectsConfig {
    #[serde(default)]
    pub projects: BTreeMap<String, ProjectSpec>,
}

impl ProjectsConfig {
    /// Loads `projects.{local,plain,example}.toml` when present, else empty map.
    pub fn load_optional(config_dir: &Path) -> Result<Self, ConfigError> {
        match load_file::<Self>(config_dir, "projects") {
            Ok((p, _)) => Ok(p),
            Err(ConfigError::NotFound { .. }) => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }
}

/// One `[servers.<name>]` stdio MCP server entry in `mcp.toml`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpServerSpec {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Tool names on this server classified as read-only Tier 0.
    #[serde(default)]
    pub tier0_tools: Vec<String>,
    /// Tool names on this server classified as sandboxed Tier 1.
    #[serde(default)]
    pub tier1_tools: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// Typed `mcp.toml`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpConfig {
    #[serde(default)]
    pub servers: BTreeMap<String, McpServerSpec>,
}

impl McpConfig {
    /// Loads `mcp.{local,plain,example}.toml` when present, else empty map.
    pub fn load_optional(config_dir: &Path) -> Result<Self, ConfigError> {
        match load_file::<Self>(config_dir, "mcp") {
            Ok((m, _)) => Ok(m),
            Err(ConfigError::NotFound { .. }) => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }
}

/// Validated `accounts` + `routing`, with the files they came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub accounts: Accounts,
    pub routing: Routing,
    pub accounts_path: PathBuf,
    pub routing_path: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("no {name} config in {}: expected {name}.local.toml, {name}.toml or {name}.example.toml", dir.display())]
    NotFound { name: String, dir: PathBuf },
    #[error("cannot read {}: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot parse {}: {source}", path.display())]
    Parse {
        path: PathBuf,
        source: toml::de::Error,
    },
    #[error("invalid config:\n  {}", .0.join("\n  "))]
    Invalid(Vec<String>),
}

/// First existing file among `<name>.local.toml`, `<name>.toml`,
/// `<name>.example.toml` in `config_dir`. Whole-file choice, no merging.
pub fn find_config_file(config_dir: &Path, name: &str) -> Result<PathBuf, ConfigError> {
    ["local.toml", "toml", "example.toml"]
        .iter()
        .map(|ext| config_dir.join(format!("{name}.{ext}")))
        .find(|p| p.is_file())
        .ok_or_else(|| ConfigError::NotFound {
            name: name.to_owned(),
            dir: config_dir.to_path_buf(),
        })
}

fn load_file<T: serde::de::DeserializeOwned>(
    config_dir: &Path,
    name: &str,
) -> Result<(T, PathBuf), ConfigError> {
    let path = find_config_file(config_dir, name)?;
    let text = std::fs::read_to_string(&path).map_err(|source| ConfigError::Io {
        path: path.clone(),
        source,
    })?;
    let value = toml::from_str(&text).map_err(|source| ConfigError::Parse {
        path: path.clone(),
        source,
    })?;
    Ok((value, path))
}

impl Config {
    /// Loads and validates `accounts` and `routing` from `config_dir`.
    pub fn load(config_dir: &Path) -> Result<Self, ConfigError> {
        let (accounts, accounts_path) = load_file(config_dir, "accounts")?;
        let (routing, routing_path) = load_file(config_dir, "routing")?;
        validate(&accounts, &routing).map_err(ConfigError::Invalid)?;
        Ok(Self {
            accounts,
            routing,
            accounts_path,
            routing_path,
        })
    }
}

/// Cross-checks both files; returns every problem found, each naming its slot or role.
pub fn validate(accounts: &Accounts, routing: &Routing) -> Result<(), Vec<String>> {
    let mut problems = Vec::new();

    for (id, s) in &accounts.slots {
        let mut need = |ok: bool, what: &str| {
            if !ok {
                problems.push(format!("slot `{id}`: {what}"));
            }
        };
        match s.kind {
            ProviderKind::HttpApi => {
                need(
                    s.provider.is_some(),
                    "kind \"http_api\" requires `provider`",
                );
                need(s.key_ref.is_some(), "kind \"http_api\" requires `key_ref`");
            }
            ProviderKind::Local => {
                need(s.provider.is_some(), "kind \"local\" requires `provider`");
                need(s.base_url.is_some(), "kind \"local\" requires `base_url`");
            }
            ProviderKind::CliSub => {
                need(s.driver.is_some(), "kind \"cli_sub\" requires `driver`");
                need(s.binary.is_some(), "kind \"cli_sub\" requires `binary`");
            }
        }
        if s.provider == Some(Provider::OpenAiCompat) {
            need(
                s.base_url.is_some(),
                "provider \"openai-compat\" requires `base_url`",
            );
        }
        if let Some(url) = &s.base_url {
            need(
                url.starts_with("http://") || url.starts_with("https://"),
                "`base_url` must start with http:// or https://",
            );
        }
        if let Some(mc) = s.max_concurrency {
            need(mc > 0, "`max_concurrency` must be >= 1 when set");
        }
    }

    for (role, r) in &routing.roles {
        if r.chain.is_empty() {
            problems.push(format!("role `{role}`: `chain` is empty"));
        }
        for slot in &r.chain {
            if !accounts.slots.contains_key(slot) {
                problems.push(format!(
                    "role `{role}`: chain references unknown slot `{slot}`"
                ));
            }
        }
    }

    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_config_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config")
    }

    fn slot(toml_body: &str) -> Accounts {
        toml::from_str(&format!(
            "[slots.s]\nmodel_family = \"f\"\nmodel = \"m\"\n{toml_body}"
        ))
        .unwrap()
    }

    fn routing_with(chain: &str) -> Routing {
        toml::from_str(&format!(
            "[global]\nmax_delegation_depth = 2\nmax_review_rounds = 3\ndefault_task_budget_usd = 2.0\n\
             [roles.r]\nstrategy = \"fast_reliable\"\nchain = {chain}\n"
        ))
        .unwrap()
    }

    fn problems(accounts_body: &str) -> Vec<String> {
        validate(&slot(accounts_body), &routing_with("[\"s\"]"))
            .err()
            .unwrap_or_default()
    }

    #[test]
    fn repo_examples_load_and_validate() {
        // Copied so a developer's gitignored *.local.toml cannot shadow the examples.
        let dir = tempfile::tempdir().unwrap();
        for name in ["accounts", "routing", "memory"] {
            let file = format!("{name}.example.toml");
            std::fs::copy(repo_config_dir().join(&file), dir.path().join(&file)).unwrap();
        }
        let cfg = Config::load(dir.path()).unwrap();

        assert_eq!(cfg.accounts.slots.len(), 6);
        assert_eq!(
            cfg.accounts.slots["grok-sub-main"].driver.as_deref(),
            Some("grok-build")
        );
        assert_eq!(
            cfg.accounts.slots["gemini-sub-main"].driver.as_deref(),
            Some("antigravity-cli")
        );
        let gemini = &cfg.accounts.slots["gemini-flash-api"];
        assert_eq!(gemini.provider, Some(Provider::Gemini));
        assert_eq!(
            gemini.key_ref.as_ref().unwrap().to_string(),
            "nexus:gemini_api_key"
        );
        assert_eq!(
            cfg.routing.roles["reviewer"].strategy,
            Strategy::DifferentFamilyThanAuthor
        );
        assert_eq!(
            cfg.routing.roles["small_task"].strategy,
            Strategy::RoundRobin
        );
        assert!(cfg.accounts_path.ends_with("accounts.example.toml"));

        let mem = MemoryConfig::load_optional(dir.path()).unwrap();
        assert_eq!(mem.vault_path, None);
        assert_eq!(mem.compaction_role, "triage");
    }

    #[test]
    fn lookup_order_local_then_plain_then_example() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        assert!(matches!(
            find_config_file(p, "accounts"),
            Err(ConfigError::NotFound { .. })
        ));
        std::fs::write(p.join("accounts.example.toml"), "").unwrap();
        assert_eq!(
            find_config_file(p, "accounts").unwrap(),
            p.join("accounts.example.toml")
        );
        std::fs::write(p.join("accounts.toml"), "").unwrap();
        assert_eq!(
            find_config_file(p, "accounts").unwrap(),
            p.join("accounts.toml")
        );
        std::fs::write(p.join("accounts.local.toml"), "").unwrap();
        assert_eq!(
            find_config_file(p, "accounts").unwrap(),
            p.join("accounts.local.toml")
        );
    }

    #[test]
    fn http_api_requires_provider_and_key_ref() {
        let p = problems("kind = \"http_api\"");
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p[0].contains("slot `s`") && p[0].contains("provider"));
        assert!(p[1].contains("key_ref"));
    }

    #[test]
    fn local_requires_provider_and_base_url_but_no_key() {
        let p = problems("kind = \"local\"");
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p[0].contains("provider"));
        assert_eq!(p[1], "slot `s`: kind \"local\" requires `base_url`");
        let p = problems("kind = \"local\"\nprovider = \"anthropic\"");
        assert_eq!(
            p,
            vec!["slot `s`: kind \"local\" requires `base_url`".to_owned()]
        );
        assert!(
            problems("kind = \"local\"\nprovider = \"gemini\"\nbase_url = \"http://127.0.0.1:9\"")
                .is_empty()
        );
    }

    #[test]
    fn cli_sub_requires_driver_and_binary() {
        let p = problems("kind = \"cli_sub\"");
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p[0].contains("driver") && p[1].contains("binary"));
    }

    #[test]
    fn openai_compat_requires_base_url() {
        let p =
            problems("kind = \"http_api\"\nprovider = \"openai-compat\"\nkey_ref = \"nexus:k\"");
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].contains("openai-compat") && p[0].contains("base_url"));
    }

    #[test]
    fn base_url_allowed_on_any_kind_but_must_be_http() {
        let ok = "kind = \"http_api\"\nprovider = \"anthropic\"\nkey_ref = \"nexus:k\"\n";
        assert!(problems(&format!("{ok}base_url = \"http://127.0.0.1:9/\"")).is_empty());
        assert!(
            problems(
                "kind = \"cli_sub\"\ndriver = \"d\"\nbinary = \"b\"\nbase_url = \"https://x\""
            )
            .is_empty()
        );
        let p = problems(&format!("{ok}base_url = \"ftp://x\""));
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].contains("http://"));
    }

    #[test]
    fn key_ref_parsing() {
        let k: KeyRef = "nexus:gemini_api_key".parse().unwrap();
        assert_eq!((k.service(), k.account()), ("nexus", "gemini_api_key"));
        for bad in ["nexus", ":acct", "svc:", ""] {
            assert!(bad.parse::<KeyRef>().is_err(), "{bad}");
        }
        let err = toml::from_str::<Accounts>(
            "[slots.s]\nkind = \"http_api\"\nmodel_family = \"f\"\nmodel = \"m\"\nkey_ref = \"nokey\"",
        )
        .unwrap_err();
        assert!(err.to_string().contains("invalid key_ref"), "{err}");
    }

    #[test]
    fn unknown_provider_rejected() {
        let err = toml::from_str::<Accounts>(
            "[slots.s]\nkind = \"http_api\"\nmodel_family = \"f\"\nmodel = \"m\"\nprovider = \"deepseek\"",
        );
        assert!(err.is_err());
    }

    #[test]
    fn chain_must_be_non_empty_and_reference_known_slots() {
        let a = slot("kind = \"local\"\nprovider = \"gemini\"\nbase_url = \"http://127.0.0.1:9\"");
        let p = validate(&a, &routing_with("[]")).unwrap_err();
        assert_eq!(p, vec!["role `r`: `chain` is empty".to_owned()]);
        let p = validate(&a, &routing_with("[\"s\", \"ghost\"]")).unwrap_err();
        assert_eq!(
            p,
            vec!["role `r`: chain references unknown slot `ghost`".to_owned()]
        );
    }

    #[test]
    fn all_problems_reported_together() {
        let a: Accounts = toml::from_str(
            "[slots.a]\nkind = \"cli_sub\"\nmodel_family = \"f\"\nmodel = \"m\"\n\
             [slots.b]\nkind = \"http_api\"\nmodel_family = \"f\"\nmodel = \"m\"\n",
        )
        .unwrap();
        let p = validate(&a, &routing_with("[\"zzz\"]")).unwrap_err();
        assert_eq!(p.len(), 5, "{p:?}");
    }

    #[test]
    fn deny_unknown_fields_everywhere() {
        assert!(toml::from_str::<Accounts>(
            "[slots.s]\nkind = \"local\"\nmodel_family = \"f\"\nmodel = \"m\"\nprovidr = \"gemini\""
        )
        .is_err());
        assert!(toml::from_str::<Accounts>("extra = 1\n[slots]\n").is_err());
        let base = "[global]\nmax_delegation_depth = 2\nmax_review_rounds = 3\ndefault_task_budget_usd = 2.0\n";
        assert!(toml::from_str::<Routing>(&format!("{base}typo = 1\n[roles]\n")).is_err());
        assert!(
            toml::from_str::<Routing>(&format!(
                "{base}[roles.r]\nstrategy = \"fast_reliable\"\nchain = []\nchian = []\n"
            ))
            .is_err()
        );
        assert!(toml::from_str::<Routing>(&format!("{base}[roles]\n[other]\n")).is_err());
    }

    #[test]
    fn accounts_and_routing_roundtrip_toml_including_env() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["accounts", "routing", "memory"] {
            let file = format!("{name}.example.toml");
            std::fs::copy(repo_config_dir().join(&file), dir.path().join(&file)).unwrap();
        }
        let mut cfg = Config::load(dir.path()).unwrap();
        if let Some(first) = cfg.accounts.slots.values_mut().next() {
            first.env.insert("FOO".to_owned(), "bar".to_owned());
        }
        let acc_toml = toml::to_string_pretty(&cfg.accounts).unwrap();
        let rt_toml = toml::to_string_pretty(&cfg.routing).unwrap();
        let parsed_acc: Accounts = toml::from_str(&acc_toml).unwrap();
        let parsed_rt: Routing = toml::from_str(&rt_toml).unwrap();
        assert_eq!(parsed_acc, cfg.accounts);
        assert_eq!(parsed_rt, cfg.routing);
        validate(&parsed_acc, &parsed_rt).unwrap();
    }
}
