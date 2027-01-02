//! Subscription CLI drivers implementing [`nexus_router::ChatProvider`].
//!
//! Supported drivers (`accounts.toml` `driver` field):
//! - `claude-code` (`claude -p --output-format stream-json ...`)
//! - `codex-cli`   (`codex exec --json --ephemeral --skip-git-repo-check --sandbox read-only -`)
//! - `gemini-cli`  (`gemini -p "" -o stream-json --approval-mode plan`)
//! - `grok-build`  (`grok --prompt-file /dev/stdin --output-format streaming-json ...`)
//! - `hermes`      (`hermes chat --query-file - --format stream-json ...`; bills the
//!   provider credentials Hermes holds, so keep it at the end of role chains)
//!
//! Prompts travel over stdin, except for Antigravity, whose CLI only takes them as an
//! argument: other programs on the computer can see that text. Every child uses
//! `kill_on_drop(true)`, and stderr is drained concurrently with a bounded
//! buffer so children can never deadlock on full pipes or leak as zombies.

use std::collections::VecDeque;
use std::process::Stdio;
use std::sync::Arc;

use nexus_protocol::SlotSpec;
use nexus_protocol::os::{self, expand_tilde};
use nexus_router::{
    BoxFuture, ChatProvider, ChatRequest, EventStream, Message, Part, ProviderCall, ProviderError,
    Role, StopReason, StreamEvent, Usage,
};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdout, Command};
use tokio::task::JoinHandle;

use crate::quota::{classify_cli_failure, is_rate_limit_message};
use crate::worker_watch::WorkerActivity;

/// Max stderr bytes retained for failure classification.
const MAX_STDERR_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliKind {
    ClaudeCode,
    CodexCli,
    GeminiCli,
    AntigravityCli,
    GrokBuild,
    Hermes,
}

impl CliKind {
    pub const fn driver_key(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::CodexCli => "codex-cli",
            Self::GeminiCli => "gemini-cli",
            Self::AntigravityCli => "antigravity-cli",
            Self::GrokBuild => "grok-build",
            Self::Hermes => "hermes",
        }
    }

    pub fn from_driver_key(key: &str) -> Option<Self> {
        match key {
            "claude-code" => Some(Self::ClaudeCode),
            "codex-cli" => Some(Self::CodexCli),
            "gemini-cli" => Some(Self::GeminiCli),
            "antigravity-cli" => Some(Self::AntigravityCli),
            "grok-build" => Some(Self::GrokBuild),
            "hermes" => Some(Self::Hermes),
            _ => None,
        }
    }

    pub const fn profile_env_var(self) -> &'static str {
        match self {
            Self::ClaudeCode => "CLAUDE_CONFIG_DIR",
            Self::CodexCli => "CODEX_HOME",
            Self::GeminiCli => "GEMINI_CLI_HOME",
            Self::AntigravityCli => "ANTIGRAVITY_CONFIG_DIR",
            Self::GrokBuild => "GROK_HOME",
            Self::Hermes => "HERMES_HOME",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CliDriver {
    kind: CliKind,
}

impl CliDriver {
    pub const fn new(kind: CliKind) -> Self {
        Self { kind }
    }
}

/// Registers all built-in subscription CLI drivers on `router`.
pub fn register_cli_drivers(router: &mut nexus_router::Router) {
    for kind in [
        CliKind::ClaudeCode,
        CliKind::CodexCli,
        CliKind::GeminiCli,
        CliKind::AntigravityCli,
        CliKind::GrokBuild,
        CliKind::Hermes,
    ] {
        router.register_adapter(kind.driver_key(), Arc::new(CliDriver::new(kind)));
    }
}

/// Runs a subscription CLI (`claude-code`, `codex-cli`, `gemini-cli`) in
/// workspace-write **coding worker mode** confined to `worktree_path`, while
/// still stripping ambient API keys and passing the prompt via stdin.
pub async fn run_cli_worker_in_worktree(
    slot: &SlotSpec,
    worktree_path: &std::path::Path,
    request: &ChatRequest,
) -> Result<(String, Option<Usage>), ProviderError> {
    run_cli_worker_in_worktree_streaming(slot, worktree_path, request, WorkerRun::default(), |_| {})
        .await
}

/// A Claude conversation that a later run can continue.
#[derive(Debug, Clone, Copy)]
pub struct WorkerSession<'a> {
    /// UUID chosen by the caller.
    pub id: &'a str,
    pub resume: bool,
}

/// What a caller that watches a worker passes to the run.
#[derive(Debug, Clone, Copy, Default)]
pub struct WorkerRun<'a> {
    /// Ignored by CLIs other than Claude Code.
    pub session: Option<WorkerSession<'a>>,
    /// Cut the worker, and what it started, once it shows no sign of work for
    /// this long. The error then starts with [`WORKER_HUNG`].
    pub watch: Option<(&'a Arc<WorkerActivity>, std::time::Duration)>,
}

/// Starts the detail of the error of a worker cut by [`WorkerRun::watch`].
pub const WORKER_HUNG: &str = "worker hung";

/// Whether `slot` can name a conversation now and continue it later.
pub fn supports_worker_session(slot: &SlotSpec) -> bool {
    slot.driver.as_deref().and_then(CliKind::from_driver_key) == Some(CliKind::ClaudeCode)
}

/// How long ago the conversation `id`, saved in the profile of `slot`, was last
/// used. `None` when it is not there.
pub fn worker_session_idle(slot: &SlotSpec, id: &str) -> Option<std::time::Duration> {
    // Same order as the spawn: `env` wins over `profile_dir`.
    let var = CliKind::ClaudeCode.profile_env_var();
    let profile = slot
        .env
        .get(var)
        .or(slot.profile_dir.as_ref())
        .cloned()
        .filter(|d| !d.trim().is_empty())
        .or_else(|| std::env::var(var).ok().filter(|d| !d.trim().is_empty()))
        .unwrap_or_else(|| "~/.claude".into());
    let projects = std::path::PathBuf::from(expand_tilde(&profile)).join("projects");
    let last_used = std::fs::read_dir(projects)
        .ok()?
        .flatten()
        .filter_map(|d| std::fs::metadata(d.path().join(format!("{id}.jsonl"))).ok())
        .find(|file| file.is_file())?
        .modified()
        .ok()?;
    Some(last_used.elapsed().unwrap_or_default())
}

/// Ends the CLI of conversation `id` in `worktree_path` when it outlived the
/// daemon that started it, so that two never work in the same folder.
pub async fn end_orphan_worker(id: &str, worktree_path: &std::path::Path) {
    #[cfg(unix)]
    {
        // As `build_worker_invocation` writes them, so nothing else matches.
        let args = ["--session-id", "--resume"]
            .map(|flag| format!("{flag} {id} --add-dir {}", worktree_path.display()));
        let ended = tokio::task::spawn_blocking(move || os::kill_orphans_started_with(&args)).await;
        if let Ok(1..) = ended {
            tracing::warn!(conversation = id, "ended a worker left by a dead daemon");
        }
    }
    #[cfg(not(unix))]
    let _ = (id, worktree_path);
}

/// Like [`run_cli_worker_in_worktree`], forwarding parsed [`StreamEvent`]s as
/// they arrive so callers can broadcast live partial speech and tool calls.
pub async fn run_cli_worker_in_worktree_streaming<F>(
    slot: &SlotSpec,
    worktree_path: &std::path::Path,
    request: &ChatRequest,
    run: WorkerRun<'_>,
    mut on_event: F,
) -> Result<(String, Option<Usage>), ProviderError>
where
    F: FnMut(&StreamEvent) + Send,
{
    let driver = slot
        .driver
        .as_deref()
        .and_then(CliKind::from_driver_key)
        .ok_or_else(|| ProviderError::transient("slot has no supported cli_sub driver", None))?;
    let binary = slot
        .binary
        .as_deref()
        .filter(|b| !b.trim().is_empty())
        .ok_or_else(|| ProviderError::transient("cli_sub slot missing `binary`", None))?;

    #[cfg_attr(not(windows), allow(unused_mut))]
    let (mut args, mut stdin_payload) =
        build_worker_invocation(driver, slot, worktree_path, request, run.session);
    #[cfg(not(windows))]
    let prompt_file = None;
    #[cfg(windows)]
    let prompt_file = windows_prompt(&mut args, &mut stdin_payload)
        .map_err(|e| ProviderError::from_spawn(binary, None, &e))?;
    let watch = run.watch;
    let mut cmd = Command::from(os::background_command(binary));
    cmd.args(&args)
        .current_dir(worktree_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    for key in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_BASE_URL",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR",
        "OPENAI_API_KEY",
        "CODEX_API_KEY",
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        "XAI_API_KEY",
        "GROK_CODE_XAI_API_KEY",
    ] {
        cmd.env_remove(key);
    }
    if driver == CliKind::Hermes {
        // Hermes' terminal tool prefers TERMINAL_CWD over the process cwd; pin it
        // so `terminal.cwd` from ~/.hermes/config.yaml can't re-home the worker.
        cmd.env("TERMINAL_CWD", worktree_path);
    }
    if let Some(dir) = slot.profile_dir.as_deref().filter(|d| !d.trim().is_empty()) {
        cmd.env(driver.profile_env_var(), expand_tilde(dir));
    }
    for (k, v) in &slot.env {
        cmd.env(k, expand_tilde(v));
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| ProviderError::from_spawn(binary, cmd.as_std().get_current_dir(), &e))?;
    let tree = os::ProcessTree::adopt(child.id());
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| ProviderError::transient("worker stdin unavailable", None))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| ProviderError::transient("worker stdout unavailable", None))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| ProviderError::transient("worker stderr unavailable", None))?;

    tokio::spawn(async move {
        let _ = stdin.write_all(stdin_payload.as_bytes()).await;
        let _ = stdin.shutdown().await;
    });
    let stderr_task = tokio::spawn(async move {
        let mut kept: VecDeque<u8> = VecDeque::with_capacity(MAX_STDERR_BYTES.min(4096));
        let mut buf = [0u8; 2048];
        loop {
            match stderr.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    for &b in &buf[..n] {
                        if kept.len() == MAX_STDERR_BYTES {
                            kept.pop_front();
                        }
                        kept.push_back(b);
                    }
                }
            }
        }
        let contiguous: Vec<u8> = kept.into_iter().collect();
        String::from_utf8_lossy(&contiguous).into_owned()
    });

    let mut stream = CliEventStream {
        kind: driver,
        child,
        lines: BufReader::new(stdout).lines(),
        stderr_task: Some(stderr_task),
        pending: VecDeque::new(),
        finished: false,
        saw_partial: false,
        saw_text: false,
        reject_empty: false,
        leading_ws: String::new(),
        last_usage: None,
        last_codex_error: None,
        activity: watch.map(|(a, _)| Arc::clone(a)),
        background_jobs: false,
        awaiting_jobs: false,
        new_message: false,
        non_json_tail: VecDeque::new(),
        streamed: String::new(),
        claude_account: claude_account_for_slot(driver, slot),
        _system_file: prompt_file,
        tree,
    };

    // A run that is cut leaves nothing behind: the next one works in the same folder.
    let mut cut = KillTreeOnDrop {
        child: stream.child.id(),
        activity: watch.map(|(a, _)| Arc::clone(a)),
    };
    if let (Some(activity), Some(pid)) = (&cut.activity, cut.child) {
        activity.started(pid);
    }
    let mut text = String::new();
    let mut usage = None;
    let hung = async {
        match watch {
            Some((a, silence)) => a.until_hung(worktree_path, silence).await,
            None => std::future::pending().await,
        }
    };
    tokio::pin!(hung);
    let result = loop {
        let item = tokio::select! {
            biased;
            item = stream.next() => item,
            () = &mut hung => {
                cut.child = stream.child.id();
                // The answer is complete; only a program it left open is idle.
                if stream.awaiting_jobs {
                    return Ok((text, usage.or(stream.last_usage)));
                }
                let quiet = watch.map_or(0, |(_, silence)| silence.as_secs());
                return Err(ProviderError::transient(
                    format!("{WORKER_HUNG}: no sign of work for {quiet}s"),
                    None,
                ));
            }
        };
        match item {
            Some(Ok(ev)) => {
                on_event(&ev);
                match ev {
                    StreamEvent::TextDelta(t) => text.push_str(&t),
                    StreamEvent::Usage(u) => usage = Some(u),
                    StreamEvent::Done { .. } => break Ok((text, usage)),
                    StreamEvent::Reasoning(_) | StreamEvent::ToolCall(_) => {}
                }
            }
            Some(Err(e)) => break Err(e),
            None => break Ok((text, usage)),
        }
    };
    cut.child = None;
    if result.is_ok() {
        cut.activity = None;
    }
    result
}

fn build_worker_invocation(
    kind: CliKind,
    slot: &SlotSpec,
    worktree_path: &std::path::Path,
    request: &ChatRequest,
    session: Option<WorkerSession<'_>>,
) -> (Vec<String>, String) {
    let mut args = Vec::new();
    let transcript = format_messages(&request.messages);
    let stdin_payload = prepend_system(request.system.as_deref(), &transcript);

    match kind {
        CliKind::ClaudeCode => {
            args.extend(
                [
                    "-p",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                    "--include-partial-messages",
                    "--permission-mode",
                    "auto",
                ]
                .into_iter()
                .map(String::from),
            );
            match session {
                Some(s) => {
                    args.push(if s.resume { "--resume" } else { "--session-id" }.into());
                    args.push(s.id.to_owned());
                }
                None => args.push("--no-session-persistence".into()),
            }
            args.push("--add-dir".into());
            args.push(worktree_path.to_string_lossy().into_owned());
            if let Some(m) = use_explicit_model(&slot.model) {
                args.push("--model".into());
                args.push(m.into());
            }
            args.extend(slot.extra_args.iter().cloned());
        }
        CliKind::CodexCli => {
            args.extend(
                [
                    "exec",
                    "--json",
                    "--ephemeral",
                    "--sandbox",
                    "workspace-write",
                    "-C",
                ]
                .into_iter()
                .map(String::from),
            );
            args.push(worktree_path.to_string_lossy().into_owned());
            if let Some(m) = use_explicit_model(&slot.model) {
                args.push("-m".into());
                args.push(m.into());
            }
            args.extend(slot.extra_args.iter().cloned());
            args.push("-".into());
        }
        CliKind::GeminiCli => {
            args.extend(
                [
                    "-p",
                    "",
                    "-o",
                    "stream-json",
                    "--sandbox",
                    "--approval-mode",
                    "auto_edit",
                ]
                .into_iter()
                .map(String::from),
            );
            if let Some(m) = use_explicit_model(&slot.model) {
                args.push("-m".into());
                args.push(m.into());
            }
            args.extend(slot.extra_args.iter().cloned());
        }
        CliKind::AntigravityCli => {
            args.extend(
                [
                    "--output-format",
                    "stream-json",
                    "--disable-slash-commands",
                    "--sandbox",
                    "--dangerously-skip-permissions",
                    "--add-dir",
                ]
                .into_iter()
                .map(String::from),
            );
            args.push(worktree_path.to_string_lossy().into_owned());
            if let Some(m) = use_explicit_model(&slot.model) {
                args.push("--model".into());
                args.push(m.into());
            }
            args.extend(slot.extra_args.iter().cloned());
            args.push(format!("-p={stdin_payload}"));
            return (args, String::new());
        }
        CliKind::GrokBuild => {
            // Headless `grok` never reads piped stdin as the prompt, but
            // `--prompt-file /dev/stdin` does, which keeps the prompt out of argv.
            // Writes stay inside the worktree (`--sandbox workspace`) and MCP
            // tools stay denied so a worker cannot reach external services.
            args.extend(grok_common_args());
            args.extend(
                [
                    "--sandbox",
                    "workspace",
                    "--always-approve",
                    "--deny",
                    "MCPTool",
                    "--cwd",
                ]
                .into_iter()
                .map(String::from),
            );
            args.push(worktree_path.to_string_lossy().into_owned());
            if let Some(m) = use_explicit_model(&slot.model) {
                args.push("-m".into());
                args.push(m.into());
            }
            args.extend(slot.extra_args.iter().cloned());
        }
        CliKind::Hermes => {
            // Full Hermes agent (default toolsets, project AGENTS.md, skills and
            // memory), as the user runs it in the app, pinned to the worktree via
            // `--in` + `TERMINAL_CWD`. Hermes has no write sandbox: confinement
            // is the start directory, and the DAG resets the worktree on failure.
            args.push("chat".into());
            args.extend(slot.extra_args.iter().cloned());
            args.extend(
                [
                    "--query-file",
                    "-",
                    "--oneshot",
                    "--format",
                    "stream-json",
                    "--source",
                    "tool",
                    "--yolo",
                    "--in",
                ]
                .into_iter()
                .map(String::from),
            );
            args.push(worktree_path.to_string_lossy().into_owned());
            if let Some(m) = use_explicit_model(&slot.model) {
                args.push("-m".into());
                args.push(m.into());
            }
        }
    }

    (args, stdin_payload)
}

/// Flags after `chat` for every headless `hermes` invocation: prompt over stdin,
/// JSONL events, no AGENTS.md/SOUL/memory injection (the router already sends
/// curated context) and sessions tagged `tool` so they stay out of the user's
/// Hermes session list.
fn hermes_common_args() -> impl Iterator<Item = String> {
    [
        "--query-file",
        "-",
        "--oneshot",
        "--format",
        "stream-json",
        "--ignore-rules",
        "--source",
        "tool",
    ]
    .into_iter()
    .map(String::from)
}

/// Flags shared by every headless `grok` invocation: prompt over stdin,
/// NDJSON events, and no cross-session memory or subagents.
fn grok_common_args() -> impl Iterator<Item = String> {
    [
        "--prompt-file",
        "/dev/stdin",
        "--output-format",
        "streaming-json",
        "--no-memory",
        "--no-subagents",
    ]
    .into_iter()
    .map(String::from)
}

/// Adapts how a prompt reaches the CLI to Windows. Grok's `/dev/stdin` does not
/// exist there, so its prompt goes in a private temp file, which must outlive the
/// child. Agy takes the prompt in argv, and Windows caps the whole command line.
#[cfg(any(windows, test))]
pub fn windows_prompt(
    args: &mut [String],
    stdin: &mut String,
) -> std::io::Result<Option<tempfile::NamedTempFile>> {
    use std::io::Write as _;
    // CreateProcess allows 32,767 UTF-16 units; the rest is for the program path
    // and the escaping of quotes.
    const MAX_ARGV_UNITS: usize = 30_000;
    if args
        .iter()
        .map(|a| a.encode_utf16().count() + 3)
        .sum::<usize>()
        > MAX_ARGV_UNITS
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the prompt is too long for a Windows command line; use a model that reads it from stdin",
        ));
    }
    let Some(at) = args.iter().position(|a| a == "--prompt-file") else {
        return Ok(None);
    };
    let Some(path) = args.get_mut(at + 1).filter(|p| *p == "/dev/stdin") else {
        return Ok(None);
    };
    // Created in the user's temp folder, whose ACL is already per user.
    let mut file = tempfile::Builder::new()
        .prefix("nexus-prompt-")
        .suffix(".md")
        .tempfile()?;
    file.write_all(std::mem::take(stdin).as_bytes())?;
    file.flush()?;
    *path = file.path().to_string_lossy().into_owned();
    Ok(Some(file))
}

impl ChatProvider for CliDriver {
    fn start<'a>(
        &'a self,
        call: ProviderCall<'a>,
    ) -> BoxFuture<'a, Result<Box<dyn EventStream>, ProviderError>> {
        let kind = self.kind;
        let slot = call.slot.clone();
        let request = call.request.clone();
        let slot_id = call.slot_id.to_owned();
        Box::pin(async move { spawn_cli(kind, &slot_id, &slot, &request).await })
    }
}

async fn spawn_cli(
    kind: CliKind,
    slot_id: &str,
    slot: &SlotSpec,
    request: &ChatRequest,
) -> Result<Box<dyn EventStream>, ProviderError> {
    let binary = slot
        .binary
        .as_deref()
        .filter(|b| !b.trim().is_empty())
        .ok_or_else(|| ProviderError::transient("cli_sub slot missing `binary`", None))?;

    // `_system_file` must outlive the child: Claude reads it at startup, and
    // the stream below owns it so it is deleted only when the call ends.
    #[cfg_attr(not(windows), allow(unused_mut))]
    let Invocation {
        mut args,
        stdin: mut stdin_payload,
        mut system_file,
        cwd,
    } = build_invocation(kind, slot_id, slot, request);
    #[cfg(windows)]
    if let Some(file) = windows_prompt(&mut args, &mut stdin_payload)
        .map_err(|e| ProviderError::from_spawn(binary, None, &e))?
    {
        system_file = Some(file);
    }
    // A reviewer runs tests and builds; any other call may have a person waiting.
    let mut cmd = Command::from(if request.review_copy {
        os::background_command(binary)
    } else {
        os::command(binary)
    });
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    // Strip ambient API keys so subscription CLIs never silently bill paid APIs
    // instead of using the logged-in subscription profile. Explicit `slot.env`
    // entries below can still override if intentionally configured.
    for key in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_BASE_URL",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR",
        "OPENAI_API_KEY",
        "CODEX_API_KEY",
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        "XAI_API_KEY",
        "GROK_CODE_XAI_API_KEY",
    ] {
        cmd.env_remove(key);
    }

    if let Some(dir) = slot.profile_dir.as_deref().filter(|d| !d.trim().is_empty()) {
        cmd.env(kind.profile_env_var(), expand_tilde(dir));
    }
    for (k, v) in &slot.env {
        cmd.env(k, expand_tilde(v));
    }

    tracing::debug!(
        driver = kind.driver_key(),
        binary,
        arg_count = args.len(),
        "spawning cli subscription driver"
    );

    let mut child = cmd
        .spawn()
        .map_err(|e| ProviderError::from_spawn(binary, cmd.as_std().get_current_dir(), &e))?;
    let tree = os::ProcessTree::adopt(child.id());

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| ProviderError::transient("child stdin unavailable", None))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| ProviderError::transient("child stdout unavailable", None))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| ProviderError::transient("child stderr unavailable", None))?;

    // Feed stdin and close it promptly in a detached child-scoped task so large
    // prompts cannot deadlock against stdout/stderr pipe buffers.
    tokio::spawn(async move {
        let _ = stdin.write_all(stdin_payload.as_bytes()).await;
        let _ = stdin.shutdown().await;
    });

    // Drain stderr concurrently keeping the *tail* MAX_STDERR_BYTES (ring buffer)
    // so late fatal auth/quota messages are never lost behind early debug chatter.
    let stderr_task = tokio::spawn(async move {
        let mut kept: VecDeque<u8> = VecDeque::with_capacity(MAX_STDERR_BYTES.min(4096));
        let mut buf = [0u8; 2048];
        loop {
            match stderr.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    for &b in &buf[..n] {
                        if kept.len() == MAX_STDERR_BYTES {
                            kept.pop_front();
                        }
                        kept.push_back(b);
                    }
                }
            }
        }
        let contiguous: Vec<u8> = kept.into_iter().collect();
        String::from_utf8_lossy(&contiguous).into_owned()
    });

    Ok(Box::new(CliEventStream {
        kind,
        child,
        lines: BufReader::new(stdout).lines(),
        stderr_task: Some(stderr_task),
        pending: VecDeque::new(),
        finished: false,
        saw_partial: false,
        saw_text: false,
        reject_empty: true,
        leading_ws: String::new(),
        last_usage: None,
        last_codex_error: None,
        activity: None,
        background_jobs: false,
        awaiting_jobs: false,
        new_message: false,
        non_json_tail: VecDeque::new(),
        streamed: String::new(),
        claude_account: claude_account_for_slot(kind, slot),
        _system_file: system_file,
        tree,
    }))
}

fn use_explicit_model(model: &str) -> Option<&str> {
    let m = model.trim();
    if m.is_empty() || m.eq_ignore_ascii_case("default") || m.eq_ignore_ascii_case("codex-default")
    {
        None
    } else {
        Some(m)
    }
}

/// One CLI call: argv, stdin, the system prompt file it reads (kept alive by
/// the stream) and the working directory, when it must differ from ours.
struct Invocation {
    args: Vec<String>,
    stdin: String,
    system_file: Option<tempfile::NamedTempFile>,
    cwd: Option<std::path::PathBuf>,
}

fn build_invocation(
    kind: CliKind,
    slot_id: &str,
    slot: &SlotSpec,
    request: &ChatRequest,
) -> Invocation {
    // Write access and a shell only ever go with a named throwaway copy.
    let review_copy = request.review_copy && request.audit_root.is_some();
    let mut args = Vec::new();
    let mut transcript = format_messages(&request.messages);
    let mut system_file = None;
    let mut cwd = request.audit_root.clone();

    let stdin_payload = match kind {
        CliKind::ClaudeCode => {
            args.extend(
                [
                    "-p",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                    "--include-partial-messages",
                    "--tools",
                    if review_copy {
                        "Read,Glob,Grep,Bash"
                    } else if request.audit_root.is_some() {
                        "Read,Glob,Grep"
                    } else {
                        ""
                    },
                ]
                .into_iter()
                .map(String::from),
            );
            if request.audit_root.is_some() {
                // Confine built-in reads to cwd. Do not import profile hooks, MCP
                // or extra flags that could expand the available tools.
                let deny: Vec<_> = [
                    "./.env*",
                    "./**/.env*",
                    "./runtime/**",
                    "./config/*.local.*",
                    "./.git/**",
                    "./**/*.pem",
                    "./**/*.key",
                    "./**/credentials*",
                    "./.ssh/**",
                    "./.aws/**",
                    "./.npmrc",
                ]
                .into_iter()
                .flat_map(|path| ["Read", "Grep", "Glob"].map(|tool| format!("{tool}({path})")))
                .collect();
                args.extend(
                    [
                        "--restricted",
                        "--permission-mode",
                        "dontAsk",
                        "--strict-mcp-config",
                        "--settings",
                    ]
                    .map(String::from),
                );
                let mut settings =
                    serde_json::json!({"disableAllHooks":true,"permissions":{"deny":deny}});
                if review_copy {
                    // Commands write only inside the copy.
                    settings["sandbox"] = serde_json::json!({
                        "enabled": true,
                        "autoAllowBashIfSandboxed": true,
                        "allowUnsandboxedCommands": false,
                    });
                }
                args.push(settings.to_string());
            // `--tools ""` also turns off Claude's deferred tool search, so every
            // MCP server of the profile gets loaded and its schemas sent inline:
            // with a profile of many servers, ~746k context tokens and
            // 4.5-16 s to first token per call, vs ~12k and ~1.5 s without MCP.
            // This chat path runs no tools, so drop the profile's MCP servers
            // unless the slot already chose (an explicit `--mcp-config` still loads).
            } else if !slot.extra_args.iter().any(|a| a == "--strict-mcp-config") {
                args.push("--strict-mcp-config".into());
            }
            // P1b: an agent loop keeps one Claude session per slot and sends
            // only the new messages; the rest is read from cache. Without a
            // hint, nothing is saved to disk, as before.
            match request
                .cli_session
                .as_ref()
                .filter(|_| request.audit_root.is_none())
            {
                Some(hint) => {
                    if let Some(dir) = hint.cwd.as_deref().filter(|d| !d.trim().is_empty()) {
                        let dir = std::path::PathBuf::from(expand_tilde(dir));
                        if std::fs::create_dir_all(&dir).is_ok() {
                            cwd = Some(dir);
                        }
                    }
                    let store = claude_sessions_dir(slot, cwd.as_deref());
                    // Prune only the dedicated folder: without a hint cwd the
                    // store is the user's own project sessions.
                    if cwd.is_some()
                        && let Some(store) = store.as_deref()
                    {
                        prune_old_claude_sessions(store);
                    }
                    let plan = match hint.plan(slot_id, &request.messages) {
                        // `--resume` on a session file that is gone (pruned)
                        // would fail the call: recreate it under the same id
                        // with the full history, so the caller's record holds.
                        nexus_router::CliSessionPlan::Resume { session_id, .. }
                            if !store.as_deref().is_some_and(|d| {
                                d.join(format!("{session_id}.jsonl")).is_file()
                            }) =>
                        {
                            nexus_router::CliSessionPlan::Start { session_id }
                        }
                        plan => plan,
                    };
                    match plan {
                        nexus_router::CliSessionPlan::Resume { session_id, from } => {
                            args.push("--resume".into());
                            args.push(session_id);
                            transcript = format_messages(&request.messages[from..]);
                        }
                        nexus_router::CliSessionPlan::Start { session_id } => {
                            args.push("--session-id".into());
                            args.push(session_id);
                        }
                    }
                }
                None => args.push("--no-session-persistence".into()),
            }
            if let Some(m) = use_explicit_model(&slot.model) {
                args.push("--model".into());
                args.push(m.into());
            }
            if request.audit_root.is_none() {
                args.extend(slot.extra_args.iter().cloned());
            }
            // A system prompt with a static/dynamic boundary goes in a 0600
            // temp file through `--system-prompt-file`, so Claude caches the
            // static prefix across loop steps and turns (P1a). Otherwise, or if
            // the file can't be written, it rides on stdin as before. Either
            // way curated memory never leaks into argv (`ps`) or ARG_MAX.
            match request
                .system
                .as_deref()
                .filter(|s| nexus_router::split_system_boundary(s).1.is_some())
                .and_then(write_system_prompt_file)
            {
                Some(file) => {
                    args.push("--system-prompt-file".into());
                    args.push(file.path().to_string_lossy().into_owned());
                    system_file = Some(file);
                    transcript
                }
                None => prepend_system(request.system.as_deref(), &transcript),
            }
        }
        CliKind::CodexCli => {
            args.extend(
                [
                    "exec",
                    "--json",
                    "--ephemeral",
                    "--skip-git-repo-check",
                    "--sandbox",
                    // Writes stay inside the throwaway copy, with no network.
                    if review_copy {
                        "workspace-write"
                    } else {
                        "read-only"
                    },
                ]
                .into_iter()
                .map(String::from),
            );
            if let Some(m) = use_explicit_model(&slot.model) {
                args.push("-m".into());
                args.push(m.into());
            }
            args.extend(slot.extra_args.iter().cloned());
            args.push("-".into());
            prepend_system(request.system.as_deref(), &transcript)
        }
        CliKind::GeminiCli => {
            args.extend(
                ["-p", "", "-o", "stream-json", "--approval-mode", "plan"]
                    .into_iter()
                    .map(String::from),
            );
            if let Some(m) = use_explicit_model(&slot.model) {
                args.push("-m".into());
                args.push(m.into());
            }
            args.extend(slot.extra_args.iter().cloned());
            prepend_system(request.system.as_deref(), &transcript)
        }
        CliKind::AntigravityCli => {
            let prompt = prepend_system(request.system.as_deref(), &transcript);
            // Chat/router slots must stay read-only (matching `codex --sandbox read-only`
            // and `claude --tools ""`) so pre-output failover can never repeat a
            // workspace file mutation.
            // Its shell still writes in the working folder and temp, but nowhere
            // else, so code reviews hand it a throwaway copy.
            // Without the shell it cannot even list files, so audits of a real
            // checkout keep it.
            let mut deny = vec!["write_file(*)"];
            if request.audit_root.is_some() {
                // Nothing leaves the machine without approval.
                deny.extend([
                    "mcp(*)",
                    "command(git push)",
                    "command(gh)",
                    "command(curl)",
                    "command(wget)",
                    "command(ssh)",
                    "command(scp)",
                    "command(rsync)",
                    "command(nc)",
                    "command(osascript)",
                ]);
            }
            args.extend(
                [
                    "--output-format",
                    "stream-json",
                    "--disable-slash-commands",
                    "--sandbox",
                    "--settings",
                ]
                .map(String::from),
            );
            args.push(serde_json::json!({"permissions":{"deny":deny}}).to_string());
            if let Some(m) = use_explicit_model(&slot.model) {
                args.push("--model".into());
                args.push(m.into());
            }
            if request.audit_root.is_none() {
                args.extend(slot.extra_args.iter().cloned());
            }
            args.push(format!("-p={prompt}"));
            String::new()
        }
        CliKind::GrokBuild => {
            // Chat/router slots must not act: grok 1.0.96 ignores `--tools ""`,
            // so the guard is permission deny rules (probed 30/11/2026: shell
            // and write calls come back "Denied by permission policy") on top
            // of a read-only sandbox. WebFetch is denied so a chat prompt can't
            // exfiltrate through a URL; web search stays available.
            args.extend(grok_common_args());
            args.extend(
                [
                    "--sandbox",
                    "read-only",
                    "--disallowed-tools",
                    "search_tool,use_tool",
                    "--deny",
                    "MCPTool",
                    "--deny",
                    "WebFetch",
                ]
                .into_iter()
                .map(String::from),
            );
            if !review_copy {
                args.extend(["--deny", "Edit", "--deny", "Write"].map(String::from));
            }
            if request.audit_root.is_some() {
                for rule in [
                    "Read(**/.env*)",
                    "Read(**/config/*.local.*)",
                    "Read(~/.ssh/**)",
                    "Read(~/.aws/**)",
                ] {
                    args.push("--deny".into());
                    args.push(rule.into());
                }
            }
            if review_copy {
                // Reviewers use tools. The shell runs inside the
                // read-only sandbox, which leaves only temp folders writable, so
                // the copy can run tests and the original cannot change.
                // Secrets and commands that send data out stay refused.
                for rule in [
                    "Bash(*.env*)",
                    "Bash(*.local.toml*)",
                    "Bash(*git*push*)",
                    "Bash(gh *)",
                    "Bash(*curl *)",
                    "Bash(*wget *)",
                    "Bash(*ssh *)",
                    "Bash(*scp *)",
                    "Bash(*rsync *)",
                    "Bash(nc *)",
                    "Bash(*osascript*)",
                ] {
                    args.push("--deny".into());
                    args.push(rule.into());
                }
            } else {
                args.extend(["--deny", "Bash"].map(String::from));
            }
            if let Some(m) = use_explicit_model(&slot.model) {
                args.push("-m".into());
                args.push(m.into());
            }
            if request.audit_root.is_none() {
                args.extend(slot.extra_args.iter().cloned());
            }
            prepend_system(request.system.as_deref(), &transcript)
        }
        CliKind::Hermes => {
            // Chat/router slots must not act: the only toolset is `search`
            // (web_search), matching grok's chat guard. No file, terminal or
            // web_extract tools, so pre-output failover never repeats a side effect.
            // `extra_args` (e.g. `--provider anthropic`) go before the guard:
            // argparse keeps the last value, so `-t search` always wins.
            args.push("chat".into());
            args.extend(slot.extra_args.iter().cloned());
            args.extend(hermes_common_args());
            args.extend(["-t", "search"].into_iter().map(String::from));
            if let Some(m) = use_explicit_model(&slot.model) {
                args.push("-m".into());
                args.push(m.into());
            }
            prepend_system(request.system.as_deref(), &transcript)
        }
    };

    Invocation {
        args,
        stdin: stdin_payload,
        system_file,
        cwd,
    }
}

/// Loop sessions older than this are deleted from the CLI's store.
const CLAUDE_SESSION_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(48 * 3600);

/// Where Claude files the sessions of a process running in `cwd` (ours when
/// `None`): `<config>/projects/<cwd with every non-alphanumeric char as '-'>`.
fn claude_sessions_dir(
    slot: &SlotSpec,
    cwd: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    let config_dir = slot
        .env
        .get("CLAUDE_CONFIG_DIR")
        .or(slot.profile_dir.as_ref())
        .filter(|d| !d.trim().is_empty())
        .map(|d| expand_tilde(d))
        .or_else(|| std::env::var("CLAUDE_CONFIG_DIR").ok())
        .unwrap_or_else(|| expand_tilde("~/.claude"));
    let cwd = match cwd {
        Some(c) => os::canonicalize(c).ok()?,
        None => std::env::current_dir().ok()?,
    };
    // Claude resolves a relative config dir against its own working directory.
    let config_dir = cwd.join(config_dir);
    let slug: String = cwd
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    Some(
        std::path::Path::new(&config_dir)
            .join("projects")
            .join(slug),
    )
}

/// Deletes `*.jsonl` sessions older than [`CLAUDE_SESSION_MAX_AGE`] from the
/// agent-loop session folder. Runs at most once an hour per process.
fn prune_old_claude_sessions(dir: &std::path::Path) {
    use std::sync::Mutex;
    use std::time::{Instant, SystemTime};
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(3600)) {
            return;
        }
        *last = Some(Instant::now());
    }
    // Never follow a symlinked folder into another project's sessions.
    if !std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for e in entries.flatten() {
        let path = e.path();
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age > CLAUDE_SESSION_MAX_AGE);
        if old && path.extension().is_some_and(|x| x == "jsonl") {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Writes the system prompt to a private temp file (0600 on unix) for
/// `claude --system-prompt-file`. `None` on any I/O error, so the caller
/// falls back to stdin.
fn write_system_prompt_file(system: &str) -> Option<tempfile::NamedTempFile> {
    use std::io::Write as _;
    let mut file = tempfile::Builder::new()
        .prefix("nexus-sys-")
        .suffix(".md")
        .tempfile()
        .map_err(|e| tracing::warn!(error = %e, "system prompt file failed; using stdin"))
        .ok()?;
    file.write_all(system.as_bytes())
        .and_then(|()| file.flush())
        .map_err(|e| tracing::warn!(error = %e, "system prompt file failed; using stdin"))
        .ok()?;
    Some(file)
}

fn prepend_system(system: Option<&str>, body: &str) -> String {
    let system = system.map(nexus_router::strip_system_boundary);
    match system.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(sys) => format!("<system>\n{sys}\n</system>\n\n{body}"),
        None => body.to_owned(),
    }
}

fn format_messages(messages: &[Message]) -> String {
    if let [m] = messages
        && m.role == Role::User
    {
        return render_parts(&m.parts);
    }
    let mut out = String::new();
    for m in messages {
        let label = match m.role {
            Role::User => "User",
            Role::Assistant => "Assistant",
        };
        let body = render_parts(&m.parts);
        if body.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(label);
        out.push_str(":\n");
        out.push_str(&body);
    }
    out
}

fn render_parts(parts: &[Part]) -> String {
    let mut out = Vec::new();
    for p in parts {
        match p {
            Part::Text(t) if !t.is_empty() => out.push(t.clone()),
            Part::ToolCall(c) => out.push(format!("[tool_call {}({})]", c.name, c.arguments)),
            Part::ToolResult(r) => out.push(format!("[tool_result {}: {}]", r.name, r.content)),
            Part::Text(_) | Part::Reasoning(_) => {}
        }
    }
    out.join("\n")
}

/// Account key for quota readings of a `claude-code` slot (None for other CLIs).
fn claude_account_for_slot(kind: CliKind, slot: &SlotSpec) -> Option<String> {
    if kind != CliKind::ClaudeCode {
        return None;
    }
    // Same precedence as the spawn: slot.env wins over profile_dir, and with
    // neither the CLI inherits the daemon's own CLAUDE_CONFIG_DIR.
    let inherited = std::env::var("CLAUDE_CONFIG_DIR").ok();
    let dir = slot
        .env
        .get("CLAUDE_CONFIG_DIR")
        .map(String::as_str)
        .or(slot.profile_dir.as_deref())
        .or(inherited.as_deref())
        .filter(|d| !d.trim().is_empty())
        .map(|d| std::path::PathBuf::from(expand_tilde(d)));
    Some(crate::quota_probe::claude_account_key(dir.as_deref()))
}

enum ParseError {
    Failure(String),
    /// The slot aborted this specific turn without producing output (e.g.
    /// headless tool permission auto-denied); fail over without cooling down
    /// the slot for unrelated prompts.
    Rejected(String),
}

/// Longest silence accepted while a finished turn waits for its background jobs.
const BACKGROUND_WAIT: std::time::Duration =
    std::time::Duration::from_secs(if cfg!(test) { 8 } else { 600 });

/// Whether an output line shows the worker moving on. Claude also prints timers
/// for a command that is still running and retries of a request that got no answer.
fn is_progress(kind: CliKind, v: &Value) -> bool {
    kind != CliKind::ClaudeCode
        || matches!(
            v["type"].as_str(),
            Some("stream_event" | "assistant" | "user" | "result")
        )
}

/// Kills what a worker started when its run is dropped halfway.
struct KillTreeOnDrop {
    child: Option<u32>,
    activity: Option<Arc<WorkerActivity>>,
}

impl Drop for KillTreeOnDrop {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(activity) = &self.activity {
            let mut programs = activity.programs.lock().unwrap_or_else(|e| e.into_inner());
            programs.kill(self.child);
        }
    }
}

struct CliEventStream {
    kind: CliKind,
    child: Child,
    lines: Lines<BufReader<ChildStdout>>,
    stderr_task: Option<JoinHandle<String>>,
    pending: VecDeque<StreamEvent>,
    finished: bool,
    saw_partial: bool,
    saw_text: bool,
    reject_empty: bool,
    /// Buffers leading whitespace-only deltas until real non-whitespace text
    /// arrives so indentation is preserved without triggering premature
    /// first-event commit or suppressing `item.completed` fallback.
    leading_ws: String,
    last_usage: Option<Usage>,
    last_codex_error: Option<String>,
    /// Set when the caller watches the run and decides how long it may be quiet.
    activity: Option<Arc<WorkerActivity>>,
    /// Claude only: jobs left in the background keep the CLI alive after `result`.
    background_jobs: bool,
    /// The turn already reported `result` and only waits for those jobs.
    awaiting_jobs: bool,
    /// Grok only: a tool ran, so the next text is a new message.
    new_message: bool,
    non_json_tail: VecDeque<String>,
    /// Text already streamed (Hermes only), to stitch a `replay_gap` result.
    streamed: String,
    /// Claude account (profile e-mail) this stream bills, for quota readings.
    claude_account: Option<String>,
    /// System prompt file passed with `--system-prompt-file`; deleted on drop.
    _system_file: Option<tempfile::NamedTempFile>,
    /// Windows: what the CLI started. Empty elsewhere.
    tree: os::ProcessTree,
}

impl CliEventStream {
    async fn finish_and_stderr(&mut self) -> (Option<i32>, String) {
        self.awaiting_jobs = false;
        // Drain any remaining stdout lines before waiting so the child can
        // never block on a full stdout pipe after emitting its final JSON line.
        let drain_result = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while let Ok(Some(_)) = self.lines.next_line().await {}
            self.child.wait().await
        })
        .await;
        let status = match drain_result {
            Ok(Ok(s)) => {
                self.tree.release();
                s.code()
            }
            Ok(Err(_)) => None,
            Err(_) => {
                self.tree.kill();
                let _ = self.child.start_kill();
                let _ = self.child.wait().await;
                None
            }
        };
        if let Some(activity) = &self.activity {
            activity.ended();
        }
        let stderr = match self.stderr_task.take() {
            // A program left open may hold this pipe long after the CLI is gone.
            Some(h) => tokio::time::timeout(std::time::Duration::from_secs(5), h)
                .await
                .map_or_else(|_| String::new(), Result::unwrap_or_default),
            None => String::new(),
        };
        (status, stderr)
    }

    fn parse_line(&mut self, line: &str) -> Result<bool, ParseError> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Ok(false);
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
            tracing::debug!(
                driver = self.kind.driver_key(),
                line = trimmed,
                "non-json cli stdout line"
            );
            if self.non_json_tail.len() >= 8 {
                self.non_json_tail.pop_front();
            }
            self.non_json_tail.push_back(trimmed.to_owned());
            return Ok(false);
        };
        if let Some(activity) = &self.activity
            && is_progress(self.kind, &v)
        {
            activity.touch();
            // It went back to work after the answer, or the answer is an error.
            self.awaiting_jobs = false;
        }

        match self.kind {
            CliKind::ClaudeCode => self.handle_claude(&v),
            CliKind::CodexCli => self.handle_codex(&v),
            CliKind::GeminiCli => self.handle_gemini(&v),
            CliKind::AntigravityCli => self.handle_antigravity(&v),
            CliKind::GrokBuild => self.handle_grok(&v),
            CliKind::Hermes => self.handle_hermes(&v),
        }
    }

    /// Buffers leading whitespace until real text arrives, preserving leading
    /// indentation while keeping `saw_text` and `saw_partial` false for
    /// whitespace-only streams.
    fn push_text_chunk(&mut self, chunk: &str, is_partial: bool) {
        if chunk.is_empty() {
            return;
        }
        if !self.saw_text {
            if chunk.trim().is_empty() {
                self.leading_ws.push_str(chunk);
                return;
            }
            let combined = if self.leading_ws.is_empty() {
                chunk.to_owned()
            } else {
                let mut s = std::mem::take(&mut self.leading_ws);
                s.push_str(chunk);
                s
            };
            self.saw_text = true;
            if is_partial {
                self.saw_partial = true;
            }
            self.pending.push_back(StreamEvent::TextDelta(combined));
        } else {
            if is_partial {
                self.saw_partial = true;
            }
            self.pending
                .push_back(StreamEvent::TextDelta(chunk.to_owned()));
        }
    }

    fn handle_claude(&mut self, v: &Value) -> Result<bool, ParseError> {
        // Already executed by the CLI. Never forward arguments or request a second execution.
        if v["type"] == "assistant"
            && let Some(parts) = v["message"]["content"].as_array()
        {
            for part in parts {
                if part["type"] == "tool_use"
                    && let Some(name) = part["name"].as_str()
                    && (1..=100).contains(&name.len())
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                {
                    self.pending
                        .push_back(StreamEvent::Reasoning(nexus_router::Reasoning {
                            text: format!("[tool:{name}]"),
                            signature: None,
                            redacted: false,
                        }));
                }
            }
        }
        match v.get("type").and_then(Value::as_str) {
            Some("stream_event") => {
                let ev = v.get("event");
                if ev.and_then(|e| e.get("type")).and_then(Value::as_str)
                    == Some("content_block_delta")
                    && ev
                        .and_then(|e| e.get("delta"))
                        .and_then(|d| d.get("type"))
                        .and_then(Value::as_str)
                        == Some("text_delta")
                    && let Some(text) = ev
                        .and_then(|e| e.get("delta"))
                        .and_then(|d| d.get("text"))
                        .and_then(Value::as_str)
                    && !text.is_empty()
                {
                    if !self.saw_text && is_rate_limit_message(text) {
                        return Err(ParseError::Failure(text.to_owned()));
                    }
                    self.push_text_chunk(text, true);
                }
                Ok(false)
            }
            Some("assistant") => {
                if let Some(u) = v
                    .get("message")
                    .and_then(|m| m.get("usage"))
                    .and_then(parse_usage)
                {
                    self.last_usage = Some(u);
                }
                if !self.saw_partial
                    && let Some(arr) = v
                        .get("message")
                        .and_then(|m| m.get("content"))
                        .and_then(Value::as_array)
                {
                    for item in arr {
                        if item.get("type").and_then(Value::as_str) == Some("text")
                            && let Some(t) = item.get("text").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            if !self.saw_text && is_rate_limit_message(t) {
                                return Err(ParseError::Failure(t.to_owned()));
                            }
                            self.leading_ws.clear();
                            self.push_text_chunk(t, false);
                        }
                    }
                }
                Ok(false)
            }
            Some("result") => {
                let is_error = v.get("is_error").and_then(Value::as_bool).unwrap_or(false)
                    || v.get("subtype").and_then(Value::as_str) == Some("error");
                if is_error {
                    let msg = extract_error_text(v)
                        .unwrap_or_else(|| "claude-code returned error result".into());
                    return Err(ParseError::Failure(msg));
                }
                if !self.saw_text
                    && let Some(res) = v.get("result").and_then(Value::as_str)
                    && !res.trim().is_empty()
                {
                    self.leading_ws.clear();
                    self.saw_text = true;
                    self.pending
                        .push_back(StreamEvent::TextDelta(res.to_owned()));
                }
                // Not the end yet: the CLI reports again when its background jobs finish.
                self.awaiting_jobs = self.background_jobs;
                if self.awaiting_jobs {
                    self.last_usage = v.get("usage").and_then(parse_usage).or(self.last_usage);
                    return Ok(false);
                }
                if self.reject_empty && !self.saw_text {
                    return Err(ParseError::Failure(
                        "claude-code returned empty response".into(),
                    ));
                }
                if let Some(u) = v.get("usage").and_then(parse_usage).or(self.last_usage) {
                    self.pending.push_back(StreamEvent::Usage(u));
                }
                let raw = v
                    .get("subtype")
                    .and_then(Value::as_str)
                    .unwrap_or("success")
                    .to_owned();
                self.pending.push_back(StreamEvent::Done {
                    reason: StopReason::EndTurn,
                    raw,
                });
                Ok(true)
            }
            Some("system")
                if v.get("subtype").and_then(Value::as_str) == Some("background_tasks_changed") =>
            {
                self.background_jobs = v
                    .get("tasks")
                    .and_then(Value::as_array)
                    .is_some_and(|jobs| !jobs.is_empty());
                Ok(false)
            }
            Some("rate_limit_event") => {
                let windows = crate::quota_probe::parse_claude_rate_limit_windows(v, unix_now());
                if let Some(acct) = self.claude_account.as_deref() {
                    crate::quota_probe::record_claude_windows(acct, windows);
                }
                Ok(false)
            }
            Some("error") => {
                let msg = extract_error_text(v).unwrap_or_else(|| "claude-code error".into());
                Err(ParseError::Failure(msg))
            }
            _ => Ok(false),
        }
    }

    fn handle_codex(&mut self, v: &Value) -> Result<bool, ParseError> {
        match v.get("type").and_then(Value::as_str) {
            Some("item.delta" | "agent_message_delta") => {
                if let Some(t) = v
                    .get("delta")
                    .and_then(Value::as_str)
                    .or_else(|| v.get("text").and_then(Value::as_str))
                    && !t.is_empty()
                {
                    self.push_text_chunk(t, true);
                }
                Ok(false)
            }
            Some("item.completed") => {
                let item = v.get("item");
                if !self.saw_partial
                    && item.and_then(|i| i.get("type")).and_then(Value::as_str)
                        == Some("agent_message")
                    && let Some(t) = item.and_then(|i| i.get("text")).and_then(Value::as_str)
                    && !t.trim().is_empty()
                {
                    // Keep complete CLI messages distinct when ChatResponse folds text deltas.
                    if self.saw_text {
                        self.pending.push_back(StreamEvent::Reasoning(nexus_router::Reasoning {
                            text: "[codex:message_boundary]".into(),
                            signature: None,
                            redacted: false,
                        }));
                    }
                    self.leading_ws.clear();
                    self.saw_text = true;
                    self.pending.push_back(StreamEvent::TextDelta(t.to_owned()));
                }
                Ok(false)
            }
            Some("turn.completed") => {
                if self.reject_empty && !self.saw_text {
                    return Err(ParseError::Failure(
                        "codex-cli returned empty response".into(),
                    ));
                }
                if let Some(u) = v.get("usage").and_then(parse_usage) {
                    self.pending.push_back(StreamEvent::Usage(u));
                }
                self.pending.push_back(StreamEvent::Done {
                    reason: StopReason::EndTurn,
                    raw: "turn.completed".into(),
                });
                Ok(true)
            }
            Some("turn.failed") => {
                let msg = extract_error_text(v)
                    .or_else(|| self.last_codex_error.take())
                    .unwrap_or_else(|| "codex-cli turn failed".into());
                Err(ParseError::Failure(msg))
            }
            Some("error") => {
                // Codex emits transient `error` events during reconnection
                // retries and may still succeed with `turn.completed`. Keep the
                // latest message in case the stream fails at EOF/turn.failed.
                if let Some(msg) = extract_error_text(v) {
                    self.last_codex_error = Some(msg);
                }
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    fn handle_gemini(&mut self, v: &Value) -> Result<bool, ParseError> {
        match v.get("type").and_then(Value::as_str) {
            Some("message") => {
                let role = v.get("role").and_then(Value::as_str).unwrap_or("assistant");
                if role != "user"
                    && let Some(t) = v.get("content").and_then(Value::as_str)
                    && !t.is_empty()
                {
                    self.push_text_chunk(t, false);
                }
                Ok(false)
            }
            Some("result") => {
                let status = v.get("status").and_then(Value::as_str).unwrap_or("success");
                if status.eq_ignore_ascii_case("error") {
                    let msg = extract_error_text(v).unwrap_or_else(|| "gemini-cli error".into());
                    return Err(ParseError::Failure(msg));
                }
                if self.reject_empty && !self.saw_text {
                    return Err(ParseError::Failure(
                        "gemini-cli returned empty response".into(),
                    ));
                }
                if let Some(u) = v
                    .get("stats")
                    .or_else(|| v.get("usage"))
                    .and_then(parse_usage)
                {
                    self.pending.push_back(StreamEvent::Usage(u));
                }
                self.pending.push_back(StreamEvent::Done {
                    reason: StopReason::EndTurn,
                    raw: status.to_owned(),
                });
                Ok(true)
            }
            Some("error") => {
                let msg = extract_error_text(v).unwrap_or_else(|| "gemini-cli error".into());
                Err(ParseError::Failure(msg))
            }
            _ => Ok(false),
        }
    }

    fn handle_antigravity(&mut self, v: &Value) -> Result<bool, ParseError> {
        match v.get("event").and_then(Value::as_str) {
            Some("init") => {
                if !self.saw_text {
                    self.pending
                        .push_back(StreamEvent::Reasoning(nexus_router::Reasoning {
                            text: "[init]".to_owned(),
                            signature: None,
                            redacted: false,
                        }));
                }
                Ok(false)
            }
            Some("step_update") => {
                let su = v.get("step_update");
                let step_type = su.and_then(|s| s.get("step_type")).and_then(Value::as_str);
                if step_type == Some("agent_response") {
                    let mut emitted_text = false;
                    if let Some(delta) =
                        su.and_then(|s| s.get("text_delta")).and_then(Value::as_str)
                        && !delta.is_empty()
                    {
                        self.push_text_chunk(delta, true);
                        emitted_text = true;
                    }
                    if let Some(u) = su.and_then(|s| s.get("usage")).and_then(parse_usage) {
                        self.last_usage = Some(u);
                    }
                    if !emitted_text && !self.saw_text {
                        self.pending
                            .push_back(StreamEvent::Reasoning(nexus_router::Reasoning {
                                text: "[agent_response]".to_owned(),
                                signature: None,
                                redacted: false,
                            }));
                    }
                } else if let Some(st) = step_type {
                    // Emit non-visible Reasoning heartbeat for tool/thinking steps so the
                    // router resets its idle timer while `agy` is actively working without
                    // committing early or blocking failover on subsequent `denied_actions`.
                    let tool = su.and_then(|s| s.get("tool_name")).and_then(Value::as_str);
                    let summary = match tool {
                        Some(t) if !t.is_empty() => format!("[{st}:{t}]"),
                        _ => format!("[{st}]"),
                    };
                    self.pending
                        .push_back(StreamEvent::Reasoning(nexus_router::Reasoning {
                            text: summary,
                            signature: None,
                            redacted: false,
                        }));
                }
                Ok(false)
            }
            Some("result") => {
                let res = v.get("result").unwrap_or(v);
                let status = res
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("SUCCESS");
                if status.eq_ignore_ascii_case("error") {
                    let msg = res
                        .get("error")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .or_else(|| extract_error_text(res))
                        .unwrap_or_else(|| "antigravity-cli error".into());
                    return Err(ParseError::Failure(msg));
                }
                if !self.saw_text
                    && let Some(text) = res.get("response").and_then(Value::as_str)
                    && !text.trim().is_empty()
                {
                    self.leading_ws.clear();
                    self.saw_text = true;
                    self.pending
                        .push_back(StreamEvent::TextDelta(text.to_owned()));
                }
                if !self.saw_text {
                    if let Some(denied) = extract_denied_actions(res) {
                        return Err(ParseError::Rejected(format!(
                            "antigravity-cli produced no output (denied_actions: {denied})"
                        )));
                    }
                    if self.reject_empty {
                        return Err(ParseError::Failure(
                            "antigravity-cli returned empty response".into(),
                        ));
                    }
                }
                if let Some(u) = res.get("usage").and_then(parse_usage).or(self.last_usage) {
                    self.pending.push_back(StreamEvent::Usage(u));
                }
                self.pending.push_back(StreamEvent::Done {
                    reason: StopReason::EndTurn,
                    raw: status.to_owned(),
                });
                Ok(true)
            }
            Some("error") => {
                let msg = extract_error_text(v).unwrap_or_else(|| "antigravity-cli error".into());
                Err(ParseError::Failure(msg))
            }
            _ => Ok(false),
        }
    }

    /// `grok --output-format streaming-json` events: `text`, `thought`,
    /// `tool_call`, per-round `usage`, a final `end` (aggregate usage), or
    /// `error`. Unknown types (`available_commands`, `auto_compact_*`, ...)
    /// are ignored.
    fn handle_grok(&mut self, v: &Value) -> Result<bool, ParseError> {
        match v.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(t) = v.get("data").and_then(Value::as_str)
                    && !t.is_empty()
                {
                    // Keep messages distinct, as for Codex: a verdict must not be glued
                    // to the sentence said before the tools ran.
                    if std::mem::take(&mut self.new_message) && self.saw_text {
                        self.pending
                            .push_back(StreamEvent::Reasoning(nexus_router::Reasoning {
                                text: "[codex:message_boundary]".into(),
                                signature: None,
                                redacted: false,
                            }));
                    }
                    // No rate-limit sniffing here: Grok streams 1-3 char chunks
                    // and reports quota failures as an `error` event instead.
                    self.push_text_chunk(t, true);
                }
                Ok(false)
            }
            Some(kind @ ("thought" | "tool_call")) => {
                self.new_message |= kind == "tool_call";
                // Heartbeat only: resets the router idle timer while Grok
                // thinks or runs a tool, without surfacing reasoning text.
                let text = match v.get("toolName").and_then(Value::as_str) {
                    Some(t) if kind == "tool_call" && !t.is_empty() => format!("[tool:{t}]"),
                    _ => format!("[{kind}]"),
                };
                self.pending
                    .push_back(StreamEvent::Reasoning(nexus_router::Reasoning {
                        text,
                        signature: None,
                        redacted: false,
                    }));
                Ok(false)
            }
            Some("usage") => {
                // Per-round usage: accumulate as a fallback for an `end` without totals.
                if let Some(u) = v.get("usage").and_then(parse_separate_usage) {
                    self.last_usage = Some(match self.last_usage.take() {
                        Some(acc) => Usage {
                            input_tokens: acc.input_tokens + u.input_tokens,
                            output_tokens: acc.output_tokens + u.output_tokens,
                            cache_read_tokens: acc.cache_read_tokens + u.cache_read_tokens,
                            cache_write_tokens: acc.cache_write_tokens + u.cache_write_tokens,
                            reasoning_tokens: acc.reasoning_tokens + u.reasoning_tokens,
                        },
                        None => u,
                    });
                }
                Ok(false)
            }
            Some("end") => {
                if self.reject_empty && !self.saw_text {
                    return Err(ParseError::Failure(
                        "grok-build returned empty response".into(),
                    ));
                }
                let raw = v
                    .get("stopReason")
                    .and_then(Value::as_str)
                    .unwrap_or("end_turn")
                    .to_owned();
                let reason = match raw.to_ascii_lowercase().replace('_', "").as_str() {
                    "endturn" => StopReason::EndTurn,
                    "maxtokens" => StopReason::MaxTokens,
                    "refusal" => StopReason::Refusal,
                    _ => StopReason::Other,
                };
                // `end.usage` is the prompt total; per-round `usage` is only a fallback.
                let usage = v
                    .get("usage")
                    .and_then(parse_separate_usage)
                    .or(self.last_usage.take());
                if let Some(u) = usage {
                    self.pending.push_back(StreamEvent::Usage(u));
                }
                self.pending.push_back(StreamEvent::Done { reason, raw });
                Ok(true)
            }
            Some("error") => {
                let msg = extract_error_text(v).unwrap_or_else(|| "grok-build error".into());
                Err(ParseError::Failure(msg))
            }
            _ => Ok(false),
        }
    }

    /// `hermes chat --format stream-json` events: `system` (init), `text`,
    /// `tool_use`, `tool_result` and one terminal `result` carrying
    /// `exit_code`, the full `text`, `tokens` and an optional `error`.
    fn handle_hermes(&mut self, v: &Value) -> Result<bool, ParseError> {
        match v.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(t) = v.get("text").and_then(Value::as_str) {
                    self.streamed.push_str(t);
                    self.push_text_chunk(t, true);
                }
                Ok(false)
            }
            Some(kind @ ("tool_use" | "tool_result")) => {
                // Heartbeat only, so the router idle timer resets during tool calls.
                let text = match v.get("name").and_then(Value::as_str) {
                    Some(n) if kind == "tool_use" && !n.is_empty() => format!("[tool:{n}]"),
                    _ => format!("[{kind}]"),
                };
                self.pending
                    .push_back(StreamEvent::Reasoning(nexus_router::Reasoning {
                        text,
                        signature: None,
                        redacted: false,
                    }));
                Ok(false)
            }
            Some("result") => {
                let exit_code = v.get("exit_code").and_then(Value::as_i64).unwrap_or(-1);
                if let Some(err) = v
                    .get("error")
                    .and_then(Value::as_str)
                    .filter(|e| !e.trim().is_empty())
                {
                    return Err(ParseError::Failure(err.to_owned()));
                }
                if exit_code != 0 {
                    return Err(ParseError::Failure(format!(
                        "hermes result exit_code {exit_code}"
                    )));
                }
                // `text` events can stop early (`replay_gap`); the result carries
                // the whole reply, so use it when nothing was streamed.
                if let Some(full) = v.get("text").and_then(Value::as_str) {
                    if !self.saw_text {
                        self.push_text_chunk(full, false);
                    } else if v.get("replay_gap").and_then(Value::as_bool) == Some(true) {
                        // Emit only the part the stream missed; if the streamed
                        // prefix doesn't match, the reply can't be stitched safely.
                        match full.strip_prefix(self.streamed.as_str()) {
                            Some(rest) => self.push_text_chunk(rest, true),
                            None => {
                                return Err(ParseError::Failure(
                                    "hermes replay_gap: streamed text diverges from result".into(),
                                ));
                            }
                        }
                    }
                }
                if self.reject_empty && !self.saw_text {
                    return Err(ParseError::Failure("hermes returned empty response".into()));
                }
                if let Some(t) = v.get("tokens") {
                    let n = |k: &str| t.get(k).and_then(Value::as_u64).unwrap_or(0);
                    let usage = Usage {
                        input_tokens: n("input"),
                        output_tokens: n("output"),
                        cache_read_tokens: n("cache_read"),
                        cache_write_tokens: n("cache_write"),
                        reasoning_tokens: 0,
                    };
                    if usage.input_tokens
                        + usage.output_tokens
                        + usage.cache_read_tokens
                        + usage.cache_write_tokens
                        > 0
                    {
                        self.pending.push_back(StreamEvent::Usage(usage));
                    }
                }
                self.pending.push_back(StreamEvent::Done {
                    reason: StopReason::EndTurn,
                    raw: "result".into(),
                });
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    async fn next(&mut self) -> Option<Result<StreamEvent, ProviderError>> {
        loop {
            if let Some(ev) = self.pending.pop_front() {
                return Some(Ok(ev));
            }
            if self.finished {
                return None;
            }
            let read = if self.awaiting_jobs && self.activity.is_none() {
                let Ok(read) = tokio::time::timeout(BACKGROUND_WAIT, self.lines.next_line()).await
                else {
                    self.finished = true;
                    let _ = self.finish_and_stderr().await;
                    return Some(Err(ProviderError::transient(
                        "background job still running long after the turn ended",
                        None,
                    )));
                };
                read
            } else {
                self.lines.next_line().await
            };
            match read {
                Ok(Some(line)) => match self.parse_line(&line) {
                    Ok(done) => {
                        if done {
                            self.finished = true;
                            let (code, stderr) = self.finish_and_stderr().await;
                            if code != Some(0) {
                                // Drop queued terminal Done if process exited non-zero.
                                self.pending
                                    .retain(|e| !matches!(e, StreamEvent::Done { .. }));
                                return Some(Err(classify_cli_failure(
                                    code,
                                    &stderr,
                                    self.last_codex_error.as_deref(),
                                )));
                            }
                        }
                    }
                    Err(ParseError::Failure(err_msg)) => {
                        self.finished = true;
                        let (code, stderr) = self.finish_and_stderr().await;
                        return Some(Err(classify_cli_failure(code, &stderr, Some(&err_msg))));
                    }
                    Err(ParseError::Rejected(err_msg)) => {
                        self.finished = true;
                        let _ = self.finish_and_stderr().await;
                        return Some(Err(ProviderError::Rejected {
                            status: None,
                            detail: nexus_router::sanitize(&err_msg, None),
                        }));
                    }
                },
                Ok(None) => {
                    self.finished = true;
                    let (code, stderr) = self.finish_and_stderr().await;
                    if code == Some(0) && self.saw_text {
                        if let Some(u) = self.last_usage.take() {
                            self.pending.push_back(StreamEvent::Usage(u));
                        }
                        self.pending.push_back(StreamEvent::Done {
                            reason: StopReason::EndTurn,
                            raw: "eof".into(),
                        });
                        continue;
                    }
                    let tail = self.last_codex_error.take().or_else(|| {
                        if self.non_json_tail.is_empty() {
                            None
                        } else {
                            Some(self.non_json_tail.make_contiguous().join(" "))
                        }
                    });
                    return Some(Err(classify_cli_failure(code, &stderr, tail.as_deref())));
                }
                Err(e) => {
                    self.finished = true;
                    let _ = self.finish_and_stderr().await;
                    return Some(Err(ProviderError::transient(
                        format!("reading cli stdout failed: {e}"),
                        None,
                    )));
                }
            }
        }
    }
}

impl EventStream for CliEventStream {
    fn next_event(&mut self) -> BoxFuture<'_, Option<Result<StreamEvent, ProviderError>>> {
        Box::pin(self.next())
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn parse_usage(v: &Value) -> Option<Usage> {
    // Claude reports uncached input separately. OpenAI includes cached input.
    parse_cli_usage(v, v.get("cache_read_input_tokens").is_some()
        || v.get("cache_creation_input_tokens").is_some())
}

fn parse_separate_usage(v: &Value) -> Option<Usage> {
    parse_cli_usage(v, true)
}

fn parse_cli_usage(v: &Value, separate: bool) -> Option<Usage> {
    let input = v
        .get("input_tokens")
        .or_else(|| v.get("prompt_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let output = v
        .get("output_tokens")
        .or_else(|| v.get("completion_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_read = v
        .get("cache_read_input_tokens")
        .or_else(|| v.get("cache_read_tokens"))
        .or_else(|| v.get("cached_input_tokens"))
        .or_else(|| v.get("cached"))
        .or_else(|| v.pointer("/prompt_tokens_details/cached_tokens"))
        .or_else(|| v.pointer("/input_tokens_details/cached_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_write = v
        .get("cache_creation_input_tokens")
        .or_else(|| v.get("cache_write_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let reasoning = v
        .get("thinking_tokens")
        .or_else(|| v.get("reasoning_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if input == 0 && output == 0 && cache_read == 0 && cache_write == 0 && reasoning == 0 {
        return None;
    }
    let cached = cache_read.saturating_add(cache_write);
    Some(Usage {
        input_tokens: if separate { input.saturating_add(cached) } else { input.max(cached) },
        output_tokens: output,
        cache_read_tokens: cache_read,
        cache_write_tokens: cache_write,
        reasoning_tokens: reasoning,
    })
}

fn extract_denied_actions(res: &Value) -> Option<String> {
    let arr = res.get("denied_actions").and_then(Value::as_array)?;
    if arr.is_empty() {
        return None;
    }
    let names: Vec<&str> = arr
        .iter()
        .filter_map(|item| {
            item.get("action")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    item.get("display_name")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
                .or_else(|| item.as_str().map(str::trim).filter(|s| !s.is_empty()))
        })
        .collect();
    if names.is_empty() {
        Some("unknown".to_owned())
    } else {
        Some(names.join(", "))
    }
}

fn extract_error_text(v: &Value) -> Option<String> {
    v.get("error")
        .and_then(|e| {
            e.get("message")
                .and_then(Value::as_str)
                .or_else(|| e.as_str())
        })
        .map(str::to_owned)
        .or_else(|| {
            v.get("errors").and_then(Value::as_array).and_then(|arr| {
                let joined: Vec<&str> = arr
                    .iter()
                    .filter_map(|item| {
                        item.as_str()
                            .or_else(|| item.get("message").and_then(Value::as_str))
                    })
                    .filter(|s| !s.is_empty())
                    .collect();
                (!joined.is_empty()).then(|| joined.join("; "))
            })
        })
        .or_else(|| v.get("message").and_then(Value::as_str).map(str::to_owned))
        .or_else(|| v.get("result").and_then(Value::as_str).map(str::to_owned))
}

// The fake CLIs below are `#!/bin/sh` scripts.
#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn cache_usage_includes_separate_input_once() {
        let separate = serde_json::json!({"input_tokens":10,"cache_read_input_tokens":80,"cache_creation_input_tokens":10});
        let inclusive = serde_json::json!({"input_tokens":100,"cached_input_tokens":80});
        let nested = serde_json::json!({"prompt_tokens":100,"prompt_tokens_details":{"cached_tokens":80}});
        for value in [separate, inclusive, nested] {
            let usage = super::parse_usage(&value).unwrap();
            assert_eq!((usage.input_tokens, usage.cache_read_tokens), (100, 80));
        }
    }

    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::sync::atomic::{AtomicI64, Ordering};

    use super::*;
    use nexus_ledger::{Ledger, NewTask};
    use nexus_protocol::{CircuitState, Config, EventType, Sensitivity, TaskStatus};
    use nexus_router::{RouteQuery, Router};

    fn slot_from_toml(driver: &str) -> SlotSpec {
        toml::from_str(&format!(
            "kind = \"cli_sub\"\ndriver = \"{driver}\"\nmodel_family = \"x\"\nmodel = \"default\"\nbinary = \"/bin/true\"\n"
        ))
        .unwrap()
    }

    #[test]
    fn audit_reads_are_scoped_and_do_not_inherit_extra_tools() {
        let mut slot = slot_from_toml("claude-code");
        slot.extra_args = vec!["--dangerously-skip-permissions".into()];
        let req = ChatRequest {
            audit_root: Some("fixture".into()),
            ..Default::default()
        };
        let inv = build_invocation(CliKind::ClaudeCode, "test", &slot, &req);
        assert_eq!(inv.cwd, req.audit_root);
        assert!(inv.args.iter().any(|a| a == "--restricted"));
        assert!(
            inv.args
                .windows(2)
                .any(|a| a == ["--tools", "Read,Glob,Grep"])
        );
        assert!(!inv.args.contains(&slot.extra_args[0]));
        for tool in ["Read", "Grep", "Glob"] {
            assert!(
                inv.args
                    .iter()
                    .any(|arg| arg.contains(&format!("{tool}(./runtime/**)")))
            );
        }
    }

    #[test]
    fn every_reviewer_can_run_commands_in_a_throwaway_copy() {
        let args = |kind: CliKind, driver: &str, review_copy: bool| {
            let req = ChatRequest {
                audit_root: Some("fixture".into()),
                review_copy,
                ..Default::default()
            };
            build_invocation(kind, "s", &slot_from_toml(driver), &req)
                .args
                .join(" ")
        };
        let claude = args(CliKind::ClaudeCode, "claude-code", true);
        assert!(claude.contains("--tools Read,Glob,Grep,Bash"));
        assert!(claude.contains(r#""allowUnsandboxedCommands":false"#));
        assert!(!args(CliKind::ClaudeCode, "claude-code", false).contains("Bash"));
        assert!(args(CliKind::CodexCli, "codex-cli", true).contains("--sandbox workspace-write"));
        assert!(args(CliKind::CodexCli, "codex-cli", false).contains("--sandbox read-only"));
        let grok = args(CliKind::GrokBuild, "grok-build", true);
        assert!(grok.contains("--sandbox read-only") && !grok.contains("--deny Bash "));
        assert!(!grok.contains("--deny Edit"));
        let agy = args(CliKind::AntigravityCli, "antigravity-cli", true);
        assert!(agy.contains("--sandbox") && agy.contains("command(git push)"));
        for args in [&claude, &grok, &agy] {
            assert!(!args.contains("dangerously") && !args.contains("--always-approve"));
        }
    }

    #[test]
    fn writes_need_a_named_throwaway_copy() {
        let args = |kind: CliKind, driver: &str, root: bool, review_copy: bool| {
            let req = ChatRequest {
                audit_root: root.then(|| "fixture".into()),
                review_copy,
                ..Default::default()
            };
            build_invocation(kind, "s", &slot_from_toml(driver), &req)
                .args
                .join(" ")
        };
        for (root, copy) in [(true, false), (false, false), (false, true)] {
            let grok = args(CliKind::GrokBuild, "grok-build", root, copy);
            for tool in ["Edit", "Write", "Bash", "MCPTool"] {
                assert!(grok.contains(&format!("--deny {tool}")), "{tool}");
            }
            assert!(
                args(CliKind::CodexCli, "codex-cli", root, copy).contains("--sandbox read-only")
            );
            assert!(!args(CliKind::ClaudeCode, "claude-code", root, copy).contains("Bash"));
        }
    }

    #[test]
    fn claude_chat_drops_profile_mcp_servers_once() {
        let req = ChatRequest {
            messages: vec![Message::user("oi")],
            ..ChatRequest::default()
        };
        let count = |inv: &Invocation| {
            inv.args
                .iter()
                .filter(|a| *a == "--strict-mcp-config")
                .count()
        };
        let plain = slot_from_toml("claude-code");
        assert_eq!(
            count(&build_invocation(CliKind::ClaudeCode, "c", &plain, &req)),
            1
        );

        let mut chosen = slot_from_toml("claude-code");
        chosen.extra_args = vec!["--strict-mcp-config".into()];
        assert_eq!(
            count(&build_invocation(CliKind::ClaudeCode, "c", &chosen, &req)),
            1
        );
    }

    #[test]
    fn claude_resumes_loop_session_with_only_the_delta() {
        let config = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let slot: SlotSpec = toml::from_str(&format!(
            "kind = \"cli_sub\"\ndriver = \"claude-code\"\nmodel_family = \"claude\"\nmodel = \"default\"\nbinary = \"/bin/true\"\nenv = {{ CLAUDE_CONFIG_DIR = \"{}\" }}\n",
            config.path().display()
        ))
        .unwrap();
        let assistant = |t: &str| Message {
            role: Role::Assistant,
            parts: vec![Part::Text(t.into())],
        };
        let mut req = ChatRequest {
            messages: vec![
                Message::user("pedido longo"),
                assistant("passo 1"),
                Message::user("resultado novo"),
            ],
            cli_session: Some(nexus_router::CliSession {
                start_key: "k2".into(),
                resume: Some(nexus_router::CliSessionResume {
                    slot_id: "claude-a".into(),
                    session_id: "11111111-2222-4333-8444-555555555555".into(),
                    messages: 1,
                }),
                cwd: Some(work.path().to_string_lossy().into_owned()),
            }),
            ..ChatRequest::default()
        };
        let flag = |inv: &Invocation, f: &str| {
            inv.args
                .iter()
                .position(|a| a == f)
                .map(|i| inv.args[i + 1].clone())
        };

        // Session file missing: recreate it under the same id, full history.
        let inv = build_invocation(CliKind::ClaudeCode, "claude-a", &slot, &req);
        assert_eq!(
            flag(&inv, "--session-id").as_deref(),
            Some("11111111-2222-4333-8444-555555555555")
        );
        assert!(
            !inv.args
                .iter()
                .any(|a| a == "--resume" || a == "--no-session-persistence")
        );
        assert!(inv.stdin.contains("pedido longo") && inv.stdin.contains("resultado novo"));
        assert_eq!(inv.cwd.as_deref(), Some(work.path()));

        // Session file present: resume and send only the new user message.
        let store = claude_sessions_dir(&slot, Some(work.path())).unwrap();
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(
            store.join("11111111-2222-4333-8444-555555555555.jsonl"),
            "{}",
        )
        .unwrap();
        let inv = build_invocation(CliKind::ClaudeCode, "claude-a", &slot, &req);
        assert_eq!(
            flag(&inv, "--resume").as_deref(),
            Some("11111111-2222-4333-8444-555555555555")
        );
        assert_eq!(inv.stdin, "resultado novo");

        // Another slot never resumes someone else's session.
        let inv = build_invocation(CliKind::ClaudeCode, "claude-b", &slot, &req);
        assert_eq!(
            flag(&inv, "--session-id"),
            Some(nexus_router::cli_session_uuid("k2", "claude-b"))
        );

        // No hint: nothing persisted, daemon cwd.
        req.cli_session = None;
        let inv = build_invocation(CliKind::ClaudeCode, "claude-a", &slot, &req);
        assert!(inv.args.iter().any(|a| a == "--no-session-persistence"));
        assert!(inv.cwd.is_none() && flag(&inv, "--session-id").is_none());
    }

    #[test]
    fn claude_gets_system_prompt_file_only_with_boundary() {
        let slot = slot_from_toml("claude-code");
        let sys = format!(
            "persona\n{}\n## Durable Memory\nfact",
            nexus_router::SYSTEM_DYNAMIC_BOUNDARY
        );
        let req = ChatRequest {
            system: Some(sys.clone()),
            messages: vec![Message::user("oi")],
            ..ChatRequest::default()
        };
        let Invocation {
            args,
            stdin,
            system_file: file,
            ..
        } = build_invocation(CliKind::ClaudeCode, "s", &slot, &req);
        let file = file.expect("boundary => system prompt file");
        let pos = args
            .iter()
            .position(|a| a == "--system-prompt-file")
            .unwrap();
        assert_eq!(args[pos + 1], file.path().to_string_lossy());
        assert_eq!(std::fs::read_to_string(file.path()).unwrap(), sys);
        assert_eq!(
            std::fs::metadata(file.path()).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(!stdin.contains("<system>") && !stdin.contains("persona"));
        assert!(stdin.contains("oi"));

        // No boundary: unchanged stdin path, no file.
        let plain = ChatRequest {
            system: Some("persona".into()),
            ..req.clone()
        };
        let Invocation {
            args,
            stdin,
            system_file: file,
            ..
        } = build_invocation(CliKind::ClaudeCode, "s", &slot, &plain);
        assert!(file.is_none() && !args.iter().any(|a| a == "--system-prompt-file"));
        assert!(stdin.starts_with("<system>\npersona\n</system>"));

        // Other CLIs never see the marker.
        let Invocation {
            stdin,
            system_file: file,
            ..
        } = build_invocation(CliKind::GrokBuild, "g", &slot_from_toml("grok-build"), &req);
        assert!(file.is_none());
        assert!(!stdin.contains(nexus_router::SYSTEM_DYNAMIC_BOUNDARY));
        assert!(stdin.starts_with("<system>\npersona\n\n## Durable Memory\nfact\n</system>"));
    }
    use nexus_security::MemoryStore;

    #[test]
    fn windows_prompt_moves_grok_stdin_to_a_file_and_caps_argv() {
        let mut args: Vec<String> = grok_common_args().collect();
        let mut stdin = "line one\nline two".to_owned();
        let file = windows_prompt(&mut args, &mut stdin).unwrap().unwrap();
        assert!(stdin.is_empty());
        assert_eq!(args[1], file.path().to_string_lossy());
        assert_eq!(
            std::fs::read_to_string(file.path()).unwrap(),
            "line one\nline two"
        );

        let mut args = vec!["exec".to_owned(), "-".to_owned()];
        let mut stdin = "hi".to_owned();
        assert!(windows_prompt(&mut args, &mut stdin).unwrap().is_none());
        assert_eq!(stdin, "hi");

        let mut args = vec![format!("-p={}", "x".repeat(40_000))];
        assert!(windows_prompt(&mut args, &mut String::new()).is_err());
    }

    fn write_script(dir: &Path, name: &str, body: &str) -> String {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        path.to_string_lossy().into_owned()
    }

    async fn router_with_config(
        dir: &Path,
        accounts_toml: &str,
        routing_toml: &str,
    ) -> (Ledger, Router) {
        let cfg_dir = dir.join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join("accounts.toml"), accounts_toml).unwrap();
        std::fs::write(cfg_dir.join("routing.toml"), routing_toml).unwrap();
        let config = Config::load(&cfg_dir).unwrap();
        let ledger = Ledger::open(dir.join("ledger.db")).await.unwrap();
        let mut router = Router::new(config, ledger.clone(), Arc::new(MemoryStore::default()))
            .await
            .unwrap();
        register_cli_drivers(&mut router);
        (ledger, router)
    }

    #[tokio::test]
    async fn cli_quota_failover_switches_subscriptions_and_preserves_env() {
        let dir = tempfile::tempdir().unwrap();
        let claude_429 = write_script(
            dir.path(),
            "fake-claude",
            r#"cat >/dev/null
echo "Error: You have hit your 5-hour usage limit. Try again in 10 minutes." >&2
exit 1"#,
        );
        let codex_ok = write_script(
            dir.path(),
            "fake-codex",
            r#"PROMPT=$(cat)
printf '{"type":"item.completed","item":{"type":"agent_message","text":"codex-ok home=%s prompt=%s"}}\n' "$CODEX_HOME" "$PROMPT"
printf '{"type":"turn.completed","usage":{"input_tokens":12,"output_tokens":7}}\n'"#,
        );
        let profile = dir.path().join("codex-acct-2");
        let accounts = format!(
            r#"
[slots.claude-sub]
kind = "cli_sub"
driver = "claude-code"
model_family = "claude"
model = "default"
binary = "{claude_429}"

[slots.codex-sub]
kind = "cli_sub"
driver = "codex-cli"
model_family = "openai"
model = "default"
binary = "{codex_ok}"
profile_dir = "{}"
"#,
            profile.display()
        );
        let routing = r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0

[roles.coder]
strategy = "subscription_first"
chain = ["claude-sub", "codex-sub"]
"#;
        let (ledger, mut router) = router_with_config(dir.path(), &accounts, routing).await;
        router.set_clock(|| 1_700_000_000);
        ledger
            .insert_task(&NewTask {
                task_id: "tsk_1",
                root_task_id: "tsk_1",
                parent_task_id: None,
                role: "coder",
                objective: "ping",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();

        let req = ChatRequest {
            messages: vec![Message::user("hello")],
            ..ChatRequest::default()
        };
        let mut streamed = String::new();
        let resp = router
            .call("tsk_1", &RouteQuery::role("coder"), &req, &mut |ev| {
                if let StreamEvent::TextDelta(t) = ev {
                    streamed.push_str(t);
                }
            })
            .await
            .unwrap();

        assert_eq!(resp.slot_id, "codex-sub");
        assert!(streamed.contains(&format!("home={}", profile.display())));
        assert!(streamed.contains("prompt=hello"));
        assert_eq!(resp.response.usage.unwrap().input_tokens, 12);

        let claude_health = ledger.slot_health("claude-sub").await.unwrap().unwrap();
        assert_eq!(claude_health.circuit_state, CircuitState::Cooldown);
        assert_eq!(claude_health.cooldown_until, Some(1_700_000_000 + 600));

        let events = ledger.events_for_task("tsk_1").await.unwrap();
        assert!(events.iter().any(|e| e.event_type == EventType::SlotSwitch));
        assert!(events.iter().any(|e| e.event_type == EventType::ModelCall));
    }

    #[tokio::test]
    async fn round_robin_rotates_between_gemini_and_claude_subscriptions() {
        let dir = tempfile::tempdir().unwrap();
        let gemini_ok = write_script(
            dir.path(),
            "fake-gemini",
            r#"cat >/dev/null
printf '{"type":"message","role":"assistant","content":"from-gemini","delta":true}\n'
printf '{"type":"result","status":"success","stats":{"input_tokens":5,"output_tokens":3}}\n'"#,
        );
        let claude_ok = write_script(
            dir.path(),
            "fake-claude-ok",
            r#"cat >/dev/null
printf '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"from-claude"}}}\n'
printf '{"type":"result","subtype":"success","is_error":false,"usage":{"input_tokens":6,"output_tokens":4}}\n'"#,
        );
        let accounts = format!(
            r#"
[slots.gemini-sub]
kind = "cli_sub"
driver = "gemini-cli"
model_family = "gemini"
model = "default"
binary = "{gemini_ok}"

[slots.claude-sub]
kind = "cli_sub"
driver = "claude-code"
model_family = "claude"
model = "default"
binary = "{claude_ok}"
"#
        );
        let routing = r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0

[roles.small_task]
strategy = "round_robin"
chain = ["gemini-sub", "claude-sub"]
"#;
        let (ledger, mut router) = router_with_config(dir.path(), &accounts, routing).await;
        let tick = Arc::new(AtomicI64::new(1_700_000_100));
        let tick_c = Arc::clone(&tick);
        router.set_clock(move || tick_c.fetch_add(1, Ordering::SeqCst));

        ledger
            .insert_task(&NewTask {
                task_id: "tsk_rr",
                root_task_id: "tsk_rr",
                parent_task_id: None,
                role: "small_task",
                objective: "rr",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();

        let req = ChatRequest {
            messages: vec![Message::user("hi")],
            ..ChatRequest::default()
        };
        let r1 = router
            .call("tsk_rr", &RouteQuery::role("small_task"), &req, &mut |_| {})
            .await
            .unwrap();
        let r2 = router
            .call("tsk_rr", &RouteQuery::role("small_task"), &req, &mut |_| {})
            .await
            .unwrap();
        let r3 = router
            .call("tsk_rr", &RouteQuery::role("small_task"), &req, &mut |_| {})
            .await
            .unwrap();

        assert_eq!(r1.slot_id, "gemini-sub");
        assert_eq!(r1.response.text(), "from-gemini");
        assert_eq!(r2.slot_id, "claude-sub");
        assert_eq!(r2.response.text(), "from-claude");
        assert_eq!(r3.slot_id, "gemini-sub");
    }

    #[tokio::test]
    async fn codex_survives_reconnect_error_and_strips_api_keys() {
        let dir = tempfile::tempdir().unwrap();
        let codex_reconn = write_script(
            dir.path(),
            "fake-codex-reconn",
            r#"cat >/dev/null
printf '{"type":"error","message":"Reconnecting... 1/5"}\n'
printf '{"type":"item.completed","item":{"type":"agent_message","text":"recovered api=%s"}}\n' "${OPENAI_API_KEY:-none}"
printf '{"type":"turn.completed","usage":{"input_tokens":4,"output_tokens":2}}\n'"#,
        );
        let accounts = format!(
            r#"
[slots.codex-sub]
kind = "cli_sub"
driver = "codex-cli"
model_family = "openai"
model = "default"
binary = "{codex_reconn}"
"#
        );
        let routing = r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0

[roles.reviewer]
strategy = "subscription_first"
chain = ["codex-sub"]
"#;
        let (ledger, router) = router_with_config(dir.path(), &accounts, routing).await;
        ledger
            .insert_task(&NewTask {
                task_id: "tsk_rec",
                root_task_id: "tsk_rec",
                parent_task_id: None,
                role: "reviewer",
                objective: "rec",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        let req = ChatRequest {
            messages: vec![Message::user("hi")],
            ..ChatRequest::default()
        };
        let resp = router
            .call("tsk_rec", &RouteQuery::role("reviewer"), &req, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(resp.response.text(), "recovered api=none");
    }

    #[tokio::test]
    async fn claude_quota_banner_fails_before_first_event_and_falls_back_to_antigravity() {
        let dir = tempfile::tempdir().unwrap();
        let claude_quota = write_script(
            dir.path(),
            "fake-claude-weekly",
            r#"cat >/dev/null
printf '{"type":"assistant","message":{"content":[{"type":"text","text":"You'\''ve hit your weekly limit · resets 8pm (Europe/London)"}]}}\n'
printf '{"type":"result","is_error":true,"result":"You'\''ve hit your weekly limit"}\n'
exit 1"#,
        );
        let agy_ok = write_script(
            dir.path(),
            "fake-agy-ok",
            r#"printf '{"event":"init","conversation_id":"c1"}\n'
printf '{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"Ola "}}\n'
printf '{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"Antigravity!"}}\n'
printf '{"event":"result","result":{"status":"SUCCESS","response":"Ola Antigravity!","usage":{"input_tokens":10,"output_tokens":3}}}\n'"#,
        );
        let accounts = format!(
            r#"
[slots.claude-sub]
kind = "cli_sub"
driver = "claude-code"
model_family = "claude"
model = "default"
binary = "{claude_quota}"

[slots.agy-sub]
kind = "cli_sub"
driver = "antigravity-cli"
model_family = "gemini"
model = "gemini-3.8-flash-medium"
binary = "{agy_ok}"
"#
        );
        let routing = r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0

[roles.chat]
strategy = "subscription_first"
chain = ["claude-sub", "agy-sub"]
"#;
        let (ledger, router) = router_with_config(dir.path(), &accounts, routing).await;
        ledger
            .insert_task(&NewTask {
                task_id: "tsk_agy_fb",
                root_task_id: "tsk_agy_fb",
                parent_task_id: None,
                role: "chat",
                objective: "agy fallback",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        let req = ChatRequest {
            messages: vec![Message::user("oi")],
            ..ChatRequest::default()
        };
        let mut streamed = String::new();
        let resp = router
            .call("tsk_agy_fb", &RouteQuery::role("chat"), &req, &mut |ev| {
                if let StreamEvent::TextDelta(t) = ev {
                    streamed.push_str(t);
                }
            })
            .await
            .unwrap();
        assert_eq!(resp.slot_id, "agy-sub");
        assert_eq!(streamed, "Ola Antigravity!");
        assert_eq!(resp.response.usage.unwrap().output_tokens, 3);
    }

    #[tokio::test]
    async fn antigravity_denied_actions_empty_result_fails_over_without_cooldown() {
        let dir = tempfile::tempdir().unwrap();
        let agy_denied = write_script(
            dir.path(),
            "fake-agy-denied",
            r#"printf '{"event":"init","conversation_id":"c2"}\n'
printf 'jetski: no output produced — a tool required the "command" permission\n' >&2
printf '{"event":"result","result":{"status":"SUCCESS","response":"","usage":{"input_tokens":100,"output_tokens":10},"denied_actions":[{"action":"command","display_name":"Bash"}]}}\n'"#,
        );
        let codex_ok = write_script(
            dir.path(),
            "fake-codex-fb",
            r#"cat >/dev/null
printf '{"type":"item.completed","item":{"type":"agent_message","text":"codex-fallback-ok"}}\n'
printf '{"type":"turn.completed","usage":{"input_tokens":8,"output_tokens":4}}\n'"#,
        );
        let accounts = format!(
            r#"
[slots.agy-sub]
kind = "cli_sub"
driver = "antigravity-cli"
model_family = "gemini"
model = "gemini-4-neon-high"
binary = "{agy_denied}"

[slots.codex-sub]
kind = "cli_sub"
driver = "codex-cli"
model_family = "openai"
model = "gpt-6.2-sol"
binary = "{codex_ok}"
"#
        );
        let routing = r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0

[roles.chat]
strategy = "subscription_first"
chain = ["agy-sub", "codex-sub"]
"#;
        let (ledger, router) = router_with_config(dir.path(), &accounts, routing).await;
        ledger
            .insert_task(&NewTask {
                task_id: "tsk_agy_denied",
                root_task_id: "tsk_agy_denied",
                parent_task_id: None,
                role: "chat",
                objective: "denied action fallback",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        let req = ChatRequest {
            messages: vec![Message::user("status dos anuncios?")],
            ..ChatRequest::default()
        };
        let resp = router
            .call(
                "tsk_agy_denied",
                &RouteQuery::role("chat"),
                &req,
                &mut |_| {},
            )
            .await
            .unwrap();
        assert_eq!(resp.slot_id, "codex-sub");
        assert_eq!(resp.response.text(), "codex-fallback-ok");

        // Headless permission denial is per-request (Rejected): slot stays healthy.
        let agy_health = ledger.slot_health("agy-sub").await.unwrap().unwrap();
        assert_eq!(agy_health.circuit_state, CircuitState::Closed);
        assert_eq!(agy_health.cooldown_until, None);

        let events = ledger.events_for_task("tsk_agy_denied").await.unwrap();
        assert!(events.iter().any(|e| e.event_type == EventType::SlotSwitch));
    }

    #[tokio::test]
    async fn antigravity_empty_result_without_denied_actions_fails_over() {
        let dir = tempfile::tempdir().unwrap();
        let agy_empty = write_script(
            dir.path(),
            "fake-agy-empty",
            r#"printf '{"event":"init","conversation_id":"c3"}\n'
printf '{"event":"result","result":{"status":"SUCCESS","response":"   "}}\n'"#,
        );
        let codex_ok = write_script(
            dir.path(),
            "fake-codex-fb2",
            r#"cat >/dev/null
printf '{"type":"item.completed","item":{"type":"agent_message","text":"recovered-from-empty"}}\n'
printf '{"type":"turn.completed","usage":{"input_tokens":5,"output_tokens":3}}\n'"#,
        );
        let accounts = format!(
            r#"
[slots.agy-sub]
kind = "cli_sub"
driver = "antigravity-cli"
model_family = "gemini"
model = "gemini-4-neon-high"
binary = "{agy_empty}"

[slots.codex-sub]
kind = "cli_sub"
driver = "codex-cli"
model_family = "openai"
model = "gpt-6.2-sol"
binary = "{codex_ok}"
"#
        );
        let routing = r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0

[roles.chat]
strategy = "subscription_first"
chain = ["agy-sub", "codex-sub"]
"#;
        let (ledger, router) = router_with_config(dir.path(), &accounts, routing).await;
        ledger
            .insert_task(&NewTask {
                task_id: "tsk_agy_empty",
                root_task_id: "tsk_agy_empty",
                parent_task_id: None,
                role: "chat",
                objective: "empty output fallback",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        let req = ChatRequest {
            messages: vec![Message::user("oi")],
            ..ChatRequest::default()
        };
        let resp = router
            .call(
                "tsk_agy_empty",
                &RouteQuery::role("chat"),
                &req,
                &mut |_| {},
            )
            .await
            .unwrap();
        assert_eq!(resp.slot_id, "codex-sub");
        assert_eq!(resp.response.text(), "recovered-from-empty");
    }

    #[tokio::test]
    async fn leading_whitespace_preserved_codex_ws_fallback_and_blank_action_denied() {
        let dir = tempfile::tempdir().unwrap();
        // 1. Blank `action: ""` with `display_name: "Bash"` still classifies as Rejected.
        let agy_blank_action = write_script(
            dir.path(),
            "fake-agy-blank-action",
            r#"printf '{"event":"result","result":{"status":"SUCCESS","response":"","denied_actions":[{"action":"","display_name":"Bash"}]}}\n'"#,
        );
        // 2. Codex emits a whitespace-only delta before `item.completed`; full message must survive.
        let codex_ws_then_done = write_script(
            dir.path(),
            "fake-codex-ws",
            r#"cat >/dev/null
printf '{"type":"item.delta","delta":"   "}\n'
printf '{"type":"item.completed","item":{"type":"agent_message","text":"  indented: true"}}\n'
printf '{"type":"turn.completed","usage":{"input_tokens":4,"output_tokens":3}}\n'"#,
        );
        // 3. Antigravity emits leading indentation in a separate delta before text.
        let agy_indented = write_script(
            dir.path(),
            "fake-agy-indented",
            r#"printf '{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"  "}}\n'
printf '{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"key: val"}}\n'
printf '{"event":"result","result":{"status":"SUCCESS","response":"  key: val"}}\n'"#,
        );
        let accounts = format!(
            r#"
[slots.agy-denied]
kind = "cli_sub"
driver = "antigravity-cli"
model_family = "gemini"
model = "gemini-4-neon-high"
binary = "{agy_blank_action}"

[slots.codex-ws]
kind = "cli_sub"
driver = "codex-cli"
model_family = "openai"
model = "gpt-6.2-sol"
binary = "{codex_ws_then_done}"

[slots.agy-indent]
kind = "cli_sub"
driver = "antigravity-cli"
model_family = "gemini"
model = "gemini-4-neon-high"
binary = "{agy_indented}"
"#
        );
        let routing = r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0

[roles.chat]
strategy = "subscription_first"
chain = ["agy-denied", "codex-ws"]

[roles.triage]
strategy = "subscription_first"
chain = ["agy-indent"]
"#;
        let (ledger, router) = router_with_config(dir.path(), &accounts, routing).await;
        for tid in ["tsk_ws1", "tsk_ws2"] {
            ledger
                .insert_task(&NewTask {
                    task_id: tid,
                    root_task_id: tid,
                    parent_task_id: None,
                    role: "chat",
                    objective: tid,
                    status: TaskStatus::Running,
                    sensitivity: Sensitivity::Standard,
                })
                .await
                .unwrap();
        }
        let req = ChatRequest {
            messages: vec![Message::user("test")],
            ..ChatRequest::default()
        };

        let r1 = router
            .call("tsk_ws1", &RouteQuery::role("chat"), &req, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(r1.slot_id, "codex-ws");
        assert_eq!(r1.response.text(), "  indented: true");
        let denied_health = ledger.slot_health("agy-denied").await.unwrap().unwrap();
        assert_eq!(denied_health.circuit_state, CircuitState::Closed);

        let r2 = router
            .call("tsk_ws2", &RouteQuery::role("triage"), &req, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(r2.slot_id, "agy-indent");
        assert_eq!(r2.response.text(), "  key: val");
    }

    #[tokio::test]
    async fn antigravity_tool_step_updates_prevent_premature_first_event_timeout() {
        let dir = tempfile::tempdir().unwrap();
        // Emits tool `step_update` heartbeats across ~600ms (> 400ms first_event_timeout)
        // before producing the final `agent_response`. Must succeed on first slot.
        let agy_tools = write_script(
            dir.path(),
            "fake-agy-tools",
            r#"printf '{"event":"init","conversation_id":"c-tools"}\n'
sleep 0.2
printf '{"event":"step_update","step_update":{"step_type":"tool","tool_name":"run_command"}}\n'
sleep 0.2
printf '{"event":"step_update","step_update":{"step_type":"tool","tool_name":"read_file"}}\n'
sleep 0.2
printf '{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"Botão corrigido."}}\n'
printf '{"event":"result","result":{"status":"SUCCESS","response":"Botão corrigido.","usage":{"input_tokens":50,"output_tokens":10}}}\n'"#,
        );
        let codex_fb = write_script(
            dir.path(),
            "fake-codex-unused",
            r#"cat >/dev/null
printf '{"type":"item.completed","item":{"type":"agent_message","text":"fallback-should-not-run"}}\n'
printf '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}\n'"#,
        );
        let accounts = format!(
            r#"
[slots.agy-sub]
kind = "cli_sub"
driver = "antigravity-cli"
model_family = "gemini"
model = "gemini-4-neon-xhigh"
binary = "{agy_tools}"

[slots.codex-sub]
kind = "cli_sub"
driver = "codex-cli"
model_family = "openai"
model = "gpt-6.2-sol"
binary = "{codex_fb}"
"#
        );
        let routing = r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0

[roles.chat]
strategy = "subscription_first"
chain = ["agy-sub", "codex-sub"]
"#;
        let (ledger, mut router) = router_with_config(dir.path(), &accounts, routing).await;
        router.set_first_event_timeout(std::time::Duration::from_millis(400));
        ledger
            .insert_task(&NewTask {
                task_id: "tsk_agy_tools_ok",
                root_task_id: "tsk_agy_tools_ok",
                parent_task_id: None,
                role: "chat",
                objective: "button check",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        let req = ChatRequest {
            messages: vec![Message::user("verifica o botão")],
            ..ChatRequest::default()
        };
        let resp = router
            .call(
                "tsk_agy_tools_ok",
                &RouteQuery::role("chat"),
                &req,
                &mut |_| {},
            )
            .await
            .unwrap();
        assert_eq!(resp.slot_id, "agy-sub");
        assert_eq!(resp.response.text(), "Botão corrigido.");
    }

    #[tokio::test]
    async fn antigravity_tool_steps_then_denied_actions_still_fails_over() {
        let dir = tempfile::tempdir().unwrap();
        // Emits multiple tool `step_update` heartbeats, then soft-denies Bash with empty text.
        // Because no visible output was committed, router must still fail over cleanly.
        let agy_denied = write_script(
            dir.path(),
            "fake-agy-tools-denied",
            r#"printf '{"event":"init","conversation_id":"c-denied"}\n'
printf '{"event":"step_update","step_update":{"step_type":"tool","tool_name":"read_file"}}\n'
printf '{"event":"step_update","step_update":{"step_type":"tool","tool_name":"run_command"}}\n'
printf '{"event":"result","result":{"status":"SUCCESS","response":"","denied_actions":[{"action":"command","display_name":"Bash"}]}}\n'"#,
        );
        let codex_ok = write_script(
            dir.path(),
            "fake-codex-after-tools",
            r#"cat >/dev/null
printf '{"type":"item.completed","item":{"type":"agent_message","text":"codex-took-over"}}\n'
printf '{"type":"turn.completed","usage":{"input_tokens":5,"output_tokens":3}}\n'"#,
        );
        let accounts = format!(
            r#"
[slots.agy-sub]
kind = "cli_sub"
driver = "antigravity-cli"
model_family = "claude"
model = "claude-opus-5-5-high"
binary = "{agy_denied}"

[slots.codex-sub]
kind = "cli_sub"
driver = "codex-cli"
model_family = "openai"
model = "gpt-6.2-sol"
binary = "{codex_ok}"
"#
        );
        let routing = r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0

[roles.chat]
strategy = "subscription_first"
chain = ["agy-sub", "codex-sub"]
"#;
        let (ledger, router) = router_with_config(dir.path(), &accounts, routing).await;
        ledger
            .insert_task(&NewTask {
                task_id: "tsk_agy_tools_denied",
                root_task_id: "tsk_agy_tools_denied",
                parent_task_id: None,
                role: "chat",
                objective: "denied after tool steps",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        let req = ChatRequest {
            messages: vec![Message::user("verifica o botão")],
            ..ChatRequest::default()
        };
        let resp = router
            .call(
                "tsk_agy_tools_denied",
                &RouteQuery::role("chat"),
                &req,
                &mut |_| {},
            )
            .await
            .unwrap();
        assert_eq!(resp.slot_id, "codex-sub");
        assert_eq!(resp.response.text(), "codex-took-over");
        let agy_health = ledger.slot_health("agy-sub").await.unwrap().unwrap();
        assert_eq!(agy_health.circuit_state, CircuitState::Closed);
    }

    #[tokio::test]
    async fn grok_outdated_error_fails_over_and_chat_args_stay_toolless() {
        let dir = tempfile::tempdir().unwrap();
        let grok_outdated = write_script(
            dir.path(),
            "fake-grok-outdated",
            r#"cat >/dev/null
printf '{"type":"error","message":"API error (status 426 Upgrade Required): Your Grok CLI version (0.2.101) is outdated."}\n'
exit 1"#,
        );
        let grok_ok = write_script(
            dir.path(),
            "fake-grok-ok",
            r#"PROMPT=$(cat)
case "$*" in *segredo*) echo "prompt leaked into argv" >&2; exit 3;; esac
case "$*" in *"--prompt-file /dev/stdin"*"--deny MCPTool"*) ;; *) echo "missing flags: $*" >&2; exit 4;; esac
printf '{"type":"available_commands","tools":[]}\n'
printf '{"type":"thought","data":"pensando"}\n'
printf '{"type":"text","data":"grok "}\n'
printf '{"type":"text","data":"ok home=%s api=%s prompt=%s"}\n' "$GROK_HOME" "${XAI_API_KEY:-none}" "$PROMPT"
printf '{"type":"usage","usage":{"input_tokens":5,"output_tokens":1}}\n'
printf '{"type":"end","stopReason":"end_turn","usage":{"input_tokens":20,"output_tokens":4}}\n'"#,
        );
        let profile = dir.path().join("grok-home");
        let accounts = format!(
            r#"
[slots.grok-old]
kind = "cli_sub"
driver = "grok-build"
model_family = "xai"
model = "default"
binary = "{grok_outdated}"

[slots.grok-new]
kind = "cli_sub"
driver = "grok-build"
model_family = "xai"
model = "grok-4.7"
binary = "{grok_ok}"
profile_dir = "{}"
"#,
            profile.display()
        );
        let routing = r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0

[roles.chat]
strategy = "subscription_first"
chain = ["grok-old", "grok-new"]
"#;
        let (ledger, router) = router_with_config(dir.path(), &accounts, routing).await;
        ledger
            .insert_task(&NewTask {
                task_id: "tsk_grok",
                root_task_id: "tsk_grok",
                parent_task_id: None,
                role: "chat",
                objective: "grok",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        let req = ChatRequest {
            messages: vec![Message::user("segredo")],
            ..ChatRequest::default()
        };
        let resp = router
            .call("tsk_grok", &RouteQuery::role("chat"), &req, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(resp.slot_id, "grok-new");
        assert_eq!(
            resp.response.text(),
            format!("grok ok home={} api=none prompt=segredo", profile.display())
        );
        // The `end` total wins over the per-round `usage` event.
        assert_eq!(resp.response.usage.unwrap().input_tokens, 20);
    }

    /// Reviews open with a sentence, use tools, then give the verdict. Without a
    /// boundary the two were glued ("git tracking.APPROVED") and five approvals
    /// were once read as rejections.
    #[tokio::test]
    async fn grok_text_after_a_tool_call_starts_a_new_message() {
        let dir = tempfile::tempdir().unwrap();
        let fake = write_script(
            dir.path(),
            "fake-grok-review",
            r#"cat >/dev/null
printf '{"type":"tool_call","toolName":"list_dir"}\n'
printf '{"type":"text","data":"I will check git "}\n'
printf '{"type":"text","data":"tracking."}\n'
printf '{"type":"tool_call","toolName":"read_file"}\n'
printf '{"type":"thought","data":"ok"}\n'
printf '{"type":"text","data":"APPRO"}\n'
printf '{"type":"text","data":"VED"}\n'
printf '{"type":"end","stopReason":"end_turn","usage":{"input_tokens":2,"output_tokens":1}}\n'"#,
        );
        let accounts = format!(
            "[slots.grok]\nkind = \"cli_sub\"\ndriver = \"grok-build\"\nmodel_family = \"xai\"\nmodel = \"default\"\nbinary = \"{fake}\"\n"
        );
        let routing = r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0

[roles.chat]
strategy = "subscription_first"
chain = ["grok"]
"#;
        let (ledger, router) = router_with_config(dir.path(), &accounts, routing).await;
        ledger
            .insert_task(&NewTask {
                task_id: "tsk_boundary",
                root_task_id: "tsk_boundary",
                parent_task_id: None,
                role: "chat",
                objective: "review",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        let req = ChatRequest {
            messages: vec![Message::user("review")],
            ..ChatRequest::default()
        };
        let resp = router
            .call("tsk_boundary", &RouteQuery::role("chat"), &req, &mut |_| {})
            .await
            .unwrap();
        let parts = &resp.response.parts;
        let [
            ..,
            nexus_router::Part::Reasoning(boundary),
            nexus_router::Part::Text(last),
        ] = parts.as_slice()
        else {
            panic!("no boundary before the verdict: {parts:?}");
        };
        assert_eq!(boundary.text, "[codex:message_boundary]");
        assert_eq!(last, "APPROVED");
        let boundaries = parts
            .iter()
            .filter(|p| matches!(p, nexus_router::Part::Reasoning(r) if r.text == boundary.text))
            .count();
        assert_eq!(boundaries, 1);
    }

    #[tokio::test]
    async fn hermes_credit_error_fails_over_and_replay_gap_is_stitched() {
        let dir = tempfile::tempdir().unwrap();
        let hermes_broke = write_script(
            dir.path(),
            "fake-hermes-broke",
            r#"cat >/dev/null
printf '{"type":"system","subtype":"init","model":"claude-opus-5-5"}\n'
printf '{"type":"result","exit_code":1,"text":"","error":"Your credit balance is too low","tokens":{"input":0,"output":0}}\n'
exit 1"#,
        );
        let hermes_ok = write_script(
            dir.path(),
            "fake-hermes-ok",
            r#"PROMPT=$(cat)
case "$*" in *segredo*) echo "prompt leaked into argv" >&2; exit 3;; esac
case "$*" in "chat --provider example-provider -t file --query-file - --oneshot --format stream-json --ignore-rules --source tool -t search -m gemini-4-neon") ;; *) echo "bad flags: $*" >&2; exit 4;; esac
printf '{"type":"system","subtype":"init","model":"gemini-4-neon"}\n'
printf '{"type":"tool_use","name":"web_search","input":{}}\n'
printf '{"type":"tool_result","name":"web_search","output":"x"}\n'
printf '{"type":"text","text":"hermes "}\n'
printf '{"type":"text","text":"ok home=%s api=%s "}\n' "$HERMES_HOME" "${ANTHROPIC_API_KEY:-none}"
printf '{"type":"result","exit_code":0,"replay_gap":true,"text":"hermes ok home=%s api=%s prompt=%s","tokens":{"input":20,"output":4,"total":24}}\n' "$HERMES_HOME" "${ANTHROPIC_API_KEY:-none}" "$PROMPT""#,
        );
        let profile = dir.path().join("hermes-home");
        let accounts = format!(
            r#"
[slots.gateway-first]
kind = "cli_sub"
driver = "hermes"
model_family = "claude"
model = "claude-opus-5-5"
binary = "{hermes_broke}"
extra_args = ["--provider", "anthropic"]

[slots.gateway-second]
kind = "cli_sub"
driver = "hermes"
model_family = "gemini"
model = "gemini-4-neon"
binary = "{hermes_ok}"
extra_args = ["--provider", "example-provider", "-t", "file"]
profile_dir = "{}"
"#,
            profile.display()
        );
        let routing = r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0

[roles.chat]
strategy = "subscription_first"
chain = ["gateway-first", "gateway-second"]
"#;
        let (ledger, router) = router_with_config(dir.path(), &accounts, routing).await;
        ledger
            .insert_task(&NewTask {
                task_id: "tsk_hermes",
                root_task_id: "tsk_hermes",
                parent_task_id: None,
                role: "chat",
                objective: "hermes",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        let req = ChatRequest {
            messages: vec![Message::user("segredo")],
            ..ChatRequest::default()
        };
        let resp = router
            .call("tsk_hermes", &RouteQuery::role("chat"), &req, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(resp.slot_id, "gateway-second");
        assert_eq!(
            resp.response.text(),
            format!(
                "hermes ok home={} api=none prompt=segredo",
                profile.display()
            )
        );
        assert_eq!(resp.response.usage.unwrap().input_tokens, 20);
    }

    #[tokio::test]
    async fn hermes_worker_runs_full_agent_pinned_to_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let wt = dir.path().join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        let fake = write_script(
            dir.path(),
            "fake-hermes-worker",
            r#"PROMPT=$(cat)
case "$*" in *segredo*) echo "prompt leaked into argv" >&2; exit 3;; esac
case "$*" in *"-t "*|*--ignore-rules*) echo "worker must keep default toolsets: $*" >&2; exit 4;; esac
case "$*" in "chat --provider anthropic --query-file - --oneshot --format stream-json --source tool --yolo --in "*" -m claude-opus-5-5") ;; *) echo "bad flags: $*" >&2; exit 5;; esac
printf '{"type":"text","text":"args=%s cwd=%s pwd=%s prompt=%s"}\n' "$*" "$TERMINAL_CWD" "$(pwd)" "$PROMPT"
printf '{"type":"result","exit_code":0,"text":"","tokens":{"input":9,"output":2}}\n'"#,
        );
        let slot: SlotSpec = toml::from_str(&format!(
            "kind = \"cli_sub\"\ndriver = \"hermes\"\nmodel_family = \"claude\"\nmodel = \"claude-opus-5-5\"\nbinary = \"{fake}\"\nextra_args = [\"--provider\", \"anthropic\"]"
        ))
        .unwrap();
        let req = ChatRequest {
            messages: vec![Message::user("segredo")],
            ..ChatRequest::default()
        };
        let (text, usage) = run_cli_worker_in_worktree(&slot, &wt, &req).await.unwrap();
        let wt_real = wt.canonicalize().unwrap();
        assert!(
            text.contains(&format!("--yolo --in {} -m claude-opus-5-5 ", wt.display())),
            "{text}"
        );
        assert!(text.contains(&format!("cwd={}", wt.display())), "{text}");
        assert!(
            text.contains(&format!("pwd={}", wt_real.display())),
            "{text}"
        );
        assert!(text.ends_with("prompt=segredo"), "{text}");
        assert_eq!(usage.unwrap().input_tokens, 9);
    }

    #[tokio::test]
    async fn grok_end_without_text_is_rejected_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let grok_empty = write_script(
            dir.path(),
            "fake-grok-empty",
            r#"cat >/dev/null
printf '{"type":"thought","data":"hmm"}\n'
printf '{"type":"end","stopReason":"end_turn"}\n'"#,
        );
        let accounts = format!(
            r#"
[slots.grok-empty]
kind = "cli_sub"
driver = "grok-build"
model_family = "xai"
model = "default"
binary = "{grok_empty}"
"#
        );
        let routing = r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0

[roles.chat]
strategy = "subscription_first"
chain = ["grok-empty"]
"#;
        let (ledger, router) = router_with_config(dir.path(), &accounts, routing).await;
        ledger
            .insert_task(&NewTask {
                task_id: "tsk_grok_empty",
                root_task_id: "tsk_grok_empty",
                parent_task_id: None,
                role: "chat",
                objective: "grok empty",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        let req = ChatRequest {
            messages: vec![Message::user("oi")],
            ..ChatRequest::default()
        };
        let err = router
            .call(
                "tsk_grok_empty",
                &RouteQuery::role("chat"),
                &req,
                &mut |_| {},
            )
            .await
            .unwrap_err();
        assert!(format!("{err:?}").contains("empty"), "{err:?}");
    }

    #[tokio::test]
    async fn claude_tool_activity_is_visible_without_replaying_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let fake = write_script(
            dir.path(),
            "fake-tools",
            r#"cat >/dev/null
printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"checking"}}}' '{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"private"}}]}}' '{"type":"result","subtype":"success","result":"done"}'"#,
        );
        let slot: SlotSpec = toml::from_str(&format!(
            "kind = \"cli_sub\"\ndriver = \"claude-code\"\nmodel_family = \"claude\"\nmodel = \"default\"\nbinary = \"{fake}\"\nprofile_dir = \"{}\"",dir.path().display()
        )).unwrap();
        let mut events = Vec::new();
        run_cli_worker_in_worktree_streaming(
            &slot,
            dir.path(),
            &ChatRequest::default(),
            WorkerRun::default(),
            |ev| events.push(format!("{ev:?}")),
        )
        .await
        .unwrap();
        assert_eq!(
            events.iter().filter(|x| x.contains("[tool:Read]")).count(),
            1
        );
        assert!(
            events
                .iter()
                .all(|x| !x.contains("private") && !x.contains("ToolCall"))
        );
    }

    async fn run_fake_claude_with_a_background_job(
        after_first_result: &str,
        watch: Option<(&Arc<WorkerActivity>, std::time::Duration)>,
    ) -> Result<(String, Option<Usage>), ProviderError> {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("claude-work");
        std::fs::create_dir_all(&profile).unwrap();
        let body = format!(
            "{}\n{after_first_result}",
            r#"cat >/dev/null
printf '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"b1","task_type":"local_bash"}]}\n'
printf '{"type":"assistant","message":{"content":[{"type":"text","text":"started. "}]}}\n'
printf '{"type":"result","subtype":"success","usage":{"input_tokens":1,"output_tokens":1}}\n'"#
        );
        let fake = write_script(dir.path(), "fake-claude-background", &body);
        let slot: SlotSpec = toml::from_str(&format!(
            "kind = \"cli_sub\"\ndriver = \"claude-code\"\nmodel_family = \"claude\"\nmodel = \"default\"\nbinary = \"{fake}\"\nprofile_dir = \"{}\"",
            profile.display()
        ))
        .unwrap();
        let req = ChatRequest {
            messages: vec![Message::user("render")],
            ..ChatRequest::default()
        };
        let run = WorkerRun {
            session: None,
            watch,
        };
        run_cli_worker_in_worktree_streaming(&slot, dir.path(), &req, run, |_| {}).await
    }

    /// A turn that leaves a background job running reports `result`, stays alive
    /// and reports again when the job ends. Killing it at the first `result` failed
    /// healthy swarm workers.
    #[tokio::test]
    async fn claude_with_a_background_job_is_not_killed_at_the_first_result() {
        let (text, usage) = run_fake_claude_with_a_background_job(
            r#"sleep 6
printf '{"type":"system","subtype":"background_tasks_changed","tasks":[]}\n'
printf '{"type":"assistant","message":{"content":[{"type":"text","text":"job done"}]}}\n'
printf '{"type":"result","subtype":"success","usage":{"input_tokens":12,"output_tokens":4}}\n'"#,
            None,
        )
        .await
        .unwrap();
        assert!(
            text.contains("started.") && text.contains("job done"),
            "{text}"
        );
        assert_eq!(usage.unwrap().input_tokens, 12);
    }

    #[tokio::test]
    async fn claude_with_a_background_job_that_never_ends_does_not_hang() {
        let err = run_fake_claude_with_a_background_job("exec sleep 40", None)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("background job"), "{err}");
    }

    #[tokio::test]
    async fn a_watched_worker_that_answered_is_done_even_if_it_left_a_program_open() {
        let activity = Arc::new(WorkerActivity::default());
        let silence = std::time::Duration::from_millis(800);
        let (text, usage) =
            run_fake_claude_with_a_background_job("exec sleep 40", Some((&activity, silence)))
                .await
                .unwrap();
        assert!(text.contains("started."), "{text}");
        assert!(usage.is_some());
    }

    #[tokio::test]
    async fn a_watched_worker_that_went_back_to_work_and_hung_is_not_done() {
        let activity = Arc::new(WorkerActivity::default());
        let silence = std::time::Duration::from_millis(800);
        let again = r#"printf '{"type":"assistant","message":{"content":[]}}\n'; exec sleep 40"#;
        let err = run_fake_claude_with_a_background_job(again, Some((&activity, silence)))
            .await
            .unwrap_err();
        assert!(err.detail().starts_with(WORKER_HUNG), "{err}");

        let activity = Arc::new(WorkerActivity::default());
        let failed = r#"printf '{"type":"error","message":"boom"}\n'; exec sleep 40"#;
        run_fake_claude_with_a_background_job(failed, Some((&activity, silence)))
            .await
            .unwrap_err();
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    /// The npm layout: a `.cmd` shim, the prompt on stdin, JSON lines on stdout.
    #[tokio::test]
    async fn cmd_shim_gets_the_prompt_on_stdin_and_streams_the_answer() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("codex.cmd"),
            "@echo off\r\n\
             findstr /C:\"second line\" >nul || exit /b 1\r\n\
             echo {\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"ok\"}}\r\n\
             echo {\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":4,\"output_tokens\":2}}\r\n",
        )
        .unwrap();
        // No extension, as `accounts.toml` has it.
        let binary = dir
            .path()
            .join("codex")
            .to_string_lossy()
            .replace('\\', "/");
        let slot: SlotSpec = toml::from_str(&format!(
            "kind = \"cli_sub\"\ndriver = \"codex-cli\"\nmodel_family = \"openai\"\nmodel = \"default\"\nbinary = \"{binary}\"\n"
        ))
        .unwrap();
        let request = ChatRequest {
            messages: vec![Message::user("first line\nsecond line")],
            ..ChatRequest::default()
        };
        let mut stream = spawn_cli(CliKind::CodexCli, "codex", &slot, &request)
            .await
            .unwrap();
        let mut text = String::new();
        while let Some(event) = stream.next_event().await {
            match event.unwrap() {
                StreamEvent::TextDelta(t) => text.push_str(&t),
                StreamEvent::Done { .. } => break,
                _ => {}
            }
        }
        assert_eq!(text, "ok");
    }
}
