//! Deterministic Policy Engine enforcing Tier 0 / Tier 1 / Tier 2 tool
//! guardrails plus user-delegated `/auto` mode per thread/task.

use std::path::{Component, Path, PathBuf};

use nexus_protocol::{AutonomyMode, PoliciesConfig, PolicyTier};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyDecision {
    Allow {
        tier: PolicyTier,
        auto_approved: bool,
    },
    RequireApproval {
        tier: PolicyTier,
        reason: String,
    },
    Deny {
        reason: String,
    },
}

/// A scoped, optionally time-bounded `/auto` permission grant
/// (e.g. `scope_pattern = "browser.*"`, `"git.merge_main"`, or `"*"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeGrant {
    pub scope_pattern: String,
    pub expires_at: Option<i64>,
}

impl ScopeGrant {
    pub fn matches(&self, tool_name: &str, now_secs: i64) -> bool {
        if let Some(exp) = self.expires_at
            && exp <= now_secs
        {
            return false;
        }
        let pat = self.scope_pattern.trim();
        if pat.is_empty() {
            return false;
        }
        if pat == "*" || pat.eq_ignore_ascii_case("all") {
            return true;
        }
        if let Some(prefix) = pat.strip_suffix('*') {
            // Require a namespace boundary (`.` or `:`) and forbid internal wildcards
            // so `git*` cannot accidentally grant `github.delete`.
            if prefix.is_empty()
                || prefix.contains('*')
                || (!prefix.ends_with('.') && !prefix.ends_with(':'))
            {
                return false;
            }
            return tool_name.starts_with(prefix);
        }
        if pat.contains('*') {
            return false;
        }
        pat == tool_name
    }
}

#[derive(Debug, Clone)]
pub struct PolicyEngine {
    config: PoliciesConfig,
}

impl PolicyEngine {
    pub fn new(config: PoliciesConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &PoliciesConfig {
        &self.config
    }

    /// Classifies `tool_name` (failing closed to `Tier2RequireApproval` for
    /// unknown tools).
    pub fn tier_for(&self, tool_name: &str) -> PolicyTier {
        if self.config.tiers.tier0_auto.iter().any(|t| t == tool_name) {
            PolicyTier::Tier0Auto
        } else if self
            .config
            .tiers
            .tier1_sandbox
            .iter()
            .any(|t| t == tool_name)
        {
            PolicyTier::Tier1Sandbox
        } else {
            PolicyTier::Tier2RequireApproval
        }
    }

    /// Evaluates whether `tool_name` with `args_summary` may run under
    /// `autonomy` mode. Catastrophic commands are always denied even in
    /// `AutonomyMode::Auto`.
    pub fn evaluate(
        &self,
        tool_name: &str,
        args_summary: &str,
        autonomy: AutonomyMode,
    ) -> PolicyDecision {
        self.evaluate_with_grants(tool_name, args_summary, autonomy, &[], 0)
    }

    /// Like [`Self::evaluate`], also honoring active scoped `/auto` grants with TTL
    /// when `autonomy == AutonomyMode::Balanced`. Catastrophic commands remain
    /// hard-denied regardless of grants or mode.
    pub fn evaluate_with_grants(
        &self,
        tool_name: &str,
        args_summary: &str,
        autonomy: AutonomyMode,
        grants: &[ScopeGrant],
        now_secs: i64,
    ) -> PolicyDecision {
        if !is_readonly_tool(tool_name)
            && let Some(reason) = catastrophic_block(args_summary)
        {
            return PolicyDecision::Deny { reason };
        }

        let tier = self.tier_for(tool_name);
        match tier {
            PolicyTier::Tier0Auto | PolicyTier::Tier1Sandbox => PolicyDecision::Allow {
                tier,
                auto_approved: false,
            },
            PolicyTier::Tier2RequireApproval => match autonomy {
                AutonomyMode::Auto => PolicyDecision::Allow {
                    tier,
                    auto_approved: true,
                },
                AutonomyMode::Balanced => {
                    if grants.iter().any(|g| g.matches(tool_name, now_secs)) {
                        PolicyDecision::Allow {
                            tier,
                            auto_approved: true,
                        }
                    } else {
                        PolicyDecision::RequireApproval {
                            tier,
                            reason: format!("tool `{tool_name}` requires Tier 2 approval"),
                        }
                    }
                }
            },
        }
    }
}

/// Fail-closed exemption list: only pure read-only observation tools skip
/// catastrophic command-pattern scanning (preventing false positives when
/// reading files named e.g. `src/mkfs.rs`). Every mutating, shell, CLI, cron,
/// MCP, or unknown tool is scanned.
fn is_readonly_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "fs.read"
            | "fs.search"
            | "fs.list"
            | "memory.search"
            | "pc.sysinfo"
            | "pc.screenshot"
            | "browser.observe"
            | "browser.tabs"
            | "browser.status"
    )
}

fn is_catastrophic_target(target: &str, include_dot: bool) -> bool {
    let trimmed = target.trim_end_matches('/');
    target == "/"
        || target == "/*"
        || target == "/."
        || target == "/.."
        || target == "/*/"
        || trimmed.is_empty()
        || (include_dot && trimmed == ".")
        || trimmed == "/."
        || trimmed == "/.."
        || trimmed == "~"
        || trimmed == "~/*"
        || trimmed == "$home"
        || trimmed == "${home}"
        || trimmed == "$home/*"
        || trimmed == "${home}/*"
}

fn cmd_basename(tok: &str) -> &str {
    let clean = tok.trim_start_matches(['\\', '(', '`', '$']);
    clean.rsplit('/').next().unwrap_or(clean)
}

fn catastrophic_block(args: &str) -> Option<String> {
    let lower = args.to_ascii_lowercase();
    let normalized: String = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    const LITERAL_BLOCKED: &[(&str, &str)] = &[
        (":(){ :|:& };:", "fork bomb blocked"),
        ("mkfs.", "disk format command blocked"),
        ("diskutil erasedisk", "raw disk wipe blocked"),
        ("diskutil zerodisk", "raw disk wipe blocked"),
        ("dd if=/dev/zero of=/dev/disk", "raw disk wipe blocked"),
    ];
    for (pat, reason) in LITERAL_BLOCKED {
        if normalized.contains(pat) {
            return Some((*reason).to_owned());
        }
    }
    #[cfg(windows)]
    if let Some(reason) = windows_catastrophic_block(&lower) {
        return Some(reason.to_owned());
    }

    // Token-based checks across subshell/pipe/list segments.
    for segment in normalized.split([';', '|', '&', '\n']) {
        let cleaned_seg = segment.replace(['(', ')', '`'], " ");
        let tokens: Vec<&str> = cleaned_seg
            .split_whitespace()
            .map(|t| t.trim_matches(|c| c == '"' || c == '\''))
            .filter(|t| !t.is_empty())
            .collect();
        if tokens.is_empty() {
            continue;
        }
        // Raw block-device `dd` wipe regardless of argument order (`of=/dev/disk0`, `of=/dev/rdisk0`, etc.).
        if tokens.iter().any(|&t| cmd_basename(t) == "dd")
            && tokens.iter().any(|t| {
                t.starts_with("of=/dev/disk")
                    || t.starts_with("of=/dev/rdisk")
                    || t.starts_with("of=/dev/nvme")
                    || t.starts_with("of=/dev/sd")
                    || t.starts_with("of=/dev/hd")
            })
        {
            return Some("raw disk wipe blocked".to_owned());
        }
        // `mkfs` command token regardless of flag style (`mkfs -t ext4 ...`).
        if tokens.iter().any(|&t| {
            let b = cmd_basename(t);
            b == "mkfs" || b.starts_with("mkfs.")
        }) {
            return Some("disk format command blocked".to_owned());
        }
        // `find / ... -delete` or `find / ... -exec/-execdir rm -rf ...`
        if tokens.iter().any(|&t| cmd_basename(t) == "find")
            && tokens.iter().any(|&t| is_catastrophic_target(t, false))
            && (tokens.contains(&"-delete")
                || ((tokens.contains(&"-exec") || tokens.contains(&"-execdir"))
                    && tokens.iter().any(|&t| cmd_basename(t) == "rm")))
        {
            return Some("catastrophic recursive deletion blocked".to_owned());
        }

        let Some(rm_pos) = tokens.iter().position(|&t| cmd_basename(t) == "rm") else {
            continue;
        };
        let mut recursive = false;
        let mut force = false;
        let mut end_of_opts = false;
        let mut targets = Vec::new();
        for &tok in &tokens[rm_pos + 1..] {
            if !end_of_opts && tok == "--" {
                end_of_opts = true;
                continue;
            }
            if !end_of_opts && tok.starts_with("--") {
                if tok == "--recursive" {
                    recursive = true;
                } else if tok == "--force" {
                    force = true;
                }
                continue;
            }
            if !end_of_opts && tok.starts_with('-') && tok.len() > 1 {
                for ch in tok[1..].chars() {
                    if ch == 'r' {
                        recursive = true;
                    } else if ch == 'f' {
                        force = true;
                    }
                }
                continue;
            }
            targets.push(tok);
        }
        if recursive && force {
            if tokens[..rm_pos].iter().any(|&t| cmd_basename(t) == "xargs") {
                return Some("catastrophic recursive deletion blocked".to_owned());
            }
            for target in targets {
                if is_catastrophic_target(target, true) {
                    return Some("catastrophic recursive deletion blocked".to_owned());
                }
            }
        }
    }
    None
}

/// `cmd.exe` and PowerShell counterpart of the rules above, on lowercased text.
/// It is a second line of defence: on Windows every shell command also needs
/// approval (see [`classify_shell_command`]).
#[cfg(any(windows, test))]
fn windows_catastrophic_block(lower: &str) -> Option<&'static str> {
    const WIPE: [&str; 5] =
        ["diskpart", "format-volume", "clear-disk", "initialize-disk", "remove-partition"];
    const DELETE: [&str; 7] = ["rd", "rmdir", "del", "erase", "remove-item", "ri", "rm"];

    fn is_drive(t: &str) -> bool {
        t.len() == 2 && t.as_bytes()[0].is_ascii_alphabetic() && t.ends_with(':')
    }
    fn is_recursive(t: &str) -> bool {
        if let Some(flags) = t.strip_prefix('/') {
            return flags.split('/').any(|f| f == "s");
        }
        t.strip_prefix('-')
            .is_some_and(|f| !f.is_empty() && ("recurse".starts_with(f) || f == "rf" || f == "fr"))
    }
    fn is_root(t: &str) -> bool {
        const VARS: [&str; 6] =
            ["systemdrive", "systemroot", "windir", "userprofile", "homepath", "homedrive"];
        // `c:\windows\\..` is the drive: fold dots and repeated separators as Windows does.
        let mut parts: Vec<&str> = Vec::new();
        for part in t.split(['/', '\\']) {
            match part {
                ".." if parts.last().is_some_and(|p| !p.is_empty() && *p != ".." && !is_drive(p)) => {
                    parts.pop();
                }
                ".." if parts.last().is_some_and(|p| p.is_empty() || is_drive(p)) => {}
                "." | "" if !parts.is_empty() => {}
                part => parts.push(part),
            }
        }
        let path = parts.join("\\");
        let path = path.trim_end_matches("*.*").trim_end_matches('*').trim_end_matches('\\');
        if path.is_empty() {
            return t != "*" && t != "*.*";
        }
        if let (Some(drive), Some(rest)) = (path.get(..2), path.get(2..))
            && is_drive(drive)
        {
            return ["", "\\windows", "\\users"].contains(&rest)
                || rest.strip_prefix("\\users\\").is_some_and(|user| !user.contains('\\'));
        }
        [".", "..", "~", "$home", "%homedrive%%homepath%"].contains(&path)
            || VARS.iter().any(|v| path == format!("%{v}%") || path == format!("$env:{v}"))
    }

    // `^` is cmd.exe's escape character and is gone by the time the command runs.
    let text = lower.replace(['^', '{', '}'], "").replace(['(', ')'], " ");
    for segment in text.split([';', '|', '&', '`', '\n']) {
        let tokens: Vec<&str> = segment
            .split_whitespace()
            .map(|t| t.trim_matches(['"', '\'', ',']))
            .filter(|t| !t.is_empty())
            .collect();
        for (i, tok) in tokens.iter().enumerate() {
            // `rd/s/q` is one token, and so is `c:/windows/system32/format.com`.
            let file = tok.rsplit('\\').next().unwrap_or(tok);
            let is = |names: &[&str]| {
                [file.split('/').next(), file.rsplit('/').next()].into_iter().flatten().any(|n| {
                    let n = n.strip_suffix(".exe").or(n.strip_suffix(".com")).unwrap_or(n);
                    names.contains(&n)
                })
            };
            let rest = &tokens[i + 1..];
            if is(&WIPE) || (is(&["format"]) && rest.iter().any(|t| is_drive(t))) {
                return Some("disk format command blocked");
            }
            if is(&DELETE)
                && (file.split('/').skip(1).any(|f| f == "s") || rest.iter().any(|t| is_recursive(t)))
                && rest.iter().any(|t| !is_recursive(t) && is_root(t))
            {
                return Some("catastrophic recursive deletion blocked");
            }
        }
    }
    None
}

fn is_safe_scheduled_task_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 128
        && !slug.starts_with('-')
        && slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Returns `true` ONLY for `~/.claude/scheduled-tasks/<slug>/SKILL.md`
/// (resolved against `HOME` or literal `~`), keeping every other path under
/// `~/.claude` (`.env`, tokens, `.bridge-token`, keys, cookies, `*.pem`,
/// credentials, settings, subdirectories, etc.) blocked.
pub fn is_allowed_claude_scheduled_task_skill(path: &Path) -> bool {
    let home = nexus_protocol::os::home_var_os().map(PathBuf::from);
    is_allowed_claude_scheduled_task_skill_in_home(path, home.as_deref())
}

fn is_allowed_claude_scheduled_task_skill_lexical(path: &Path, home: Option<&Path>) -> bool {
    let Some(raw) = path.to_str() else {
        return false;
    };
    let raw = nexus_protocol::os::slashed(raw);
    if raw.ends_with('/') || raw.contains("//") || raw.contains('\\') {
        return false;
    }
    if path
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return false;
    }

    let rel = if let Ok(r) = path.strip_prefix("~") {
        Some(r)
    } else if let Some(h) = home {
        if let Ok(r) = path.strip_prefix(h) {
            Some(r)
        } else if let Ok(h_canon) = nexus_protocol::os::canonicalize(h)
            && let Ok(r) = path.strip_prefix(&h_canon)
        {
            Some(r)
        } else {
            None
        }
    } else {
        None
    };

    let Some(rel) = rel else {
        return false;
    };

    let mut comps = rel.components();
    let (
        Some(Component::Normal(c0)),
        Some(Component::Normal(c1)),
        Some(Component::Normal(c2)),
        Some(Component::Normal(c3)),
        None,
    ) = (
        comps.next(),
        comps.next(),
        comps.next(),
        comps.next(),
        comps.next(),
    )
    else {
        return false;
    };

    c0 == ".claude"
        && c1 == "scheduled-tasks"
        && c2.to_str().is_some_and(is_safe_scheduled_task_slug)
        && c3 == "SKILL.md"
}

fn is_allowed_claude_scheduled_task_skill_in_home(path: &Path, home: Option<&Path>) -> bool {
    if !is_allowed_claude_scheduled_task_skill_lexical(path, home) {
        return false;
    }

    // If the path resolves on disk (including a symlink or broken symlink), require
    // the canonical target to be a non-directory file still inside the narrow allowlist.
    let disk_path = if let Ok(rel) = path.strip_prefix("~") {
        let Some(h) = home else {
            return false;
        };
        h.join(rel)
    } else {
        path.to_path_buf()
    };

    match std::fs::symlink_metadata(&disk_path) {
        Ok(meta) => {
            if meta.is_dir() {
                return false;
            }
            let Ok(canon) = nexus_protocol::os::canonicalize(&disk_path) else {
                return false;
            };
            if !canon.is_file() || !is_allowed_claude_scheduled_task_skill_lexical(&canon, home) {
                return false;
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return false,
    }
    true
}

/// Classification of an ad-hoc shell command for Tier 1 (`shell.exec_safe`) vs
/// Tier 2 (`shell.exec_outside_worktree`) gating. Catastrophic commands remain
/// unconditionally denied by [`PolicyEngine::evaluate_with_grants`] regardless.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellRisk {
    /// Verified read-only / local inspection command (runs autonomously in Balanced).
    SafeReadOnly,
    /// Mutating, destructive, external, script-executing, secret-touching, or
    /// unrecognized shell construct (requires Tier 2 human approval).
    RequiresApproval,
}

/// Fail-closed classifier for ad-hoc `/bin/sh -c` commands.
/// Returns `ShellRisk::SafeReadOnly` ONLY when every command segment in the
/// pipeline/chain is a known read-only diagnostic/query command, contains no
/// output redirection (except `2>/dev/null` and `2>&1`), no command/process
/// substitution, and does not reference sensitive credential paths.
pub fn classify_shell_command(command: &str) -> ShellRisk {
    // The classifier reads POSIX shell syntax. `cmd.exe` quotes and expands by
    // other rules, so there nothing counts as verified read-only.
    if cfg!(windows) {
        return ShellRisk::RequiresApproval;
    }
    let trimmed = command.trim();
    if trimmed.is_empty() || catastrophic_block(trimmed).is_some() {
        return ShellRisk::RequiresApproval;
    }
    if references_sensitive_path(trimmed) {
        return ShellRisk::RequiresApproval;
    }
    let Some(segments) = split_safe_shell_segments(trimmed) else {
        return ShellRisk::RequiresApproval;
    };
    // Again word by word with the quotes gone: `~/.s''sh/key`, and `.ssh/key` after a `cd`.
    if segments.is_empty() || segments.iter().flatten().any(|t| names_secret(&format!("/{t}"))) {
        return ShellRisk::RequiresApproval;
    }
    if segments.iter().all(|seg| is_safe_segment(seg, 0)) {
        ShellRisk::SafeReadOnly
    } else {
        ShellRisk::RequiresApproval
    }
}

fn references_sensitive_path(cmd: &str) -> bool {
    names_secret(cmd) || references_disallowed_claude_path(cmd)
}

fn names_secret(cmd: &str) -> bool {
    let lower = cmd
        .to_ascii_lowercase()
        .replace("${home}/", "~/")
        .replace("$home/", "~/");
    const SENSITIVE_SUBSTRINGS: &[&str] = &[
        "/.ssh",
        "~/.ssh",
        "/.gnupg",
        "~/.gnupg",
        "/.aws",
        "~/.aws",
        "/.kube",
        "~/.kube",
        "/.docker",
        "~/.docker",
        "/.config/gh",
        "~/.config/gh",
        "/.codex",
        "~/.codex",
        "/.gemini",
        "~/.gemini",
        "/.hermes/whatsapp",
        "~/.hermes/whatsapp",
        "/library/keychains",
        ".daemon-token",
        ".bridge-token",
        "bridge.token",
        ".netrc",
        ".npmrc",
        ".pypirc",
        ".git-credentials",
        ".zsh_history",
        ".bash_history",
        ".local.toml",
        "id_rsa",
        "id_ed25519",
        "auth.json",
        ".credentials.json",
        "oauth_creds.json",
        "whatsapp.db",
        "group.net.whatsapp",
        "/etc/shadow",
        "/etc/sudoers",
    ];
    if SENSITIVE_SUBSTRINGS.iter().any(|p| lower.contains(p)) || crate::secrets::names_secret_store(&lower) {
        return true;
    }
    // Check `.env`, `.env.*`, `.pem`, `.key`, `.p12` on token/path boundaries so
    // benign substrings (e.g. `keyword`, `monkey`, `environment`) do not false-positive.
    for raw in lower.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ';' | '|' | '&' | '=' | ':')) {
        let name = raw.rsplit('/').next().unwrap_or(raw);
        if name == ".env"
            || name == "environ"
            || name.starts_with(".env.")
            || name.ends_with(".pem")
            || name.ends_with(".key")
            || name.ends_with(".p12")
        {
            return true;
        }
    }
    false
}

fn scan_shell_words(cmd: &str) -> Option<Vec<&str>> {
    let bytes = cmd.as_bytes();
    let len = bytes.len();
    let mut words = Vec::new();
    let mut i = 0usize;
    let mut start: Option<usize> = None;
    let mut in_single = false;
    let mut in_double = false;

    while i < len {
        let b = bytes[i];
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            i += 1;
            continue;
        }
        if in_double {
            if b == b'\\' {
                let next = cmd[i + 1..].chars().next()?;
                i += 1 + next.len_utf8();
                continue;
            }
            if b == b'"' {
                in_double = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'\'' => {
                if start.is_none() {
                    start = Some(i);
                }
                in_single = true;
                i += 1;
            }
            b'"' => {
                if start.is_none() {
                    start = Some(i);
                }
                in_double = true;
                i += 1;
            }
            b'\\' => {
                let next = cmd[i + 1..].chars().next()?;
                if start.is_none() {
                    start = Some(i);
                }
                i += 1 + next.len_utf8();
            }
            b'\r' => return None,
            b' ' | b'\t' | b'\n' | b';' | b'|' | b'&' => {
                if let Some(s) = start.take() {
                    words.push(&cmd[s..i]);
                }
                i += 1;
            }
            _ => {
                if start.is_none() {
                    start = Some(i);
                }
                i += 1;
            }
        }
    }
    if in_single || in_double {
        return None;
    }
    if let Some(s) = start {
        words.push(&cmd[s..len]);
    }
    Some(words)
}

fn contains_claude_path_marker(s: &str) -> bool {
    let lower = s
        .to_ascii_lowercase()
        .replace("${home}/", "~/")
        .replace("$home/", "~/");
    lower.contains("/.claude") || lower.contains("~/.claude")
}

fn is_allowed_claude_scheduled_task_skill_token(
    raw: &str,
    after_equals: bool,
    home: Option<&Path>,
) -> bool {
    if raw.is_empty() {
        return false;
    }
    if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        // Single quotes disable both `~` and `$HOME` expansion in POSIX shell.
        let inner = &raw[1..raw.len() - 1];
        if inner.contains('\'') || !inner.starts_with('/') {
            return false;
        }
        return is_allowed_claude_scheduled_task_skill_in_home(Path::new(inner), home);
    }
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        // Double quotes expand `$HOME` / `${HOME}` but never expand `~`.
        let inner = &raw[1..raw.len() - 1];
        if inner.contains('"') || inner.contains('\\') {
            return false;
        }
        if let Some(rest) = inner
            .strip_prefix("$HOME/")
            .or_else(|| inner.strip_prefix("${HOME}/"))
        {
            if rest.is_empty() || rest.starts_with('/') || rest.contains("//") {
                return false;
            }
            let synthetic = Path::new("~").join(rest);
            return is_allowed_claude_scheduled_task_skill_in_home(&synthetic, home);
        }
        if !inner.starts_with('/') {
            return false;
        }
        return is_allowed_claude_scheduled_task_skill_in_home(Path::new(inner), home);
    }
    if raw.contains('"') || raw.contains('\'') || raw.contains('\\') {
        return false;
    }
    if !after_equals && raw.starts_with("~/") {
        return is_allowed_claude_scheduled_task_skill_in_home(Path::new(raw), home);
    }
    if raw.starts_with('/') {
        return is_allowed_claude_scheduled_task_skill_in_home(Path::new(raw), home);
    }
    false
}

fn references_disallowed_claude_path(cmd: &str) -> bool {
    let home = nexus_protocol::os::home_var_os().map(PathBuf::from);
    references_disallowed_claude_path_in_home(cmd, home.as_deref())
}

fn references_disallowed_claude_path_in_home(cmd: &str, home: Option<&Path>) -> bool {
    if !contains_claude_path_marker(cmd) {
        return false;
    }
    let Some(words) = scan_shell_words(cmd) else {
        return true;
    };
    for word in words {
        if word.is_empty() || !contains_claude_path_marker(word) {
            continue;
        }
        let allowed = if !word.starts_with('"')
            && !word.starts_with('\'')
            && let Some((lhs, rhs)) = word.split_once('=')
        {
            !contains_claude_path_marker(lhs)
                && !lhs.contains('"')
                && !lhs.contains('\'')
                && is_allowed_claude_scheduled_task_skill_token(rhs, true, home)
        } else {
            is_allowed_claude_scheduled_task_skill_token(word, false, home)
        };
        if !allowed {
            return true;
        }
    }
    false
}

/// Operands of every `cd` and `git -C` in `command`, in order, when it runs git;
/// `None` when it does not. A missing operand comes back empty.
///
/// Git runs programs named in a repository's own config (`textconv`, `filter`,
/// `diff.<driver>.command`), so a caller must check the folder before it calls
/// a git command read-only.
pub fn git_folder_operands(command: &str) -> Option<Vec<String>> {
    let segs = split_safe_shell_segments(command.trim())?;
    let name = |t: &String| t.rsplit('/').next().unwrap_or(t).to_owned();
    let runs_git = |seg: &Vec<String>| match seg.first().map(name).as_deref() {
        Some("git") => true,
        Some("command" | "timeout") => seg.iter().any(|t| name(t) == "git"),
        _ => false,
    };
    if !segs.iter().any(runs_git) {
        return None;
    }
    let mut out = Vec::new();
    for seg in &segs {
        let git = runs_git(seg);
        for (i, _) in seg.iter().enumerate().filter(|(_, t)| *t == "cd" || (git && *t == "-C")) {
            out.push(seg.get(i + 1).cloned().unwrap_or_default());
        }
    }
    Some(out)
}

/// Returns flattened command/argument tokens if `command` passes safe shell
/// tokenization (used by callers to check canonical/symlink targets before
/// treating a command as `shell.exec_safe`).
pub fn extract_safe_shell_tokens(command: &str) -> Option<Vec<String>> {
    let segs = split_safe_shell_segments(command.trim())?;
    Some(segs.into_iter().flatten().collect())
}

fn match_safe_home_var(cmd: &str, dollar_idx: usize) -> Option<usize> {
    let rest = &cmd[dollar_idx..];
    if rest.starts_with("${HOME}") {
        return Some("${HOME}".len());
    }
    if let Some(after) = rest.strip_prefix("$HOME")
        && after
            .as_bytes()
            .first()
            .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_')
    {
        return Some("$HOME".len());
    }
    None
}

/// Tokenizes a shell command into pipeline/list segments separated by unquoted
/// `|`, `&&`, `||`, `;`, or `\n`. Returns `None` (fail-closed) on unclosed
/// quotes, line continuations, variable/command/process/glob expansion
/// (`$`, `` ` ``, `*`, `?`, `[`, `~user`, `<(`, `>(`), comments, background `&`, input
/// redirection `<`, or any output redirection other than `2>/dev/null` and `2>&1`.
///
/// Also `None` for a word that starts with a quoted `~` or `$`: sh takes it literally,
/// while the callers would read `'~/x'` as a folder in HOME.
fn split_safe_shell_segments(cmd: &str) -> Option<Vec<Vec<String>>> {
    let bytes = cmd.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut segments: Vec<Vec<String>> = Vec::new();
    let mut cur_seg: Vec<String> = Vec::new();
    let mut cur_tok = String::new();
    let mut has_tok = false;

    let flush_tok = |cur_seg: &mut Vec<String>, cur_tok: &mut String, has_tok: &mut bool| {
        if *has_tok {
            cur_seg.push(std::mem::take(cur_tok));
            *has_tok = false;
        }
    };

    while i < len {
        let b = bytes[i];
        if in_single {
            if b == b'\'' {
                in_single = false;
            } else {
                let ch = cmd[i..].chars().next()?;
                if cur_tok.is_empty() && matches!(ch, '~' | '$') {
                    return None;
                }
                cur_tok.push(ch);
                i += ch.len_utf8();
                continue;
            }
            i += 1;
            continue;
        }
        if in_double {
            if b == b'\\' && i + 1 < len {
                let next = cmd[i + 1..].chars().next()?;
                // Reject line continuations inside double quotes (POSIX strips `\<newline>`
                // before scanning command substitutions like `$\<newline>(id)`).
                if next == '\n' || next == '\r' || (cur_tok.is_empty() && next == '$') {
                    return None;
                }
                // Before any other character the backslash stays in the word.
                if !matches!(next, '$' | '`' | '"' | '\\') {
                    cur_tok.push('\\');
                }
                cur_tok.push(next);
                i += 1 + next.len_utf8();
                continue;
            }
            if b == b'"' {
                in_double = false;
                i += 1;
                continue;
            }
            // Allow ONLY `$HOME` / `${HOME}` at the start of a word, the one place where the
            // callers' path checks resolve it, and only inside double quotes; reject all
            // other `$` expansions (`$VAR`, `$(...)`, `${...}`) and backticks.
            if b == b'$'
                && cur_tok.is_empty()
                && let Some(consumed) = match_safe_home_var(cmd, i)
            {
                cur_tok.push_str("$HOME");
                i += consumed;
                continue;
            }
            if b == b'`' || b == b'$' || (b == b'~' && cur_tok.is_empty()) {
                return None;
            }
            let ch = cmd[i..].chars().next()?;
            cur_tok.push(ch);
            i += ch.len_utf8();
            continue;
        }

        // Unquoted context
        match b {
            b'\'' => {
                in_single = true;
                has_tok = true;
                i += 1;
            }
            b'"' => {
                in_double = true;
                has_tok = true;
                i += 1;
            }
            b'\\' => {
                if i + 1 >= len {
                    return None;
                }
                let next = cmd[i + 1..].chars().next()?;
                if next == '\n' || next == '\r' || (cur_tok.is_empty() && matches!(next, '~' | '$')) {
                    return None;
                }
                cur_tok.push(next);
                has_tok = true;
                i += 1 + next.len_utf8();
            }
            // Reject command/variable/glob expansions outside single quotes so no
            // runtime expansion can inject write/exec flags or word-split arguments
            // (e.g. `$HOME` containing spaces, `$OPT`, or `*` -> `-o`). Double-quoted
            // `"$HOME/..."` is handled safely in the `in_double` branch above.
            // `#` starts a comment, which would hide the rest of the line from sh only.
            b'`' | b'$' | b'*' | b'?' | b'[' | b'#' | b'\r' => return None,
            // `~/x` and a lone `~` are resolved by the callers' path checks; `~user`,
            // `~+` and `~-` are not.
            b'~' if has_tok && cur_tok.is_empty() => return None,
            b'~' if !has_tok
                && !matches!(
                    bytes.get(i + 1),
                    None | Some(b'/' | b' ' | b'\t' | b'\n' | b';' | b'|' | b'&')
                ) =>
            {
                return None;
            }
            b'<' => return None, // Reject `<`, `<<`, `<<<`, `<(`
            b'>' => {
                // Allow ONLY `2>/dev/null`, `2> /dev/null`, or `2>&1`.
                // A quoted or escaped 2 is a word, not a file descriptor.
                let bare = i < 2 || matches!(bytes[i - 2], b' ' | b'\t' | b'\n' | b';' | b'|' | b'&');
                if cur_tok == "2" && has_tok && bare {
                    let rest = &cmd[i + 1..];
                    if let Some(after) = rest.strip_prefix("&1")
                        && after.chars().next().is_none_or(|c| c.is_whitespace() || matches!(c, '|' | ';' | '&' | '\n'))
                    {
                        cur_tok.clear();
                        has_tok = false;
                        i += 3; // ">&1"
                        continue;
                    }
                    let trimmed_rest = rest.trim_start_matches(' ');
                    let leading_spaces = rest.len() - trimmed_rest.len();
                    if let Some(after) = trimmed_rest.strip_prefix("/dev/null")
                        && after.chars().next().is_none_or(|c| c.is_whitespace() || matches!(c, '|' | ';' | '&' | '\n'))
                    {
                        cur_tok.clear();
                        has_tok = false;
                        i += 1 + leading_spaces + "/dev/null".len();
                        continue;
                    }
                }
                return None;
            }
            b'(' | b')' | b'{' | b'}' => return None, // Subshells / command groups stay Tier 2
            b'|' => {
                flush_tok(&mut cur_seg, &mut cur_tok, &mut has_tok);
                if cur_seg.is_empty() {
                    return None;
                }
                segments.push(std::mem::take(&mut cur_seg));
                i += if i + 1 < len && bytes[i + 1] == b'|' { 2 } else { 1 };
            }
            b'&' => {
                if i + 1 < len && bytes[i + 1] == b'&' {
                    flush_tok(&mut cur_seg, &mut cur_tok, &mut has_tok);
                    if cur_seg.is_empty() {
                        return None;
                    }
                    segments.push(std::mem::take(&mut cur_seg));
                    i += 2;
                } else {
                    return None; // Background `&` or `&>` rejected
                }
            }
            b';' | b'\n' => {
                flush_tok(&mut cur_seg, &mut cur_tok, &mut has_tok);
                if !cur_seg.is_empty() {
                    segments.push(std::mem::take(&mut cur_seg));
                }
                i += 1;
            }
            b' ' | b'\t' => {
                flush_tok(&mut cur_seg, &mut cur_tok, &mut has_tok);
                i += 1;
            }
            _ => {
                let ch = cmd[i..].chars().next()?;
                cur_tok.push(ch);
                has_tok = true;
                i += ch.len_utf8();
            }
        }
    }

    if in_single || in_double {
        return None;
    }
    flush_tok(&mut cur_seg, &mut cur_tok, &mut has_tok);
    if !cur_seg.is_empty() {
        segments.push(cur_seg);
    }
    Some(segments)
}

fn trusted_command_name(raw: &str) -> Option<&str> {
    if raw.is_empty() || raw.contains('=') {
        return None;
    }
    if !raw.contains('/') {
        return Some(raw);
    }
    for prefix in [
        "/bin/",
        "/usr/bin/",
        "/usr/local/bin/",
        "/opt/homebrew/bin/",
    ] {
        if let Some(name) = raw.strip_prefix(prefix)
            && !name.is_empty()
            && !name.contains('/')
        {
            return Some(name);
        }
    }
    None
}

fn is_safe_segment(tokens: &[String], depth: usize) -> bool {
    if tokens.is_empty() || depth > 3 {
        return false;
    }
    let Some(cmd) = trusted_command_name(&tokens[0]) else {
        return false;
    };
    let args = &tokens[1..];

    match cmd {
        // Wrappers: the inner command decides.
        "command" => {
            let rest: &[String] = match args.first().map(String::as_str) {
                Some("-v" | "-V") => return true,
                Some("--") => &args[1..],
                _ => args,
            };
            is_safe_segment(rest, depth + 1)
        }
        "timeout" => {
            // Skip flags + duration, then validate inner command.
            let mut idx = 0usize;
            while idx < args.len() && args[idx].starts_with('-') {
                match args[idx].as_str() {
                    "-k" | "-s" | "--kill-after" | "--signal" => idx += 2,
                    "-v" | "--verbose" | "--foreground" | "--preserve-status" => idx += 1,
                    _ => return false,
                }
            }
            if idx + 1 >= args.len() {
                return false;
            }
            is_safe_segment(&args[idx + 1..], depth + 1)
        }
        "xargs" => is_safe_xargs(args),

        // Pure read-only filesystem / text / process inspection commands. A command
        // belongs here only if no option of it writes a file or starts a program.
        // `cd` alone, `cd -` and `cd -P x` land where the callers' path checks do not look.
        // So does `..`: sh drops the last name instead of following a link and going up.
        "cd" => matches!(args, [dir]
            if !dir.is_empty() && !dir.starts_with('-') && !dir.split('/').any(|part| part == "..")),
        "pwd" | "ls" | "ll" | "cat" | "head" | "tail" | "wc" | "grep" | "egrep"
        | "fgrep" | "cut" | "tr" | "jq" | "stat" | "which" | "whereis" | "date" | "uname"
        | "uptime" | "df" | "du" | "pgrep" | "echo" | "basename" | "dirname"
        | "realpath" | "readlink" | "shasum" | "sha256sum" | "md5" | "diff" | "comm" | "true"
        | "false" => true,

        // `-C` compiles a magic file to disk.
        "file" => !args
            .iter()
            .any(|a| has_short_flag(a, 'C') || is_long_flag(a, &["--compile"])),
        // `-D` can write a device cache file; `-i@host` looks the name up on the network.
        "lsof" => !args.iter().any(|a| has_short_flag(a, 'D') || a.contains('@')),
        "rg" => is_safe_rg(args),
        "tree" => is_safe_tree(args),
        "sort" => is_safe_sort(args),
        "uniq" => is_safe_uniq(args),
        "sed" => is_safe_sed(args),
        "find" => is_safe_find(args),
        "git" => is_safe_git(args),
        "sqlite3" => is_safe_sqlite3(args),
        _ => false,
    }
}

fn has_short_flag(arg: &str, ch: char) -> bool {
    arg.starts_with('-') && !arg.starts_with("--") && arg.len() > 1 && arg[1..].contains(ch)
}

/// True when `arg` is one of `names` or an abbreviation of it: GNU tools and git
/// accept any unambiguous prefix of a long option.
fn is_long_flag(arg: &str, names: &[&str]) -> bool {
    let name = arg.split('=').next().unwrap_or(arg);
    name.len() > 2 && name.starts_with("--") && names.iter().any(|n| n.starts_with(name))
}

fn is_safe_rg(args: &[String]) -> bool {
    !args
        .iter()
        .any(|a| is_long_flag(a, &["--pre", "--pre-glob", "--hostname-bin"]))
}

fn is_safe_tree(args: &[String]) -> bool {
    // `-R` writes a `00Tree.html` in every folder it reaches.
    !args
        .iter()
        .any(|a| has_short_flag(a, 'o') || has_short_flag(a, 'R') || is_long_flag(a, &["--output"]))
}

/// Known read-only options only: `-o`, `-T` and `--compress-program` write files or
/// start a program, and every long option can be abbreviated.
fn is_safe_sort(args: &[String]) -> bool {
    args.iter().all(|a| {
        if let Some(long) = a.strip_prefix("--") {
            let name = long.split('=').next().unwrap_or(long);
            return matches!(
                name,
                "" | "check"
                    | "dictionary-order"
                    | "field-separator"
                    | "general-numeric-sort"
                    | "human-numeric-sort"
                    | "ignore-case"
                    | "ignore-leading-blanks"
                    | "key"
                    | "month-sort"
                    | "numeric-sort"
                    | "reverse"
                    | "stable"
                    | "unique"
                    | "version-sort"
                    | "zero-terminated"
            );
        }
        let Some(short) = a.strip_prefix('-') else {
            return true;
        };
        // `-k` and `-t` take the rest of the word as their value.
        let flags = short.split(['k', 't']).next().unwrap_or(short);
        flags.chars().all(|c| "bCcdfghiMnRrsuVz".contains(c))
    })
}

fn is_safe_uniq(args: &[String]) -> bool {
    // `uniq [opts] [input [output]]` — allow at most 1 positional operand (stdin or input only),
    // correctly counting operands that begin with `-` after `--`.
    let mut positionals = 0usize;
    let mut after_ddash = false;
    let mut idx = 0usize;
    while idx < args.len() {
        let a = args[idx].as_str();
        if !after_ddash && a == "--" {
            after_ddash = true;
            idx += 1;
            continue;
        }
        if !after_ddash && a.starts_with('-') && a != "-" {
            if matches!(
                a,
                "-f" | "-s" | "-w" | "-W" | "--skip-fields" | "--skip-chars" | "--check-chars"
            ) {
                idx += 2;
            } else {
                idx += 1;
            }
            continue;
        }
        positionals += 1;
        idx += 1;
    }
    positionals <= 1
}

fn is_safe_xargs(args: &[String]) -> bool {
    let digits = |v: &str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit());
    let mut idx = 0usize;
    while let Some(a) = args.get(idx).map(String::as_str) {
        if !a.starts_with('-') {
            break;
        }
        // An option this list does not know may take a value, and then another word
        // is the command.
        let next = args.get(idx + 1).map(String::as_str).unwrap_or_default();
        idx += match a {
            "--" => {
                idx += 1;
                break;
            }
            "-0" | "-r" | "-t" | "--null" | "--no-run-if-empty" => 1,
            "-n" | "-L" | "-P" if digits(next) => 2,
            // Any other marker could appear in the command's own name.
            "-I" if matches!(next, "{}" | "%") => 2,
            "-I{}" | "-I%" => 1,
            _ if a.get(..2).is_some_and(|f| matches!(f, "-n" | "-L" | "-P"))
                && a.get(2..).is_some_and(digits) =>
            {
                1
            }
            _ => return false,
        };
    }
    if idx >= args.len() {
        // Bare `xargs` defaults to `echo`.
        return true;
    }
    // Because stdin lines become runtime arguments to the inner command, ONLY allow
    // commands that neither write, nor start a program, nor print file contents: a
    // secret path put together at run time never passes the path checks. `wc` is out:
    // `--files0-from` prints the lines of the file it names as errors.
    let Some(inner) = trusted_command_name(&args[idx]) else {
        return false;
    };
    matches!(
        inner,
        "echo" | "stat" | "basename" | "dirname" | "ls"
    )
}

fn is_safe_sed_script(script: &str) -> bool {
    let trimmed = script.trim();
    if trimmed.is_empty() {
        return false;
    }
    // Allow ONLY pure line-range print/delete/quit statements (e.g. `1,120p`, `481p`, `50,100p;100q`).
    // Rejects all regex-addressed commands (`/re/w file`, `/re/e cmd`) and substitutions (`s///e`, `s///w`).
    for stmt in trimmed.split([';', '\n']) {
        let s = stmt.trim();
        if s.is_empty() {
            continue;
        }
        let Some(cmd_ch) = s.chars().last() else {
            return false;
        };
        if !matches!(cmd_ch, 'p' | 'd' | 'q') {
            return false;
        }
        let addr = &s[..s.len() - 1];
        if !addr
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ',' | '$' | '!' | ' ' | '\t'))
        {
            return false;
        }
    }
    true
}

fn is_safe_sed(args: &[String]) -> bool {
    let mut has_explicit_e = false;
    let mut scripts: Vec<&str> = Vec::new();
    let mut after_ddash = false;
    let mut idx = 0usize;
    while idx < args.len() {
        let a = args[idx].as_str();
        let low = a.to_ascii_lowercase();
        if !after_ddash && a == "--" {
            after_ddash = true;
            idx += 1;
            continue;
        }
        if !after_ddash && a.starts_with('-') && a != "-" {
            if has_short_flag(a, 'i')
                || has_short_flag(a, 'f')
                || low.starts_with("--in-place")
                || low.starts_with("--file")
            {
                return false;
            }
            if a == "-e" || a == "--expression" {
                let Some(expr) = args.get(idx + 1).map(String::as_str) else {
                    return false;
                };
                has_explicit_e = true;
                scripts.push(expr);
                idx += 2;
                continue;
            }
            if let Some(expr) = a.strip_prefix("--expression=") {
                has_explicit_e = true;
                scripts.push(expr);
                idx += 1;
                continue;
            }
            if matches!(a, "-n" | "-E" | "-r" | "--quiet" | "--silent" | "--regexp-extended") {
                idx += 1;
                continue;
            }
            return false;
        }
        if !has_explicit_e && scripts.is_empty() {
            scripts.push(a);
        }
        idx += 1;
    }
    !scripts.is_empty() && scripts.into_iter().all(is_safe_sed_script)
}

fn is_safe_find(args: &[String]) -> bool {
    !args.iter().any(|a| {
        matches!(
            a.as_str(),
            "-delete" | "-exec" | "-execdir" | "-ok" | "-okdir" | "-fprint" | "-fprint0" | "-fprintf" | "-fls"
        )
    })
}

fn is_safe_git(args: &[String]) -> bool {
    let mut idx = 0usize;
    while idx < args.len() {
        let a = args[idx].as_str();
        // Reject config overrides and external git-dir/exec-path options.
        if a == "-c"
            || a.starts_with("-c")
            || a.starts_with("--config")
            || a == "--git-dir"
            || a.starts_with("--git-dir=")
            || a == "--work-tree"
            || a.starts_with("--work-tree=")
            || a == "--exec-path"
            || a.starts_with("--exec-path=")
        {
            return false;
        }
        if matches!(a, "-C" | "--namespace") {
            idx += 2;
            continue;
        }
        if matches!(a, "--no-pager" | "--no-optional-locks") {
            idx += 1;
            continue;
        }
        if a.starts_with('-') {
            return false;
        }
        break;
    }
    let Some(sub) = args.get(idx).map(String::as_str) else {
        return false;
    };
    let rest = &args[idx + 1..];
    // Reject file-writing / external-helper flags across ALL read-only git subcommands.
    if rest.iter().any(|a| {
        is_long_flag(
            a,
            &["--output", "--ext-diff", "--textconv", "--exec", "--show-signature", "--filters"],
        )
    }) {
        return false;
    }
    match sub {
        "status" | "diff" | "log" | "show" | "rev-parse" | "ls-files" | "describe" | "shortlog"
        | "blame" | "ls-tree" | "cat-file" | "merge-base" | "rev-list" => true,
        "branch" => is_safe_git_list_only(rest, true),
        "tag" => is_safe_git_list_only(rest, false),
        // `-v` also goes before `add` and `update`; `show` contacts the remote.
        "remote" => match rest {
            [] => true,
            [flag] => matches!(flag.as_str(), "-v" | "--verbose"),
            [sub, name] => sub == "get-url" && !name.starts_with('-'),
            _ => false,
        },
        _ => false,
    }
}

fn is_safe_git_list_only(rest: &[String], is_branch: bool) -> bool {
    let mut explicit_list = false;
    let mut idx = 0usize;
    while idx < rest.len() {
        let a = rest[idx].as_str();
        if a == "-l" || a == "--list" {
            explicit_list = true;
            idx += 1;
            continue;
        }
        if a.starts_with("--sort=")
            || a.starts_with("--format=")
            || a.starts_with("--color=")
            || a.starts_with("--abbrev=")
            || a.starts_with("--column=")
            || a.starts_with("--contains=")
            || a.starts_with("--no-contains=")
            || a.starts_with("--merged=")
            || a.starts_with("--no-merged=")
            || a.starts_with("--points-at=")
        {
            idx += 1;
            continue;
        }
        if matches!(
            a,
            "--contains" | "--no-contains" | "--merged" | "--no-merged" | "--points-at" | "--sort" | "--format" | "-n"
        ) {
            idx += 2;
            continue;
        }
        let allowed_flag = matches!(
            a,
            "-v" | "-vv" | "--verbose" | "--color" | "--no-color" | "--no-column" | "--abbrev" | "--no-abbrev"
        ) || (is_branch
            && matches!(a, "-a" | "--all" | "-r" | "--remotes" | "--show-current"));
        if allowed_flag {
            idx += 1;
            continue;
        }
        if a.starts_with('-') {
            return false;
        }
        // Positional arg on `git branch <name>` or `git tag <name>` CREATES a branch/tag
        // unless `--list` / `-l` was explicitly passed!
        if !explicit_list {
            return false;
        }
        idx += 1;
    }
    true
}

fn is_safe_sqlite3(args: &[String]) -> bool {
    // Require `-readonly` and `-safe` BEFORE the database path positional, and only
    // allow known formatting flags + a single pure read-only query. Without `-safe` a
    // SELECT can call `edit()` (starts a program), `writefile()` and `readfile()`.
    let mut has_readonly_flag = false;
    let mut has_safe_flag = false;
    let mut positionals: Vec<&str> = Vec::new();
    let mut idx = 0usize;
    while idx < args.len() {
        let a = args[idx].as_str();
        if a == "-readonly" || a == "--readonly" {
            if !positionals.is_empty() {
                return false;
            }
            has_readonly_flag = true;
            idx += 1;
            continue;
        }
        if positionals.is_empty() && matches!(a, "-safe" | "--safe") {
            has_safe_flag = true;
            idx += 1;
            continue;
        }
        if positionals.is_empty() && a.starts_with('-') {
            // Allow benign output-formatting flags only; reject `-init`, `-cmd`, etc.
            if matches!(
                a,
                "-header"
                    | "-noheader"
                    | "-column"
                    | "-csv"
                    | "-json"
                    | "-line"
                    | "-list"
                    | "-markdown"
                    | "-table"
                    | "-box"
                    | "-tabs"
                    | "-bail"
                    | "-batch"
            ) {
                idx += 1;
                continue;
            }
            if matches!(a, "-separator" | "-newline" | "-nullvalue") {
                if idx + 1 >= args.len() {
                    return false;
                }
                idx += 2;
                continue;
            }
            return false;
        }
        positionals.push(a);
        idx += 1;
    }

    if !has_readonly_flag || !has_safe_flag || positionals.is_empty() || positionals.len() > 2 {
        return false;
    }
    // `file:` addresses are not paths, so the callers cannot check where they point.
    if positionals[0].to_ascii_lowercase().starts_with("file:") {
        return false;
    }
    let Some(&query) = positionals.get(1) else {
        // Opening interactive sqlite3 without a query does nothing useful in non-TTY shell.
        return false;
    };
    is_safe_sqlite3_query(query)
}

fn is_safe_sqlite3_query(query: &str) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return false;
    }
    // Reject all SQLite CLI dot-commands (`.read`, `.shell`, `.system`, `.output`, `.once`,
    // `.load`, `.save`, `.backup`, `.restore`, `.import`, `.open`, `.cd`, `.log`, `.excel`)
    // EXCEPT exact single-line `.tables` or `.schema [table_ident]`.
    if trimmed.starts_with('.') {
        if trimmed.contains('\n') || trimmed.contains('\r') || trimmed.contains(';') {
            return false;
        }
        let mut parts = trimmed.split_whitespace();
        let cmd = parts.next().unwrap_or("");
        let rest: Vec<&str> = parts.collect();
        return match cmd {
            ".tables" => rest.is_empty(),
            ".schema" => {
                rest.is_empty()
                    || (rest.len() == 1
                        && rest[0]
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_'))
            }
            _ => false,
        };
    }
    // Reject any embedded line starting with a dot-command.
    if trimmed.lines().any(|l| l.trim_start().starts_with('.')) {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    if low.contains("load_extension") || low.contains("attach ") || low.contains("detach ") {
        return false;
    }
    // Allow at most a single statement (optional trailing `;`, nothing non-whitespace after it).
    if !is_single_sql_statement(trimmed) {
        return false;
    }
    low.starts_with("select ")
        || low.starts_with("select\n")
        || low.starts_with("select\t")
        || low.starts_with("with ")
        || low.starts_with("with\n")
        || low.starts_with("explain ")
        || low.starts_with("pragma table_info(")
        || low.starts_with("pragma index_list(")
}

fn is_single_sql_statement(sql: &str) -> bool {
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        if in_single {
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                } else {
                    in_single = false;
                }
            }
            continue;
        }
        if in_double {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                } else {
                    in_double = false;
                }
            }
            continue;
        }
        match c {
            '\'' => in_single = true,
            '"' => in_double = true,
            ';' => {
                // Only trailing whitespace permitted after `;`
                return chars.all(|r| r.is_whitespace());
            }
            _ => {}
        }
    }
    !in_single && !in_double
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balanced_vs_auto_and_fail_closed() {
        let engine = PolicyEngine::new(PoliciesConfig::default());

        assert_eq!(
            engine.evaluate("fs.read", "README.md", AutonomyMode::Balanced),
            PolicyDecision::Allow {
                tier: PolicyTier::Tier0Auto,
                auto_approved: false,
            }
        );
        assert_eq!(
            engine.evaluate("fs.write_worktree", "src/lib.rs", AutonomyMode::Balanced),
            PolicyDecision::Allow {
                tier: PolicyTier::Tier1Sandbox,
                auto_approved: false,
            }
        );
        assert!(matches!(
            engine.evaluate("git.push", "origin main", AutonomyMode::Balanced),
            PolicyDecision::RequireApproval {
                tier: PolicyTier::Tier2RequireApproval,
                ..
            }
        ));
        // Unknown tool fails closed to Tier 2.
        assert!(matches!(
            engine.evaluate("mystery.tool", "", AutonomyMode::Balanced),
            PolicyDecision::RequireApproval {
                tier: PolicyTier::Tier2RequireApproval,
                ..
            }
        ));
        // User-delegated `/auto` pre-approves Tier 2 while auditing auto_approved=true.
        assert_eq!(
            engine.evaluate("whatsapp.send_external", "hi", AutonomyMode::Auto),
            PolicyDecision::Allow {
                tier: PolicyTier::Tier2RequireApproval,
                auto_approved: true,
            }
        );
        // Catastrophic commands are denied even in `/auto`.
        assert!(matches!(
            engine.evaluate(
                "shell.exec_outside_worktree",
                "rm -rf /",
                AutonomyMode::Auto
            ),
            PolicyDecision::Deny { .. }
        ));
        // Safe subdir cleanup is not falsely flagged as root wipe.
        assert_eq!(
            engine.evaluate(
                "shell.exec_outside_worktree",
                "rm -rf /tmp/scratch",
                AutonomyMode::Auto
            ),
            PolicyDecision::Allow {
                tier: PolicyTier::Tier2RequireApproval,
                auto_approved: true,
            }
        );
    }

    #[test]
    fn scoped_grants_allow_matching_tier2_respect_ttl_and_keep_catastrophic_blocked() {
        let engine = PolicyEngine::new(PoliciesConfig::default());
        let grants = vec![
            ScopeGrant {
                scope_pattern: "browser.*".to_owned(),
                expires_at: Some(2_000),
            },
            ScopeGrant {
                scope_pattern: "shell.exec_outside_worktree".to_owned(),
                expires_at: Some(1_500),
            },
        ];

        // Active wildcard grant pre-approves browser Tier 2 action in Balanced mode.
        assert_eq!(
            engine.evaluate_with_grants(
                "browser.act_authenticated",
                "click submit",
                AutonomyMode::Balanced,
                &grants,
                1_000,
            ),
            PolicyDecision::Allow {
                tier: PolicyTier::Tier2RequireApproval,
                auto_approved: true,
            }
        );

        // Unrelated Tier 2 tool still requires approval.
        assert!(matches!(
            engine.evaluate_with_grants(
                "git.push",
                "origin main",
                AutonomyMode::Balanced,
                &grants,
                1_000,
            ),
            PolicyDecision::RequireApproval { .. }
        ));

        // Expired grant no longer pre-approves.
        assert!(matches!(
            engine.evaluate_with_grants(
                "shell.exec_outside_worktree",
                "ls /tmp",
                AutonomyMode::Balanced,
                &grants,
                1_600,
            ),
            PolicyDecision::RequireApproval { .. }
        ));

        // Catastrophic command stays denied even under an active exact grant.
        assert!(matches!(
            engine.evaluate_with_grants(
                "shell.exec_outside_worktree",
                "rm -rf /",
                AutonomyMode::Balanced,
                &grants,
                1_000,
            ),
            PolicyDecision::Deny { .. }
        ));

        // Hardened catastrophic bypass regressions.
        for evil in [
            "/usr/bin/rm -rf /",
            "\\rm -rf ~/",
            "$(rm -rf $HOME/)",
            "rm -rf /.",
            "dd of=/dev/disk0 if=/dev/zero",
            "diskutil eraseDisk APFS bad disk0",
            "find / -print0 | xargs -0 rm -rf",
        ] {
            assert!(
                matches!(
                    engine.evaluate("shell.exec_outside_worktree", evil, AutonomyMode::Auto),
                    PolicyDecision::Deny { .. }
                ),
                "expected catastrophic deny for `{evil}`"
            );
        }

        // Non-command tools like `fs.read` on `src/mkfs.rs` must not be falsely blocked.
        assert_eq!(
            engine.evaluate("fs.read", "src/mkfs.rs", AutonomyMode::Balanced),
            PolicyDecision::Allow {
                tier: PolicyTier::Tier0Auto,
                auto_approved: false,
            }
        );
        // MCP and arbitrary non-readonly tools stay fail-closed against catastrophic commands.
        assert!(matches!(
            engine.evaluate("mcp.shell.run", "rm -rf ~", AutonomyMode::Auto),
            PolicyDecision::Deny { .. }
        ));
        assert!(matches!(
            engine.evaluate(
                "shell.exec_outside_worktree",
                "find / -exec rm -rf {} +",
                AutonomyMode::Auto,
            ),
            PolicyDecision::Deny { .. }
        ));
        // Safe local `find . -name '*.pyc' -delete` is allowed in Auto mode.
        assert_eq!(
            engine.evaluate(
                "shell.exec_outside_worktree",
                "find . -name '*.pyc' -delete",
                AutonomyMode::Auto,
            ),
            PolicyDecision::Allow {
                tier: PolicyTier::Tier2RequireApproval,
                auto_approved: true,
            }
        );

        // Undelimited wildcard `git*` must not grant `github.delete`.
        let bad_grant = [ScopeGrant {
            scope_pattern: "git*".to_owned(),
            expires_at: None,
        }];
        assert!(matches!(
            engine.evaluate_with_grants(
                "github.delete",
                "repo",
                AutonomyMode::Balanced,
                &bad_grant,
                1_000,
            ),
            PolicyDecision::RequireApproval { .. }
        ));
    }

    #[test]
    fn windows_wipes_and_root_deletions_are_blocked() {
        for evil in [
            r"rd /s /q c:\",
            r"rd/s/q c:\",
            r"r^d /s /q c:\users",
            r"rmdir /q /s %userprofile%",
            r"del /f /s /q c:\*.*",
            r"del /f /s /q c:\windows\..\*.*",
            r"del /s /q c:\windows\\..\*.*",
            r"rd /s /q c:\\windows\\.\\..\\",
            r"del /s /q \..\*.*",
            r"rd /s /q c:\users\me\app\..\..",
            r"rd /s /q c:\..\.",
            r"echo ok && del /s /q c:\windows\*",
            r"cmd.exe /c rd /s /q c:\users\me",
            r"powershell -c remove-item -recurse -force c:\",
            r"remove-item -r -fo ${env:userprofile}\",
            "shell `rd /s /q /` in `c:/work`",
            "format c: /q",
            r"c:\windows\system32\format.com d:",
            "diskpart /s wipe.txt",
            "clear-disk -number 0",
        ] {
            assert!(windows_catastrophic_block(evil).is_some(), "must block: {evil}");
        }
        for fine in [
            r"rd /s /q build",
            r"rd /s /q c:\users\me\app\node_modules",
            r"rd /s /q c:\users\me\app\..\old-app",
            r"rd /s /q ..\old-app",
            r"del /q c:\",
            r"shell `rd /s /q dist` in `c:\users\me`",
            "npm run format",
            "git status",
        ] {
            assert_eq!(windows_catastrophic_block(fine), None, "must not block: {fine}");
        }
    }

    // POSIX paths and shell syntax from here on.
    #[cfg(unix)]
    #[test]
    fn claude_scheduled_task_skill_exception_is_narrow() {
        let home = Path::new("/Users/example");

        // Exact ~/.claude/scheduled-tasks/<slug>/SKILL.md passes (both ~ and $HOME forms).
        assert!(is_allowed_claude_scheduled_task_skill_in_home(
            Path::new("~/.claude/scheduled-tasks/example-task/SKILL.md"),
            Some(home),
        ));
        assert!(is_allowed_claude_scheduled_task_skill_in_home(
            Path::new("/Users/example/.claude/scheduled-tasks/example-task/SKILL.md"),
            Some(home),
        ));

        // Same directory secrets, other files, traversal, and other ~/.claude paths stay blocked.
        for blocked in [
            "~/.claude/scheduled-tasks/example-task/.env",
            "/Users/example/.claude/scheduled-tasks/example-task/.env",
            "/Users/example/.claude/scheduled-tasks/example-task/.env.local",
            "/Users/example/.claude/scheduled-tasks/example-task/.bridge-token",
            "/Users/example/.claude/scheduled-tasks/example-task/.daemon-token",
            "/Users/example/.claude/scheduled-tasks/example-task/id_ed25519",
            "/Users/example/.claude/scheduled-tasks/example-task/cert.pem",
            "/Users/example/.claude/scheduled-tasks/example-task/cookies.sqlite",
            "/Users/example/.claude/scheduled-tasks/example-task/notes.md",
            "/Users/example/.claude/scheduled-tasks/example-task/SKILL.md.bak",
            "/Users/example/.claude/scheduled-tasks/example-task/SKILL.md/",
            "/Users/example/.claude/scheduled-tasks/example-task/sub/SKILL.md",
            "/Users/example/.claude/scheduled-tasks/SKILL.md",
            "/Users/example/.claude/scheduled-tasks",
            "/Users/example/.claude/scheduled-tasks/example-task",
            "/Users/example/.claude/scheduled-tasks/../.credentials.json",
            "/Users/example/.claude/scheduled-tasks/../settings.json",
            "/Users/example/.claude/scheduled-tasks/*/SKILL.md",
            "/Users/example/.claude/settings.json",
            "/Users/example/.claude/.credentials.json",
            "/Users/example/.ssh/.claude/scheduled-tasks/example-task/SKILL.md",
            "/Users/other/.claude/scheduled-tasks/example-task/SKILL.md",
            "/Users/example/.claude//scheduled-tasks/example-task/SKILL.md",
            "/Users/example/.claude-work/scheduled-tasks/example-task/SKILL.md",
        ] {
            assert!(
                !is_allowed_claude_scheduled_task_skill_in_home(Path::new(blocked), Some(home)),
                "expected blocked for `{blocked}`"
            );
        }

        // Symlink escape and directory masquerading as SKILL.md stay blocked on disk.
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            struct Cleanup(PathBuf);
            impl Drop for Cleanup {
                fn drop(&mut self) {
                    let _ = std::fs::remove_dir_all(&self.0);
                }
            }
            let mut attempt = 0u64;
            let tmp_home = loop {
                let cand = std::env::temp_dir().join(format!(
                    "nexus-security-skill-guard-{}-{attempt}",
                    std::process::id()
                ));
                match std::fs::create_dir(&cand) {
                    Ok(()) => break cand,
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        attempt += 1;
                    }
                    Err(e) => panic!("failed to create unique test dir `{}`: {e}", cand.display()),
                }
            };
            let _cleanup = Cleanup(tmp_home.clone());
            let task_dir = tmp_home.join(".claude/scheduled-tasks/real-task");
            let sym_task_dir = tmp_home.join(".claude/scheduled-tasks/symlink-task");
            let dir_task_dir = tmp_home.join(".claude/scheduled-tasks/dir-task");
            std::fs::create_dir_all(&task_dir).unwrap();
            std::fs::create_dir_all(&sym_task_dir).unwrap();
            std::fs::create_dir_all(dir_task_dir.join("SKILL.md")).unwrap();

            let real_skill = task_dir.join("SKILL.md");
            std::fs::write(&real_skill, "ok").unwrap();
            let outside_cookies = tmp_home.join("Cookies");
            std::fs::write(&outside_cookies, "secret-cookie").unwrap();
            let symlink_skill = sym_task_dir.join("SKILL.md");
            symlink(&outside_cookies, &symlink_skill).unwrap();

            assert!(is_allowed_claude_scheduled_task_skill_in_home(
                &real_skill,
                Some(&tmp_home),
            ));
            assert!(is_allowed_claude_scheduled_task_skill_in_home(
                Path::new("~/.claude/scheduled-tasks/real-task/SKILL.md"),
                Some(&tmp_home),
            ));
            assert!(!is_allowed_claude_scheduled_task_skill_in_home(
                &symlink_skill,
                Some(&tmp_home),
            ));
            assert!(!is_allowed_claude_scheduled_task_skill_in_home(
                Path::new("~/.claude/scheduled-tasks/symlink-task/SKILL.md"),
                Some(&tmp_home),
            ));
            assert!(!is_allowed_claude_scheduled_task_skill_in_home(
                &dir_task_dir.join("SKILL.md"),
                Some(&tmp_home),
            ));
        }
    }

    #[cfg(windows)]
    #[test]
    fn every_windows_shell_command_needs_approval() {
        for cmd in ["dir", "git status", "type notes.txt"] {
            assert_eq!(classify_shell_command(cmd), ShellRisk::RequiresApproval);
        }
    }

    #[cfg(unix)]
    #[test]
    fn shell_classifier_allows_safe_readonly_and_gates_mutations_and_bypasses() {
        for safe in [
            "ls -la /home/dev/work/orchestrator/state",
            "ls -la \"$HOME/work/orchestrator/state\"",
            "sqlite3 -safe -readonly \"$HOME/work/notes.sqlite\" \"SELECT id FROM notes LIMIT 5\"",
            "cd /home/dev/work/orchestrator && sqlite3 -readonly -safe data/db/app.sqlite \"SELECT order_id, status FROM orders LIMIT 5;\"",
            "sqlite3 -safe -readonly app.sqlite \".tables\"",
            "sqlite3 -safe -readonly app.sqlite \".schema orders\"",
            "cat /home/dev/notes/ideas.md | head -c 4000",
            "sed -n '481p' /home/dev/app/data/items.jsonl | cut -c1-1500",
            "sed -n '1,120p;120q' notes.txt",
            "rg -n -F -e 'retry' -e 'timeout' scripts/build.py 2>/dev/null | head -40",
            "rg -l -F -e 'Weekly Report' /home/dev/app/logs | xargs ls -t 2>/dev/null | head -10",
            "git status --short --branch && git log --oneline -5",
            "git -C /home/dev/theonebot diff --stat",
            "git branch -a --list 'feat*'",
            "git tag -l",
            "which python3 node ffmpeg 2>/dev/null",
            "uniq -c report.txt",
        ] {
            assert_eq!(
                classify_shell_command(safe),
                ShellRisk::SafeReadOnly,
                "expected SafeReadOnly for `{safe}`"
            );
        }

        for gated in [
            "rm -rf /tmp/foo",
            "touch /tmp/newfile",
            "echo hi > /tmp/out.txt",
            "cat foo >> bar",
            // Double-quote line-continuation & shell-expansion bypasses
            "echo \"$\\\n(whoami)\"",
            "sort $OUT_FLAG file.txt",
            "ls /tmp/*.txt",
            // sed / awk / sort / uniq / tree / rg / ffprobe / xargs bypasses
            "sed -i '' 's/a/b/g' file.txt",
            "sed -n '1w /tmp/leak' file.txt",
            "sed '/foo/w /tmp/leak' file.txt",
            "sed 's/a/b/e' file.txt",
            "awk 'BEGIN{system(\"rm -rf /tmp/x\")}'",
            "awk -f evil.awk file.txt",
            "awk --load=./evil.so '{print}'",
            "sort -o out.txt in.txt",
            "sort -uo out.txt in.txt",
            "sort --compress-program=sh in.txt",
            "uniq -- in.txt -out.txt",
            "tree -o out.txt /tmp",
            "rg --pre=sh foo .",
            "ffprobe http://127.0.0.1:4747/api/v1/health",
            "find /tmp -delete",
            "find /tmp -exec rm {} +",
            "rg -l foo | xargs rm",
            "echo -exec | xargs find .",
            // git / gh bypasses
            "git push origin main",
            "git reset --hard HEAD~1",
            "git fetch origin",
            "git -c core.pager='sh -c id' status",
            "git diff --output=/tmp/x.patch",
            "git branch new-branch",
            "git branch -D feature",
            "git tag v9.9.9",
            "gh pr merge 12",
            // Needs the network and its own token.
            "gh pr list",
            "gh auth status --show-token",
            "gh auth status -t",
            // sqlite3 bypasses
            "sqlite3 app.sqlite \"DELETE FROM orders\"",
            "sqlite3 app.sqlite \"UPDATE x SET a='mode=ro'\"",
            "sqlite3 -safe -readonly app.sqlite \".shell id\"",
            "sqlite3 -safe -readonly app.sqlite \".read /tmp/evil.sql\"",
            "sqlite3 -safe -readonly app.sqlite \"SELECT 1; ATTACH DATABASE '/tmp/x' AS x\"",
            // curl stays Tier 2 (no SSRF / --json bypass)
            "curl -sL https://example.com/",
            "curl --json '{}' https://example.com",
            "curl -X POST https://example.com -d '{}'",
            "curl -s http://127.0.0.1:9000/send",
            "curl -s file:///etc/passwd",
            // secrets, scripts, privilege
            "notes-cli write topic 'data'",
            "python3 scripts/send_reply.py --id x --text hi",
            "cat ~/.ssh/id_ed25519",
            "cat /home/dev/theonebot/runtime/.daemon-token",
            "cat /home/dev/theonebot/config/policies.local.toml",
            "cat /home/dev/work/orchestrator/.env",
            "echo $(rm -rf /tmp/x)",
            "echo \"$(whoami)\"",
            "cat \"$HOME/.ssh/id_ed25519\"",
            "cat \"${HOME}/.env\"",
            "ls $HOME_EXTRA",
            "ls \"$OTHER/foo\"",
            "/tmp/evil/ls -la",
            "LD_PRELOAD=/tmp/x.so ls",
            "sudo ls",
            "kill -9 1234",
            "launchctl bootout gui/501/foo",
        ] {
            assert_eq!(
                classify_shell_command(gated),
                ShellRisk::RequiresApproval,
                "expected RequiresApproval for `{gated}`"
            );
        }
    }

    /// Every entry ran another program, wrote a file or read a secret under `/bin/sh`
    /// while the classifier still called it read-only.
    #[cfg(unix)]
    #[test]
    fn shell_classifier_gates_hidden_execution() {
        for gated in [
            // The shell drops a comment; the classifier saw one long quoted argument.
            "echo hi #'\ntouch /tmp/x\n#'",
            "echo hi;#'\ntouch /tmp/x\n#'",
            // Globs and tilde forms the shell expands and the path checks do not.
            "sort [-]o* f",
            "sort [-]ofile f",
            "cat ~root/x",
            "cat ~+/x",
            "ls\r-la",
            // awk is a programming language.
            "awk 'BEGIN{c=\"touch /tmp/x\"; print \"x\" | c}'",
            "awk '{print}' notes.txt",
            // Long options can be abbreviated, and short ones bundled.
            "sort --outp=/tmp/x f",
            "sort --compress-prog=sh f",
            "sort -ro/tmp/x f",
            "sort -T /tmp f",
            "tree -R -L 1 -H . .",
            "tree -ao/tmp/x .",
            "file -C -m magic",
            "file --comp -m magic",
            // Shell builtins that assign variables or evaluate their operand.
            "printf -v PATH %s /tmp/evil; ls",
            "test -v 'a[$(touch /tmp/x)]'",
            "[ -v 'a[$(touch /tmp/x)]' ]",
            // xargs options that take a value move the word that names the command.
            "echo a | xargs -a echo touch /tmp/x",
            "echo a | xargs --process-slot-var echo touch /tmp/x",
            "echo a | xargs -n echo touch /tmp/x",
            "echo a | xargs -I touch /tmp/x",
            "echo touch | xargs -I ls ls /tmp/x",
            // Pieces that only become a secret path at run time.
            "printf '%s%s' /home/dev/.s sh/id_rsa | xargs head",
            "timeout --kill 1 5 ls",
            // sqlite3 functions that write files and start an editor.
            "sqlite3 -readonly :memory: \"select writefile('/tmp/x','x')\"",
            "sqlite3 -readonly :memory: \"select edit('x','touch /tmp/x; true')\"",
            // git writes and runs programs named by options.
            "git remote -v add evil ext::sh",
            "git remote -v update",
            "git remote show origin",
            "git diff --outpu=/tmp/x HEAD",
            "git diff --ext-d HEAD",
            "git log --show-sig",
            "git cat-file --textconv HEAD:f",
            "git cat-file --filters HEAD:f",
            "git --bare log -p",
            "git -p log",
            "ffprobe -report clip.mp4",
            "lsof -Db/tmp/x",
            "gh pr list -R evil.example/o/r --search data",
            "gh repo view git@evil.example:o/r",
            "cat 'Library/Group Containers/group.net.whatsapp.WhatsApp.shared/ChatStorage.sqlite'",
            // Shows what other programs were started with.
            "ps aux",
            // A quoted 2 is a file name, not a file descriptor.
            "uniq notes.txt '2'>&1",
            "cat \\2>&1",
            // sh resolves this `$HOME`; the path checks do not.
            "cat \"///$HOME/notes.txt\"",
            "cat /proc/1/environ",
        ] {
            assert_eq!(
                classify_shell_command(gated),
                ShellRisk::RequiresApproval,
                "expected RequiresApproval for `{gated}`"
            );
        }
        for safe in [
            "sort -t, -k2,2n -u table.csv | head -5",
            "sort --reverse --key=2 table.csv",
            "file photo.jpg",
            "tree -L 2 src",
            "rg -l foo | xargs -n 1 ls -l",
            "timeout -k 5 10 ls",
            "git remote -v",
            "git remote get-url origin",
            "cat ~/notes.md",
            "ls ~",
            "lsof -nP -iTCP:3000 -sTCP:LISTEN",
        ] {
            assert_eq!(
                classify_shell_command(safe),
                ShellRisk::SafeReadOnly,
                "expected SafeReadOnly for `{safe}`"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn git_folder_operands_cover_cd_and_dash_c() {
        let ops = |c: &str| git_folder_operands(c);
        assert_eq!(ops("ls -la"), None);
        assert_eq!(ops("git status"), Some(vec![]));
        assert_eq!(
            ops("cd a && git -C b log | head"),
            Some(vec!["a".to_owned(), "b".to_owned()])
        );
        assert_eq!(ops("cd; timeout 5 /usr/bin/git -C"), Some(vec![String::new(); 2]));
    }

    /// Random text goes to our splitter and to the real `/bin/sh`: both must read the same
    /// words. `NEXUS_FUZZ=20000` runs more of them.
    #[cfg(unix)]
    #[test]
    fn the_splitter_reads_words_like_sh() {
        const PIECES: [&str; 42] = [
            "a", "b", "p", " ", " ", "  ", "\t", "'", "'", "\"", "\"", "\\", "\\", "$", "$HOME", "\"$HOME/x\"",
            "\"${HOME}\"", "~", "~/", " ~/c", ">&1", ">/dev/null", "#", " #", "=", "-", "*", "?", "[", "!", "^", "%", "é", "`", ";p ", "\np ",
            "&&p ", "2", ">", " 2>/dev/null", "2>&1", "\r",
        ];
        let rounds: usize = std::env::var("NEXUS_FUZZ").ok().and_then(|n| n.parse().ok()).unwrap_or(1500);
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let dir = std::env::temp_dir().join(format!("nexus-words-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut compared = 0;
        for _ in 0..rounds {
            let mut command = String::from("p ");
            for _ in 0..=next(9) {
                command.push_str(PIECES[next(PIECES.len())]);
            }
            let Some(segments) = split_safe_shell_segments(&command) else {
                continue;
            };
            if segments.iter().any(|s| s[0] != "p") {
                continue;
            }
            let expected: String = segments
                .iter()
                .map(|s| {
                    let words = s[1..].iter().map(|w| {
                        // The start of a word is the only place where these mean the home folder.
                        match w.strip_prefix("$HOME").or_else(|| w.strip_prefix('~')) {
                            Some(rest) => format!("/h{rest}\n"),
                            None => format!("{w}\n"),
                        }
                    });
                    format!("<{}>", words.collect::<String>())
                })
                .collect();
            let out = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(format!("p() {{ printf '<'; for w in \"$@\"; do printf '%s\\n' \"$w\"; done; printf '>'; }}\n{command}"))
                .env_clear()
                .env("HOME", "/h")
                .current_dir(&dir)
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{command:?} -> {segments:?}");
            compared += 1;
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(compared > rounds / 20, "only {compared} of {rounds} compared");
        println!("{compared} of {rounds} compared");
    }

    /// Runs, under the real shell, whatever the classifier would let through. Each
    /// payload drops a marker file if it gets to write or start a program.
    #[cfg(unix)]
    #[test]
    fn nothing_called_read_only_leaves_a_marker() {
        let payloads = [
            "echo hi #'\ntouch MARK\n#'",
            "awk 'BEGIN{c=\"touch MARK\"; print \"x\" | c}'",
            "awk 'BEGIN{print \"x\" > \"MARK\"}'",
            "echo a | sort --outp=MARK",
            "echo a | sort -oMARK",
            "echo a | sort '-o' MARK",
            "sqlite3 -readonly :memory: \"select writefile('MARK','x')\"",
            "sqlite3 -readonly -safe :memory: \"select writefile('MARK','x')\"",
            "sqlite3 -readonly :memory: \"select edit('x','touch MARK; true')\"",
            "sqlite3 -readonly -safe :memory: \"select edit('x','touch MARK; true')\"",
            "echo MARK | xargs touch",
            "echo a | xargs -I touch touch MARK",
            "echo a | xargs -n 1 -t touch MARK",
            "echo MARK | xargs -I ls ls",
            "find . -maxdepth 0 -fprint MARK",
            "find . -maxdepth 0 -exec touch MARK ';'",
            "sed -n 'w MARK' seed",
            "sed -n '1,1w MARK' seed",
            "uniq seed MARK",
            "uniq -- seed MARK",
            "tree -o MARK .",
            "command touch MARK",
            "timeout -s KILL 5 touch MARK",
            "git --version > MARK",
            "ls 2>MARK",
            "git init -q MARK",
            "cat seed | tee MARK",
        ];
        for payload in payloads {
            let dir = std::env::temp_dir().join(format!(
                "nexus-marker-{}-{:x}",
                std::process::id(),
                payload.len() * 31 + usize::from(payload.as_bytes()[0])
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("seed"), "a\n").unwrap();
            if classify_shell_command(payload) == ShellRisk::SafeReadOnly {
                let _ = std::process::Command::new("/bin/sh")
                    .args(["-c", payload])
                    .current_dir(&dir)
                    .stdin(std::process::Stdio::null())
                    .output()
                    .unwrap();
            }
            let hit = dir.join("MARK").exists();
            let _ = std::fs::remove_dir_all(&dir);
            assert!(!hit, "ran without approval: `{payload}`");
        }
    }

    #[cfg(unix)]
    #[test]
    fn reads_of_secrets_are_never_free() {
        for cmd in [
            "cd; cat .ssh/work",
            "cd ~ && cat .ssh/work",
            "cd -P ~ && cat notes",
            "cd - && cat notes",
            "cat ~/.s''sh/work",
            "cat ~/.a\\ws/config",
            "git show HEAD:.e''nv",
            "gh auth status --show-token=true",
            "echo x | xargs wc",
            "sqlite3 -readonly -safe file:/tmp/x.db 'select 1'",
            "sqlite3 -readonly -safe ~/Library/Messages/chat.db 'select 1'",
            "sqlite3 -readonly -safe \"$HOME/Library/Application Support/Google/Chrome/Default/Cookies\" 'select 1'",
            "cat ~/.theonebot/runtime/remote-access.json",
            "cat /proc/1234/envi'ron'",
            "printf '%n' PATH; ls",
            "lsof -i@name.example",
            "gh auth status --hostname git.example.com",
            // Words that sh reads one way and a path check another.
            "git -C '~/repo' log",
            "git -C \"~/repo\" log",
            "git -C \\~/repo log",
            "git -C ''~/repo log",
            "git -C '$HOME/repo' log",
            "git -C \"\\$HOME/repo\" log",
            "cd link/.. && git log",
            "cd .. && cat notes",
        ] {
            assert_eq!(classify_shell_command(cmd), ShellRisk::RequiresApproval, "`{cmd}`");
        }
        for cmd in ["cd src && ls", "cat src/environment.rs", "rg token src", "git show HEAD:src/lib.rs"] {
            assert_eq!(classify_shell_command(cmd), ShellRisk::SafeReadOnly, "`{cmd}`");
        }
    }

    #[test]
    fn words_keep_the_backslashes_sh_keeps() {
        let words = extract_safe_shell_tokens(r#"cat "kn\own" "a\"b" kn\own"#).unwrap();
        assert_eq!(words, ["cat", r"kn\own", "a\"b", "known"]);
    }

    #[cfg(unix)]
    #[test]
    fn shell_classifier_allows_claude_scheduled_task_skill_and_blocks_env() {
        let mut allowed = vec![
            "cat ~/.claude/scheduled-tasks/example-task/SKILL.md".to_owned(),
            "cat \"$HOME/.claude/scheduled-tasks/example-task/SKILL.md\"".to_owned(),
            "cat \"${HOME}/.claude/scheduled-tasks/example-task/SKILL.md\"".to_owned(),
            "sed -n '1,40p' ~/.claude/scheduled-tasks/example-task/SKILL.md".to_owned(),
        ];
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim_end_matches('/');
            if !trimmed.is_empty() && !trimmed.contains(' ') {
                allowed.push(format!(
                    "cat {trimmed}/.claude/scheduled-tasks/example-task/SKILL.md"
                ));
            }
        }
        for safe in &allowed {
            assert_eq!(
                classify_shell_command(safe),
                ShellRisk::SafeReadOnly,
                "expected SafeReadOnly for `{safe}`"
            );
        }

        let mut blocked = vec![
            "cat ~/.claude/scheduled-tasks/example-task/.env".to_owned(),
            "cat ~/.claude/scheduled-tasks/example-task/.env.local".to_owned(),
            "cat \"$HOME/.claude/scheduled-tasks/example-task/.env\"".to_owned(),
            "cat ~/.claude/scheduled-tasks/example-task/.bridge-token".to_owned(),
            "cat ~/.claude/scheduled-tasks/example-task/.daemon-token".to_owned(),
            "cat ~/.claude/scheduled-tasks/example-task/secret.pem".to_owned(),
            "cat ~/.claude/scheduled-tasks/example-task/id_ed25519".to_owned(),
            "cat ~/.claude/scheduled-tasks/example-task/cookies.sqlite".to_owned(),
            "cat ~/.claude/scheduled-tasks/example-task/other.md".to_owned(),
            "cat ~/.claude/scheduled-tasks/example-task/sub/SKILL.md".to_owned(),
            "cat ~/.claude/scheduled-tasks/example-task/SKILL.md ~/.claude/scheduled-tasks/example-task/.env".to_owned(),
            "cat ~/.claude/scheduled-tasks/example-task/SKILL.md ~/.claude/settings.json".to_owned(),
            "cat \"~/.claude/scheduled-tasks/example-task/SKILL.md\"".to_owned(),
            "cat '~/.claude/scheduled-tasks/example-task/SKILL.md'".to_owned(),
            "cat '$HOME/.claude/scheduled-tasks/example-task/SKILL.md'".to_owned(),
            "cat --file=~/.claude/scheduled-tasks/example-task/SKILL.md".to_owned(),
            "cat ~/.claude/scheduled-tasks/example-task/SKILL.md\r/../../settings.json".to_owned(),
            "cat \"~/.claude/scheduled-tasks/example-task/SKILL.md\"/../../settings.json".to_owned(),
            "cat ~/.claude/.credentials.json".to_owned(),
            "cat ~/.claude/settings.json".to_owned(),
            "ls ~/.claude/scheduled-tasks".to_owned(),
            "cat ~/.ssh/.claude/scheduled-tasks/example-task/SKILL.md".to_owned(),
            "cat /tmp/fake/.claude/scheduled-tasks/example-task/SKILL.md".to_owned(),
        ];
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim_end_matches('/');
            if !trimmed.is_empty() && !trimmed.contains(' ') {
                blocked.push(format!(
                    "cat {trimmed}/.claude/scheduled-tasks/example-task/.env"
                ));
            }
        }
        for gated in &blocked {
            assert_eq!(
                classify_shell_command(gated),
                ShellRisk::RequiresApproval,
                "expected RequiresApproval for `{gated}`"
            );
        }

        // Quoted absolute path under a HOME containing spaces is preserved as one shell word.
        let spaced_home = Path::new("/Users/First Last");
        assert!(!references_disallowed_claude_path_in_home(
            "cat \"/Users/First Last/.claude/scheduled-tasks/example-task/SKILL.md\"",
            Some(spaced_home),
        ));
        assert!(!references_disallowed_claude_path_in_home(
            "cat '/Users/First Last/.claude/scheduled-tasks/example-task/SKILL.md'",
            Some(spaced_home),
        ));
        assert!(references_disallowed_claude_path_in_home(
            "cat \"/Users/First Last/.claude/scheduled-tasks/example-task/.env\"",
            Some(spaced_home),
        ));
    }
}
