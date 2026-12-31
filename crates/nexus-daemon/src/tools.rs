//! Unified Tool Registry bridging `nexus-pc`, dual-track `BrowserRouter`,
//! isolated `git worktree` code pipeline, 3-layer `MemoryEngine`, durable
//! `CronWatchdog`, persistent `Goals`, event `Triggers`, `~/.agents/skills`
//! (with Teach-a-Task crystallization), multi-agent `DAG` delegation, local
//! CLIs (`cua-driver`), and stdio `MCP` servers —
//! all under a single `PolicyEngine` + scoped `/auto` grants + `DlpRedactor`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use nexus_harness::WorktreeManager;
use nexus_ledger::{
    NewAgentMessage, NewCompanionIdea, NewCompanionLearning, NewFeedItem, NewGoal, NewLibraryItem,
    NewTrigger, UpsertCronJob,
};
use nexus_memory::{content_hash, prune_output, search_memory, write_vault_note};
use nexus_orchestrator::{
    PostBoardRequest, RecruitWorkersRequest, Schedule, SwitchModelRequest, infer_member_kind,
    infer_workspace_mode,
};
use nexus_pc::{BrowserAction, OsAction, OsDriver, PcError, RestrictedShell, ShellRequest};
use nexus_protocol::{
    AutonomyMode, CronKind, EventType, FeedKind, GoalStatus, IdeaStatus, LearningKind, LibraryKind,
    LibraryStatus, Sensitivity, SwarmMemberKind, SwarmMessageKind, SwarmWorkspaceMode, TriggerKind,
    new_id,
};
use nexus_protocol::{lang::pick, os, tr};
use nexus_security::{PolicyDecision, ScopeGrant, extract_safe_shell_tokens, git_folder_operands};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::process::Command;

use crate::agent::{AgentRunRequest, PendingChildSlot, run_autonomous_task_boxed};
use crate::state::{DaemonState, now_secs, redact_for_whatsapp, resolve_confined_worktree};

pub const MAX_TOOL_OUTPUT_CHARS: usize = 12_000;
const MAX_SUBPROC_CAPTURE_BYTES: u64 = 256 * 1024;
const MAX_PARALLEL_DELEGATES: usize = 4;
const SAFE_SUBPROC_ENV: &[&str] = &["PATH", "HOME", "USER", "LANG", "LC_ALL", "TMPDIR"];

fn apply_safe_env(cmd: &mut Command) {
    cmd.env_clear();
    for key in SAFE_SUBPROC_ENV.iter().chain(os::EXTRA_ENV) {
        if let Ok(val) = std::env::var(key) {
            cmd.env(key, val);
        }
    }
}

fn format_approval_summary(dlp: &nexus_security::DlpRedactor, raw: &str) -> (String, String) {
    let redacted = redact_for_whatsapp(dlp, raw);
    const MAX_SUMMARY_CHARS: usize = 600;
    let count = redacted.chars().count();
    let summary = if count > MAX_SUMMARY_CHARS {
        let head: String = redacted.chars().take(MAX_SUMMARY_CHARS).collect();
        tr!(
            "{head}… [TRUNCATED, {count} chars: review it in the Dashboard before you approve]",
            "{head}… [TRUNCADO {count} chars — revise no Dashboard antes de aprovar]"
        )
    } else {
        redacted.clone()
    };
    (summary, redacted)
}

pub(crate) fn sanitize_whatsapp_outbound(text: &str) -> String {
    // Prevent prompt-injected models from sending `/approve`, `/auto`, or any
    // slash command into the owner's self-chat.
    text.lines()
        .map(|line| {
            if line.trim_start().starts_with('/') {
                format!("› {line}")
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn check_outbound_url_dlp(state: &DaemonState, url: &str) -> Result<(), ToolExecOutcome> {
    match state.dlp.redact(url) {
        Ok(res) if res.redactions == 0 => Ok(()),
        Ok(_) => Err(ToolExecOutcome::Denied(
            "outbound URL blocked by DLP (secret pattern detected in URL)".into(),
        )),
        Err(e) => Err(ToolExecOutcome::Denied(format!(
            "outbound URL blocked by DLP: {e}"
        ))),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolContext {
    pub task_id: String,
    pub root_task_id: String,
    pub thread_id: Option<String>,
    pub depth: i64,
    pub autonomy: AutonomyMode,
    pub goal_id: Option<String>,
    pub notify_whatsapp: bool,
}

#[derive(Debug, Clone)]
pub enum ToolExecOutcome {
    Completed {
        output: String,
        artifacts: Vec<String>,
    },
    ApprovalRequired {
        policy_tool: String,
        action_summary: String,
        args_redacted: String,
        risk_reason: String,
    },
    WaitingChildren {
        children: Vec<PendingChildSlot>,
        approval_ids: Vec<String>,
        suspended_resume_at: Option<i64>,
    },
    Denied(String),
}

pub fn format_child_delegation_summary(
    child_id: &str,
    slot_id: Option<&str>,
    steps: usize,
    reply: &str,
) -> String {
    format!(
        "[subagent `{child_id}` slot=`{}` steps={steps}]\n{reply}",
        slot_id.unwrap_or("-"),
    )
}

/// Compact, cache-stable tool catalog injected into the agent system prompt so
/// every CLI subscription (`agy`, `claude`, `codex`, `gemini`) and HTTP/local
/// model can invoke any theONEBOT capability using `<nexus_tool>...</nexus_tool>`.
pub fn tool_catalog_prompt(mcp_servers: &[String]) -> String {
    let mcp_line = if mcp_servers.is_empty() {
        "- `mcp.list_tools` / `mcp.call`: bridge MCP (configure `config/mcp.local.toml`)."
            .to_owned()
    } else {
        format!(
            "- `mcp.list_tools` `{{\"server\"?}}` | `mcp.call` `{{\"server\",\"tool\",\"args\"}}` (active servers: {}).",
            mcp_servers.join(", ")
        )
    };

    format!(
        "## Autonomous Tool Protocol (`nexus-os`)\n\
         You can autonomously execute real tools on the user's Mac and projects. To call a tool, emit one or more blocks in this EXACT format:\n\
         <nexus_tool>{{\"name\":\"<tool_name>\",\"args\":{{...}}}}</nexus_tool>\n\
         When you emit `<nexus_tool>` blocks, STOP and wait for the `<tool_result>` blocks before answering the user. \
         When no more tools are needed, answer concisely, in the language the user writes in, without `<nexus_tool>` tags.\n\
         If a tool requires Tier 2 approval, the daemon will pause, request human approval, execute it upon approval, and resume you automatically.\n\n\
         ## WhatsApp & Execution Rules\n\
         - VERIFY FIRST: whenever the user refers to a recent alert, link, contact, WhatsApp chat, cron, file, or error, inspect real state with tools (`whatsapp.recent_notifications`, `whatsapp.read_chats`, `cron.list`, `fs.read`/`fs.search`, `memory.search`) BEFORE answering — never guess.\n\
         - OBEY THE CURRENT ASK: answer the user's latest message (and any quoted message or `<recent_whatsapp_notifications>` item it refers to). Do not drag unrelated old summary topics into the reply.\n\
         - HONESTY: never claim an action was executed unless a `<tool_result>` confirmed it. If a tool failed or needs approval, state clearly what happened.\n\
         - WHATSAPP UX: be direct and mobile-friendly; never send `file:///` paths (they do not open on phones); when the user asks for a message/reply to copy and paste, provide the ready-to-paste text inline.\n\
         - NO UNSOLICITED EXTERNAL SENDS: never send messages to third-party contacts without explicit approval; use `whatsapp.notify_owner` only for asynchronous proactive alerts (normal replies go in your assistant text).\n\n\
         Available tools:\n\
         - `memory.search` `{{\"query\",\"scope\"?,\"limit\"?}}` — BM25 search over the notes vault + threads + curated memory (Tier 0)\n\
         - `memory.remember` `{{\"fact\"}}` — saves a durable fact to MEMORY.md (Tier 1)\n\
         - `memory.write_vault` `{{\"relative_path\",\"content\"}}` — creates/updates a markdown note in the notes vault (Tier 1)\n\
         - `whatsapp.recent_notifications` `{{\"limit\"?,\"hours\"?}}` — reads the full text of alerts/crons recently sent to the user's self-chat (Tier 0)\n\
         - `whatsapp.read_chats` `{{\"query\"?,\"limit\"?}}` — reads recent chats/messages from the Mac's local WhatsApp, read-only; without `query` it lists active chats, with `query` (name/phone/JID) it reads the latest messages + attachments (Tier 2)\n\
         - `projects.list` `{{}}` — lists configured and discovered local projects (Tier 0)\n\
         - `session.list` `{{\"project_id\"?,\"source\"?,\"limit\"?}}` — lists local Claude Code, Antigravity, Codex and Grok Build sessions (Tier 0)\n\
         - `session.read` `{{\"source\",\"session_id\",\"project_id\"?,\"limit\"?}}` — reads the latest messages of a session: Claude Code / Antigravity / Codex / Grok Build (Tier 0)\n\
         - `session.send` `{{\"project_id\",\"source\"?,\"session_id\"?,\"message\",\"background\"?}}` — creates a session or continues an existing one (`session_id`: ID, prefix or `\"last\"`) in Claude Code (`claude-code`, default), Antigravity (`antigravity`), Codex (`codex-cli`) or Grok Build (`grok-build`) (Tier 2 — needs `/approve` in balanced mode or `/auto session.send`)\n\
         - `session.handoff` `{{\"project_id\",\"objective\",\"source\"?,\"done_criteria\"?,\"decisions\"?,\"open_items\"?,\"ids\"?,\"approvals\"?,\"invariants\"?}}` — opens a NEW background session for a new, independent request (1 request per session), with a structured brief in `runtime/handoffs/`; it reports in the thread. Use it instead of asking the user to open a session. Limit: 2 Claude Code (Opus) sessions at a time (Tier 2)\n\
         - `fs.read` `{{\"path\",\"start_line\"?,\"end_line\"?}}` — reads a file inside $HOME (Tier 0)\n\
         - `fs.search` `{{\"pattern\",\"path\"?}}` — fast literal search (`rg -F`) inside $HOME (Tier 0)\n\
         - `fs.list` `{{\"path\"?,\"limit\"?}}` — lists files and folders inside $HOME (Tier 0)\n\
         - `code.run_task` `{{\"project_id\",\"objective\",\"require_merge_approval\"?,\"wait\"?}}` — starts a coding agent in an isolated git worktree + 0-token tests + cross-review (Tier 1)\n\
         - `code.task_diff` `{{\"task_id\"}}` — reads a worktree's diff (Tier 0)\n\
         - `swarm.launch` `{{\"goal\",\"project_id\"?,\"autonomy_mode\"?,\"max_concurrency\"?,\"auto_start\"?,\"source_hint\"?}}` — Regent dispatch: automatically finds the best matching git repository (or creates a managed folderless workspace), recruits domain leaders & 1 focused agent per small task (up to 24 workers; `inherit` read-only vs `worktree` edits); plans in `assisted` mode by default (Tier 1; `auto_start:true` is Tier 2)\n\
         - `swarm.status` `{{\"swarm_id\"?}}` — inspects recent swarms or a specific swarm's workers, board posts and blockers (Tier 0)\n\
         - `swarm.board_post` `{{\"swarm_id\",\"body\",\"to_node\"?,\"kind\"?}}` — posts a numbered message to a swarm's shared board and wakes `@mentioned` workers (Tier 1)\n\
         - `swarm.add_worker` `{{\"swarm_id\",\"name\",\"brief\",\"tasks\"?,\"workspace_mode\"?,\"member_kind\"?,\"preferred_source\"?}}` — dynamically recruits 1 worker or a sharded batch (`tasks[]` -> `<name>-1..N`) into an existing swarm (`inherit` read-only: Tier 1; `worktree`: Tier 2)\n\
         - `swarm.switch_model` `{{\"swarm_id\",\"node_key\",\"preferred_source\",\"model_override\"?,\"wake\"?}}` — switches the provider/model slot of a waiting or quota-paused swarm worker (Tier 1)\n\
         - `shell.exec` `{{\"command\",\"cwd\"?,\"timeout_secs\"?}}` — restricted shell (on macOS Tier 1, autonomous, for reads/queries such as ls/rg/cat/sed/sqlite3 -safe -readonly/git status in a known project, in a sandbox without writing, network or secret files; Tier 2 for writes, scripts, gh, ps and external sends, and for every command on Windows and Linux; catastrophic commands are blocked)\n\
         - `pc.sysinfo` `{{}}` | `pc.screenshot` `{{\"display\"?}}` — diagnostics and a silent screenshot (Tier 0)\n\
         - `pc.os_action` `{{\"action\":\"frontmost_app\"|\"open_app\"|\"notify\"|\"keystroke\"|\"click\",...}}` — native macOS control (Tier 0/2)\n\
         - `pc.cua` `{{\"args\":[\"call\",\"<tool>\",\"<json>\"]}}` — computer use on the real Mac through `cua-driver` (observation: `list_apps`/`list_windows`/`get_window_state`/`get_browser_state`; actions: `click`/`type_text`/`press_key`/`hotkey`/`launch_app`/`browser_navigate`/`browser_click`/`browser_type`). For signed-in sites (Stripe, Meta, Google etc.) use the Mac's real Chrome through `browser.*` (extension) or `pc.cua`; NEVER `browser.public_fetch`/`browser.navigate_isolated`, which open an empty Chromium with no login. If a password/2FA is requested, ask the user to finish signing in and continue afterwards.\n\
         - `browser.status` `{{}}` | `browser.tabs` `{{}}` | `browser.observe` `{{\"domain\"?,\"modal_only\"?}}` — signed-in browser through the Chrome extension (Tier 0)\n\
         - `browser.act_authenticated` `{{\"action_name\",\"payload\"}}` — action on a signed-in site through the extension on port 8765 (Tier 2)\n\
         - `browser.public_fetch` `{{\"url\",\"mode\"?:\"text\"|\"links\"|\"act_steps\",\"steps\"?}}` — isolated Playwright for public pages (Tier 1)\n\
         - `web.crawl` `{{\"url\",\"max_chars\"?}}` — lean web extraction through Playwright (Tier 1)\n\
         - `cron.list` `{{\"filter\"?}}` | `cron.run` `{{\"cron_id\"}}` | `cron.toggle` `{{\"cron_id_or_name\",\"enabled\":true|false}}` | `cron.create` `{{\"name\",\"kind\":\"script\"|\"agent\",\"schedule_expr\",\"script_path\"?,\"prompt_template\"?,\"working_dir\"?,\"role_profile\"?}}` (Tier 0/1; create: Tier 2)\n\
         - `goal.create` `{{\"title\",\"description\",\"category\"?,\"next_action\"?,\"check_interval_secs\"?,\"project_id\"?,\"milestones\"?,\"notify_whatsapp\"?}}` | `goal.list` `{{}}` | `goal.update` `{{\"goal_id\",\"status\"?,\"milestones\"?,\"state\"?,\"summary\"?,\"next_action\"?,\"library_item_id\"?,\"next_check_secs\"?}}` (Tier 1; create: Tier 2)\n\
         - `idea.list` `{{\"status\"?,\"category\"?}}` | `idea.create` `{{\"title\",\"summary\",\"category\",\"action_prompt\",\"source_refs\":[...]}}` | `idea.update_status` `{{\"idea_id\",\"status\",\"note\"?}}` (Tier 0/1)\n\
         - `feed.publish` `{{\"kind\"?,\"title\",\"body_md\",\"category\"?,\"priority\"?}}` (Tier 1)\n\
         - `library.list` `{{\"kind\"?,\"query\"?}}` | `library.read` `{{\"item_id\"}}` | `library.save` `{{\"title\",\"kind\",\"category\"?,\"content_md\",\"summary\"?,\"status\"?,\"goal_id\"?,\"idea_id\"?}}` (Tier 0/1)\n\
         - `learning.list` `{{}}` | `learning.record` `{{\"kind\",\"statement\",\"evidence\"?,\"category\"?}}` (Tier 0/1)\n\
         - `trigger.create` `{{\"name\",\"kind\":\"webhook\"|\"command_watch\",\"command\"?,\"action_prompt\",\"cooldown_secs\"?,\"goal_id\"?}}` | `trigger.list` `{{}}` (create: Tier 2)\n\
         - `skill.list` `{{}}` | `skill.read` `{{\"name\"}}` | `skill.crystallize` `{{\"name\",\"description\",\"instructions\",\"script_content\"?}}` — reads installed skills and crystallizes reusable routines / 0-token scripts (Tier 0/1)\n\
         - `agent.delegate` `{{\"role\",\"objective\",\"max_steps\"?}}` | `agent.delegate_parallel` `{{\"tasks\":[{{\"role\",\"objective\"}}]}}` — recruits DAG sub-agents spread across quota plans (Tier 1)\n\
         - `agent.mailbox_send` `{{\"topic\",\"content\",\"to_task_id\"?,\"artifacts\"?}}` | `agent.mailbox_read` `{{\"limit\"?}}` — handoff between agents (Tier 0/1)\n\
         - `whatsapp.notify_owner` `{{\"text\"}}` — sends a proactive alert to the user's self-chat (Tier 1)\n\
         {mcp_line}"
    )
}

async fn active_grants_for(state: &DaemonState, ctx: &ToolContext) -> Vec<ScopeGrant> {
    let Some(tid) = ctx.thread_id.as_deref() else {
        return Vec::new();
    };
    state
        .ledger
        .list_active_grants(tid, now_secs())
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|g| ScopeGrant {
            scope_pattern: g.scope_pattern,
            expires_at: g.expires_at,
        })
        .collect()
}

/// The catastrophic-command rules know POSIX shells better than `cmd.exe`, so on
/// Windows `/auto` and standing grants do not cover shell commands: each one asks.
fn always_asks(policy_tool: &str) -> bool {
    cfg!(windows) && policy_tool.starts_with("shell.exec")
}

fn eval_policy(
    state: &DaemonState,
    ctx: &ToolContext,
    grants: &[ScopeGrant],
    policy_tool: &str,
    summary: &str,
    force_approved: bool,
) -> Result<(), ToolExecOutcome> {
    let (eff_autonomy, grants) = if force_approved {
        (AutonomyMode::Auto, grants)
    } else if always_asks(policy_tool) {
        (AutonomyMode::Balanced, &[][..])
    } else {
        (ctx.autonomy, grants)
    };
    match state
        .policy
        .evaluate_with_grants(policy_tool, summary, eff_autonomy, grants, now_secs())
    {
        PolicyDecision::Allow { .. } => Ok(()),
        PolicyDecision::Deny { reason } => Err(ToolExecOutcome::Denied(reason)),
        PolicyDecision::RequireApproval { reason, .. } => {
            let (action_summary, args_redacted) = format_approval_summary(&state.dlp, summary);
            Err(ToolExecOutcome::ApprovalRequired {
                policy_tool: policy_tool.to_owned(),
                action_summary,
                args_redacted,
                risk_reason: reason,
            })
        }
    }
}

fn effective_autonomy_for_pc(
    ctx: &ToolContext,
    grants: &[ScopeGrant],
    policy_tool: &str,
    force_approved: bool,
) -> AutonomyMode {
    if !force_approved && always_asks(policy_tool) {
        return AutonomyMode::Balanced;
    }
    if force_approved || ctx.autonomy == AutonomyMode::Auto {
        return AutonomyMode::Auto;
    }
    let now = now_secs();
    if grants.iter().any(|g| g.matches(policy_tool, now)) {
        AutonomyMode::Auto
    } else {
        AutonomyMode::Balanced
    }
}

fn map_pc_err(state: &DaemonState, summary: &str, err: PcError) -> ToolExecOutcome {
    match err {
        PcError::ApprovalRequired { tool, reason } => {
            let (action_summary, args_redacted) = format_approval_summary(&state.dlp, summary);
            ToolExecOutcome::ApprovalRequired {
                policy_tool: tool,
                action_summary,
                args_redacted,
                risk_reason: reason,
            }
        }
        PcError::PolicyDenied(r) => ToolExecOutcome::Denied(r),
        other => ToolExecOutcome::Completed {
            output: format!("error: {other}"),
            artifacts: Vec::new(),
        },
    }
}

fn finalize_output(state: &DaemonState, raw: &str, artifacts: Vec<String>) -> ToolExecOutcome {
    match state.dlp.redact(raw) {
        Ok(safe) => ToolExecOutcome::Completed {
            output: prune_output(&safe.text, MAX_TOOL_OUTPUT_CHARS),
            artifacts,
        },
        Err(e) => ToolExecOutcome::Denied(format!("DLP blocked tool output: {e}")),
    }
}

fn is_forbidden_read_path(canon: &Path) -> bool {
    if !canon.is_dir() && nexus_security::is_allowed_claude_scheduled_task_skill(canon) {
        return false;
    }
    let s = os::slashed(&canon.to_string_lossy()).to_ascii_lowercase();
    let file_name = canon
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if cfg!(windows) && is_windows_secret_path(&s, &file_name) {
        return true;
    }
    nexus_security::is_secret_path(&s)
        || s.split('/')
            .any(|seg| seg.starts_with(".claude-") && seg.len() > ".claude-".len())
}

/// Windows counterparts of `~/Library/Keychains` and `~/.config/gh`, lowercase.
const WINDOWS_SECRET_DIRS: [&str; 5] = [
    "microsoft/credentials",
    "microsoft/protect",
    "microsoft/vault",
    "github cli",
    "roaming/gnupg",
];

/// Takes a lowercase path with `/` separators. A `:` in the name is an alternate data
/// stream: `.env::$DATA` reads `.env`.
fn is_windows_secret_path(path: &str, file_name: &str) -> bool {
    file_name.contains(':')
        || WINDOWS_SECRET_DIRS
            .iter()
            .any(|dir| path.ends_with(&format!("/{dir}")) || path.contains(&format!("/{dir}/")))
}

/// A shell word as a path: `~` and `$HOME` expanded, relative words under `base`.
fn expand_shell_path(raw: &str, base: &Path) -> PathBuf {
    let rel = if matches!(raw, "~" | "$HOME" | "${HOME}") {
        Some("")
    } else {
        ["~/", "$HOME/", "${HOME}/"]
            .iter()
            .find_map(|p| raw.strip_prefix(p))
    };
    match (rel, os::home_var()) {
        // Repeated slashes go, so `$HOME//.ssh` stays under HOME as in a POSIX shell
        // instead of `join` resetting to `/`.
        (Some(rel), Ok(home)) => PathBuf::from(home).join(rel.trim_start_matches('/')),
        (Some(_), Err(_)) => PathBuf::from(raw),
        (None, _) => base.join(raw),
    }
}

/// The metadata folder git would use from `dir`: the first `.git` on the way up, followed
/// when it is a file, or a folder laid out as one itself.
fn git_dir_from(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().find_map(|d| {
        let dot = d.join(".git");
        if dot.symlink_metadata().is_ok() {
            let link = std::fs::read_to_string(&dot).ok();
            let target = link.as_deref().and_then(|s| s.strip_prefix("gitdir:"));
            Some(target.map_or(dot, |t| d.join(t.trim())))
        } else {
            d.join("HEAD").exists().then(|| d.to_path_buf())
        }
    })
}

/// Git runs programs named in a repository's own config, so a git command is read-only
/// only when its metadata belongs to a project the user already works in, which covers
/// that project's worktrees and submodules. An unpacked archive or a repository hidden
/// inside another one is not.
pub(crate) async fn git_outside_known_repos(
    state: &DaemonState,
    command: &str,
    cwd: &Path,
) -> bool {
    let Some(operands) = git_folder_operands(command) else {
        return false;
    };
    // A failed `cd` leaves git in an earlier folder, so every combination counts.
    let Ok(cwd) = os::canonicalize(cwd) else {
        return true;
    };
    let mut dirs = vec![cwd];
    for raw in &operands {
        let next: Vec<PathBuf> = dirs
            .iter()
            .filter_map(|base| os::canonicalize(expand_shell_path(raw, base)).ok())
            .collect();
        if raw.is_empty() || next.is_empty() || dirs.len() > 32 {
            return true;
        }
        dirs.extend(next);
    }
    let git_dirs: Vec<PathBuf> = dirs.iter().filter_map(|d| git_dir_from(d)).collect();
    if git_dirs.is_empty() {
        return false;
    }
    let index = state.workspace_index().await;
    let known: Vec<PathBuf> = state
        .projects
        .projects
        .values()
        .map(|p| p.repo_path.as_str())
        .chain(index.projects.iter().map(|p| p.repo_path.as_str()))
        .filter_map(|p| os::canonicalize(p).ok())
        // A project can be a folder inside its repository.
        .filter_map(|p| {
            p.ancestors()
                .map(|d| d.join(".git"))
                .find(|g| g.symlink_metadata().is_ok())
        })
        .filter(|g| g.symlink_metadata().is_ok_and(|m| m.is_dir()))
        .collect();
    git_dirs
        .iter()
        .any(|g| !os::canonicalize(g).is_ok_and(|g| known.iter().any(|k| g.starts_with(k))))
}

/// Resolves symlink/canonical targets of path-like tokens in a read-only shell
/// command against `cwd` (and any earlier `cd <dir>` token) so a benign-looking
/// symlink pointing into `~/.ssh`, `.env`, `.daemon-token`, etc. cannot bypass
/// `is_forbidden_read_path` under `shell.exec_safe`.
fn shell_tokens_touch_forbidden_path(command: &str, cwd: &Path) -> bool {
    let Some(tokens) = extract_safe_shell_tokens(command) else {
        return false;
    };
    let mut base_dirs: Vec<PathBuf> = vec![cwd.to_path_buf()];
    for (i, tok) in tokens.iter().enumerate() {
        // A `cd` can fail, be skipped by `||` or run in a pipe's own shell, so any earlier
        // folder can still be the current one.
        if tok == "cd"
            && let Some(dir) = tokens.get(i + 1)
        {
            for next in base_dirs
                .iter()
                .filter_map(|base| os::canonicalize(expand_shell_path(dir, base)).ok())
                .collect::<Vec<_>>()
            {
                if !base_dirs.contains(&next) {
                    base_dirs.push(next);
                }
            }
            if base_dirs.len() > 64 {
                return true;
            }
        }
        let mut candidates = vec![tok.as_str()];
        candidates.extend(tok.split_once('=').map(|(_, rhs)| rhs));
        if tok.starts_with('-') {
            // A value glued to its option: `-f.ssh/config`, `-rf/etc/x`.
            candidates.extend(tok.get(2..));
            candidates.extend(tok.find(['.', '/', '~']).map(|at| &tok[at..]));
        }
        for cand in candidates.into_iter().filter(|c| !c.is_empty()) {
            for base in &base_dirs {
                let Ok(canon) = os::canonicalize(expand_shell_path(cand, base)) else {
                    continue;
                };
                if is_forbidden_read_path(&canon) {
                    return true;
                }
            }
        }
    }
    false
}

/// The arguments an approval text does not show yet, so nothing is approved unseen.
fn other_args(args: &Value, shown: &[&str]) -> String {
    let mut out = String::new();
    for (key, value) in args.as_object().into_iter().flatten() {
        let empty = value.is_null() || value.as_str().is_some_and(|v| v.trim().is_empty());
        if !empty && !shown.contains(&key.as_str()) {
            out.push_str(&match value.as_str() {
                Some(text) => format!("; {key}: {text}"),
                None => format!("; {key}: {value}"),
            });
        }
    }
    out
}

fn resolve_home_path(raw: &str) -> Result<PathBuf, String> {
    let home = os::home_var().map_err(|_| "HOME not set".to_owned())?;
    let home_canon = os::canonicalize(&home).map_err(|e| format!("invalid HOME: {e}"))?;
    let expanded = if let Some(rest) = os::slashed(raw.trim()).strip_prefix("~/") {
        home_canon.join(rest)
    } else if raw.trim() == "~" {
        home_canon.clone()
    } else {
        PathBuf::from(raw.trim())
    };
    let canon =
        os::canonicalize(&expanded).map_err(|e| format!("path `{raw}` unavailable: {e}"))?;
    if !canon.starts_with(&home_canon) {
        return Err(format!("path `{raw}` escapes HOME"));
    }
    Ok(canon)
}

/// Executes one tool call by name under `PolicyEngine` + `ScopeGrant`s + `DlpRedactor`.
/// When `force_approved` is true, Tier 2 approval gates are satisfied for this
/// single call (used when resuming after explicit human approval), while
/// catastrophic blocks and DLP remain strictly enforced.
pub async fn execute_tool(
    state: &DaemonState,
    ctx: &ToolContext,
    tool_name: &str,
    args: &Value,
    force_approved: bool,
) -> ToolExecOutcome {
    let grants = active_grants_for(state, ctx).await;
    let arg_str = |k: &str| {
        args.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
    };

    match tool_name {
        "memory.search" => {
            let q = arg_str("query");
            if q.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `query` is required".into(),
                    artifacts: Vec::new(),
                };
            }
            let scope = args.get("scope").and_then(Value::as_str);
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(6)
                .clamp(1, 20) as usize;
            match search_memory(&state.ledger, q, scope, limit).await {
                Ok(hits) => {
                    if hits.is_empty() {
                        ToolExecOutcome::Completed {
                            output: pick(
                                "No results found in memory.",
                                "Nenhum resultado encontrado na memória.",
                            )
                            .into(),
                            artifacts: Vec::new(),
                        }
                    } else {
                        let lines: Vec<String> = hits
                            .into_iter()
                            .map(|h| {
                                format!(
                                    "- [{} | {}]: {}",
                                    h.scope,
                                    h.title,
                                    h.snippet.replace('\n', " ").trim()
                                )
                            })
                            .collect();
                        finalize_output(state, &lines.join("\n"), Vec::new())
                    }
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "memory.remember" => {
            let fact = arg_str("fact");
            if fact.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `fact` is required".into(),
                    artifacts: Vec::new(),
                };
            }
            let safe_fact = match state.dlp.redact(fact) {
                Ok(r) => r.text,
                Err(e) => return ToolExecOutcome::Denied(format!("DLP blocked memory write: {e}")),
            };
            match state.memory.curated().append_fact(&safe_fact) {
                Ok(added) => {
                    let _ = state.memory.curated().sync_to_fts(&state.ledger).await;
                    ToolExecOutcome::Completed {
                        output: if added {
                            pick(
                                "Fact saved to MEMORY.md and indexed in FTS5.",
                                "Fato salvo em MEMORY.md e indexado no FTS5.",
                            )
                            .into()
                        } else {
                            pick(
                                "That fact was already in MEMORY.md.",
                                "Fato já existia em MEMORY.md.",
                            )
                            .into()
                        },
                        artifacts: Vec::new(),
                    }
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "memory.write_vault" => {
            let rel = arg_str("relative_path");
            let content = arg_str("content");
            if rel.is_empty() || content.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `relative_path` and `content` are required".into(),
                    artifacts: Vec::new(),
                };
            }
            let Some(vault) = state.memory.vault_path() else {
                return ToolExecOutcome::Completed {
                    output: "error: vault_path not configured in config/memory.local.toml".into(),
                    artifacts: Vec::new(),
                };
            };
            let safe_content = match state.dlp.redact(content) {
                Ok(r) => r.text,
                Err(e) => return ToolExecOutcome::Denied(format!("DLP blocked vault write: {e}")),
            };
            match write_vault_note(&vault, rel, &safe_content) {
                Ok(path) => {
                    let _ = nexus_memory::sync_vault(&state.ledger, &vault).await;
                    ToolExecOutcome::Completed {
                        output: tr!(
                            "Note written and indexed in `{}`.",
                            "Nota gravada e indexada em `{}`.",
                            path.display()
                        ),
                        artifacts: vec![path.to_string_lossy().into_owned()],
                    }
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "projects.list" => {
            let index = state.workspace_index().await;
            let lines: Vec<String> = index
                .projects
                .iter()
                .take(40)
                .map(|p| {
                    format!(
                        "- `{}` (git={}): {}",
                        p.project_id, p.is_git_repo, p.repo_path
                    )
                })
                .collect();
            finalize_output(state, &lines.join("\n"), Vec::new())
        }
        "session.list" => {
            let project_filter = args
                .get("project_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let raw_source = args
                .get("source")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let source_filter = match raw_source {
                Some(raw) => match crate::state::normalize_external_source(raw) {
                    Some(norm) => Some(norm),
                    None => {
                        return ToolExecOutcome::Completed {
                            output: format!(
                                "error: unsupported source `{raw}` (use claude-code, antigravity, codex-cli or grok-build)"
                            ),
                            artifacts: Vec::new(),
                        };
                    }
                },
                None => None,
            };
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(15)
                .clamp(1, 50) as usize;
            if let Err(out) = eval_policy(
                state,
                ctx,
                &grants,
                "fs.read",
                "session.list",
                force_approved,
            ) {
                return out;
            }
            let index = state.workspace_index().await;
            let lines: Vec<String> = index
                .sessions
                .iter()
                .filter(|s| project_filter.is_none_or(|p| s.project_id == p))
                .filter(|s| source_filter.is_none_or(|src| s.source == src))
                .take(limit)
                .map(|s| {
                    let kind = if s.source == "antigravity" && !s.resumable {
                        "antigravity/desktop"
                    } else {
                        s.source.as_str()
                    };
                    let safe_title = match state.dlp.redact(&s.title) {
                        Ok(red) => red.text,
                        Err(_) => {
                            pick("[title redacted by DLP]", "[título redigido por DLP]").to_owned()
                        }
                    };
                    format!(
                        "- `{}` [{kind}] `{}` — {safe_title}",
                        s.project_id, s.session_id
                    )
                })
                .collect();
            let text = if lines.is_empty() {
                pick(
                    "No external session found for this filter.",
                    "Nenhuma sessão externa encontrada para esse filtro.",
                )
                .to_owned()
            } else {
                lines.join("\n")
            };
            finalize_output(state, &text, Vec::new())
        }
        "session.read" => {
            let raw_src = arg_str("source");
            let raw_sid = arg_str("session_id");
            if raw_src.is_empty() || raw_sid.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `source` and `session_id` are required".into(),
                    artifacts: Vec::new(),
                };
            }
            let Some(source) = crate::state::normalize_external_source(raw_src) else {
                return ToolExecOutcome::Completed {
                    output: format!("error: unsupported source `{raw_src}`"),
                    artifacts: Vec::new(),
                };
            };
            if let Err(out) = eval_policy(
                state,
                ctx,
                &grants,
                "fs.read",
                &format!("session.read {source}:{raw_sid}"),
                force_approved,
            ) {
                return out;
            }
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(16)
                .clamp(1, 60) as usize;
            let index = state.workspace_index().await;
            let resolved_sid = if let Some(pid) = args
                .get("project_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                match crate::state::resolve_session_id_hint(&index, pid, source, raw_sid) {
                    Ok(id) => id,
                    Err(e) => {
                        return ToolExecOutcome::Completed {
                            output: format!("error: {e}"),
                            artifacts: Vec::new(),
                        };
                    }
                }
            } else if raw_sid.eq_ignore_ascii_case("last")
                || raw_sid.eq_ignore_ascii_case("ultima")
                || raw_sid.eq_ignore_ascii_case("última")
            {
                match index.sessions.iter().find(|s| s.source == source) {
                    Some(s) => s.session_id.clone(),
                    None => {
                        return ToolExecOutcome::Completed {
                            output: tr!(
                                "error: no `{source}` session found",
                                "error: nenhuma sessão `{source}` encontrada"
                            ),
                            artifacts: Vec::new(),
                        };
                    }
                }
            } else if raw_sid.len() >= 6
                && !index
                    .sessions
                    .iter()
                    .any(|s| s.source == source && s.session_id == raw_sid)
            {
                let matches: Vec<&str> = index
                    .sessions
                    .iter()
                    .filter(|s| s.source == source && s.session_id.starts_with(raw_sid))
                    .map(|s| s.session_id.as_str())
                    .collect();
                if matches.len() == 1 {
                    matches[0].to_owned()
                } else if matches.len() > 1 {
                    return ToolExecOutcome::Completed {
                        output: tr!(
                            "error: session prefix `{raw_sid}` is ambiguous ({} sessions); give `project_id` or more characters",
                            "error: prefixo de sessão `{raw_sid}` ambíguo ({} sessões); informe `project_id` ou mais caracteres",
                            matches.len()
                        ),
                        artifacts: Vec::new(),
                    };
                } else {
                    raw_sid.to_owned()
                }
            } else {
                raw_sid.to_owned()
            };
            match crate::sessions::read_external_transcript(
                &index,
                &state.dlp,
                source,
                &resolved_sid,
            )
            .await
            {
                Ok(tr) => {
                    let start = tr.messages.len().saturating_sub(limit);
                    let mut out = vec![tr!(
                        "Session `{}` [{}] in `{}` — {}",
                        "Sessão `{}` [{}] em `{}` — {}",
                        tr.session_id,
                        tr.source,
                        tr.project_id,
                        tr.title
                    )];
                    for m in &tr.messages[start..] {
                        let snippet: String = m.content.chars().take(1_200).collect();
                        let tools_note = if m.tools.is_empty() {
                            String::new()
                        } else {
                            format!(" [tools: {}]", m.tools.join(", "))
                        };
                        out.push(format!("[{}{tools_note}]: {snippet}", m.role));
                    }
                    finalize_output(state, &out.join("\n\n"), Vec::new())
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "session.handoff" => {
            let raw_src = args
                .get("source")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("claude-code");
            let Some(source) = crate::state::normalize_external_source(raw_src) else {
                return ToolExecOutcome::Completed {
                    output: format!(
                        "error: unsupported source `{raw_src}` (use claude-code, antigravity, codex-cli or grok-build)"
                    ),
                    artifacts: Vec::new(),
                };
            };
            // The approval shows everything the new session will be told.
            let summary = match crate::handoff::HandoffBrief::from_args(
                String::new(),
                &ctx.task_id,
                source,
                args,
            ) {
                Ok(b) => format!(
                    "session.handoff {source} in {}: {}",
                    b.project_id,
                    b.render()
                ),
                Err(e) => {
                    return ToolExecOutcome::Completed {
                        output: format!("error: {e}"),
                        artifacts: Vec::new(),
                    };
                }
            };
            if let Err(out) = eval_policy(
                state,
                ctx,
                &grants,
                "session.handoff",
                &summary,
                force_approved,
            ) {
                return out;
            }
            let out = crate::handoff::run(state, ctx, source, args).await;
            finalize_output(state, &out, Vec::new())
        }
        "session.send" => {
            let project_id = arg_str("project_id");
            let message = arg_str("message");
            let raw_src = args
                .get("source")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("claude-code");
            if project_id.is_empty() || message.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `project_id` and `message` are required".into(),
                    artifacts: Vec::new(),
                };
            }
            let Some(source) = crate::state::normalize_external_source(raw_src) else {
                return ToolExecOutcome::Completed {
                    output: format!(
                        "error: unsupported source `{raw_src}` (use claude-code, antigravity, codex-cli or grok-build)"
                    ),
                    artifacts: Vec::new(),
                };
            };
            let summary = format!("session.send {source} in {project_id}: {message}");
            if let Err(out) = eval_policy(
                state,
                ctx,
                &grants,
                "session.send",
                &summary,
                force_approved,
            ) {
                return out;
            }
            let raw_sid = args
                .get("session_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let resolved_sid = if let Some(hint) = raw_sid {
                let index = state.workspace_index().await;
                match crate::state::resolve_session_id_hint(&index, project_id, source, hint) {
                    Ok(id) => Some(id),
                    Err(e) => {
                        return ToolExecOutcome::Completed {
                            output: format!("error: {e}"),
                            artifacts: Vec::new(),
                        };
                    }
                }
            } else {
                None
            };
            let background = args
                .get("background")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let overrides = match crate::sessions::ClaudeOverrides::from_tool_args(args) {
                Ok(o) => o,
                Err(e) => {
                    return ToolExecOutcome::Completed {
                        output: format!("error: {e}"),
                        artifacts: Vec::new(),
                    };
                }
            };
            match state
                .launch_external_session_turn(
                    source,
                    project_id,
                    resolved_sid.as_deref(),
                    message,
                    background && ctx.notify_whatsapp,
                    overrides,
                )
                .await
            {
                Ok(launched) => {
                    if background {
                        let out = tr!(
                            "`{source}` session started in the background in `{}` (task_id=`{}`, session_id=`{}`).",
                            "Sessão `{source}` iniciada em segundo plano em `{}` (task_id=`{}`, session_id=`{}`).",
                            launched.project_id,
                            launched.task_id,
                            launched
                                .session_id
                                .as_deref()
                                .unwrap_or(pick("new", "nova")),
                        );
                        finalize_output(state, &out, Vec::new())
                    } else {
                        let wait_task_id = launched.task_id.clone();
                        let wait_proj = launched.project_id.clone();
                        match tokio::time::timeout(Duration::from_secs(180), launched.rx).await {
                            Ok(Ok(Ok(turn))) => {
                                let out = format!(
                                    "[{}] {} (session_id=`{}`)\n\n{}",
                                    turn.source, turn.project_id, turn.session_id, turn.reply
                                );
                                finalize_output(state, &out, Vec::new())
                            }
                            Ok(Ok(Err(err))) => ToolExecOutcome::Completed {
                                output: format!("error: {err}"),
                                artifacts: Vec::new(),
                            },
                            Ok(Err(_)) => ToolExecOutcome::Completed {
                                output: pick(
                                    "error: the external session was cancelled",
                                    "error: sessão externa foi cancelada",
                                )
                                .into(),
                                artifacts: Vec::new(),
                            },
                            Err(_) => {
                                let out = tr!(
                                    "The `{source}` session in `{wait_proj}` is still running in the background (task_id=`{wait_task_id}`). Follow it in the app or cancel it with `/cancel {wait_task_id}`.",
                                    "Sessão `{source}` em `{wait_proj}` segue executando em segundo plano (task_id=`{wait_task_id}`). Acompanhe no app ou cancele com `/cancel {wait_task_id}`."
                                );
                                finalize_output(state, &out, Vec::new())
                            }
                        }
                    }
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "fs.read" => {
            let raw_path = arg_str("path");
            let canon = match resolve_home_path(raw_path) {
                Ok(p) => p,
                Err(e) => return ToolExecOutcome::Denied(e),
            };
            if !canon.is_file() {
                return ToolExecOutcome::Completed {
                    output: format!("error: `{raw_path}` is not a regular file"),
                    artifacts: Vec::new(),
                };
            }
            if is_forbidden_read_path(&canon) {
                return ToolExecOutcome::Denied(format!(
                    "sensitive credential file `{}` cannot be read directly",
                    canon.display()
                ));
            }
            if let Err(out) = eval_policy(state, ctx, &grants, "fs.read", raw_path, force_approved)
            {
                return out;
            }
            const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;
            if let Ok(meta) = tokio::fs::metadata(&canon).await
                && meta.len() > MAX_READ_BYTES
            {
                return ToolExecOutcome::Completed {
                    output: format!(
                        "error: file `{raw_path}` ({} bytes) exceeds 2 MiB read limit",
                        meta.len()
                    ),
                    artifacts: Vec::new(),
                };
            }
            match tokio::fs::read_to_string(&canon).await {
                Ok(text) => {
                    let start = args
                        .get("start_line")
                        .and_then(Value::as_u64)
                        .unwrap_or(1)
                        .max(1) as usize;
                    let end = args
                        .get("end_line")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize)
                        .unwrap_or_else(|| start.saturating_add(240));
                    let sliced: Vec<String> = text
                        .lines()
                        .enumerate()
                        .skip(start - 1)
                        .take(end.saturating_sub(start).saturating_add(1).min(400))
                        .map(|(idx, line)| format!("{}: {line}", idx + 1))
                        .collect();
                    finalize_output(state, &sliced.join("\n"), Vec::new())
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error reading file: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "fs.search" => {
            let pattern = arg_str("pattern");
            if pattern.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `pattern` is required".into(),
                    artifacts: Vec::new(),
                };
            }
            let target_dir = if !arg_str("path").is_empty() {
                match resolve_home_path(arg_str("path")) {
                    Ok(p) => p,
                    Err(e) => return ToolExecOutcome::Denied(e),
                }
            } else {
                state
                    .orchestrator
                    .worktrees()
                    .worktrees_root()
                    .to_path_buf()
            };
            if is_forbidden_read_path(&target_dir) {
                return ToolExecOutcome::Denied(format!(
                    "sensitive credential path `{}` cannot be searched",
                    target_dir.display()
                ));
            }
            if let Err(out) = eval_policy(
                state,
                ctx,
                &grants,
                "fs.search",
                &target_dir.to_string_lossy(),
                force_approved,
            ) {
                return out;
            }
            let mut cmd = Command::from(os::command("rg"));
            cmd.args([
                "-F",
                "-n",
                "--no-follow",
                "--max-count",
                "80",
                "--max-columns",
                "400",
                "--max-filesize",
                "512K",
                "--glob",
                "!**/.ssh/**",
                "--glob",
                "!**/.gnupg/**",
                "--glob",
                "!**/.aws/**",
                "--glob",
                "!**/.kube/**",
                "--glob",
                "!**/.docker/**",
                "--glob",
                "!**/.config/gh/**",
                "--glob",
                "!**/.codex/**",
                "--glob",
                "!**/.claude/**",
                "--glob",
                "!**/.gemini/**",
                "--glob",
                "!**/.hermes/whatsapp/**",
                "--glob",
                "!.env",
                "--glob",
                "!.env.*",
                "--glob",
                "!*.local.toml",
                "--glob",
                "!.netrc",
                "--glob",
                "!.npmrc",
                "--glob",
                "!.pypirc",
                "--glob",
                "!.git-credentials",
                "--glob",
                "!.zsh_history",
                "--glob",
                "!.bash_history",
                "--glob",
                "!.daemon-token",
                "--glob",
                "!.bridge-token",
                "--glob",
                "!bridge.token",
                "--glob",
                "!*.pem",
                "--glob",
                "!*.key",
                "--glob",
                "!*.p12",
                "--glob",
                "!auth.json",
                "--glob",
                "!.credentials.json",
                "--glob",
                "!oauth_creds.json",
                "--glob",
                "!**/.claude-*/**",
            ]);
            if cfg!(windows) {
                // File names ignore case there, so the exclusions above must too.
                cmd.arg("--glob-case-insensitive");
                for dir in WINDOWS_SECRET_DIRS {
                    cmd.arg("--glob").arg(format!("!**/{dir}/**"));
                }
            }
            // rg matches the exclusions from its own folder down: started inside a
            // protected one, it would not see that folder's name.
            if let Some(root) = target_dir.ancestors().last().filter(|r| r.is_absolute()) {
                cmd.current_dir(root);
            }
            cmd.arg("-e")
                .arg(pattern)
                .arg("--")
                .arg(&target_dir)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            match run_cmd_capped(&mut cmd, Duration::from_secs(15)).await {
                Ok(body) => {
                    if body.trim().is_empty() {
                        ToolExecOutcome::Completed {
                            output: pick("No matches found.", "Nenhuma ocorrência encontrada.")
                                .into(),
                            artifacts: Vec::new(),
                        }
                    } else {
                        finalize_output(state, &body, Vec::new())
                    }
                }
                Err(msg) => ToolExecOutcome::Completed {
                    output: msg,
                    artifacts: Vec::new(),
                },
            }
        }
        "fs.list" => {
            let target_dir = if !arg_str("path").is_empty() {
                match resolve_home_path(arg_str("path")) {
                    Ok(p) => p,
                    Err(e) => return ToolExecOutcome::Denied(e),
                }
            } else {
                state
                    .orchestrator
                    .worktrees()
                    .worktrees_root()
                    .to_path_buf()
            };
            if !target_dir.is_dir() {
                return ToolExecOutcome::Completed {
                    output: format!("error: `{}` is not a directory", target_dir.display()),
                    artifacts: Vec::new(),
                };
            }
            if is_forbidden_read_path(&target_dir) {
                return ToolExecOutcome::Denied(format!(
                    "sensitive credential path `{}` cannot be listed",
                    target_dir.display()
                ));
            }
            if let Err(out) = eval_policy(
                state,
                ctx,
                &grants,
                "fs.list",
                &target_dir.to_string_lossy(),
                force_approved,
            ) {
                return out;
            }
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(100)
                .clamp(1, 300) as usize;
            let mut entries = Vec::new();
            match tokio::fs::read_dir(&target_dir).await {
                Ok(mut rd) => {
                    while let Ok(Some(entry)) = rd.next_entry().await {
                        let p = entry.path();
                        if is_forbidden_read_path(&p) {
                            continue;
                        }
                        let name = entry.file_name().to_string_lossy().into_owned();
                        let kind = match entry.file_type().await {
                            Ok(ft) if ft.is_dir() => "dir",
                            Ok(ft) if ft.is_symlink() => "link",
                            _ => "file",
                        };
                        entries.push(format!("{kind}\t{name}"));
                    }
                    entries.sort();
                    let total = entries.len();
                    entries.truncate(limit);
                    let mut body = entries.join("\n");
                    if total > limit {
                        body.push_str(&tr!("\n... ({} more)", "\n... ({} mais)", total - limit));
                    }
                    if body.is_empty() {
                        body = pick("(empty directory)", "(diretório vazio)").into();
                    }
                    finalize_output(state, &body, Vec::new())
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error listing directory: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "swarm.status" => {
            let swarm_id = arg_str("swarm_id");
            if swarm_id.is_empty() {
                match state.ledger.list_recent_swarms(10).await {
                    Ok(list) => {
                        let lines: Vec<String> = list
                            .into_iter()
                            .map(|s| {
                                format!(
                                    "- `{}` [{}] `{}` — {}",
                                    s.swarm_id, s.status, s.project_id, s.title
                                )
                            })
                            .collect();
                        let text = if lines.is_empty() {
                            "No swarms found.".to_owned()
                        } else {
                            lines.join("\n")
                        };
                        finalize_output(state, &text, Vec::new())
                    }
                    Err(e) => ToolExecOutcome::Completed {
                        output: format!("error: {e}"),
                        artifacts: Vec::new(),
                    },
                }
            } else {
                match state.swarm_runner.get_snapshot(swarm_id).await {
                    Ok(Some(snap)) => {
                        let mut lines = vec![format!(
                            "swarm `{}` [{}] project=`{}` — {}",
                            snap.swarm.swarm_id,
                            snap.swarm.status,
                            snap.swarm.project_id,
                            snap.swarm.title
                        )];
                        for n in &snap.nodes {
                            lines.push(format!(
                                "- `{}` [{}/{}] ({}, {}/{}) — {}",
                                n.node_key,
                                n.stage,
                                n.member_state,
                                n.workspace_mode,
                                n.role,
                                n.preferred_source,
                                n.title
                            ));
                        }
                        if !snap.messages.is_empty() {
                            if snap.messages.len() >= 500 {
                                lines.push(format!(
                                    "Recent board posts: {} (window).",
                                    snap.messages.len()
                                ));
                            } else {
                                lines.push(format!("Recent board posts: {}.", snap.messages.len()));
                            }
                        }
                        finalize_output(state, &lines.join("\n"), Vec::new())
                    }
                    Ok(None) => ToolExecOutcome::Completed {
                        output: format!("error: swarm `{swarm_id}` not found"),
                        artifacts: Vec::new(),
                    },
                    Err(e) => ToolExecOutcome::Completed {
                        output: format!("error: {e}"),
                        artifacts: Vec::new(),
                    },
                }
            }
        }
        "swarm.launch" => {
            let goal = arg_str("goal");
            if goal.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `goal` is required".into(),
                    artifacts: Vec::new(),
                };
            }
            let auto_start = args
                .get("auto_start")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let policy_tool = if auto_start {
                "code.run_task"
            } else {
                "fs.read"
            };
            if let Err(out) = eval_policy(
                state,
                ctx,
                &grants,
                policy_tool,
                &format!("swarm.launch: {}", prune_output(goal, 120)),
                force_approved,
            ) {
                return out;
            }
            let project_id = args
                .get("project_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let autonomy_mode = match args
                .get("autonomy_mode")
                .and_then(Value::as_str)
                .map(str::trim)
            {
                Some("auto") => Some(nexus_protocol::SwarmAutonomyMode::Auto),
                Some("assisted") => Some(nexus_protocol::SwarmAutonomyMode::Assisted),
                _ => None,
            };
            let max_concurrency = args.get("max_concurrency").and_then(Value::as_i64);
            let source_hint = args
                .get("source_hint")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let req = crate::swarm_api::DispatchSwarmReq {
                goal: goal.to_owned(),
                project_id,
                autonomy_mode,
                max_concurrency,
                auto_start,
                source_hint,
                create_workspace_if_missing: true,
            };
            match crate::swarm_api::dispatch_swarm_internal(state, req).await {
                Ok(dispatched) => {
                    let sw = &dispatched.snapshot.swarm;
                    let workers: Vec<String> = dispatched
                        .snapshot
                        .nodes
                        .iter()
                        .map(|n| format!("`{}` ({}/{})", n.node_key, n.role, n.preferred_source))
                        .collect();
                    let text = format!(
                        "Swarm `{}` [{}] in `{}` ({}): {} worker(s) [{}].",
                        sw.swarm_id,
                        sw.status,
                        dispatched.project.project_id,
                        dispatched.match_reason,
                        dispatched.snapshot.nodes.len(),
                        workers.join(", ")
                    );
                    finalize_output(state, &text, Vec::new())
                }
                Err((_, msg)) => ToolExecOutcome::Completed {
                    output: format!("error: {msg}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "swarm.board_post" => {
            let swarm_id = arg_str("swarm_id");
            let body = arg_str("body");
            if swarm_id.is_empty() || body.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `swarm_id` and `body` are required".into(),
                    artifacts: Vec::new(),
                };
            }
            let to_node = args
                .get("to_node")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let kind = match args
                .get("kind")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(raw) => match raw.to_ascii_lowercase().parse::<SwarmMessageKind>() {
                    Ok(k) => k,
                    Err(_) => {
                        return ToolExecOutcome::Completed {
                            output: format!(
                                "error: invalid `kind` `{raw}` (use plan, handoff, steer, blocker, review or summary)"
                            ),
                            artifacts: Vec::new(),
                        };
                    }
                },
                None => SwarmMessageKind::Steer,
            };
            if let Err(out) = eval_policy(
                state,
                ctx,
                &grants,
                "fs.write_worktree",
                &format!("swarm.board_post `{swarm_id}`: {}", prune_output(body, 120)),
                force_approved,
            ) {
                return out;
            }
            let swarm = match state.ledger.get_swarm(swarm_id).await {
                Ok(Some(s)) => s,
                Ok(None) => {
                    return ToolExecOutcome::Completed {
                        output: format!("error: swarm `{swarm_id}` not found"),
                        artifacts: Vec::new(),
                    };
                }
                Err(e) => {
                    return ToolExecOutcome::Completed {
                        output: format!("error: {e}"),
                        artifacts: Vec::new(),
                    };
                }
            };
            let Some(mut project) = state.resolve_project_spec(&swarm.project_id).await else {
                return ToolExecOutcome::Completed {
                    output: format!("error: project `{}` not found", swarm.project_id),
                    artifacts: Vec::new(),
                };
            };
            let Some(canon) = crate::sessions::validate_exact_project_dir(&project.repo_path) else {
                return ToolExecOutcome::Denied(format!(
                    "project directory for `{}` is invalid or outside HOME",
                    swarm.project_id
                ));
            };
            project.repo_path = canon.to_string_lossy().into_owned();
            let nodes = match state.ledger.list_swarm_nodes(swarm_id).await {
                Ok(nodes) => nodes,
                Err(e) => {
                    return ToolExecOutcome::Completed {
                        output: format!("error: {e}"),
                        artifacts: Vec::new(),
                    };
                }
            };
            let from_node = if let Some(node) = nodes.into_iter().find(|n| n.task_id == ctx.task_id)
            {
                node.node_key
            } else if ctx.task_id == swarm.root_task_id || ctx.root_task_id == swarm.root_task_id {
                "coordinator".to_owned()
            } else {
                "user".to_owned()
            };
            match state
                .swarm_runner
                .post_board_message_with_record(
                    swarm_id,
                    &project,
                    PostBoardRequest {
                        from_node,
                        to_node,
                        kind,
                        body: body.to_owned(),
                    },
                )
                .await
            {
                Ok((snap, msg)) => {
                    let mentions_tag = if msg.mentions.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " mentions=[{}]",
                            msg.mentions
                                .iter()
                                .map(|k| format!("@{k}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    };
                    let text = format!(
                        "Posted #{} to swarm `{}` [{}]{mentions_tag}.",
                        msg.seq, snap.swarm.swarm_id, snap.swarm.status
                    );
                    finalize_output(state, &text, Vec::new())
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "swarm.add_worker" => {
            let swarm_id = arg_str("swarm_id");
            let name = arg_str("name");
            let brief = arg_str("brief");
            if swarm_id.is_empty() || name.is_empty() || brief.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `swarm_id`, `name` and `brief` are required".into(),
                    artifacts: Vec::new(),
                };
            }
            let tasks: Vec<String> = match args.get("tasks") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(arr)) => arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .collect(),
                Some(_) => {
                    return ToolExecOutcome::Completed {
                        output: "error: `tasks` must be an array of strings".into(),
                        artifacts: Vec::new(),
                    };
                }
            };
            let owned_paths: Vec<String> = args
                .get("owned_paths")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let depends_on: Vec<String> = args
                .get("depends_on")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let workspace_mode = match args
                .get("workspace_mode")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(raw) => match raw.to_ascii_lowercase().parse::<SwarmWorkspaceMode>() {
                    Ok(mode) => Some(mode),
                    Err(_) => {
                        return ToolExecOutcome::Completed {
                            output: format!(
                                "error: invalid `workspace_mode` `{raw}` (use inherit or worktree)"
                            ),
                            artifacts: Vec::new(),
                        };
                    }
                },
                None => None,
            };
            let member_kind = match args
                .get("member_kind")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(raw) => match raw.to_ascii_lowercase().parse::<SwarmMemberKind>() {
                    Ok(kind) => Some(kind),
                    Err(_) => {
                        return ToolExecOutcome::Completed {
                            output: format!(
                                "error: invalid `member_kind` `{raw}` (use coordinator, worker, verifier or monitor)"
                            ),
                            artifacts: Vec::new(),
                        };
                    }
                },
                None => None,
            };
            let title = args
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let role = args
                .get("role")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let preferred_source = args
                .get("preferred_source")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);

            let eff_role = role.as_deref().unwrap_or("coder");
            let eff_kind = member_kind.unwrap_or_else(|| infer_member_kind(eff_role));
            let eff_ws = workspace_mode.unwrap_or_else(|| infer_workspace_mode(eff_role, eff_kind));
            let policy_tool = match eff_ws {
                SwarmWorkspaceMode::Inherit => "fs.write_worktree",
                SwarmWorkspaceMode::Worktree => "swarm.add_worker",
            };
            let summary = format!(
                "swarm.add_worker `{swarm_id}` name=`{name}` mode={} count={}: {}{}",
                eff_ws.as_str(),
                tasks.len().max(1),
                prune_output(brief, 120),
                other_args(args, &["swarm_id", "name", "brief", "workspace_mode"])
            );
            if let Err(out) =
                eval_policy(state, ctx, &grants, policy_tool, &summary, force_approved)
            {
                return out;
            }

            let swarm = match state.ledger.get_swarm(swarm_id).await {
                Ok(Some(s)) => s,
                Ok(None) => {
                    return ToolExecOutcome::Completed {
                        output: format!("error: swarm `{swarm_id}` not found"),
                        artifacts: Vec::new(),
                    };
                }
                Err(e) => {
                    return ToolExecOutcome::Completed {
                        output: format!("error: {e}"),
                        artifacts: Vec::new(),
                    };
                }
            };
            let Some(mut project) = state.resolve_project_spec(&swarm.project_id).await else {
                return ToolExecOutcome::Completed {
                    output: format!("error: project `{}` not found", swarm.project_id),
                    artifacts: Vec::new(),
                };
            };
            let Some(canon) = crate::sessions::validate_exact_project_dir(&project.repo_path) else {
                return ToolExecOutcome::Denied(format!(
                    "project directory for `{}` is invalid or outside HOME",
                    swarm.project_id
                ));
            };
            project.repo_path = canon.to_string_lossy().into_owned();
            match state
                .swarm_runner
                .recruit_workers_with_keys(
                    swarm_id,
                    &project,
                    RecruitWorkersRequest {
                        name: name.to_owned(),
                        title,
                        role,
                        brief: brief.to_owned(),
                        tasks,
                        workspace_mode,
                        member_kind,
                        preferred_source,
                        owned_paths,
                        depends_on,
                    },
                )
                .await
            {
                Ok((snap, recruited_keys)) => {
                    let added_set: std::collections::HashSet<&str> =
                        recruited_keys.iter().map(String::as_str).collect();
                    let added: Vec<String> = snap
                        .nodes
                        .iter()
                        .filter(|n| added_set.contains(n.node_key.as_str()))
                        .map(|n| {
                            format!(
                                "`{}` ({}/{}, {})",
                                n.node_key, n.workspace_mode, n.member_kind, n.preferred_source
                            )
                        })
                        .collect();
                    let text = format!(
                        "Recruited {} worker(s) into swarm `{}` (total={}): [{}].",
                        recruited_keys.len(),
                        snap.swarm.swarm_id,
                        snap.nodes.len(),
                        added.join(", ")
                    );
                    finalize_output(state, &text, Vec::new())
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "swarm.switch_model" => {
            let swarm_id = arg_str("swarm_id");
            let node_key = arg_str("node_key");
            let preferred_source = arg_str("preferred_source");
            if swarm_id.is_empty() || node_key.is_empty() || preferred_source.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `swarm_id`, `node_key` and `preferred_source` are required"
                        .into(),
                    artifacts: Vec::new(),
                };
            }
            let model_override = args
                .get("model_override")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let wake = args.get("wake").and_then(Value::as_bool).unwrap_or(false);
            let summary = format!(
                "swarm.switch_model `{swarm_id}`/`{node_key}` -> `{preferred_source}`{}",
                other_args(args, &["swarm_id", "node_key", "preferred_source"])
            );
            if let Err(out) = eval_policy(
                state,
                ctx,
                &grants,
                "fs.write_worktree",
                &summary,
                force_approved,
            ) {
                return out;
            }

            let swarm = match state.ledger.get_swarm(swarm_id).await {
                Ok(Some(s)) => s,
                Ok(None) => {
                    return ToolExecOutcome::Completed {
                        output: format!("error: swarm `{swarm_id}` not found"),
                        artifacts: Vec::new(),
                    };
                }
                Err(e) => {
                    return ToolExecOutcome::Completed {
                        output: format!("error: {e}"),
                        artifacts: Vec::new(),
                    };
                }
            };
            let Some(mut project) = state.resolve_project_spec(&swarm.project_id).await else {
                return ToolExecOutcome::Completed {
                    output: format!("error: project `{}` not found", swarm.project_id),
                    artifacts: Vec::new(),
                };
            };
            let Some(canon) = crate::sessions::validate_exact_project_dir(&project.repo_path) else {
                return ToolExecOutcome::Denied(format!(
                    "project directory for `{}` is invalid or outside HOME",
                    swarm.project_id
                ));
            };
            project.repo_path = canon.to_string_lossy().into_owned();
            match state
                .swarm_runner
                .switch_node_model(
                    swarm_id,
                    node_key,
                    &project,
                    SwitchModelRequest {
                        preferred_source: preferred_source.to_owned(),
                        model_override,
                        wake,
                    },
                )
                .await
            {
                Ok(snap) => {
                    let target = snap.nodes.iter().find(|n| n.node_key == node_key);
                    let node_info = target
                        .map(|n| {
                            format!(
                                "source=`{}` override={:?} state={} stage={}",
                                n.preferred_source, n.model_override, n.member_state, n.stage
                            )
                        })
                        .unwrap_or_else(|| format!("source=`{preferred_source}`"));
                    let worktree_note = target
                        .filter(|n| n.workspace_mode == SwarmWorkspaceMode::Worktree)
                        .and_then(|n| n.model_override.as_deref())
                        .filter(|ov| {
                            !ov.is_empty()
                                && !state.router.config().accounts.slots.contains_key(*ov)
                        })
                        .map(|_| {
                            " (note: worktree workers route by preferred_source or configured slot ID in accounts.slots; arbitrary model_override names apply only to inherit workers)"
                        })
                        .unwrap_or("");
                    let text = format!(
                        "Switched worker `{node_key}` in swarm `{}`: {node_info}.{worktree_note}",
                        snap.swarm.swarm_id
                    );
                    finalize_output(state, &text, Vec::new())
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "code.run_task" => {
            let project_id = arg_str("project_id");
            let objective = arg_str("objective");
            if project_id.is_empty() || objective.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `project_id` and `objective` are required".into(),
                    artifacts: Vec::new(),
                };
            }
            // Never allow the LLM to disable the Tier 2 merge gate unless `Auto` mode
            // or an explicit active `git.merge_main` grant authorizes it.
            let merge_preauthorized = ctx.autonomy == AutonomyMode::Auto
                || grants
                    .iter()
                    .any(|g| g.matches("git.merge_main", now_secs()));
            let require_merge = if merge_preauthorized {
                args.get("require_merge_approval")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            } else {
                true
            };
            let wait = args.get("wait").and_then(Value::as_bool).unwrap_or(false);
            if wait {
                let Some(project) = state.resolve_project_spec(project_id).await else {
                    return ToolExecOutcome::Completed {
                        output: format!("error: unknown project `{project_id}`"),
                        artifacts: Vec::new(),
                    };
                };
                let child_id = match state
                    .orchestrator
                    .recruit_child(
                        &ctx.task_id,
                        "coder",
                        objective,
                        Some(project_id),
                        Sensitivity::Standard,
                    )
                    .await
                {
                    Ok(id) => id,
                    Err(e) => {
                        return ToolExecOutcome::Completed {
                            output: format!("error: {e}"),
                            artifacts: Vec::new(),
                        };
                    }
                };
                match state
                    .orchestrator
                    .run_code_task(&child_id, &project, require_merge)
                    .await
                {
                    Ok(outcome) => finalize_output(state, &format!("{outcome:?}"), Vec::new()),
                    Err(e) => ToolExecOutcome::Completed {
                        output: format!("error: {e}"),
                        artifacts: Vec::new(),
                    },
                }
            } else {
                match state
                    .launch_code_task_bg(
                        project_id,
                        objective,
                        require_merge,
                        "agent_tool",
                        ctx.notify_whatsapp,
                    )
                    .await
                {
                    Ok(tid) => ToolExecOutcome::Completed {
                        output: tr!(
                            "Code task `{tid}` started in an isolated worktree for `{project_id}` (merge_approval={require_merge}).",
                            "Tarefa de código `{tid}` iniciada em worktree isolado para `{project_id}` (merge_approval={require_merge})."
                        ),
                        artifacts: Vec::new(),
                    },
                    Err(e) => ToolExecOutcome::Completed {
                        output: format!("error: {e}"),
                        artifacts: Vec::new(),
                    },
                }
            }
        }
        "code.task_diff" => {
            let tid = arg_str("task_id");
            let Ok(Some(task)) = state.ledger.get_task(tid).await else {
                return ToolExecOutcome::Completed {
                    output: format!("error: task `{tid}` not found"),
                    artifacts: Vec::new(),
                };
            };
            let Some(wt) = task.worktree_path.as_deref() else {
                return ToolExecOutcome::Completed {
                    output: format!("task `{tid}` has no worktree"),
                    artifacts: Vec::new(),
                };
            };
            let base_ref = task
                .checkpoint_json
                .as_deref()
                .and_then(|s| serde_json::from_str::<nexus_orchestrator::TaskCheckpoint>(s).ok())
                .map(|c| c.base_sha)
                .unwrap_or_else(|| "HEAD".to_owned());
            match resolve_confined_worktree(state.orchestrator.worktrees().worktrees_root(), wt) {
                Ok(Some(wt_path)) => match WorktreeManager::diff(&wt_path, &base_ref).await {
                    Ok(diff) => finalize_output(
                        state,
                        &format!("files: {:?}\n{}", diff.files_changed, diff.patch),
                        Vec::new(),
                    ),
                    Err(e) => ToolExecOutcome::Completed {
                        output: format!("error: {e}"),
                        artifacts: Vec::new(),
                    },
                },
                Ok(None) => ToolExecOutcome::Completed {
                    output: "worktree no longer exists on disk".into(),
                    artifacts: Vec::new(),
                },
                Err(e) => ToolExecOutcome::Denied(e),
            }
        }
        "shell.exec" => {
            let command = arg_str("command");
            if command.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `command` is required".into(),
                    artifacts: Vec::new(),
                };
            }
            let wt_root = state
                .orchestrator
                .worktrees()
                .worktrees_root()
                .to_path_buf();
            let _ = std::fs::create_dir_all(&wt_root);
            let cwd = if !arg_str("cwd").is_empty() {
                match resolve_home_path(arg_str("cwd")) {
                    Ok(p) if p.is_dir() => p,
                    Ok(_) => return ToolExecOutcome::Denied("cwd is not a directory".into()),
                    Err(e) => return ToolExecOutcome::Denied(e),
                }
            } else {
                wt_root
            };
            // Verified read-only commands map to Tier 1 (`shell.exec_safe`) and run in the
            // macOS sandbox; every other command, and every command on a system without
            // it, stays Tier 2 (`shell.exec_outside_worktree`).
            let shell = RestrictedShell::new(state.policy.clone(), state.dlp.clone());
            let needs_approval = is_forbidden_read_path(&cwd)
                || shell_tokens_touch_forbidden_path(command, &cwd)
                || git_outside_known_repos(state, command, &cwd).await;
            // Only a yes for any command takes this one out of the sandbox.
            let eff_autonomy = effective_autonomy_for_pc(
                ctx,
                &grants,
                "shell.exec_outside_worktree",
                force_approved,
            );
            let timeout_secs = args
                .get("timeout_secs")
                .and_then(Value::as_u64)
                .map(|s| s.clamp(1, 180));
            let req = ShellRequest {
                command: command.to_owned(),
                cwd: cwd.clone(),
                allowed_worktree: None,
                autonomy: eff_autonomy,
                timeout_secs,
            };
            let summary = format!("shell `{command}` in `{}`", cwd.display());
            if needs_approval
                && let Err(out) = eval_policy(
                    state,
                    ctx,
                    &grants,
                    "shell.exec_outside_worktree",
                    &summary,
                    force_approved,
                )
            {
                return out;
            }
            match shell.run(&req).await {
                Ok(out) => {
                    let body = format!(
                        "exit_code={}\nstdout:\n{}\nstderr:\n{}",
                        out.exit_code,
                        out.stdout.trim(),
                        out.stderr.trim()
                    );
                    finalize_output(state, &body, Vec::new())
                }
                Err(err) => map_pc_err(state, &summary, err),
            }
        }
        "pc.sysinfo" => {
            let policy = state.policy.clone();
            match tokio::task::spawn_blocking(move || {
                nexus_pc::collect_sysinfo(&policy, AutonomyMode::Balanced)
            })
            .await
            {
                Ok(Ok(info)) => finalize_output(
                    state,
                    &serde_json::to_string_pretty(&info).unwrap_or_default(),
                    Vec::new(),
                ),
                Ok(Err(e)) => map_pc_err(state, "pc.sysinfo", e),
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "pc.screenshot" => {
            let display = args
                .get("display")
                .and_then(Value::as_u64)
                .map(|d| d as u32);
            match nexus_pc::capture_screenshot(
                &state.policy,
                &state.artifacts_dir,
                display,
                ctx.autonomy,
            )
            .await
            {
                Ok(shot) => ToolExecOutcome::Completed {
                    output: tr!(
                        "Screenshot saved to `{}` ({} bytes).",
                        "Screenshot salvo em `{}` ({} bytes).",
                        shot.path,
                        shot.bytes
                    ),
                    artifacts: vec![shot.path],
                },
                Err(e) => map_pc_err(state, "pc.screenshot", e),
            }
        }
        "pc.os_action" => {
            let Ok(action) = serde_json::from_value::<OsAction>(args.clone()) else {
                return ToolExecOutcome::Completed {
                    output: "error: invalid OsAction JSON (expected `action`: frontmost_app|open_app|notify|keystroke|click)".into(),
                    artifacts: Vec::new(),
                };
            };
            let tool_key = match action {
                OsAction::FrontmostApp => "pc.sysinfo",
                _ => "pc.input_control",
            };
            let eff_autonomy = effective_autonomy_for_pc(ctx, &grants, tool_key, force_approved);
            let driver = OsDriver::new(state.policy.clone(), state.dlp.clone());
            let summary = format!("os_action {}", args);
            match driver.execute(&action, eff_autonomy).await {
                Ok(out) => finalize_output(
                    state,
                    if out.stdout.is_empty() {
                        "ok"
                    } else {
                        &out.stdout
                    },
                    Vec::new(),
                ),
                Err(e) => map_pc_err(state, &summary, e),
            }
        }
        "pc.cua" => {
            let raw_args: Vec<String> = args
                .get("args")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            if raw_args.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `args` array is required for pc.cua (e.g. [\"call\",\"list_windows\",\"{}\"])".into(),
                    artifacts: Vec::new(),
                };
            }
            let is_read = is_cua_readonly_command(&raw_args);
            let policy_tool = if is_read {
                "pc.screenshot"
            } else {
                "pc.input_control"
            };
            let summary = format!("cua-driver {}", raw_args.join(" "));
            if let Err(out) =
                eval_policy(state, ctx, &grants, policy_tool, &summary, force_approved)
            {
                return out;
            }
            let mut cmd = Command::from(os::command("cua-driver"));
            apply_safe_env(&mut cmd);
            cmd.args(&raw_args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            match run_cmd_capped(&mut cmd, Duration::from_secs(20)).await {
                Ok(combined) => finalize_output(state, combined.trim(), Vec::new()),
                Err(msg) => ToolExecOutcome::Completed {
                    output: msg,
                    artifacts: Vec::new(),
                },
            }
        }
        "browser.status" => match state.browser.extension.status().await {
            Ok(v) => finalize_output(
                state,
                &json!({
                    "extension": v,
                    "public_sidecar_running": state.browser.public.is_running().await,
                })
                .to_string(),
                Vec::new(),
            ),
            Err(e) => finalize_output(
                state,
                &json!({
                    "extension_reachable": false,
                    "error": e.to_string(),
                    "public_sidecar_running": state.browser.public.is_running().await,
                })
                .to_string(),
                Vec::new(),
            ),
        },
        "browser.tabs" => {
            match state
                .browser
                .execute(BrowserAction::ListAuthenticatedTabs, ctx.autonomy)
                .await
            {
                Ok(res) => finalize_output(state, &res.data.to_string(), Vec::new()),
                Err(e) => map_pc_err(state, "browser.tabs", e),
            }
        }
        "browser.observe" => {
            let domain = args
                .get("domain")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let modal_only = args
                .get("modal_only")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match state
                .browser
                .execute(
                    BrowserAction::ObserveAuthenticated { domain, modal_only },
                    ctx.autonomy,
                )
                .await
            {
                Ok(res) => finalize_output(state, &res.data.to_string(), Vec::new()),
                Err(e) => map_pc_err(state, "browser.observe", e),
            }
        }
        "browser.act_authenticated" => {
            let action_name = arg_str("action_name");
            if action_name.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `action_name` is required".into(),
                    artifacts: Vec::new(),
                };
            }
            let payload = args.get("payload").cloned().unwrap_or_else(|| json!({}));
            let eff_autonomy = effective_autonomy_for_pc(
                ctx,
                &grants,
                "browser.act_authenticated",
                force_approved,
            );
            let summary = format!("browser authenticated `{action_name}`: {payload}");
            match state
                .browser
                .execute(
                    BrowserAction::AuthenticatedCommand {
                        action_name: action_name.to_owned(),
                        payload,
                    },
                    eff_autonomy,
                )
                .await
            {
                Ok(res) => finalize_output(state, &res.data.to_string(), Vec::new()),
                Err(e) => map_pc_err(state, &summary, e),
            }
        }
        "browser.public_fetch" => {
            let url = arg_str("url");
            if url.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `url` is required".into(),
                    artifacts: Vec::new(),
                };
            }
            if let Err(out) = check_outbound_url_dlp(state, url) {
                return out;
            }
            let mode = arg_str("mode");
            let action = match mode {
                "links" => BrowserAction::PublicExtractLinks {
                    url: url.to_owned(),
                },
                "act_steps" => {
                    let steps = args
                        .get("steps")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    BrowserAction::PublicActSteps {
                        url: url.to_owned(),
                        steps,
                    }
                }
                _ => BrowserAction::PublicFetchText {
                    url: url.to_owned(),
                },
            };
            match state.browser.execute(action, ctx.autonomy).await {
                Ok(res) => finalize_output(state, &res.data.to_string(), Vec::new()),
                Err(e) => map_pc_err(state, &format!("browser.public_fetch {url}"), e),
            }
        }
        "web.crawl" => {
            let url = arg_str("url");
            if url.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `url` is required".into(),
                    artifacts: Vec::new(),
                };
            }
            if let Err(out) = check_outbound_url_dlp(state, url) {
                return out;
            }
            if let Err(e) = nexus_pc::validate_public_url(url) {
                return map_pc_err(state, url, e);
            }
            match state
                .browser
                .execute(
                    BrowserAction::PublicFetchText {
                        url: url.to_owned(),
                    },
                    ctx.autonomy,
                )
                .await
            {
                Ok(res) => finalize_output(state, &res.data.to_string(), Vec::new()),
                Err(e) => map_pc_err(state, &format!("web.crawl {url}"), e),
            }
        }
        "cron.list" => {
            let filter = arg_str("filter").to_ascii_lowercase();
            match state.ledger.list_cron_jobs().await {
                Ok(jobs) => {
                    let lines: Vec<String> = jobs
                        .into_iter()
                        .filter(|j| {
                            filter.is_empty()
                                || j.name.to_ascii_lowercase().contains(&filter)
                                || j.cron_id.to_ascii_lowercase().contains(&filter)
                        })
                        .take(30)
                        .map(|j| {
                            format!(
                                "- `{}` ({}) [{}] sched=`{}` enabled={} last={:?}",
                                j.name,
                                j.cron_id,
                                j.kind,
                                j.schedule_expr,
                                j.enabled,
                                j.last_status
                            )
                        })
                        .collect();
                    finalize_output(state, &lines.join("\n"), Vec::new())
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "cron.run" => {
            let cid = arg_str("cron_id");
            if cid.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `cron_id` is required".into(),
                    artifacts: Vec::new(),
                };
            }
            if let Ok(jobs) = state.ledger.list_cron_jobs().await
                && let Some(job) = jobs.into_iter().find(|j| j.cron_id == cid)
                && (job.kind == CronKind::Script || job.script_path.is_some())
            {
                let summary = format!(
                    "cron.run `{}` script={}",
                    job.name,
                    job.script_path.as_deref().unwrap_or("")
                );
                if let Err(out) = eval_policy(
                    state,
                    ctx,
                    &grants,
                    "shell.exec_outside_worktree",
                    &summary,
                    force_approved,
                ) {
                    return out;
                }
            }
            match state.watchdog.run_now(cid, now_secs()).await {
                Ok(rep) => finalize_output(
                    state,
                    &format!(
                        "cron `{}` succeeded={} task=`{}`\n{}",
                        rep.name, rep.succeeded, rep.task_id, rep.preview
                    ),
                    Vec::new(),
                ),
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "cron.toggle" => {
            let query = {
                let a = arg_str("cron_id_or_name");
                if !a.is_empty() {
                    a
                } else {
                    let b = arg_str("cron_id");
                    if !b.is_empty() { b } else { arg_str("name") }
                }
            };
            let enabled = args.get("enabled").and_then(|v| {
                v.as_bool()
                    .or_else(|| match v.as_str()?.trim().to_ascii_lowercase().as_str() {
                        "true" | "1" | "on" | "enable" | "resume" => Some(true),
                        "false" | "0" | "off" | "disable" | "pause" => Some(false),
                        _ => None,
                    })
            });
            if query.is_empty() || enabled.is_none() {
                return ToolExecOutcome::Completed {
                    output: "error: `cron_id_or_name` and boolean `enabled` are required".into(),
                    artifacts: Vec::new(),
                };
            }
            let enabled = enabled.unwrap();
            let jobs = match state.ledger.list_cron_jobs().await {
                Ok(j) => j,
                Err(e) => {
                    return ToolExecOutcome::Completed {
                        output: format!("error: {e}"),
                        artifacts: Vec::new(),
                    };
                }
            };
            let q_low = query.to_ascii_lowercase();
            let matched = jobs
                .iter()
                .find(|j| j.cron_id == query)
                .cloned()
                .or_else(|| {
                    let exact: Vec<_> = jobs
                        .iter()
                        .filter(|j| j.name.eq_ignore_ascii_case(query))
                        .cloned()
                        .collect();
                    if exact.len() == 1 {
                        Some(exact[0].clone())
                    } else {
                        None
                    }
                })
                .or_else(|| {
                    let sub: Vec<_> = jobs
                        .iter()
                        .filter(|j| {
                            j.name.to_ascii_lowercase().contains(&q_low)
                                || j.cron_id.to_ascii_lowercase().contains(&q_low)
                        })
                        .cloned()
                        .collect();
                    if sub.len() == 1 {
                        Some(sub[0].clone())
                    } else {
                        None
                    }
                });
            let Some(job) = matched else {
                let candidates: Vec<String> = jobs
                    .iter()
                    .filter(|j| {
                        j.name.to_ascii_lowercase().contains(&q_low)
                            || j.cron_id.to_ascii_lowercase().contains(&q_low)
                    })
                    .take(8)
                    .map(|j| format!("`{}` (`{}`)", j.name, j.cron_id))
                    .collect();
                let msg = if candidates.is_empty() {
                    tr!(
                        "error: no cron found for `{query}`",
                        "error: nenhum cron encontrado para `{query}`"
                    )
                } else {
                    tr!(
                        "error: search `{query}` is ambiguous; give the cron_id: {}",
                        "error: busca `{query}` é ambígua; especifique o cron_id: {}",
                        candidates.join(", ")
                    )
                };
                return ToolExecOutcome::Completed {
                    output: msg,
                    artifacts: Vec::new(),
                };
            };
            let policy_tool = if enabled && job.kind == CronKind::Script {
                "shell.exec_outside_worktree"
            } else {
                "cron.toggle"
            };
            let summary = format!(
                "cron.toggle `{}` (`{}`) enabled={enabled}",
                job.name, job.cron_id
            );
            if let Err(out) =
                eval_policy(state, ctx, &grants, policy_tool, &summary, force_approved)
            {
                return out;
            }
            match state.ledger.set_cron_enabled(&job.cron_id, enabled).await {
                Ok(true) => ToolExecOutcome::Completed {
                    output: format!(
                        "Cron `{}` (`{}`) {}.",
                        job.name,
                        job.cron_id,
                        if enabled {
                            pick("enabled again (enabled=true)", "reativado (enabled=true)")
                        } else {
                            pick("paused (enabled=false)", "pausado (enabled=false)")
                        }
                    ),
                    artifacts: Vec::new(),
                },
                Ok(false) => ToolExecOutcome::Completed {
                    output: tr!(
                        "error: cron `{}` not found",
                        "error: cron `{}` não encontrado",
                        job.cron_id
                    ),
                    artifacts: Vec::new(),
                },
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "cron.create" => {
            let name = arg_str("name");
            let sched_expr = arg_str("schedule_expr");
            let kind_str = arg_str("kind");
            if name.is_empty() || sched_expr.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `name` and `schedule_expr` are required".into(),
                    artifacts: Vec::new(),
                };
            }
            let kind = match kind_str {
                "script" => CronKind::Script,
                "agent" | "" => CronKind::Agent,
                other => {
                    return ToolExecOutcome::Completed {
                        output: format!("error: invalid cron kind `{other}` (use script|agent)"),
                        artifacts: Vec::new(),
                    };
                }
            };
            let tz = if arg_str("timezone").is_empty() {
                "UTC"
            } else {
                arg_str("timezone")
            };
            let next_run_at =
                match Schedule::parse(sched_expr).and_then(|s| s.next_after(now_secs(), tz)) {
                    Ok(ts) => ts,
                    Err(e) => {
                        return ToolExecOutcome::Completed {
                            output: format!("error invalid schedule `{sched_expr}`: {e}"),
                            artifacts: Vec::new(),
                        };
                    }
                };
            let role_profile = if arg_str("role_profile").is_empty() {
                "automation"
            } else {
                arg_str("role_profile")
            };
            let cron_id = new_id("crn");
            let script_path = args.get("script_path").and_then(Value::as_str);
            let working_dir = args.get("working_dir").and_then(Value::as_str);
            let prompt_template = arg_str("prompt_template");
            if kind == CronKind::Script && script_path.is_none_or(|s| s.trim().is_empty()) {
                return ToolExecOutcome::Completed {
                    output: "error: script cron requires `script_path`".into(),
                    artifacts: Vec::new(),
                };
            }
            if let Some(wd) = working_dir.filter(|s| !s.trim().is_empty())
                && let Err(e) = resolve_home_path(wd)
            {
                return ToolExecOutcome::Denied(e);
            }
            if kind == CronKind::Script || script_path.is_some_and(|s| !s.trim().is_empty()) {
                let sp = script_path.unwrap_or("").trim();
                if !sp.is_empty()
                    && let Err(e) = resolve_home_path(sp)
                {
                    return ToolExecOutcome::Denied(e);
                }
                let mut summary =
                    format!("cron.create `{name}` script=`{sp}` sched=`{sched_expr}`");
                if !prompt_template.is_empty() {
                    summary.push_str(&format!(" prompt: {prompt_template}"));
                }
                summary.push_str(&other_args(
                    args,
                    &["name", "script_path", "schedule_expr", "prompt_template"],
                ));
                if let Err(out) = eval_policy(
                    state,
                    ctx,
                    &grants,
                    "shell.exec_outside_worktree",
                    &summary,
                    force_approved,
                ) {
                    return out;
                }
            } else {
                // Keeps running after this conversation ends, so the user sees it first.
                let summary = format!(
                    "cron.create `{name}` sched=`{sched_expr}` prompt: {prompt_template}{}",
                    other_args(args, &["name", "schedule_expr", "prompt_template"])
                );
                if let Err(out) =
                    eval_policy(state, ctx, &grants, "cron.create", &summary, force_approved)
                {
                    return out;
                }
            }
            match state
                .ledger
                .upsert_cron_job(&UpsertCronJob {
                    cron_id: &cron_id,
                    name,
                    kind,
                    schedule_expr: sched_expr,
                    timezone: tz,
                    project_id: args.get("project_id").and_then(Value::as_str),
                    role_profile,
                    prompt_template,
                    script_path,
                    working_dir,
                    sensitivity: Sensitivity::Standard,
                    missed_policy: "skip_missed",
                    next_run_at,
                    enabled: true,
                })
                .await
            {
                Ok(()) => ToolExecOutcome::Completed {
                    output: tr!(
                        "Cron `{name}` (`{cron_id}`, {kind}) created with schedule `{sched_expr}`.",
                        "Cron `{name}` (`{cron_id}`, {kind}) criado com agenda `{sched_expr}`."
                    ),
                    artifacts: Vec::new(),
                },
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "goal.create" => {
            let title = arg_str("title");
            let description = if arg_str("description").is_empty() {
                title
            } else {
                arg_str("description")
            };
            if title.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `title` is required".into(),
                    artifacts: Vec::new(),
                };
            }
            let interval = args
                .get("check_interval_secs")
                .and_then(Value::as_i64)
                .unwrap_or(1800)
                .clamp(60, 86_400);
            let milestones_json = args
                .get("milestones")
                .map(|v| v.to_string())
                .unwrap_or_else(|| "[]".to_owned());
            let notify_wa = args
                .get("notify_whatsapp")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let role_profile = if arg_str("role_profile").is_empty() {
                "automation"
            } else {
                arg_str("role_profile")
            };
            let summary = format!(
                "goal.create `{title}` every {interval}s: {description}{}",
                other_args(args, &["title", "description", "check_interval_secs"])
            );
            if let Err(out) =
                eval_policy(state, ctx, &grants, "goal.create", &summary, force_approved)
            {
                return out;
            }
            let goal_id = new_id("gol");
            let now = now_secs();
            match state
                .ledger
                .create_goal(&NewGoal {
                    goal_id: &goal_id,
                    title,
                    description,
                    project_id: args.get("project_id").and_then(Value::as_str),
                    thread_id: ctx.thread_id.as_deref(),
                    role_profile,
                    check_interval_secs: interval,
                    next_check_at: now + interval,
                    milestones_json: &milestones_json,
                    notify_whatsapp: notify_wa,
                })
                .await
            {
                Ok(()) => {
                    let cat = args.get("category").and_then(Value::as_str);
                    let icon = args.get("icon_key").and_then(Value::as_str);
                    let next_act = args.get("next_action").and_then(Value::as_str);
                    let lib_id = args.get("library_item_id").and_then(Value::as_str);
                    if cat.is_some() || icon.is_some() || next_act.is_some() || lib_id.is_some() {
                        let _ = state
                            .ledger
                            .update_goal_metadata(&goal_id, cat, icon, next_act, lib_id, None, None)
                            .await;
                    }
                    ToolExecOutcome::Completed {
                        output: tr!(
                            "Autonomous goal `{title}` (`{goal_id}`) created; checked every {interval}s.",
                            "Objetivo autônomo `{title}` (`{goal_id}`) criado; check a cada {interval}s."
                        ),
                        artifacts: Vec::new(),
                    }
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "goal.list" => match state.ledger.list_goals(30).await {
            Ok(goals) => {
                if goals.is_empty() {
                    ToolExecOutcome::Completed {
                        output: pick(
                            "No autonomous goals yet.",
                            "Nenhum objetivo autônomo cadastrado.",
                        )
                        .into(),
                        artifacts: Vec::new(),
                    }
                } else {
                    let lines: Vec<String> = goals
                        .into_iter()
                        .map(|g| {
                            format!(
                                "- `{}` [{}] `{}` — {} (interval={}s, summary={:?})",
                                g.goal_id,
                                g.status,
                                g.title,
                                g.description.chars().take(100).collect::<String>(),
                                g.check_interval_secs,
                                g.last_summary
                            )
                        })
                        .collect();
                    finalize_output(state, &lines.join("\n"), Vec::new())
                }
            }
            Err(e) => ToolExecOutcome::Completed {
                output: format!("error: {e}"),
                artifacts: Vec::new(),
            },
        },
        "goal.update" => {
            let requested_gid = arg_str("goal_id");
            let gid = if let Some(scoped) = ctx.goal_id.as_deref() {
                if !requested_gid.is_empty() && requested_gid != scoped {
                    return ToolExecOutcome::Denied(format!(
                        "goal check-in `{scoped}` cannot modify another goal `{requested_gid}`"
                    ));
                }
                scoped
            } else {
                requested_gid
            };
            if gid.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `goal_id` is required".into(),
                    artifacts: Vec::new(),
                };
            }
            let status = args
                .get("status")
                .and_then(Value::as_str)
                .and_then(|s| s.to_ascii_uppercase().parse::<GoalStatus>().ok());
            let milestones = args.get("milestones").map(ToString::to_string);
            let state_json = args.get("state").map(ToString::to_string);
            let summary = args.get("summary").and_then(Value::as_str);
            let next_check_at = args
                .get("next_check_secs")
                .and_then(Value::as_i64)
                .map(|s| now_secs() + s.clamp(60, 86_400 * 7));
            match state
                .ledger
                .update_goal_progress(
                    gid,
                    status,
                    milestones.as_deref(),
                    state_json.as_deref(),
                    summary,
                    next_check_at,
                )
                .await
            {
                Ok(true) => {
                    let cat = args.get("category").and_then(Value::as_str);
                    let icon = args.get("icon_key").and_then(Value::as_str);
                    let next_act = args.get("next_action").and_then(Value::as_str);
                    let lib_id = args.get("library_item_id").and_then(Value::as_str);
                    let pinned = args.get("pinned").and_then(Value::as_bool);
                    if cat.is_some()
                        || icon.is_some()
                        || next_act.is_some()
                        || lib_id.is_some()
                        || pinned.is_some()
                    {
                        let _ = state
                            .ledger
                            .update_goal_metadata(gid, cat, icon, next_act, lib_id, None, pinned)
                            .await;
                    }
                    ToolExecOutcome::Completed {
                        output: tr!("Goal `{gid}` updated.", "Objetivo `{gid}` atualizado."),
                        artifacts: Vec::new(),
                    }
                }
                Ok(false) => ToolExecOutcome::Completed {
                    output: format!("error: goal `{gid}` not found"),
                    artifacts: Vec::new(),
                },
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "idea.list" => {
            let st_filter = args
                .get("status")
                .and_then(Value::as_str)
                .and_then(|s| s.to_ascii_uppercase().parse::<IdeaStatus>().ok());
            let cat_filter = args.get("category").and_then(Value::as_str);
            match state
                .ledger
                .list_companion_ideas(st_filter, cat_filter, 20)
                .await
            {
                Ok(items) if items.is_empty() => ToolExecOutcome::Completed {
                    output: pick("No ideas found.", "Nenhuma ideia encontrada.").into(),
                    artifacts: Vec::new(),
                },
                Ok(items) => {
                    let lines: Vec<String> = items
                        .into_iter()
                        .map(|i| {
                            format!(
                                "- `{}` [{} | {}] **{}** — {} (library={:?})",
                                i.idea_id,
                                i.status,
                                i.category,
                                i.title,
                                i.summary,
                                i.library_item_id
                            )
                        })
                        .collect();
                    finalize_output(state, &lines.join("\n"), Vec::new())
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "idea.create" => {
            let title = arg_str("title");
            let summary = arg_str("summary");
            let action_prompt = arg_str("action_prompt");
            let cat = match arg_str("category").to_ascii_lowercase().as_str() {
                "sales" => "sales",
                "content" => "content",
                "product" => "product",
                "personal" => "personal",
                "learning" => "learning",
                _ => "ops",
            };
            let source_refs: Vec<String> = args
                .get("source_refs")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let Ok(safe_refs) = source_refs
                .iter()
                .map(|r| state.dlp.redact(r).map(|res| res.text))
                .collect::<Result<Vec<String>, _>>()
            else {
                return ToolExecOutcome::Denied("source_refs blocked by DLP".into());
            };
            let prop = crate::companion::ProposedIdea {
                title: title.to_owned(),
                summary: summary.to_owned(),
                category: cat.to_owned(),
                icon_key: arg_str("icon_key").to_owned(),
                action_prompt: action_prompt.to_owned(),
                source_refs: safe_refs.clone(),
                confidence: args
                    .get("confidence")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.8)
                    .clamp(0.0, 1.0),
            };
            let active = state.ledger.count_active_ideas().await.unwrap_or(0) as usize;
            if let Err(reason) = crate::companion::validate_proposed_idea(&prop, active) {
                return ToolExecOutcome::Completed {
                    output: format!("error: idea rejected ({reason})"),
                    artifacts: Vec::new(),
                };
            }
            let fp = crate::companion::idea_fingerprint(cat, title, &safe_refs);
            let refs_json = serde_json::to_string(&safe_refs).unwrap_or_else(|_| "[]".into());
            let iid = new_id("ida");
            let icon = if arg_str("icon_key").is_empty() {
                "lightbulb"
            } else {
                arg_str("icon_key")
            };
            let safe_title = redact_for_whatsapp(&state.dlp, title);
            let safe_summary = redact_for_whatsapp(&state.dlp, summary);
            let Ok(red_prompt) = state.dlp.redact(action_prompt) else {
                return ToolExecOutcome::Denied("action_prompt blocked by DLP".into());
            };
            match state
                .ledger
                .upsert_companion_idea(&NewCompanionIdea {
                    idea_id: &iid,
                    fingerprint: &fp,
                    title: &safe_title,
                    summary: &safe_summary,
                    category: cat,
                    icon_key: icon,
                    action_prompt: &red_prompt.text,
                    source_refs_json: &refs_json,
                    confidence: prop.confidence,
                    goal_id: args.get("goal_id").and_then(Value::as_str),
                    space_id: None,
                    expires_at: now_secs() + crate::companion::IDEA_TTL_SECS,
                })
                .await
            {
                Ok(true) => {
                    crate::companion::emit_companion_event(
                        state,
                        Some(&ctx.task_id),
                        EventType::IdeaUpdated,
                        json!({ "idea_id": iid }),
                    )
                    .await;
                    ToolExecOutcome::Completed {
                        output: tr!("Idea `{iid}` created.", "Idea `{iid}` criada."),
                        artifacts: Vec::new(),
                    }
                }
                Ok(false) => ToolExecOutcome::Completed {
                    output: pick(
                        "Idea ignored (duplicate or recently dismissed).",
                        "Idea ignorada (duplicada ou descartada recentemente).",
                    )
                    .into(),
                    artifacts: Vec::new(),
                },
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "idea.update_status" => {
            let iid = arg_str("idea_id");
            let action = match arg_str("status").to_ascii_uppercase().as_str() {
                "ACCEPTED" => "accept",
                "DISMISSED" => "dismiss",
                "SNOOZED" => "snooze",
                "READY" => {
                    let lib_id = args.get("library_item_id").and_then(Value::as_str);
                    let ok = state
                        .ledger
                        .update_companion_idea_status(
                            iid,
                            IdeaStatus::Ready,
                            lib_id,
                            None,
                            None,
                            args.get("note").and_then(Value::as_str),
                            None,
                        )
                        .await
                        .unwrap_or(false);
                    if ok {
                        crate::companion::emit_companion_event(
                            state,
                            Some(&ctx.task_id),
                            EventType::IdeaUpdated,
                            json!({ "idea_id": iid, "status": "READY" }),
                        )
                        .await;
                    }
                    return ToolExecOutcome::Completed {
                        output: if ok {
                            tr!(
                                "Idea `{iid}` marked as READY.",
                                "Idea `{iid}` marcada como READY."
                            )
                        } else {
                            format!("error: idea `{iid}` not found")
                        },
                        artifacts: Vec::new(),
                    };
                }
                other => {
                    return ToolExecOutcome::Completed {
                        output: format!("error: unsupported status `{other}`"),
                        artifacts: Vec::new(),
                    };
                }
            };
            match crate::companion::act_on_idea(
                state,
                iid,
                action,
                args.get("note").and_then(Value::as_str),
                None,
            )
            .await
            {
                Ok(Some(out)) => ToolExecOutcome::Completed {
                    output: tr!(
                        "Idea `{}` updated to `{}`.",
                        "Idea `{}` atualizada para `{}`.",
                        out.idea_id,
                        out.status
                    ),
                    artifacts: Vec::new(),
                },
                Ok(None) => ToolExecOutcome::Completed {
                    output: format!("error: idea `{iid}` not found"),
                    artifacts: Vec::new(),
                },
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "feed.publish" => {
            let title = arg_str("title");
            let body = arg_str("body_md");
            if title.is_empty() || body.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `title` and `body_md` are required".into(),
                    artifacts: Vec::new(),
                };
            }
            let kind = args
                .get("kind")
                .and_then(Value::as_str)
                .and_then(|s| s.to_ascii_lowercase().parse::<FeedKind>().ok())
                .unwrap_or(FeedKind::Insight);
            let cat = if arg_str("category").is_empty() {
                "ops"
            } else {
                arg_str("category")
            };
            let prio = if arg_str("priority") == "high" {
                "high"
            } else {
                "normal"
            };
            let safe_title = redact_for_whatsapp(&state.dlp, title);
            let Ok(red_body) = state.dlp.redact(body) else {
                return ToolExecOutcome::Denied("body_md blocked by DLP".into());
            };
            let fid = new_id("fed");
            match state
                .ledger
                .insert_feed_item(&NewFeedItem {
                    item_id: &fid,
                    dedup_key: args.get("dedup_key").and_then(Value::as_str),
                    kind,
                    title: &safe_title,
                    body_md: &red_body.text,
                    category: cat,
                    icon_key: "sparkles",
                    priority: prio,
                    linked_goal_id: args.get("linked_goal_id").and_then(Value::as_str),
                    linked_idea_id: args.get("linked_idea_id").and_then(Value::as_str),
                    linked_library_id: args.get("linked_library_id").and_then(Value::as_str),
                    linked_approval_id: None,
                    space_id: None,
                })
                .await
            {
                Ok(id) => {
                    crate::companion::emit_companion_event(
                        state,
                        Some(&ctx.task_id),
                        EventType::FeedPublished,
                        json!({ "item_id": id }),
                    )
                    .await;
                    ToolExecOutcome::Completed {
                        output: tr!(
                            "Published in the Feed (`{id}`).",
                            "Publicado no Feed (`{id}`)."
                        ),
                        artifacts: Vec::new(),
                    }
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "library.list" => {
            let kind = args
                .get("kind")
                .and_then(Value::as_str)
                .and_then(|s| s.to_ascii_lowercase().parse::<LibraryKind>().ok());
            let query = args.get("query").and_then(Value::as_str);
            match state
                .ledger
                .list_library_items(kind, None, None, query, 25)
                .await
            {
                Ok(items) if items.is_empty() => ToolExecOutcome::Completed {
                    output: pick(
                        "The Library has nothing for this filter.",
                        "Library vazia para esse filtro.",
                    )
                    .into(),
                    artifacts: Vec::new(),
                },
                Ok(items) => {
                    let lines: Vec<String> = items
                        .into_iter()
                        .map(|l| {
                            format!(
                                "- `{}` [{} | {} | {}] **{}** — {}",
                                l.item_id, l.kind, l.status, l.source, l.title, l.summary
                            )
                        })
                        .collect();
                    finalize_output(state, &lines.join("\n"), Vec::new())
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "library.read" => {
            let id = arg_str("item_id");
            if id.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `item_id` is required".into(),
                    artifacts: Vec::new(),
                };
            }
            match state.ledger.get_library_item(id).await {
                Ok(Some(item)) => finalize_output(
                    state,
                    &format!(
                        "# {} (`{}`)\n\n{}",
                        item.title, item.item_id, item.content_md
                    ),
                    Vec::new(),
                ),
                Ok(None) => ToolExecOutcome::Completed {
                    output: format!("error: library item `{id}` not found"),
                    artifacts: Vec::new(),
                },
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "library.save" => {
            let title = arg_str("title");
            let content = arg_str("content_md");
            if title.is_empty() || content.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `title` and `content_md` are required".into(),
                    artifacts: Vec::new(),
                };
            }
            let kind = args
                .get("kind")
                .and_then(Value::as_str)
                .and_then(|s| s.to_ascii_lowercase().parse::<LibraryKind>().ok())
                .unwrap_or(LibraryKind::Draft);
            let status = args
                .get("status")
                .and_then(Value::as_str)
                .and_then(|s| s.to_ascii_uppercase().parse::<LibraryStatus>().ok())
                .unwrap_or(LibraryStatus::Ready);
            let cat = if arg_str("category").is_empty() {
                "ops"
            } else {
                arg_str("category")
            };
            let safe_title = redact_for_whatsapp(&state.dlp, title);
            let Ok(red_body) = state.dlp.redact(content) else {
                return ToolExecOutcome::Denied("content_md blocked by DLP".into());
            };
            let summary_raw = if arg_str("summary").is_empty() {
                prune_output(red_body.text.trim(), 180)
            } else {
                redact_for_whatsapp(&state.dlp, arg_str("summary"))
            };
            let lid = new_id("lib");
            let hash = content_hash(red_body.text.as_bytes());
            match state
                .ledger
                .create_library_item(&NewLibraryItem {
                    item_id: &lid,
                    title: &safe_title,
                    kind,
                    category: cat,
                    content_md: &red_body.text,
                    summary: &summary_raw,
                    source: "companion",
                    source_path: None,
                    source_hash: Some(&hash),
                    status,
                    goal_id: args.get("goal_id").and_then(Value::as_str),
                    idea_id: args.get("idea_id").and_then(Value::as_str),
                    thread_id: ctx.thread_id.as_deref(),
                    space_id: None,
                })
                .await
            {
                Ok(()) => {
                    crate::companion::emit_companion_event(
                        state,
                        Some(&ctx.task_id),
                        EventType::LibraryUpdated,
                        json!({ "item_id": lid }),
                    )
                    .await;
                    ToolExecOutcome::Completed {
                        output: tr!(
                            "Saved in the Library (`{lid}`).",
                            "Salvo na Library (`{lid}`)."
                        ),
                        artifacts: Vec::new(),
                    }
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "learning.list" => match state.ledger.list_learnings(false, 30).await {
            Ok(items) if items.is_empty() => ToolExecOutcome::Completed {
                output: pick(
                    "No learnings recorded yet.",
                    "Nenhum aprendizado registrado ainda.",
                )
                .into(),
                artifacts: Vec::new(),
            },
            Ok(items) => {
                let lines: Vec<String> = items
                    .into_iter()
                    .map(|l| {
                        format!(
                            "- `{}` [{} | active={} | w={:.2}] {}",
                            l.learning_id, l.kind, l.active, l.weight, l.statement
                        )
                    })
                    .collect();
                finalize_output(state, &lines.join("\n"), Vec::new())
            }
            Err(e) => ToolExecOutcome::Completed {
                output: format!("error: {e}"),
                artifacts: Vec::new(),
            },
        },
        "learning.record" => {
            let stmt = arg_str("statement");
            if stmt.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `statement` is required".into(),
                    artifacts: Vec::new(),
                };
            }
            let kind = args
                .get("kind")
                .and_then(Value::as_str)
                .and_then(|s| s.to_ascii_lowercase().parse::<LearningKind>().ok())
                .unwrap_or(LearningKind::Preference);
            let cat = if arg_str("category").is_empty() {
                "general"
            } else {
                arg_str("category")
            };
            let safe_stmt = redact_for_whatsapp(&state.dlp, stmt);
            let safe_ev = redact_for_whatsapp(&state.dlp, arg_str("evidence"));
            let lid = new_id("lrn");
            match state
                .ledger
                .create_learning(&NewCompanionLearning {
                    learning_id: &lid,
                    kind,
                    statement: &safe_stmt,
                    evidence: &safe_ev,
                    category: cat,
                    confidence: 0.85,
                    weight: 1.2,
                })
                .await
            {
                Ok(id) => {
                    crate::companion::emit_companion_event(
                        state,
                        Some(&ctx.task_id),
                        EventType::LearningUpdated,
                        json!({ "learning_id": id }),
                    )
                    .await;
                    ToolExecOutcome::Completed {
                        output: tr!(
                            "Learning recorded (`{id}`).",
                            "Aprendizado registrado (`{id}`)."
                        ),
                        artifacts: Vec::new(),
                    }
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "trigger.create" => {
            let name = arg_str("name");
            let action_prompt = arg_str("action_prompt");
            if name.is_empty() || action_prompt.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `name` and `action_prompt` are required".into(),
                    artifacts: Vec::new(),
                };
            }
            let kind = match arg_str("kind") {
                "command_watch" => TriggerKind::CommandWatch,
                "webhook" | "" => TriggerKind::Webhook,
                other => {
                    return ToolExecOutcome::Completed {
                        output: format!("error: invalid trigger kind `{other}`"),
                        artifacts: Vec::new(),
                    };
                }
            };
            let mut config_obj = json!({});
            if kind == TriggerKind::CommandWatch {
                let cmd = arg_str("command");
                if cmd.is_empty() {
                    return ToolExecOutcome::Completed {
                        output: "error: `command` is required for command_watch trigger".into(),
                        artifacts: Vec::new(),
                    };
                }
                let mut summary = tr!(
                    "RECURRING (command_watch): `{cmd}`",
                    "RECORRENTE (command_watch): `{cmd}`"
                );
                if !arg_str("cwd").is_empty() {
                    let canon_cwd = match resolve_home_path(arg_str("cwd")) {
                        Ok(p) if p.is_dir() => p,
                        Ok(_) => return ToolExecOutcome::Denied("cwd is not a directory".into()),
                        Err(e) => return ToolExecOutcome::Denied(e),
                    };
                    summary.push_str(&format!(" in `{}`", canon_cwd.display()));
                    config_obj["cwd"] = Value::String(canon_cwd.to_string_lossy().into_owned());
                }
                summary.push_str(&format!(" prompt: {action_prompt}"));
                summary.push_str(&other_args(args, &["command", "cwd", "action_prompt"]));
                if let Err(out) = eval_policy(
                    state,
                    ctx,
                    &grants,
                    "shell.exec_outside_worktree",
                    &summary,
                    force_approved,
                ) {
                    return out;
                }
                config_obj["command"] = Value::String(cmd.to_owned());
            } else {
                let summary = format!(
                    "trigger.create `{name}` (webhook) prompt: {action_prompt}{}",
                    other_args(args, &["name", "action_prompt"])
                );
                if let Err(out) = eval_policy(
                    state,
                    ctx,
                    &grants,
                    "trigger.create",
                    &summary,
                    force_approved,
                ) {
                    return out;
                }
            }
            let cooldown = args
                .get("cooldown_secs")
                .and_then(Value::as_i64)
                .unwrap_or(300)
                .clamp(15, 86_400);
            let role_profile = if arg_str("role_profile").is_empty() {
                "automation"
            } else {
                arg_str("role_profile")
            };
            let trigger_id = new_id("trg");
            let cfg_str = config_obj.to_string();
            match state
                .ledger
                .create_trigger(&NewTrigger {
                    trigger_id: &trigger_id,
                    name,
                    kind,
                    config_json: &cfg_str,
                    action_prompt,
                    role_profile,
                    goal_id: args.get("goal_id").and_then(Value::as_str),
                    cooldown_secs: cooldown,
                    enabled: true,
                })
                .await
            {
                Ok(()) => ToolExecOutcome::Completed {
                    output: tr!(
                        "Trigger `{name}` (`{trigger_id}`, {kind}) created. Webhook endpoint: `POST /api/v1/triggers/{trigger_id}/fire`.",
                        "Trigger `{name}` (`{trigger_id}`, {kind}) criado. Endpoint webhook: `POST /api/v1/triggers/{trigger_id}/fire`."
                    ),
                    artifacts: Vec::new(),
                },
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "trigger.list" => match state.ledger.list_triggers().await {
            Ok(items) => {
                let lines: Vec<String> = items
                    .into_iter()
                    .map(|t| {
                        format!(
                            "- `{}` (`{}`) [{}] enabled={} cooldown={}s last_fired={:?}",
                            t.name,
                            t.trigger_id,
                            t.kind,
                            t.enabled,
                            t.cooldown_secs,
                            t.last_fired_at
                        )
                    })
                    .collect();
                let text = if lines.is_empty() {
                    pick("No triggers yet.", "Nenhum trigger cadastrado.").to_owned()
                } else {
                    lines.join("\n")
                };
                finalize_output(state, &text, Vec::new())
            }
            Err(e) => ToolExecOutcome::Completed {
                output: format!("error: {e}"),
                artifacts: Vec::new(),
            },
        },
        "skill.list" => {
            let overview = crate::sessions::discover_harness();
            finalize_output(
                state,
                &format!(
                    "Total skills: {}\nSkills: {}",
                    overview.skills_count,
                    overview.sample_skills.join(", ")
                ),
                Vec::new(),
            )
        }
        "skill.read" => {
            let name = arg_str("name");
            if !is_safe_slug(name) {
                return ToolExecOutcome::Denied(format!("invalid skill name `{name}`"));
            }
            let mut candidates: Vec<(PathBuf, PathBuf)> = Vec::new();
            // Always prioritize trusted global `~/.agents/skills` before crystallized local
            // skills so an agent-written skill can never shadow a global skill.
            if let Ok(home) = os::home_var() {
                let global_root = PathBuf::from(home).join(".agents/skills");
                candidates.push((global_root.clone(), global_root.join(name).join("SKILL.md")));
            }
            let local_root = state.artifacts_dir.join("skills");
            candidates.push((local_root.clone(), local_root.join(name).join("SKILL.md")));
            for (root, path) in candidates {
                let Ok(root_canon) = os::canonicalize(&root) else {
                    continue;
                };
                let Ok(file_canon) = os::canonicalize(&path) else {
                    continue;
                };
                if !file_canon.starts_with(&root_canon) || is_forbidden_read_path(&file_canon) {
                    return ToolExecOutcome::Denied(format!("skill path `{name}` escapes root"));
                }
                if let Ok(text) = tokio::fs::read_to_string(&file_canon).await {
                    return finalize_output(state, &text, Vec::new());
                }
            }
            ToolExecOutcome::Completed {
                output: format!("error: skill `{name}` not found"),
                artifacts: Vec::new(),
            }
        }
        "skill.crystallize" => {
            // Teach-a-Task: crystallize a repeatable autonomous routine into
            // a versionable `~/.agents/skills/<name>/SKILL.md` AND optional
            // 0-token shell script inside `runtime/scripts/<name>.sh`.
            let name = arg_str("name");
            let description = arg_str("description").replace(['\r', '\n'], " ");
            let instructions = arg_str("instructions");
            if !is_safe_slug(name) || description.trim().is_empty() || instructions.is_empty() {
                return ToolExecOutcome::Completed {
                    output:
                        "error: valid slug `name`, `description`, and `instructions` are required"
                            .into(),
                    artifacts: Vec::new(),
                };
            }
            let script_body_opt = args
                .get("script_content")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let scripts_dir = state
                .artifacts_dir
                .parent()
                .unwrap_or(&state.artifacts_dir)
                .join("scripts");
            let script_path = scripts_dir.join(format!("{name}.sh"));

            // Check policy BEFORE writing any file (SKILL.md or script) so a rejected
            // approval leaves zero side effects on disk.
            if let Some(script_body) = script_body_opt {
                let overwrite_tag = if script_path.exists() {
                    " [OVERWRITE EXISTING SCRIPT]"
                } else {
                    ""
                };
                let summary =
                    format!("skill.crystallize `{name}.sh`{overwrite_tag}: {script_body}");
                if let Err(out) = eval_policy(
                    state,
                    ctx,
                    &grants,
                    "shell.exec_outside_worktree",
                    &summary,
                    force_approved,
                ) {
                    return out;
                }
            }

            let safe_instr = match state.dlp.redact(instructions) {
                Ok(r) => r.text,
                Err(e) => {
                    return ToolExecOutcome::Denied(format!("DLP blocked skill content: {e}"));
                }
            };
            let mut created_artifacts = Vec::new();
            let skill_dir = state.artifacts_dir.join("skills").join(name);
            if let Err(e) = tokio::fs::create_dir_all(&skill_dir).await {
                return ToolExecOutcome::Completed {
                    output: format!("error creating skill dir: {e}"),
                    artifacts: Vec::new(),
                };
            }
            let safe_desc = description.replace('"', "'");
            let skill_md =
                format!("---\nname: {name}\ndescription: \"{safe_desc}\"\n---\n\n{safe_instr}\n");
            let skill_path = skill_dir.join("SKILL.md");
            if let Err(e) = tokio::fs::write(&skill_path, &skill_md).await {
                return ToolExecOutcome::Completed {
                    output: format!("error writing skill: {e}"),
                    artifacts: Vec::new(),
                };
            }
            created_artifacts.push(skill_path.to_string_lossy().into_owned());

            if let Some(script_body) = script_body_opt {
                let _ = tokio::fs::create_dir_all(&scripts_dir).await;
                if tokio::fs::write(&script_path, script_body).await.is_ok() {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = std::fs::set_permissions(
                            &script_path,
                            std::fs::Permissions::from_mode(0o755),
                        );
                    }
                    created_artifacts.push(script_path.to_string_lossy().into_owned());
                }
            }
            ToolExecOutcome::Completed {
                output: tr!(
                    "Routine crystallized: {:?}. You can schedule it as a 0-token cron with `cron.create`.",
                    "Rotina cristalizada com sucesso: {:?}. Pode ser agendada como cron 0-token com `cron.create`.",
                    created_artifacts
                ),
                artifacts: created_artifacts,
            }
        }
        "agent.delegate" => {
            let role = if arg_str("role").is_empty() {
                "small_task"
            } else {
                arg_str("role")
            };
            let objective = arg_str("objective");
            if objective.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `objective` is required".into(),
                    artifacts: Vec::new(),
                };
            }
            let max_steps = args
                .get("max_steps")
                .and_then(Value::as_u64)
                .unwrap_or(6)
                .clamp(1, 10) as usize;
            delegate_one(state, ctx, role, objective, max_steps).await
        }
        "agent.delegate_parallel" => {
            let Some(tasks_arr) = args.get("tasks").and_then(Value::as_array) else {
                return ToolExecOutcome::Completed {
                    output: "error: `tasks` array is required".into(),
                    artifacts: Vec::new(),
                };
            };
            if tasks_arr.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `tasks` array cannot be empty".into(),
                    artifacts: Vec::new(),
                };
            }
            let mut join_set = tokio::task::JoinSet::new();
            for (idx, item) in tasks_arr.iter().take(MAX_PARALLEL_DELEGATES).enumerate() {
                let role = item
                    .get("role")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("small_task")
                    .to_owned();
                let objective = item
                    .get("objective")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_owned();
                if objective.is_empty() {
                    continue;
                }
                let st = state.clone();
                let parent_ctx = ctx.clone();
                join_set.spawn(async move {
                    let res = delegate_one(&st, &parent_ctx, &role, &objective, 6).await;
                    (idx, role, res)
                });
            }
            let mut results = Vec::new();
            while let Some(joined) = join_set.join_next().await {
                if let Ok((idx, role, outcome)) = joined {
                    results.push((idx, role, outcome));
                }
            }
            results.sort_by_key(|(idx, _, _)| *idx);

            let any_waiting = results
                .iter()
                .any(|(_, _, o)| matches!(o, ToolExecOutcome::WaitingChildren { .. }));
            if any_waiting {
                let mut slots = Vec::with_capacity(results.len());
                let mut approval_ids = Vec::new();
                let mut earliest_resume: Option<i64> = None;
                for (idx, role, outcome) in results {
                    match outcome {
                        ToolExecOutcome::WaitingChildren {
                            mut children,
                            approval_ids: child_aprs,
                            suspended_resume_at,
                        } => {
                            approval_ids.extend(child_aprs);
                            if let Some(ts) = suspended_resume_at {
                                earliest_resume = Some(match earliest_resume {
                                    Some(cur) => cur.min(ts),
                                    None => ts,
                                });
                            }
                            if let Some(mut slot) = children.pop() {
                                slot.idx = idx;
                                slot.role = role;
                                slots.push(slot);
                            }
                        }
                        ToolExecOutcome::Completed { output, .. } => {
                            slots.push(PendingChildSlot {
                                idx,
                                role,
                                child_task_id: String::new(),
                                result_text: Some(output),
                            });
                        }
                        ToolExecOutcome::ApprovalRequired { action_summary, .. } => {
                            slots.push(PendingChildSlot {
                                idx,
                                role,
                                child_task_id: String::new(),
                                result_text: Some(format!("[WAITING_APPROVAL] {action_summary}")),
                            });
                        }
                        ToolExecOutcome::Denied(r) => {
                            slots.push(PendingChildSlot {
                                idx,
                                role,
                                child_task_id: String::new(),
                                result_text: Some(format!("[DENIED] {r}")),
                            });
                        }
                    }
                }
                return ToolExecOutcome::WaitingChildren {
                    children: slots,
                    approval_ids,
                    suspended_resume_at: earliest_resume,
                };
            }

            let formatted: Vec<String> = results
                .into_iter()
                .map(|(idx, role, outcome)| {
                    let text = match outcome {
                        ToolExecOutcome::Completed { output, .. } => output,
                        ToolExecOutcome::ApprovalRequired { action_summary, .. } => {
                            format!("[WAITING_APPROVAL] {action_summary}")
                        }
                        ToolExecOutcome::Denied(r) => format!("[DENIED] {r}"),
                        ToolExecOutcome::WaitingChildren { .. } => unreachable!(),
                    };
                    format!("### Subagent #{idx} ({role})\n{text}")
                })
                .collect();
            finalize_output(state, &formatted.join("\n\n"), Vec::new())
        }
        "agent.mailbox_send" => {
            let topic = if arg_str("topic").is_empty() {
                "handoff"
            } else {
                arg_str("topic")
            };
            let content = arg_str("content");
            if content.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `content` is required".into(),
                    artifacts: Vec::new(),
                };
            }
            let safe_content = match state.dlp.redact(content) {
                Ok(r) => r.text,
                Err(e) => return ToolExecOutcome::Denied(format!("DLP blocked message: {e}")),
            };
            let artifacts_json = args
                .get("artifacts")
                .map(ToString::to_string)
                .unwrap_or_else(|| "[]".to_owned());
            let to_task_id = args.get("to_task_id").and_then(Value::as_str);
            match state
                .ledger
                .post_agent_message(&NewAgentMessage {
                    root_task_id: &ctx.root_task_id,
                    from_task_id: &ctx.task_id,
                    to_task_id,
                    topic,
                    content: &safe_content,
                    artifacts_json: &artifacts_json,
                })
                .await
            {
                Ok(mid) => {
                    let _ = state
                        .ledger
                        .append_event(
                            &ctx.task_id,
                            EventType::AgentHandoff,
                            &json!({
                                "msg_id": mid,
                                "to_task_id": to_task_id,
                                "topic": topic,
                            })
                            .to_string(),
                        )
                        .await;
                    ToolExecOutcome::Completed {
                        output: tr!(
                            "Message #{mid} posted to the mailbox (`{topic}`).",
                            "Mensagem #{mid} publicada no mailbox (`{topic}`)."
                        ),
                        artifacts: Vec::new(),
                    }
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "agent.mailbox_read" => {
            let limit = args
                .get("limit")
                .and_then(Value::as_i64)
                .unwrap_or(20)
                .clamp(1, 100);
            match state
                .ledger
                .list_agent_messages(&ctx.root_task_id, Some(&ctx.task_id), limit)
                .await
            {
                Ok(msgs) => {
                    let lines: Vec<String> = msgs
                        .into_iter()
                        .map(|m| {
                            format!(
                                "- #{} from `{}` [{}]: {} (artifacts={})",
                                m.msg_id, m.from_task_id, m.topic, m.content, m.artifacts_json
                            )
                        })
                        .collect();
                    let text = if lines.is_empty() {
                        pick("The mailbox is empty.", "Mailbox vazio.").to_owned()
                    } else {
                        lines.join("\n")
                    };
                    finalize_output(state, &text, Vec::new())
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "whatsapp.recent_notifications" => {
            let limit = args
                .get("limit")
                .and_then(Value::as_i64)
                .unwrap_or(15)
                .clamp(1, 40);
            let hours = args
                .get("hours")
                .and_then(Value::as_i64)
                .unwrap_or(24)
                .clamp(1, 72);
            let since = now_secs().saturating_sub(hours * 3600);
            match state.ledger.recent_whatsapp_outbound(since, limit).await {
                Ok(entries) if entries.is_empty() => ToolExecOutcome::Completed {
                    output: tr!(
                        "No proactive notification recorded in the last {hours}h.",
                        "Nenhuma notificação proativa registrada nas últimas {hours}h."
                    ),
                    artifacts: Vec::new(),
                },
                Ok(entries) => {
                    let formatted: Vec<String> = entries
                        .into_iter()
                        .map(|e| {
                            let ts = chrono::DateTime::from_timestamp(e.updated_at, 0)
                                .map(|dt| {
                                    dt.with_timezone(&chrono::Local)
                                        .format("%d/%m %H:%M")
                                        .to_string()
                                })
                                .unwrap_or_else(|| e.updated_at.to_string());
                            let rep = if e.repeat_count > 1 {
                                format!(" ×{}", e.repeat_count)
                            } else {
                                String::new()
                            };
                            format!("--- [{ts}{rep} | {}] ---\n{}", e.source, e.text)
                        })
                        .collect();
                    finalize_output(state, &formatted.join("\n\n"), Vec::new())
                }
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "whatsapp.read_chats" => {
            let query = arg_str("query");
            let limit = args
                .get("limit")
                .and_then(Value::as_i64)
                .unwrap_or(20)
                .clamp(1, 40);
            let Ok(home) = os::home_var() else {
                return ToolExecOutcome::Completed {
                    output: "error: HOME not set".into(),
                    artifacts: Vec::new(),
                };
            };
            let db_path = PathBuf::from(home).join(
                "Library/Group Containers/group.net.whatsapp.WhatsApp.shared/ChatStorage.sqlite",
            );
            // Other people's private messages: always asks, in every thread.
            let summary = format!(
                "whatsapp.read_chats query=`{}` limit={limit}",
                if query.is_empty() { "*" } else { query }
            );
            if let Err(out) = eval_policy(
                state,
                ctx,
                &grants,
                "shell.exec_outside_worktree",
                &summary,
                force_approved,
            ) {
                return out;
            }
            match read_macos_whatsapp_chats(&db_path, query, limit).await {
                Ok(body) => finalize_output(state, &body, Vec::new()),
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error reading WhatsApp ChatStorage: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "whatsapp.notify_owner" => {
            if !ctx.notify_whatsapp {
                return ToolExecOutcome::Denied(
                    pick(
                        "whatsapp.notify_owner is disabled in draft-only runs",
                        "whatsapp.notify_owner desabilitado em execuções draft-only",
                    )
                    .into(),
                );
            }
            let text = arg_str("text");
            if text.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `text` is required".into(),
                    artifacts: Vec::new(),
                };
            }
            let safe = sanitize_whatsapp_outbound(&redact_for_whatsapp(&state.dlp, text));
            state.record_whatsapp_outbound("notify_owner", &safe).await;
            state.push_notification(
                "whatsapp.send_message",
                json!({ "target": "self_chat", "text": safe }),
            );
            ToolExecOutcome::Completed {
                output: pick(
                    "Notification queued for the WhatsApp self-chat.",
                    "Notificação enfileirada para o self-chat do WhatsApp.",
                )
                .into(),
                artifacts: Vec::new(),
            }
        }
        "mcp.list_tools" => {
            let server = args.get("server").and_then(Value::as_str);
            match state.mcp.list_tools(server, &state.dlp).await {
                Ok(tools) => finalize_output(
                    state,
                    &serde_json::to_string_pretty(&tools).unwrap_or_default(),
                    Vec::new(),
                ),
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        "mcp.call" => {
            let server = arg_str("server");
            let mcp_tool = arg_str("tool");
            if server.is_empty() || mcp_tool.is_empty() {
                return ToolExecOutcome::Completed {
                    output: "error: `server` and `tool` are required".into(),
                    artifacts: Vec::new(),
                };
            }
            let call_args = args.get("args").cloned().unwrap_or_else(|| json!({}));
            let tier = state.mcp.default_tier_for(server, mcp_tool);
            let canonical_tool = state.mcp.canonical_tool_name(server, mcp_tool);
            let summary = format!("mcp {server}.{mcp_tool} {call_args}");
            // Always run policy evaluation so catastrophic Deny rules apply even
            // when an MCP tool is configured in tier0_tools / tier1_tools.
            let eff_force =
                force_approved || tier != nexus_protocol::PolicyTier::Tier2RequireApproval;
            if let Err(out) = eval_policy(state, ctx, &grants, &canonical_tool, &summary, eff_force)
            {
                return out;
            }
            match state
                .mcp
                .call_tool(server, mcp_tool, call_args, &state.dlp)
                .await
            {
                Ok(out) => finalize_output(state, &out, Vec::new()),
                Err(e) => ToolExecOutcome::Completed {
                    output: format!("error: {e}"),
                    artifacts: Vec::new(),
                },
            }
        }
        other => ToolExecOutcome::Completed {
            output: format!("error: unknown tool `{other}`"),
            artifacts: Vec::new(),
        },
    }
}

async fn delegate_one(
    state: &DaemonState,
    parent_ctx: &ToolContext,
    role: &str,
    objective: &str,
    max_steps: usize,
) -> ToolExecOutcome {
    let child_id = match state
        .orchestrator
        .recruit_child(
            &parent_ctx.task_id,
            role,
            objective,
            None,
            Sensitivity::Standard,
        )
        .await
    {
        Ok(id) => id,
        Err(e) => {
            return ToolExecOutcome::Completed {
                output: format!("delegation refused: {e}"),
                artifacts: Vec::new(),
            };
        }
    };

    let req = AgentRunRequest {
        existing_task_id: Some(child_id.clone()),
        root_task_id: Some(parent_ctx.root_task_id.clone()),
        depth: parent_ctx.depth + 1,
        thread_id: parent_ctx.thread_id.clone(),
        role: role.to_owned(),
        explicit_slots: Vec::new(),
        objective: objective.to_owned(),
        autonomy: parent_ctx.autonomy,
        max_steps,
        goal_id: parent_ctx.goal_id.clone(),
        notify_whatsapp: parent_ctx.notify_whatsapp,
        persist_to_thread: false,
    };

    match run_autonomous_task_boxed(state.clone(), req).await {
        Ok(outcome) => {
            if outcome.is_paused() {
                return ToolExecOutcome::WaitingChildren {
                    children: vec![PendingChildSlot {
                        idx: 0,
                        role: role.to_owned(),
                        child_task_id: child_id,
                        result_text: None,
                    }],
                    approval_ids: outcome.waiting_approval_id.into_iter().collect(),
                    suspended_resume_at: outcome.suspended_resume_at,
                };
            }
            let summary = format_child_delegation_summary(
                &child_id,
                outcome.slot_id.as_deref(),
                outcome.steps,
                &outcome.reply,
            );
            let safe_reply = redact_for_whatsapp(&state.dlp, &prune_output(&outcome.reply, 4000));
            let _ = state
                .ledger
                .post_agent_message(&NewAgentMessage {
                    root_task_id: &parent_ctx.root_task_id,
                    from_task_id: &child_id,
                    to_task_id: Some(&parent_ctx.task_id),
                    topic: "delegation_result",
                    content: &safe_reply,
                    artifacts_json: "[]",
                })
                .await;
            finalize_output(state, &summary, Vec::new())
        }
        Err(e) => finalize_output(
            state,
            &format!("subagent `{child_id}` failed: {e}"),
            Vec::new(),
        ),
    }
}

async fn run_cmd_capped(cmd: &mut Command, timeout: Duration) -> Result<String, String> {
    use tokio::io::AsyncReadExt;
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("error spawning process: {e}"))?;
    let mut tree = os::ProcessTree::adopt(child.id());
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let read_fut = async {
        let mut out_buf = Vec::new();
        if let Some(s) = stdout {
            let _ = s
                .take(MAX_SUBPROC_CAPTURE_BYTES)
                .read_to_end(&mut out_buf)
                .await;
        }
        let mut err_buf = Vec::new();
        if let Some(s) = stderr {
            let _ = s.take(32 * 1024).read_to_end(&mut err_buf).await;
        }
        let _ = child.wait().await;
        let out_s = String::from_utf8_lossy(&out_buf).into_owned();
        let err_s = String::from_utf8_lossy(&err_buf).into_owned();
        if err_s.trim().is_empty() {
            out_s
        } else if out_s.trim().is_empty() {
            err_s
        } else {
            format!("{out_s}\n{err_s}")
        }
    };
    match tokio::time::timeout(timeout, read_fut).await {
        Ok(text) => {
            tree.release();
            Ok(text)
        }
        Err(_) => {
            tree.kill();
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(format!(
                "error: command timed out after {}s",
                timeout.as_secs()
            ))
        }
    }
}

fn json_has_mutating_cua_key(val: &Value) -> bool {
    match val {
        Value::Object(map) => map.iter().any(|(k, v)| {
            let low = k.to_ascii_lowercase();
            matches!(
                low.as_str(),
                "screenshot_out_file" | "out_file" | "output_path" | "debug_image_out"
            ) || json_has_mutating_cua_key(v)
        }),
        Value::Array(arr) => arr.iter().any(json_has_mutating_cua_key),
        _ => false,
    }
}

fn is_cua_readonly_command(raw_args: &[String]) -> bool {
    if raw_args.is_empty() {
        return false;
    }
    for a in &raw_args[1..] {
        let trimmed = a.trim();
        let low = trimmed.to_ascii_lowercase();
        if low.starts_with("--out")
            || low.starts_with("--screenshot-out")
            || low.starts_with("--file")
            || low.starts_with("--write")
            || low.starts_with("--save")
            || low == "-o"
        {
            return false;
        }
        if trimmed.starts_with('{') || trimmed.starts_with('[') {
            match serde_json::from_str::<Value>(trimmed) {
                Ok(parsed) => {
                    if json_has_mutating_cua_key(&parsed) {
                        return false;
                    }
                }
                Err(_) => return false,
            }
        }
    }
    let mut first = raw_args[0].to_ascii_lowercase();
    // cua-driver v0.28 runs tools as `call <tool> '<json>'`; classify by the tool.
    if first == "call" {
        match raw_args.get(1) {
            Some(tool) => first = tool.to_ascii_lowercase(),
            None => return false,
        }
    }
    if matches!(first.as_str(), "permissions" | "channel" | "recording") {
        return raw_args
            .get(1)
            .map(|s| s.eq_ignore_ascii_case("status"))
            .unwrap_or(false);
    }
    matches!(
        first.as_str(),
        "snapshot"
            | "list"
            | "windows"
            | "apps"
            | "status"
            | "tree"
            | "list_windows"
            | "list_apps"
            | "get_window_state"
            | "get_accessibility_tree"
            | "get_screen_size"
            | "get_cursor_position"
            | "get_desktop_state"
            | "get_browser_state"
            | "verify_state"
            | "zoom"
            | "get_config"
            | "get_session"
            | "list_sessions"
            | "check_permissions"
            | "health_report"
            | "doctor"
            | "list-tools"
            | "describe"
            | "check-update"
    )
}

fn is_safe_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(test)]
mod scheduled_task_guard_tests {
    use super::*;

    #[test]
    fn forbidden_read_path_allows_only_scheduled_task_skill_md() {
        let home = PathBuf::from(os::home_var().expect("home folder set in test env"));
        let task_dir = home.join(".claude/scheduled-tasks/example-task");

        assert!(
            !is_forbidden_read_path(&task_dir.join("SKILL.md")),
            "scheduled-task SKILL.md must be allowed for fs.read"
        );

        for blocked in [
            task_dir.join(".env"),
            task_dir.join(".env.local"),
            task_dir.join(".bridge-token"),
            task_dir.join(".daemon-token"),
            task_dir.join("key.pem"),
            task_dir.join("id_ed25519"),
            task_dir.join("cookies.sqlite"),
            task_dir.join("other.md"),
            task_dir.join("sub/SKILL.md"),
            task_dir.clone(),
            home.join(".claude/settings.json"),
            home.join(".claude/.credentials.json"),
            home.join(".claude-work"),
            home.join(".claude-work/settings.json"),
            home.join(".ssh/.claude/scheduled-tasks/example-task/SKILL.md"),
        ] {
            assert!(
                is_forbidden_read_path(&blocked),
                "expected blocked for `{}`",
                blocked.display()
            );
        }
    }
}

/// CoreData epoch (2001-01-01 00:00:00 UTC) offset in seconds relative to Unix epoch.
const COREDATA_UNIX_OFFSET_SECS: i64 = 978_307_200;

fn format_coredata_ts(raw: Option<f64>) -> String {
    let Some(secs) = raw else {
        return "-".to_owned();
    };
    let unix = (secs as i64).saturating_add(COREDATA_UNIX_OFFSET_SECS);
    chrono::DateTime::from_timestamp(unix, 0)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%d/%m %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "-".to_owned())
}

fn wa_message_type_tag(msg_type: i64) -> &'static str {
    match msg_type {
        0 => "",
        1 => pick("[Image]", "[Imagem]"),
        2 => pick("[Video]", "[Vídeo]"),
        3 => pick("[Audio]", "[Áudio]"),
        7 => "[Link]",
        8 => pick("[Document]", "[Documento]"),
        15 => pick("[Sticker]", "[Figurinha]"),
        _ => pick("[Media/Event]", "[Mídia/Evento]"),
    }
}

pub(crate) async fn read_macos_whatsapp_chats(
    db_path: &Path,
    query: &str,
    limit: i64,
) -> Result<String, String> {
    use sqlx::Connection;
    use sqlx::Row;
    use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};

    if !db_path.is_file() {
        return Err(tr!(
            "local database not found at `{}`",
            "banco local não encontrado em `{}`",
            db_path.display()
        ));
    }
    let opts = SqliteConnectOptions::new()
        .filename(db_path)
        .read_only(true)
        .busy_timeout(Duration::from_secs(3));
    let mut conn = SqliteConnection::connect_with(&opts).await.map_err(|e| {
        tr!(
            "could not open ChatStorage.sqlite read-only: {e}",
            "falha ao abrir ChatStorage.sqlite em modo leitura: {e}"
        )
    })?;

    let trimmed = query.trim();
    if trimmed.is_empty() {
        let rows = sqlx::query(
            "SELECT ZPARTNERNAME, ZCONTACTJID, ZUNREADCOUNT, ZLASTMESSAGEDATE,
                    substr(COALESCE(ZLASTMESSAGETEXT, ''), 1, 180) AS preview
             FROM ZWACHATSESSION
             WHERE ZLASTMESSAGEDATE IS NOT NULL
             ORDER BY ZLASTMESSAGEDATE DESC
             LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&mut conn)
        .await
        .map_err(|e| e.to_string())?;
        if rows.is_empty() {
            return Ok(pick(
                "No conversations found in the local WhatsApp.",
                "Nenhuma conversa encontrada no WhatsApp local.",
            )
            .to_owned());
        }
        let mut lines = vec![tr!(
            "Recent conversations ({}):",
            "Conversas recentes ({}):",
            rows.len()
        )];
        for r in rows {
            let name: String = r
                .try_get::<Option<String>, _>("ZPARTNERNAME")
                .ok()
                .flatten()
                .unwrap_or_else(|| pick("(no name)", "(sem nome)").into());
            let jid: String = r
                .try_get::<Option<String>, _>("ZCONTACTJID")
                .ok()
                .flatten()
                .unwrap_or_default();
            let unread: i64 = r
                .try_get::<Option<i64>, _>("ZUNREADCOUNT")
                .ok()
                .flatten()
                .unwrap_or(0);
            let ts = format_coredata_ts(
                r.try_get::<Option<f64>, _>("ZLASTMESSAGEDATE")
                    .ok()
                    .flatten(),
            );
            let preview: String = r
                .try_get::<Option<String>, _>("preview")
                .ok()
                .flatten()
                .unwrap_or_default()
                .replace('\n', " ");
            let unread_tag = if unread > 0 {
                format!(" [unread:{unread}]")
            } else {
                String::new()
            };
            lines.push(format!("- [{ts}] {name} (`{jid}`){unread_tag}: {preview}"));
        }
        return Ok(lines.join("\n"));
    }

    // Filter in Rust with full Unicode `.to_lowercase()` because SQLite's built-in
    // `lower()` only folds ASCII (so `Álvaro` wouldn't match `álvaro`).
    let q_low = trimmed.to_lowercase();
    let all_sessions = sqlx::query(
        "SELECT Z_PK, ZPARTNERNAME, ZCONTACTJID
         FROM ZWACHATSESSION
         ORDER BY ZLASTMESSAGEDATE DESC",
    )
    .fetch_all(&mut conn)
    .await
    .map_err(|e| e.to_string())?;

    let sessions: Vec<_> = all_sessions
        .into_iter()
        .filter(|s| {
            let partner = s
                .try_get::<Option<String>, _>("ZPARTNERNAME")
                .ok()
                .flatten()
                .unwrap_or_default()
                .to_lowercase();
            let jid = s
                .try_get::<Option<String>, _>("ZCONTACTJID")
                .ok()
                .flatten()
                .unwrap_or_default()
                .to_lowercase();
            partner.contains(&q_low) || jid.contains(&q_low)
        })
        .take(3)
        .collect();

    if sessions.is_empty() {
        return Ok(tr!(
            "No WhatsApp conversation found for `{trimmed}`.",
            "Nenhuma conversa encontrada no WhatsApp para `{trimmed}`."
        ));
    }

    let mut sections = Vec::new();
    for s in sessions {
        let pk: i64 = s.try_get("Z_PK").map_err(|e| e.to_string())?;
        let partner: String = s
            .try_get::<Option<String>, _>("ZPARTNERNAME")
            .ok()
            .flatten()
            .unwrap_or_else(|| pick("(no name)", "(sem nome)").into());
        let jid: String = s
            .try_get::<Option<String>, _>("ZCONTACTJID")
            .ok()
            .flatten()
            .unwrap_or_default();

        let mut msgs = sqlx::query(
            "SELECT m.ZMESSAGEDATE, m.ZISFROMME, m.ZMESSAGETYPE, m.ZTEXT, m.ZPUSHNAME,
                    mi.ZMEDIALOCALPATH, mi.ZTITLE
             FROM ZWAMESSAGE m
             LEFT JOIN ZWAMEDIAITEM mi ON m.ZMEDIAITEM = mi.Z_PK
             WHERE m.ZCHATSESSION = ?
             ORDER BY m.ZMESSAGEDATE DESC, m.Z_PK DESC
             LIMIT ?",
        )
        .bind(pk)
        .bind(limit)
        .fetch_all(&mut conn)
        .await
        .map_err(|e| e.to_string())?;
        msgs.reverse();

        let mut out = vec![tr!(
            "=== {partner} (`{jid}`) — last {} msg(s) ===",
            "=== {partner} (`{jid}`) — últimas {} msg(s) ===",
            msgs.len()
        )];
        for m in msgs {
            let ts = format_coredata_ts(m.try_get::<Option<f64>, _>("ZMESSAGEDATE").ok().flatten());
            let from_me: i64 = m
                .try_get::<Option<i64>, _>("ZISFROMME")
                .ok()
                .flatten()
                .unwrap_or(0);
            let msg_type: i64 = m
                .try_get::<Option<i64>, _>("ZMESSAGETYPE")
                .ok()
                .flatten()
                .unwrap_or(0);
            let text: String = m
                .try_get::<Option<String>, _>("ZTEXT")
                .ok()
                .flatten()
                .unwrap_or_default();
            let push_name: String = m
                .try_get::<Option<String>, _>("ZPUSHNAME")
                .ok()
                .flatten()
                .unwrap_or_default();
            let media_path: String = m
                .try_get::<Option<String>, _>("ZMEDIALOCALPATH")
                .ok()
                .flatten()
                .unwrap_or_default();
            let media_title: String = m
                .try_get::<Option<String>, _>("ZTITLE")
                .ok()
                .flatten()
                .unwrap_or_default();

            let sender = if from_me != 0 {
                pick("You", "Você")
            } else if !push_name.trim().is_empty() {
                push_name.trim()
            } else {
                partner.as_str()
            };
            let mut body = String::new();
            let tag = wa_message_type_tag(msg_type);
            if !tag.is_empty() {
                body.push_str(tag);
            }
            if !media_title.trim().is_empty() && !text.contains(media_title.trim()) {
                if !body.is_empty() {
                    body.push(' ');
                }
                body.push_str(media_title.trim());
            }
            if !text.trim().is_empty() {
                if !body.is_empty() {
                    body.push(' ');
                }
                body.push_str(text.trim());
            }
            if !media_path.trim().is_empty() {
                body.push_str(&format!(" (media: {})", media_path.trim()));
            }
            if body.is_empty() {
                body.push_str(pick("(empty)", "(vazio)"));
            }
            out.push(format!("[{ts}] {sender}: {body}"));
        }
        sections.push(out.join("\n"));
    }
    Ok(sections.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn read_macos_whatsapp_chats_lists_and_filters_readonly() {
        use sqlx::Connection;
        use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};

        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("ChatStorage.sqlite");
        let opts = SqliteConnectOptions::new()
            .filename(&db)
            .create_if_missing(true);
        let mut conn = SqliteConnection::connect_with(&opts).await.unwrap();
        sqlx::query(
            "CREATE TABLE ZWACHATSESSION (
                Z_PK INTEGER PRIMARY KEY,
                ZPARTNERNAME TEXT,
                ZCONTACTJID TEXT,
                ZUNREADCOUNT INTEGER,
                ZLASTMESSAGEDATE REAL,
                ZLASTMESSAGETEXT TEXT
            );
            CREATE TABLE ZWAMEDIAITEM (
                Z_PK INTEGER PRIMARY KEY,
                ZMEDIALOCALPATH TEXT,
                ZTITLE TEXT
            );
            CREATE TABLE ZWAMESSAGE (
                Z_PK INTEGER PRIMARY KEY,
                ZCHATSESSION INTEGER,
                ZMESSAGEDATE REAL,
                ZISFROMME INTEGER,
                ZMESSAGETYPE INTEGER,
                ZTEXT TEXT,
                ZPUSHNAME TEXT,
                ZMEDIAITEM INTEGER
            );",
        )
        .execute(&mut conn)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO ZWACHATSESSION VALUES (1, 'Maria Exemplo', '100000000000001@lid', 1, 800000000.0, 'tabela.PDF');
             INSERT INTO ZWACHATSESSION VALUES (2, 'Álvaro Exemplo', '5500000000000@s.whatsapp.net', 0, 799999000.0, 'oi');
             INSERT INTO ZWAMEDIAITEM VALUES (10, 'Media/maria/tabela.PDF', 'tabela.PDF');
             INSERT INTO ZWAMESSAGE VALUES (100, 1, 799999900.0, 0, 8, 'Segue a tabela', 'Maria', 10);
             INSERT INTO ZWAMESSAGE VALUES (101, 1, 800000000.0, 1, 0, 'Recebi sim!', NULL, NULL);
             INSERT INTO ZWAMESSAGE VALUES (102, 2, 799999000.0, 0, 0, 'Tudo certo?', 'Álvaro', NULL);",
        )
        .execute(&mut conn)
        .await
        .unwrap();
        drop(conn);

        let list_out = read_macos_whatsapp_chats(&db, "", 10).await.unwrap();
        assert!(list_out.contains("Maria Exemplo"));
        assert!(list_out.contains("[unread:1]"));

        let chat_out = read_macos_whatsapp_chats(&db, "maria", 10).await.unwrap();
        assert!(chat_out.contains("Maria: [Document] tabela.PDF Segue a tabela"));
        assert!(chat_out.contains("You: Recebi sim!"));
        assert!(chat_out.contains("Media/maria/tabela.PDF"));

        let unicode_out = read_macos_whatsapp_chats(&db, "álvaro", 10).await.unwrap();
        assert!(unicode_out.contains("Álvaro Exemplo"), "{unicode_out}");
        assert!(unicode_out.contains("Tudo certo?"), "{unicode_out}");
    }

    #[test]
    fn windows_secret_stores_and_data_streams_are_refused() {
        for (path, name) in [
            (
                "c:/users/me/appdata/roaming/microsoft/credentials/ab12",
                "ab12",
            ),
            ("c:/users/me/appdata/local/microsoft/vault", "vault"),
            (
                "c:/users/me/appdata/roaming/github cli/hosts.yml",
                "hosts.yml",
            ),
            ("c:/users/me/app/.env::$data", ".env::$data"),
        ] {
            assert!(is_windows_secret_path(path, name), "{path}");
        }
        assert!(!is_windows_secret_path(
            "c:/users/me/app/src/main.rs",
            "main.rs"
        ));
    }

    #[test]
    fn pc_cua_readonly_classification_matches_v028_tools() {
        let read_cases = [
            vec!["snapshot"],
            vec!["status"],
            vec!["list_windows", r#"{"pid":123}"#],
            vec!["get_window_state", r#"{"pid":123,"window_id":456}"#],
            vec!["permissions", "status", "--json"],
            vec!["recording", "status"],
            vec!["describe", "click"],
            vec!["call", "list_windows", "{}"],
            vec!["call", "get_window_state", r#"{"pid":123,"window_id":456}"#],
        ];
        for case in read_cases {
            let owned: Vec<String> = case.into_iter().map(String::from).collect();
            assert!(
                is_cua_readonly_command(&owned),
                "expected readonly: {owned:?}"
            );
        }

        let write_cases = [
            vec![],
            vec!["click", r#"{"pid":123,"x":10,"y":20}"#],
            vec!["hotkey", r#"{"keys":["cmd","v"]}"#],
            vec!["permissions", "grant"],
            vec!["recording", "start"],
            vec![
                "get_window_state",
                r#"{"pid":123,"window_id":456,"screenshot_out_file":"/tmp/a.png"}"#,
            ],
            vec![
                "get_window_state",
                r#"{"pid":123,"window_id":456,"screenshot\u005fout_file":"/tmp/a.png"}"#,
            ],
            vec!["get_window_state", "{invalid json"],
            vec!["get_window_state", "--out", "/tmp/a.png"],
            vec!["call"],
            vec!["call", "click", r#"{"pid":123,"x":10,"y":20}"#],
            vec!["call", "clipboard_read", "{}"],
            vec![
                "call",
                "browser_navigate",
                r#"{"url":"https://dashboard.stripe.com"}"#,
            ],
        ];
        for case in write_cases {
            let owned: Vec<String> = case.into_iter().map(String::from).collect();
            assert!(
                !is_cua_readonly_command(&owned),
                "expected mutating: {owned:?}"
            );
        }
    }

    #[test]
    fn an_approval_shows_every_argument() {
        let args = json!({"title": "t", "next_action": "do x", "notify_whatsapp": false, "project_id": "", "n": null});
        assert_eq!(
            other_args(&args, &["title"]),
            "; next_action: do x; notify_whatsapp: false"
        );
    }

    #[cfg(unix)]
    #[test]
    fn reads_that_reach_a_secret_ask_first() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let (clean, dirty) = (home.join("clean"), home.join("dirty"));
        for d in [&home.join(".ssh"), &clean.join("src"), &dirty] {
            std::fs::create_dir_all(d).unwrap();
        }
        for f in [
            home.join(".ssh/work"),
            dirty.join(".env"),
            clean.join("src/a.txt"),
        ] {
            std::fs::write(f, "x").unwrap();
        }
        let asks = |command: &str, cwd: &Path| shell_tokens_touch_forbidden_path(command, cwd);
        for command in [
            "cat ../.ssh/work",
            "cd ..; cat .ssh/work",
            "cd .. ; cd /tmp | true; cd .ssh; cat work",
            "file -f../.ssh/work",
            "grep -r x ../.ssh",
            "cat ../dirty/.env",
        ] {
            assert!(asks(command, &clean), "`{command}` must ask");
        }
        for command in [
            "cat src/a.txt",
            "grep -rn x .",
            "cd src; cat a.txt",
            "ls -la",
        ] {
            assert!(!asks(command, &clean), "`{command}` must stay free");
        }
    }

    #[test]
    fn tool_catalog_prompt_includes_swarm_v2_tools() {
        let prompt = tool_catalog_prompt(&[]);
        for name in [
            "`swarm.launch`",
            "`swarm.status`",
            "`swarm.board_post`",
            "`swarm.add_worker`",
            "`swarm.switch_model`",
        ] {
            assert!(prompt.contains(name), "missing {name} in tool catalog");
        }
    }
}
