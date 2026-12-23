//! `nexus` admin & chat CLI: thin client of the ledger, router, CLI drivers,
//! unified 3-layer memory engine and secret store. `main` wires real
//! dependencies; [`run`] holds all behaviour so tests can drive it in-process.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use clap::{Args, Parser, Subcommand};
use nexus_harness::{WorktreeManager, register_cli_drivers};
use nexus_ledger::{Ledger, NewTask, NewThread};
use nexus_memory::{MemoryEngine, search_memory, sync_vault};
use nexus_orchestrator::{CodeTaskOutcome, CronWatchdog, DagOrchestrator, import_hermes_crons};
use nexus_protocol::{
    ApprovalDecision, AutonomyMode, CircuitState, Config, EventType, KeyRef, MemoryConfig, NexusHome, PoliciesConfig, ProjectsConfig, Sensitivity, TaskStatus,
    new_id,
};
use nexus_router::{ChatRequest, Message, RouteQuery, Router, RouterError, StreamEvent};
use nexus_security::{DlpRedactor, Secret, SecretStore};
use serde_json::json;

/// Exit code of a failed command (clap uses 2 for argument errors).
pub const EXIT_FAILURE: u8 = 1;

/// Longest `last_error` shown by `slots status`, in characters.
const LAST_ERROR_WIDTH: usize = 60;

#[derive(Debug, Parser)]
#[command(name = "nexus", version, about = "nexus-os admin & chat CLI")]
pub struct Cli {
    /// Debug logging on stderr (default level: warn)
    #[arg(short, long, global = true)]
    pub verbose: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Inspect or reset slot circuit breakers
    #[command(subcommand)]
    Slots(SlotsCommand),
    /// Store API keys in the OS credential store
    #[command(subcommand)]
    Keys(KeysCommand),
    /// Send one stateless prompt through the router and stream the reply
    Ask(AskArgs),
    /// Persistent conversation with 3-layer memory and subscription switching
    Chat(ChatArgs),
    /// Sync, search, or import unified 3-layer memory (curated + vault + threads)
    #[command(subcommand)]
    Memory(MemoryCommand),
    /// Inspect conversation threads
    #[command(subcommand)]
    Threads(ThreadsCommand),
    /// Manage durable crons (0-token scripts + subscription agents) and import from Hermes
    #[command(subcommand)]
    Cron(CronCommand),
    /// Inspect or decide pending Tier 2 approvals
    #[command(subcommand)]
    Approvals(ApprovalsCommand),
    /// Inspect DAG tasks or run a code task in an isolated git worktree
    #[command(subcommand)]
    Tasks(TasksCommand),
    /// Inspect managed git worktrees
    #[command(subcommand)]
    Worktrees(WorktreesCommand),
    /// Host PC diagnostics and on-demand screen capture (Tier 0)
    #[command(subcommand)]
    Pc(PcCommand),
    /// Dual-track browser controller (authenticated Chrome extension + isolated Playwright)
    #[command(subcommand)]
    Browser(BrowserCommand),
}

#[derive(Debug, Subcommand)]
pub enum SlotsCommand {
    /// One line per configured slot with its circuit state
    Status,
    /// Put a slot back to CLOSED
    Reset { slot_id: String },
    /// For callers outside the router (your own scripts): may this slot take a call
    /// now? Prints `use`, `use probe` (pass `--probe` to `record`) or
    /// `skip <reason>`; a usable half-open slot has its probe claimed.
    Check { slot_id: String },
    /// For callers outside the router: record the outcome of one call
    Record {
        slot_id: String,
        /// ok: call done (usage row + success); quota: rate/usage limit (opens
        /// a cooldown); fail: other failure (usage row, breaker unchanged)
        #[arg(long, value_enum)]
        outcome: CallOutcome,
        /// The call held the half-open probe (`check` printed `use probe`)
        #[arg(long)]
        probe: bool,
        /// Short error text stored as `last_error` on `quota`
        #[arg(long, default_value = "")]
        error: String,
        /// Input tokens consumed by the call (used for usage/cost accounting)
        #[arg(long, default_value_t = 0)]
        tokens_in: u64,
        /// Output tokens produced by the call (used for usage/cost accounting)
        #[arg(long, default_value_t = 0)]
        tokens_out: u64,
        /// Cache-read tokens consumed by the call
        #[arg(long, default_value_t = 0)]
        cache_read_tokens: u64,
        /// Explicit USD cost override; when omitted, estimated from slot rates
        #[arg(long)]
        cost_usd: Option<f64>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum CallOutcome {
    Ok,
    Quota,
    Fail,
}

#[derive(Debug, Subcommand)]
pub enum KeysCommand {
    /// Store a secret under key ref `nexus:<name>`; read from the TTY without
    /// echo, or the first line of piped stdin. Never taken from arguments.
    Set {
        #[arg(value_parser = parse_key_name)]
        name: String,
    },
}

#[derive(Debug, Args)]
pub struct AskArgs {
    /// Role whose chain serves the call
    #[arg(long)]
    pub role: String,
    /// Live override: try these slots, in order, instead of the role chain (repeatable)
    #[arg(long = "slot", value_name = "SLOT_ID")]
    pub slots: Vec<String>,
    /// Only local slots may serve the call (fails closed)
    #[arg(long)]
    pub local_only: bool,
    /// The prompt; becomes the task objective
    pub prompt: String,
}

#[derive(Debug, Args)]
pub struct ChatArgs {
    /// Role used for turns (defaults to `chat`)
    #[arg(long, default_value = "chat")]
    pub role: String,
    /// Resume an existing thread id (creates a new thread when omitted)
    #[arg(long)]
    pub thread: Option<String>,
    /// Resume the most recently updated thread
    #[arg(long)]
    pub last: bool,
    /// Live slot override for this session (repeatable)
    #[arg(long = "slot", value_name = "SLOT_ID")]
    pub slots: Vec<String>,
    /// Pin the thread to a specific slot
    #[arg(long)]
    pub pin: Option<String>,
    /// Send a single message and exit (non-interactive)
    #[arg(short, long)]
    pub message: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum MemoryCommand {
    /// Incrementally index curated memory + Obsidian notes vault into FTS5
    Sync {
        /// Override vault path from config/memory.toml
        #[arg(long)]
        vault: Option<PathBuf>,
    },
    /// Search across curated, vault, and episodic memory via BM25 FTS5
    Search {
        /// Optional scope filter: `curated`, `vault`, or `episodic`
        #[arg(long)]
        scope: Option<String>,
        /// Max results to return
        #[arg(long, default_value_t = 8)]
        limit: usize,
        /// Search query
        query: String,
    },
    /// Import USER.md and MEMORY.md from ~/.hermes/memories/ (one-time safe copy)
    ImportHermes {
        /// Override source directory (defaults to config/memory.toml or ~/.hermes/memories)
        #[arg(long)]
        from: Option<PathBuf>,
        /// Overwrite existing curated USER.md/MEMORY.md
        #[arg(long)]
        force: bool,
    },
    /// Append a durable fact to curated MEMORY.md and re-index it
    Remember { fact: String },
}

#[derive(Debug, Subcommand)]
pub enum ThreadsCommand {
    /// List recent conversation threads
    List {
        #[arg(long, default_value_t = 20)]
        limit: i64,
    },
}

#[derive(Debug, Subcommand)]
pub enum CronCommand {
    /// List configured cron jobs
    List,
    /// Import script + agent cron jobs from ~/.hermes/cron/jobs.json
    ImportHermes {
        /// Override path to jobs.json (defaults to ~/.hermes/cron/jobs.json)
        #[arg(long)]
        from: Option<PathBuf>,
    },
    /// Trigger one cron job immediately
    Run { cron_id: String },
    /// Add a 0-token script cron (fails if the name already exists)
    Add {
        /// Unique job name
        #[arg(long)]
        name: String,
        /// Cron expression (`30 8 * * *`) or `every 5m`; evaluated in local time
        #[arg(long)]
        schedule: String,
        /// Absolute path of the script (`.sh` runs with bash, `.py` with python3)
        #[arg(long)]
        script: PathBuf,
        /// Working directory of the script
        #[arg(long)]
        workdir: Option<PathBuf>,
        /// Create it disabled
        #[arg(long)]
        disabled: bool,
    },
    /// Enable a cron; its next run is recomputed from now (no backlog fire)
    Enable { cron_id: String },
    /// Disable a cron
    Disable { cron_id: String },
}

#[derive(Debug, Subcommand)]
pub enum ApprovalsCommand {
    /// List pending Tier 2 approvals
    List,
    /// Approve a pending Tier 2 gate
    Approve { approval_id: String },
    /// Reject a pending Tier 2 gate
    Reject { approval_id: String },
}

#[derive(Debug, Subcommand)]
pub enum TasksCommand {
    /// List recent tasks
    List {
        #[arg(long, default_value_t = 20)]
        limit: i64,
    },
    /// Show DAG subtree and event timeline for one task
    Show { task_id: String },
    /// Run a coding task in an isolated git worktree with 2-stage cross-review
    RunCode {
        /// Project id from config/projects.toml
        #[arg(long)]
        project: String,
        /// Skip Tier 2 merge approval gate (leave committed on nexus/<task_id> branch)
        #[arg(long)]
        no_merge_gate: bool,
        /// Task objective
        objective: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum WorktreesCommand {
    /// List active git worktrees under runtime/worktrees/
    List,
}

#[derive(Debug, Subcommand)]
pub enum PcCommand {
    /// Print local OS, architecture, hostname and CPU count (Tier 0)
    Sysinfo,
    /// Capture a silent PNG screenshot into runtime/artifacts/ (Tier 0, macOS)
    Screenshot {
        /// Optional display index (1..=16)
        #[arg(long)]
        display: Option<u32>,
    },
}

#[derive(Debug, Subcommand)]
pub enum BrowserCommand {
    /// Check Track 1 (Chrome extension bridge 127.0.0.1:8765) and Track 2 status
    Status,
    /// Read-only DOM/A11y snapshot via the authenticated Chrome extension bridge
    Observe {
        /// Optional domain filter (e.g. linkedin.com, x.com)
        #[arg(long)]
        domain: Option<String>,
        /// Restrict snapshot to active modal dialogs
        #[arg(long)]
        modal_only: bool,
    },
}

fn parse_key_name(s: &str) -> Result<String, String> {
    if !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
    {
        Ok(s.to_owned())
    } else {
        Err("must match [a-z0-9_-]+".to_owned())
    }
}

/// Process I/O, injected so tests never touch the real terminal.
pub struct Io<'a> {
    /// Returns the raw secret for `keys set`, given a prompt. Called only by
    /// `keys set`; the result may end with a newline.
    pub read_secret: &'a mut dyn FnMut(&str) -> io::Result<String>,
    /// Interactive input stream (used by `nexus chat` REPL).
    pub input: &'a mut dyn BufRead,
    pub out: &'a mut (dyn Write + Send),
    pub err: &'a mut dyn Write,
}

/// Runs one parsed command and returns the process exit code.
pub async fn run(cli: Cli, home: &NexusHome, secrets: Arc<dyn SecretStore>, io: Io<'_>) -> u8 {
    let Io {
        read_secret,
        input,
        out,
        err,
    } = io;
    let result = match open(home, secrets.clone()).await {
        Err(e) => Err(e),
        Ok((router, memory, dlp)) => match cli.command {
            Command::Slots(SlotsCommand::Status) => slots_status(&router, out).await,
            Command::Slots(SlotsCommand::Reset { slot_id }) => {
                slots_reset(&router, &slot_id, out).await
            }
            Command::Slots(SlotsCommand::Check { slot_id }) => {
                slots_check(&router, &slot_id, out).await
            }
            Command::Slots(SlotsCommand::Record {
                slot_id,
                outcome,
                probe,
                error,
                tokens_in,
                tokens_out,
                cache_read_tokens,
                cost_usd,
            }) => {
                slots_record(
                    &router,
                    &slot_id,
                    outcome,
                    probe,
                    &error,
                    tokens_in,
                    tokens_out,
                    cache_read_tokens,
                    cost_usd,
                    out,
                )
                .await
            }
            Command::Keys(KeysCommand::Set { name }) => {
                keys_set(&*secrets, &name, read_secret, out)
            }
            Command::Ask(args) => ask(&router, &args, out, err).await,
            Command::Chat(args) => chat(&router, &memory, &args, input, out, err).await,
            Command::Memory(cmd) => memory_cmd(&memory, router.ledger(), cmd, out).await,
            Command::Threads(ThreadsCommand::List { limit }) => {
                threads_list(router.ledger(), limit, out).await
            }
            Command::Cron(cmd) => cron_cmd(router, dlp, cmd, out).await,
            Command::Approvals(cmd) => approvals_cmd(router.ledger(), cmd, out).await,
                Command::Tasks(cmd) => tasks_cmd(home, router, dlp, cmd, out).await,
            Command::Worktrees(WorktreesCommand::List) => worktrees_list(home, out),
            Command::Pc(cmd) => pc_cmd(home, cmd, out).await,
            Command::Browser(cmd) => browser_cmd(home, dlp, cmd, out).await,
        },
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            let _ = writeln!(err, "error: {e:#}");
            EXIT_FAILURE
        }
    }
}

/// Config, `runtime/ledger.db` (same file as the daemon), router with HTTP +
/// CLI subscription drivers, and the 3-layer memory engine.
async fn open(
    home: &NexusHome,
    secrets: Arc<dyn SecretStore>,
) -> anyhow::Result<(Router, MemoryEngine, DlpRedactor)> {
    let config = Config::load(&home.config_dir())?;
    let mem_cfg = MemoryConfig::load_optional(&home.config_dir())?;
    let policies = PoliciesConfig::load_optional(&home.config_dir())?;
    let runtime = home.runtime_dir();
    std::fs::create_dir_all(&runtime)
        .with_context(|| format!("cannot create {}", runtime.display()))?;
    let db = runtime.join("ledger.db");
    let ledger = Ledger::open(&db)
        .await
        .with_context(|| format!("cannot open ledger {}", db.display()))?;
    let mut router = Router::new(config, ledger.clone(), secrets).await?;
    register_cli_drivers(&mut router);
    let dlp = DlpRedactor::new(policies.dlp);
    let memory = MemoryEngine::new(ledger, runtime.join("memory"), mem_cfg).with_dlp(dlp.clone());
    Ok((router, memory, dlp))
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

async fn slots_status(router: &Router, out: &mut dyn Write) -> anyhow::Result<()> {
    let health = router.ledger().all_slot_health().await?;
    let now = now();
    let mut rows = vec![
        [
            "SLOT",
            "KIND",
            "FAMILY",
            "MODEL",
            "STATE",
            "COOLDOWN",
            "STREAK",
            "LAST_ERROR",
        ]
        .map(String::from),
    ];
    // Configured slots only: the table may hold rows of removed slots.
    for (id, spec) in &router.config().accounts.slots {
        let h = health.iter().find(|h| &h.slot_id == id);
        let state = h.map_or(CircuitState::Closed, |h| h.circuit_state);
        let cooldown = match (state, h.and_then(|h| h.cooldown_until)) {
            (CircuitState::Cooldown | CircuitState::HalfOpen, Some(until)) => {
                format!("{}s", (until - now).max(0))
            }
            _ => "-".to_owned(),
        };
        let last_error = h
            .and_then(|h| h.last_error.as_deref())
            .map_or_else(|| "-".to_owned(), truncate);
        rows.push([
            id.clone(),
            spec.kind.to_string(),
            spec.model_family.clone(),
            spec.model.clone(),
            state.to_string(),
            cooldown,
            h.map_or(0, |h| h.failure_streak).to_string(),
            last_error,
        ]);
    }
    let mut widths = [0; 8];
    for row in &rows {
        for (w, cell) in widths.iter_mut().zip(row) {
            *w = (*w).max(cell.chars().count());
        }
    }
    for row in &rows {
        let line: Vec<String> = row
            .iter()
            .zip(widths)
            .map(|(cell, w)| format!("{cell:<w$}"))
            .collect();
        writeln!(out, "{}", line.join("  ").trim_end())?;
    }
    Ok(())
}

fn truncate(s: &str) -> String {
    let flat: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if flat.chars().count() <= LAST_ERROR_WIDTH {
        flat
    } else {
        let mut t: String = flat.chars().take(LAST_ERROR_WIDTH - 3).collect();
        t.push_str("...");
        t
    }
}

async fn slots_reset(router: &Router, slot_id: &str, out: &mut dyn Write) -> anyhow::Result<()> {
    if !router.config().accounts.slots.contains_key(slot_id) || !router.reset(slot_id).await? {
        bail!("unknown slot `{slot_id}`");
    }
    writeln!(out, "slot {slot_id}: CLOSED")?;
    Ok(())
}

fn configured_slot<'a>(
    router: &'a Router,
    slot_id: &str,
) -> anyhow::Result<&'a nexus_protocol::SlotSpec> {
    router
        .config()
        .accounts
        .slots
        .get(slot_id)
        .with_context(|| format!("unknown slot `{slot_id}`"))
}

/// Caps are hard here (the router only sorts by them): an external caller has
/// no other way to spread load. Caps are read before the breaker so a capped
/// slot never strands a claimed probe.
async fn slots_check(router: &Router, slot_id: &str, out: &mut dyn Write) -> anyhow::Result<()> {
    let spec = configured_slot(router, slot_id)?;
    let ledger = router.ledger();
    let now = now();
    let w = ledger
        .slot_usage_windows(now)
        .await?
        .into_iter()
        .find(|w| w.slot_id == slot_id);
    let (c5, c24, t24) = w.map_or((0, 0, 0), |w| (w.calls_5h, w.calls_24h, w.tokens_24h));
    let over = |cap: Option<u64>, used: u64| cap.is_some_and(|c| c > 0 && used >= c);
    let capped = if over(spec.window_5h_call_cap, c5) {
        Some(format!(
            "cap_5h {c5}/{}",
            spec.window_5h_call_cap.unwrap_or(0)
        ))
    } else if over(spec.daily_call_cap, c24) {
        Some(format!("cap_24h_calls {c24}"))
    } else if over(spec.daily_token_cap, t24) {
        Some(format!("cap_24h_tokens {t24}"))
    } else if !router.within_daily_cap(slot_id, spec).await? {
        Some("cap_usd".to_owned())
    } else {
        None
    };
    if let Some(reason) = capped {
        writeln!(out, "skip {reason}")?;
        return Ok(());
    }
    match nexus_router::breaker::acquire(ledger, slot_id, now).await? {
        nexus_router::breaker::Acquire::Use { probe: false } => writeln!(out, "use")?,
        nexus_router::breaker::Acquire::Use { probe: true } => writeln!(out, "use probe")?,
        nexus_router::breaker::Acquire::Skip { reason, until } => match until {
            Some(u) => writeln!(out, "skip {reason} {}s", (u - now).max(0))?,
            None => writeln!(out, "skip {reason}")?,
        },
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn slots_record(
    router: &Router,
    slot_id: &str,
    outcome: CallOutcome,
    probe: bool,
    error: &str,
    tokens_in: u64,
    tokens_out: u64,
    cache_read_tokens: u64,
    cost_usd: Option<f64>,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    let spec = configured_slot(router, slot_id)?;
    let ledger = router.ledger();
    let now = now();
    let pool = spec.effective_quota_pool(slot_id);
    let cost = cost_usd
        .filter(|c| c.is_finite() && *c >= 0.0)
        .unwrap_or_else(|| spec.estimate_cost_usd(tokens_in, tokens_out));
    match outcome {
        CallOutcome::Ok => {
            nexus_router::breaker::record_success(ledger, slot_id, probe, now).await?;
            ledger
                .record_slot_usage_with_cache(
                    slot_id,
                    pool,
                    tokens_in,
                    tokens_out,
                    cache_read_tokens,
                    cost,
                    now,
                )
                .await?;
            writeln!(out, "slot {slot_id}: ok")?;
        }
        CallOutcome::Quota => {
            let detail = if error.trim().is_empty() {
                "quota exhausted (external caller)".to_owned()
            } else {
                truncate(error)
            };
            let e = nexus_router::ProviderError::RateLimited {
                retry_after: None,
                detail,
            };
            let until =
                nexus_router::breaker::record_failure(ledger, slot_id, spec, &e, probe, now)
                    .await?;
            if tokens_in > 0 || tokens_out > 0 || cache_read_tokens > 0 || cost > 0.0 {
                ledger
                    .record_slot_usage_with_cache(
                        slot_id,
                        pool,
                        tokens_in,
                        tokens_out,
                        cache_read_tokens,
                        cost,
                        now,
                    )
                    .await?;
            }
            match until {
                Some(u) => writeln!(out, "slot {slot_id}: COOLDOWN {}s", (u - now).max(0))?,
                None => writeln!(out, "slot {slot_id}: unchanged (OPEN or missing)")?,
            }
        }
        CallOutcome::Fail => {
            if probe {
                ledger.release_probe(slot_id, now).await?;
            }
            ledger
                .record_slot_usage_with_cache(
                    slot_id,
                    pool,
                    tokens_in,
                    tokens_out,
                    cache_read_tokens,
                    cost,
                    now,
                )
                .await?;
            writeln!(out, "slot {slot_id}: fail recorded")?;
        }
    }
    Ok(())
}

fn keys_set(
    secrets: &dyn SecretStore,
    name: &str,
    read_secret: &mut dyn FnMut(&str) -> io::Result<String>,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    let key: KeyRef = format!("nexus:{name}").parse()?;
    let raw = read_secret(&format!("Secret for {key}: ")).context("cannot read the secret")?;
    let value = raw
        .strip_suffix('\n')
        .map(|v| v.strip_suffix('\r').unwrap_or(v))
        .unwrap_or(&raw);
    if value.is_empty() {
        bail!("empty secret; nothing stored for {key}");
    }
    secrets.set(&key, &Secret::new(value))?;
    writeln!(out, "stored {key}")?;
    Ok(())
}

async fn chat(
    router: &Router,
    memory: &MemoryEngine,
    args: &ChatArgs,
    input: &mut dyn BufRead,
    out: &mut (dyn Write + Send),
    err: &mut dyn Write,
) -> anyhow::Result<()> {
    if let Some(pin) = &args.pin
        && !router.config().accounts.slots.contains_key(pin)
    {
        bail!("unknown slot `{pin}`");
    }

    let ledger = router.ledger();
    let mut thread_id = if let Some(id) = &args.thread {
        if ledger.get_thread(id).await?.is_none() {
            bail!("thread `{id}` not found");
        }
        id.clone()
    } else if args.last {
        match ledger.list_threads(1).await?.into_iter().next() {
            Some(t) => t.thread_id,
            None => create_cli_thread(ledger, args.pin.as_deref(), args.message.as_deref()).await?,
        }
    } else {
        create_cli_thread(ledger, args.pin.as_deref(), args.message.as_deref()).await?
    };

    if let Some(pin) = &args.pin {
        ledger.set_thread_pin(&thread_id, Some(pin)).await?;
    }

    if let Some(msg) = &args.message {
        return run_chat_turn(
            router,
            memory,
            &thread_id,
            &args.role,
            &args.slots,
            msg,
            out,
            err,
        )
        .await;
    }

    writeln!(
        err,
        "thread {thread_id} (role {}, commands: /status /pin <slot> /unpin /auto /balanced /memory <q> /compact /new /quit)",
        args.role
    )?;
    let mut line = String::new();
    loop {
        line.clear();
        let n = input.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        if text.starts_with('/') {
            match handle_chat_command(router, memory, &mut thread_id, text, out, err).await? {
                ReplAction::Continue => continue,
                ReplAction::Exit => break,
            }
        }
        run_chat_turn(
            router,
            memory,
            &thread_id,
            &args.role,
            &args.slots,
            text,
            out,
            err,
        )
        .await?;
    }
    Ok(())
}

enum ReplAction {
    Continue,
    Exit,
}

async fn handle_chat_command(
    router: &Router,
    memory: &MemoryEngine,
    thread_id: &mut String,
    cmd: &str,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> anyhow::Result<ReplAction> {
    let mut parts = cmd.splitn(2, char::is_whitespace);
    let head = parts.next().unwrap_or("");
    let rest = parts.next().unwrap_or("").trim();
    let ledger = router.ledger();
    match head {
        "/quit" | "/exit" => return Ok(ReplAction::Exit),
        "/status" | "/quotas" => slots_status(router, out).await?,
        "/pin" => {
            if rest.is_empty() {
                writeln!(err, "usage: /pin <slot_id>")?;
            } else if !router.config().accounts.slots.contains_key(rest) {
                writeln!(err, "unknown slot `{rest}`")?;
            } else {
                ledger.set_thread_pin(thread_id, Some(rest)).await?;
                writeln!(out, "pinned {thread_id} -> {rest}")?;
            }
        }
        "/unpin" => {
            ledger.set_thread_pin(thread_id, None).await?;
            writeln!(out, "unpinned {thread_id}")?;
        }
        "/auto" => {
            ledger
                .set_thread_autonomy(thread_id, AutonomyMode::Auto)
                .await?;
            writeln!(out, "thread {thread_id}: autonomy=auto")?;
        }
        "/balanced" => {
            ledger
                .set_thread_autonomy(thread_id, AutonomyMode::Balanced)
                .await?;
            writeln!(out, "thread {thread_id}: autonomy=balanced")?;
        }
        "/memory" => {
            if rest.is_empty() {
                writeln!(err, "usage: /memory <query>")?;
            } else {
                let hits = search_memory(ledger, rest, None, 5).await?;
                print_memory_hits(&hits, out)?;
            }
        }
        "/compact" => match memory.compact_thread(router, thread_id).await? {
            Some(c) => writeln!(
                out,
                "compacted {thread_id} through msg {} (facts saved: {}, fallback: {})",
                c.through_seq, c.facts_saved, c.used_fallback
            )?,
            None => writeln!(out, "nothing to compact yet in {thread_id}")?,
        },
        "/new" => {
            *thread_id = create_cli_thread(ledger, None, None).await?;
            writeln!(out, "started new thread {thread_id}")?;
        }
        _ => writeln!(err, "unknown command `{head}`")?,
    }
    Ok(ReplAction::Continue)
}

async fn create_cli_thread(
    ledger: &Ledger,
    pinned_slot: Option<&str>,
    seed_title: Option<&str>,
) -> anyhow::Result<String> {
    let thread_id = new_id("thr");
    let title: Option<String> = seed_title.map(|s| {
        let mut t: String = s.chars().take(60).collect();
        if s.chars().count() > 60 {
            t.push('…');
        }
        t
    });
    ledger
        .create_thread(&NewThread {
            thread_id: &thread_id,
            channel: "cli",
            title: title.as_deref(),
            pinned_slot,
            autonomy_mode: AutonomyMode::Balanced,
        })
        .await?;
    Ok(thread_id)
}

#[allow(clippy::too_many_arguments)]
async fn run_chat_turn(
    router: &Router,
    memory: &MemoryEngine,
    thread_id: &str,
    role: &str,
    slots: &[String],
    message: &str,
    out: &mut (dyn Write + Send),
    err: &mut dyn Write,
) -> anyhow::Result<()> {
    let mut write_error = None;
    let mut ends_with_newline = true;
    let outcome = memory
        .run_turn(router, thread_id, role, slots, message, &mut |ev| {
            if let StreamEvent::TextDelta(t) = ev
                && write_error.is_none()
                && !t.is_empty()
            {
                ends_with_newline = t.ends_with('\n');
                if let Err(e) = out.write_all(t.as_bytes()).and_then(|()| out.flush()) {
                    write_error = Some(e);
                }
            }
        })
        .await
        .map_err(|e| match e {
            nexus_memory::MemoryError::Router(re) => {
                anyhow::anyhow!("{}", describe(&AskError::Router(re), now()))
            }
            other => anyhow::Error::new(other),
        })?;
    if let Some(e) = write_error {
        return Err(e.into());
    }
    if !ends_with_newline {
        writeln!(out)?;
    }
    let usage = outcome.routed.response.usage.unwrap_or_default();
    writeln!(
        err,
        "thread {thread_id} task {} slot {} tokens in {} out {}{}",
        outcome.task_id,
        outcome.routed.slot_id,
        usage.input_tokens,
        usage.output_tokens,
        if outcome.compacted {
            " [compacted]"
        } else {
            ""
        }
    )?;
    Ok(())
}

async fn memory_cmd(
    memory: &MemoryEngine,
    ledger: &Ledger,
    cmd: MemoryCommand,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    match cmd {
        MemoryCommand::Sync { vault } => {
            let start = Instant::now();
            let curated_n = memory.curated().sync_to_fts(ledger).await?;
            let vault_dir = vault.or_else(|| memory.vault_path());
            match vault_dir {
                Some(dir) => {
                    let rep = sync_vault(ledger, &dir).await?;
                    writeln!(
                        out,
                        "curated: {curated_n} | vault ({}): indexed={} unchanged={} removed={} skipped={} ({} ms)",
                        dir.display(),
                        rep.indexed,
                        rep.unchanged,
                        rep.removed,
                        rep.skipped,
                        start.elapsed().as_millis()
                    )?;
                }
                None => {
                    writeln!(
                        out,
                        "curated: {curated_n} | vault: not configured (set vault_path in config/memory.local.toml)"
                    )?;
                }
            }
        }
        MemoryCommand::Search {
            scope,
            limit,
            query,
        } => {
            let hits = search_memory(ledger, &query, scope.as_deref(), limit).await?;
            print_memory_hits(&hits, out)?;
        }
        MemoryCommand::ImportHermes { from, force } => {
            let src = from
                .or_else(|| memory.hermes_memories_dir())
                .unwrap_or_else(|| {
                    nexus_protocol::os::home_var()
                        .map(|h| PathBuf::from(h).join(".hermes/memories"))
                        .unwrap_or_else(|_| PathBuf::from(".hermes/memories"))
                });
            let rep = memory.curated().import_from_hermes(&src, force)?;
            let synced = memory.curated().sync_to_fts(ledger).await?;
            writeln!(
                out,
                "imported from {}: copied={:?} skipped={:?} missing={:?} (indexed={synced})",
                src.display(),
                rep.copied,
                rep.skipped_existing,
                rep.missing_source
            )?;
        }
        MemoryCommand::Remember { fact } => {
            let added = memory.curated().append_fact(&fact)?;
            let _ = memory.curated().sync_to_fts(ledger).await?;
            if added {
                writeln!(out, "saved to {}", memory.curated().memory_path().display())?;
            } else {
                writeln!(out, "already present (or empty); no change")?;
            }
        }
    }
    Ok(())
}

fn print_memory_hits(hits: &[nexus_ledger::MemoryHit], out: &mut dyn Write) -> anyhow::Result<()> {
    if hits.is_empty() {
        writeln!(out, "no memory matches")?;
        return Ok(());
    }
    for h in hits {
        let snippet = h.snippet.replace('\n', " ");
        writeln!(
            out,
            "[{}] {} ({})\n  {}",
            h.scope,
            h.title,
            h.doc_id,
            snippet.trim()
        )?;
    }
    Ok(())
}

async fn threads_list(ledger: &Ledger, limit: i64, out: &mut dyn Write) -> anyhow::Result<()> {
    let threads = ledger.list_threads(limit).await?;
    if threads.is_empty() {
        writeln!(out, "no threads")?;
        return Ok(());
    }
    writeln!(out, "THREAD_ID  CHANNEL  AUTONOMY  PINNED  TITLE")?;
    for t in threads {
        writeln!(
            out,
            "{}  {}  {}  {}  {}",
            t.thread_id,
            t.channel,
            t.autonomy_mode,
            t.pinned_slot.as_deref().unwrap_or("-"),
            t.title.as_deref().unwrap_or("-")
        )?;
    }
    Ok(())
}

/// Enables (next run recomputed from now, so no backlog fire) or disables a cron.
async fn cron_toggle(
    ledger: &Ledger,
    cron_id: &str,
    enable: bool,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    let job = ledger
        .get_cron_job(cron_id)
        .await?
        .with_context(|| format!("unknown cron `{cron_id}`"))?;
    let next_run_at = if enable {
        nexus_orchestrator::Schedule::parse(&job.schedule_expr)
            .and_then(|s| s.next_after(now(), &job.timezone))
            .map_err(|e| anyhow::anyhow!("bad schedule `{}`: {e}", job.schedule_expr))?
    } else {
        job.next_run_at
    };
    ledger
        .upsert_cron_job(&nexus_ledger::UpsertCronJob {
            cron_id: &job.cron_id,
            name: &job.name,
            kind: job.kind,
            schedule_expr: &job.schedule_expr,
            timezone: &job.timezone,
            project_id: job.project_id.as_deref(),
            role_profile: &job.role_profile,
            prompt_template: &job.prompt_template,
            script_path: job.script_path.as_deref(),
            working_dir: job.working_dir.as_deref(),
            sensitivity: job.sensitivity,
            missed_policy: &job.missed_policy,
            next_run_at,
            enabled: enable,
        })
        .await?;
    writeln!(
        out,
        "cron {cron_id} `{}` {} next_run_at={next_run_at}",
        job.name,
        if enable { "on" } else { "off" }
    )?;
    Ok(())
}

async fn cron_cmd(
    router: Router,
    dlp: DlpRedactor,
    cmd: CronCommand,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    let ledger = router.ledger().clone();
    match cmd {
        CronCommand::List => {
            let jobs = ledger.list_cron_jobs().await?;
            if jobs.is_empty() {
                writeln!(out, "no cron jobs")?;
                return Ok(());
            }
            writeln!(
                out,
                "CRON_ID  ENABLED  KIND  SCHEDULE  ROLE  LAST_STATUS  NAME"
            )?;
            for j in jobs {
                writeln!(
                    out,
                    "{}  {}  {}  {}  {}  {}  {}",
                    j.cron_id,
                    if j.enabled { "on" } else { "off" },
                    j.kind,
                    j.schedule_expr,
                    j.role_profile,
                    j.last_status.as_deref().unwrap_or("-"),
                    j.name
                )?;
            }
        }
        CronCommand::ImportHermes { from } => {
            let path = from.unwrap_or_else(|| {
                nexus_protocol::os::home_var()
                    .map(|h| PathBuf::from(h).join(".hermes/cron/jobs.json"))
                    .unwrap_or_else(|_| PathBuf::from(".hermes/cron/jobs.json"))
            });
            let rep = import_hermes_crons(&ledger, &path, now()).await?;
            writeln!(
                out,
                "imported from {}: total={} scripts={} agents={} skipped={}",
                path.display(),
                rep.total,
                rep.imported_scripts,
                rep.imported_agents,
                rep.skipped
            )?;
        }
        CronCommand::Add {
            name,
            schedule,
            script,
            workdir,
            disabled,
        } => {
            if !script.is_absolute() || !script.is_file() {
                bail!(
                    "script must be an existing absolute path: {}",
                    script.display()
                );
            }
            // Stored absolute: the daemon resolves paths from its own cwd, not ours.
            let workdir = match workdir {
                Some(wd) if wd.is_dir() => Some(nexus_protocol::os::canonicalize(&wd)?),
                Some(wd) => bail!("workdir is not a directory: {}", wd.display()),
                None => None,
            };
            if ledger
                .list_cron_jobs()
                .await?
                .iter()
                .any(|j| j.name == name)
            {
                bail!("a cron named `{name}` already exists");
            }
            let tz = "local";
            let next_run_at = nexus_orchestrator::Schedule::parse(&schedule)
                .and_then(|s| s.next_after(now(), tz))
                .map_err(|e| anyhow::anyhow!("bad schedule `{schedule}`: {e}"))?;
            let cron_id = new_id("crn");
            let script = script.to_string_lossy();
            let workdir = workdir.as_ref().map(|w| w.to_string_lossy());
            ledger
                .upsert_cron_job(&nexus_ledger::UpsertCronJob {
                    cron_id: &cron_id,
                    name: &name,
                    kind: nexus_protocol::CronKind::Script,
                    schedule_expr: &schedule,
                    timezone: tz,
                    project_id: None,
                    role_profile: "script",
                    prompt_template: "",
                    script_path: Some(&script),
                    working_dir: workdir.as_deref(),
                    sensitivity: Sensitivity::Standard,
                    missed_policy: "skip_missed",
                    next_run_at,
                    enabled: !disabled,
                })
                .await?;
            writeln!(
                out,
                "cron {cron_id} `{name}` {} next_run_at={next_run_at}",
                if disabled { "off" } else { "on" }
            )?;
        }
        CronCommand::Enable { cron_id } => cron_toggle(&ledger, &cron_id, true, out).await?,
        CronCommand::Disable { cron_id } => cron_toggle(&ledger, &cron_id, false, out).await?,
        CronCommand::Run { cron_id } => {
            let watchdog = CronWatchdog::new(ledger, Arc::new(router), dlp);
            let rep = watchdog.run_now(&cron_id, now()).await?;
            writeln!(
                out,
                "cron {} ({}) task {} succeeded={}\n{}",
                rep.cron_id, rep.kind, rep.task_id, rep.succeeded, rep.preview
            )?;
        }
    }
    Ok(())
}

async fn approvals_cmd(
    ledger: &Ledger,
    cmd: ApprovalsCommand,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    match cmd {
        ApprovalsCommand::List => {
            let items = ledger.list_pending_approvals().await?;
            if items.is_empty() {
                writeln!(out, "no pending approvals")?;
                return Ok(());
            }
            writeln!(out, "APPROVAL_ID  TASK_ID  TOOL  SUMMARY")?;
            for a in items {
                writeln!(
                    out,
                    "{}  {}  {}  {}",
                    a.approval_id, a.task_id, a.tool_name, a.action_summary
                )?;
            }
        }
        ApprovalsCommand::Approve { approval_id } => {
            if !ledger
                .decide_approval(&approval_id, ApprovalDecision::Approved, "cli")
                .await?
            {
                bail!("approval `{approval_id}` not found or already decided");
            }
            writeln!(out, "approval {approval_id}: APPROVED")?;
        }
        ApprovalsCommand::Reject { approval_id } => {
            if !ledger
                .decide_approval(&approval_id, ApprovalDecision::Rejected, "cli")
                .await?
            {
                bail!("approval `{approval_id}` not found or already decided");
            }
            writeln!(out, "approval {approval_id}: REJECTED")?;
        }
    }
    Ok(())
}

async fn tasks_cmd(
    home: &NexusHome,
    router: Router,
    dlp: DlpRedactor,
    cmd: TasksCommand,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    let ledger = router.ledger().clone();
    match cmd {
        TasksCommand::List { limit } => {
            let tasks = ledger.recent_tasks(limit).await?;
            if tasks.is_empty() {
                writeln!(out, "no tasks")?;
                return Ok(());
            }
            writeln!(out, "TASK_ID  STATUS  ROLE  SLOT  BRANCH  OBJECTIVE")?;
            for t in tasks {
                let obj: String = t.objective.chars().take(48).collect();
                writeln!(
                    out,
                    "{}  {}  {}  {}  {}  {}",
                    t.task_id,
                    t.status,
                    t.role,
                    t.assigned_slot.as_deref().unwrap_or("-"),
                    t.branch_name.as_deref().unwrap_or("-"),
                    obj
                )?;
            }
        }
        TasksCommand::Show { task_id } => {
            let Some(task) = ledger.get_task(&task_id).await? else {
                bail!("task `{task_id}` not found");
            };
            let tree = ledger.list_tasks_by_root(&task.root_task_id).await?;
            writeln!(out, "DAG (root={}):", task.root_task_id)?;
            for n in tree {
                let indent = "  ".repeat(usize::try_from(n.depth.max(0)).unwrap_or(0));
                writeln!(
                    out,
                    "{indent}• {} [{}] role={} slot={} family={} round={}",
                    n.task_id,
                    n.status,
                    n.role,
                    n.assigned_slot.as_deref().unwrap_or("-"),
                    n.author_family.as_deref().unwrap_or("-"),
                    n.review_round
                )?;
            }
            let events = ledger.events_for_task(&task_id).await?;
            writeln!(out, "\nEvents ({}):", events.len())?;
            for e in events {
                writeln!(
                    out,
                    "  #{} {} (in={} out={}) {}",
                    e.seq_id, e.event_type, e.tokens_in, e.tokens_out, e.payload_json
                )?;
            }
        }
        TasksCommand::RunCode {
            project,
            no_merge_gate,
            objective,
        } => {
            let projects = ProjectsConfig::load_optional(&home.config_dir())?;
            let Some(spec) = projects.projects.get(&project) else {
                bail!("unknown project `{project}` (configure in config/projects.local.toml)");
            };
            let task_id = new_id("tsk");
            ledger
                .insert_task(&NewTask {
                    task_id: &task_id,
                    root_task_id: &task_id,
                    parent_task_id: None,
                    role: "coder",
                    objective: &objective,
                    status: TaskStatus::Queued,
                    sensitivity: Sensitivity::Standard,
                })
                .await?;
            ledger
                .set_task_project_and_budget(&task_id, Some(&project), None)
                .await?;
            let orch = DagOrchestrator::new(
                ledger,
                Arc::new(router),
                WorktreeManager::new(home.runtime_dir().join("worktrees")),
                dlp,
            );
            match orch.run_code_task(&task_id, spec, !no_merge_gate).await? {
                CodeTaskOutcome::Done {
                    branch_name,
                    author_family,
                    reviewer_slot,
                    review_rounds,
                    ..
                } => writeln!(
                    out,
                    "task {task_id}: DONE branch={branch_name} author_family={author_family} reviewer={reviewer_slot} rounds={review_rounds}"
                )?,
                CodeTaskOutcome::WaitingApproval {
                    approval_id,
                    branch_name,
                    ..
                } => writeln!(
                    out,
                    "task {task_id}: WAITING_APPROVAL approval={approval_id} branch={branch_name}"
                )?,
                CodeTaskOutcome::SuspendedQuota {
                    stage, resume_at, ..
                } => writeln!(
                    out,
                    "task {task_id}: SUSPENDED_QUOTA stage={stage:?} resume_at={resume_at:?}"
                )?,
                CodeTaskOutcome::Cancelled { .. } => {
                    writeln!(out, "task {task_id}: CANCELLED")?;
                }
                CodeTaskOutcome::Failed { reason, .. } => {
                    bail!("task {task_id} failed: {reason}");
                }
            }
        }
    }
    Ok(())
}

fn worktrees_list(home: &NexusHome, out: &mut dyn Write) -> anyhow::Result<()> {
    let mgr = WorktreeManager::new(home.runtime_dir().join("worktrees"));
    let active = mgr.list_active();
    if active.is_empty() {
        writeln!(out, "no active worktrees")?;
        return Ok(());
    }
    for p in active {
        writeln!(out, "{}", p.display())?;
    }
    Ok(())
}

async fn ask(
    router: &Router,
    args: &AskArgs,
    out: &mut (dyn Write + Send),
    err: &mut dyn Write,
) -> anyhow::Result<()> {
    let ledger = router.ledger();
    let task_id = new_id("tsk");
    let sensitivity = if args.local_only {
        Sensitivity::LocalOnly
    } else {
        Sensitivity::Standard
    };
    ledger
        .insert_task(&NewTask {
            task_id: &task_id,
            root_task_id: &task_id,
            parent_task_id: None,
            role: &args.role,
            objective: &args.prompt,
            status: TaskStatus::Running,
            sensitivity,
        })
        .await?;
    // From here on every failure must end the task FAILED.
    let result = ask_task(router, &task_id, sensitivity, args, out).await;
    let status = if result.is_ok() {
        TaskStatus::Done
    } else {
        TaskStatus::Failed
    };
    let marked = ledger.update_task_status(&task_id, status).await;
    let routed = match result {
        Ok(r) => r,
        Err(e) => {
            if let Err(m) = marked {
                writeln!(err, "error: cannot mark task {task_id} FAILED: {m}")?;
            }
            bail!("task {task_id} failed: {}", describe(&e, now()));
        }
    };
    marked?;
    let usage = routed.response.usage.unwrap_or_default();
    writeln!(
        err,
        "task {task_id} slot {} model {} tokens in {} out {}",
        routed.slot_id, routed.model, usage.input_tokens, usage.output_tokens
    )?;
    Ok(())
}

async fn ask_task(
    router: &Router,
    task_id: &str,
    sensitivity: Sensitivity,
    args: &AskArgs,
    out: &mut (dyn Write + Send),
) -> Result<nexus_router::RoutedResponse, AskError> {
    let payload = json!({
        "role": args.role,
        "sensitivity": sensitivity,
        "live_override": args.slots,
    });
    router
        .ledger()
        .append_event(task_id, EventType::TaskCreated, &payload.to_string())
        .await
        .map_err(RouterError::from)?;
    let query = RouteQuery {
        live_override: Some(args.slots.as_slice()),
        sensitivity,
        ..RouteQuery::role(&args.role)
    };
    let request = ChatRequest {
        messages: vec![Message::user(args.prompt.as_str())],
        ..ChatRequest::default()
    };
    // ponytail: a stdout write error (closed pipe) cannot abort the router
    // call; it is kept and reported once the call returns.
    let mut write_error = None;
    let mut ends_with_newline = true;
    let routed = router
        .call(task_id, &query, &request, &mut |ev| {
            if let StreamEvent::TextDelta(t) = ev
                && write_error.is_none()
                && !t.is_empty()
            {
                ends_with_newline = t.ends_with('\n');
                if let Err(e) = out.write_all(t.as_bytes()).and_then(|()| out.flush()) {
                    write_error = Some(e);
                }
            }
        })
        .await?;
    if let Some(e) = write_error {
        return Err(AskError::Output(e));
    }
    if !ends_with_newline {
        writeln!(out).map_err(AskError::Output)?;
    }
    Ok(routed)
}

enum AskError {
    Router(RouterError),
    Output(io::Error),
}

impl From<RouterError> for AskError {
    fn from(e: RouterError) -> Self {
        Self::Router(e)
    }
}

/// Human-readable failure; lists every attempt when no slot could serve.
fn describe(e: &AskError, now: i64) -> String {
    let e = match e {
        AskError::Output(e) => return format!("cannot write the reply: {e}"),
        AskError::Router(e) => e,
    };
    let RouterError::AllSlotsUnavailable { retry_at, attempts } = e else {
        return e.to_string();
    };
    let mut s = String::from("all slots unavailable");
    for a in attempts {
        s.push_str(&format!("\n  {}: {}", a.slot_id, a.reason));
        if let Some(code) = a.status {
            s.push_str(&format!(" (HTTP {code})"));
        }
        if let Some(t) = a.retry_at {
            s.push_str(&format!(", retry {}", when(t, now)));
        }
    }
    match retry_at {
        Some(t) => s.push_str(&format!("\nearliest retry {}", when(*t, now))),
        None => s.push_str("\nno retry time known"),
    }
    s
}

fn when(at: i64, now: i64) -> String {
    format!("in {}s (epoch {at})", (at - now).max(0))
}

async fn pc_cmd(home: &NexusHome, cmd: PcCommand, out: &mut dyn Write) -> anyhow::Result<()> {
    let policies = PoliciesConfig::load_optional(&home.config_dir())?;
    let policy = nexus_security::PolicyEngine::new(policies);
    match cmd {
        PcCommand::Sysinfo => {
            let info = nexus_pc::collect_sysinfo(&policy, AutonomyMode::Balanced)?;
            writeln!(out, "{}", serde_json::to_string_pretty(&info)?)?;
        }
        PcCommand::Screenshot { display } => {
            let dir = home.runtime_dir().join("artifacts");
            let shot = nexus_pc::capture_screenshot(&policy, &dir, display, AutonomyMode::Balanced)
                .await?;
            writeln!(out, "saved: {} ({} bytes)", shot.path, shot.bytes)?;
        }
    }
    Ok(())
}

async fn browser_cmd(
    home: &NexusHome,
    dlp: DlpRedactor,
    cmd: BrowserCommand,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    let policies = PoliciesConfig::load_optional(&home.config_dir())?;
    let policy = nexus_security::PolicyEngine::new(policies);
    let router = nexus_pc::BrowserRouter::new(
        None,
        None,
        &home.root().join("sidecars/browser-ts/server.ts"),
        &home.runtime_dir().join("sockets/nexus-browser.sock"),
        policy,
        dlp,
    )?;
    match cmd {
        BrowserCommand::Status => {
            match router.extension.status().await {
                Ok(v) => writeln!(out, "track1_extension: reachable ({v})")?,
                Err(e) => writeln!(out, "track1_extension: unreachable ({e})")?,
            }
            writeln!(
                out,
                "track2_public_sidecar: idle (lazy-spawn on demand, 0 MB RAM)"
            )?;
        }
        BrowserCommand::Observe { domain, modal_only } => {
            let res = router
                .execute(
                    nexus_pc::BrowserAction::ObserveAuthenticated { domain, modal_only },
                    AutonomyMode::Balanced,
                )
                .await?;
            writeln!(out, "{}", serde_json::to_string_pretty(&res)?)?;
        }
    }
    Ok(())
}
