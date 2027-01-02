//! nexus-os daemon entry point: HTTP API (`127.0.0.1:4747`), authenticated
//! Unix Socket IPC (`runtime/sockets/nexus-ipc.sock`), durable Cron Watchdog,
//! and optional WhatsApp sidecar supervisor.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use nexus_daemon::http::serve_http;
use nexus_daemon::ipc::{generate_ipc_token, load_or_create_dashboard_token, serve_ipc};
use nexus_daemon::mcp::McpBridge;
use nexus_daemon::preferences::load_language;
use nexus_daemon::pty_hub::PtyHub;
use nexus_daemon::self_heal::SelfHealHub;
use nexus_daemon::state::{DaemonState, now_secs};
use nexus_daemon::supervisor::supervise_sidecar_with_restart;
use nexus_harness::{WorktreeManager, register_cli_drivers};
use nexus_ledger::Ledger;
use nexus_memory::MemoryEngine;
use nexus_orchestrator::{
    AgentCronOutcome, CronRunReport, CronWatchdog, DagOrchestrator, SwarmRunner,
};
use nexus_protocol::lang::{self, pick};
use nexus_protocol::tr;
use nexus_protocol::{
    AutonomyMode, Config, McpConfig, MemoryConfig, NexusHome, PoliciesConfig, ProjectsConfig,
    TaskStatus,
};
use nexus_router::Router;
use nexus_security::{DlpRedactor, KeyringStore, PolicyEngine};
use serde_json::json;
use tokio::sync::{broadcast, watch};

const CRON_ALERT_COOLDOWN: Duration = Duration::from_secs(6 * 3600);
const CRON_ALERT_MAX_PREVIEW_CHARS: usize = 220;
const CRON_SHUTDOWN_DRAIN_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone)]
struct CronAlertEntry {
    last_alerted_at: Instant,
    suppressed_since_alert: u32,
}

/// Deduplicates and rate-limits WhatsApp failure alerts per `cron_id` using
/// monotonic time so a broken frequent cron never floods the user's phone.
#[derive(Debug)]
struct CronAlertLimiter {
    cooldown: Duration,
    failing: HashMap<String, CronAlertEntry>,
}

fn redact_field(dlp: &DlpRedactor, text: &str) -> String {
    match dlp.redact(text) {
        Ok(r) => r.text,
        Err(_) => pick("[content blocked by DLP]", "[conteúdo bloqueado por DLP]").to_owned(),
    }
}

impl CronAlertLimiter {
    fn new(cooldown: Duration) -> Self {
        Self {
            cooldown,
            failing: HashMap::new(),
        }
    }

    /// Evaluates a cron report and delivers a WhatsApp message via `deliver`
    /// only when appropriate. Cooldown/recovery state only advances if
    /// `deliver` returns `true` (at least one sidecar received the broadcast).
    fn handle_report<F>(
        &mut self,
        rep: &CronRunReport,
        now: Instant,
        dlp: &DlpRedactor,
        mut deliver: F,
    ) where
        F: FnMut(String) -> bool,
    {
        let safe_name = redact_field(dlp, &rep.name);
        if rep.paused {
            if let Some(alert) = rep.actionable_alert.as_deref() {
                let safe_alert = redact_field(dlp, alert);
                let _ = deliver(format!("⚠️ `{safe_name}`\n{safe_alert}"));
            }
            return;
        }
        if rep.succeeded {
            if self.failing.contains_key(&rep.cron_id) {
                let msg = tr!(
                    "✅ Cron `{safe_name}` is back to normal.",
                    "✅ Cron `{safe_name}` voltou ao normal."
                );
                if deliver(msg) {
                    self.failing.remove(&rep.cron_id);
                }
            }
            if let Some(alert) = rep.actionable_alert.as_deref() {
                let safe_alert = redact_field(dlp, alert);
                let _ = deliver(format!("⚠️ `{safe_name}`\n{safe_alert}"));
            }
            return;
        }

        let safe_preview = redact_field(dlp, &rep.preview);
        let one_line: String = safe_preview
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let mut iter = one_line.chars();
        let mut summary: String = iter.by_ref().take(CRON_ALERT_MAX_PREVIEW_CHARS).collect();
        if iter.next().is_some() {
            summary.push('…');
        }

        match self.failing.get_mut(&rep.cron_id) {
            None => {
                let msg = tr!(
                    "⚠️ Cron `{safe_name}` failed: {summary}\n_(muted for 6h if it keeps failing; see `/crons failed`)_",
                    "⚠️ Cron `{safe_name}` falhou: {summary}\n_(silenciado por 6h se persistir; veja `/crons failed`)_"
                );
                if deliver(msg) {
                    self.failing.insert(
                        rep.cron_id.clone(),
                        CronAlertEntry {
                            last_alerted_at: now,
                            suppressed_since_alert: 0,
                        },
                    );
                }
            }
            Some(entry) => {
                if now.saturating_duration_since(entry.last_alerted_at) < self.cooldown {
                    entry.suppressed_since_alert = entry.suppressed_since_alert.saturating_add(1);
                    if let Some(alert) = rep.actionable_alert.as_deref() {
                        let safe_alert = redact_field(dlp, alert);
                        let _ = deliver(format!("⚠️ `{safe_name}`\n{safe_alert}"));
                    }
                } else {
                    let suppressed = entry.suppressed_since_alert;
                    let extra = if suppressed > 0 {
                        tr!(" (+{suppressed} hidden)", " (+{suppressed} ocultadas)")
                    } else {
                        String::new()
                    };
                    let msg = tr!(
                        "⚠️ Cron `{safe_name}` keeps failing{extra}: {summary}",
                        "⚠️ Cron `{safe_name}` continua falhando{extra}: {summary}"
                    );
                    if deliver(msg) {
                        entry.suppressed_since_alert = 0;
                        entry.last_alerted_at = now;
                    }
                }
            }
        }
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();

    let home = NexusHome::from_env()?;
    let config = Config::load(&home.config_dir())?;
    let mem_cfg = MemoryConfig::load_optional(&home.config_dir())?;
    let policies = PoliciesConfig::load_optional(&home.config_dir())?;
    let projects = ProjectsConfig::load_optional(&home.config_dir())?;
    let mcp_cfg = McpConfig::load_optional(&home.config_dir())?;

    let runtime = home.runtime_dir();
    tokio::fs::create_dir_all(&runtime).await?;
    // Chats, logs and the access token live here: other accounts stay out.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700))?;
    }
    // Subscription readings survive restarts (the quota panel reads them).
    nexus_harness::quota_probe::init_claude_store(runtime.join("quota").join("claude.json"));
    let db_path = runtime.join("ledger.db");
    let ledger = Ledger::open(&db_path).await?;
    match load_language(&ledger).await {
        Ok(Some(language)) => lang::set(language),
        Ok(None) => {}
        Err(e) => tracing::warn!(error = %e, "stored language unreadable; using English"),
    }

    let mut router = Router::new(config, ledger.clone(), Arc::new(KeyringStore)).await?;
    register_cli_drivers(&mut router);
    let router = Arc::new(router);

    let dlp = DlpRedactor::new(policies.dlp.clone());
    let memory =
        MemoryEngine::new(ledger.clone(), runtime.join("memory"), mem_cfg).with_dlp(dlp.clone());
    // Keep the vault/curated FTS index fresh. Before this, sync only ran on
    // `memory.write_vault` or the CLI, so recall served notes 8+ days old.
    // The sync is incremental (hash/mtime), so a 10-minute tick is cheap.
    {
        let mem_sync = memory.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(600));
            loop {
                tick.tick().await;
                match mem_sync.sync_all().await {
                    Ok(Some(report)) => tracing::debug!(?report, "memory vault sync"),
                    Ok(None) => {}
                    Err(e) => tracing::warn!(error = %e, "memory vault sync failed"),
                }
            }
        });
    }
    let policy = PolicyEngine::new(policies.clone());
    let state_slot: Arc<OnceLock<DaemonState>> = Arc::new(OnceLock::new());
    let cron_state_ref = Arc::clone(&state_slot);
    let watchdog = CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone())
        .with_agent_runner(Arc::new(move |job, task_id, prompt| {
            let slot_ref = Arc::clone(&cron_state_ref);
            Box::pin(async move {
                let Some(st) = slot_ref.get().cloned() else {
                    return Err("daemon state not initialized".to_owned());
                };
                let req = nexus_daemon::agent::AgentRunRequest {
                    existing_task_id: Some(task_id),
                    root_task_id: None,
                    depth: 0,
                    thread_id: None,
                    role: job.role_profile,
                    explicit_slots: Vec::new(),
                    objective: prompt,
                    autonomy: AutonomyMode::Balanced,
                    max_steps: 8,
                    goal_id: None,
                    notify_whatsapp: true,
                    persist_to_thread: false,
                };
                nexus_daemon::agent::run_autonomous_task(&st, req)
                    .await
                    .map(|out| {
                        if out.is_paused() {
                            let status = if out.waiting_children {
                                TaskStatus::WaitingChildren
                            } else if out.waiting_approval_id.is_some() {
                                TaskStatus::WaitingApproval
                            } else {
                                TaskStatus::SuspendedQuota
                            };
                            AgentCronOutcome::Paused {
                                status,
                                message: out.reply,
                            }
                        } else {
                            AgentCronOutcome::Completed(out.reply)
                        }
                    })
                    .map_err(|e| e.to_string())
            })
        }));
    let orchestrator = DagOrchestrator::new(
        ledger.clone(),
        Arc::clone(&router),
        WorktreeManager::new(runtime.join("worktrees")),
        dlp.clone(),
    );
    let ipc_token = generate_ipc_token();
    let token_path = runtime.join(".daemon-token");
    let dashboard_token = load_or_create_dashboard_token(&token_path)?;
    let (outbound_tx, _) = broadcast::channel(64);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    // Optional WhatsApp Go sidecar supervision flag evaluated early so SelfHealHub
    // can wire IPC-aware restart requests cleanly into the supervisor.
    let start_wa = std::env::var("NEXUS_START_WHATSAPP")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
        || std::env::args().any(|a| a == "--with-whatsapp");
    #[cfg(windows)]
    let start_wa = {
        if start_wa {
            tracing::warn!("the WhatsApp sidecar is not available on Windows; not starting it");
        }
        false
    };
    let (wa_restart_tx, wa_restart_rx) = if start_wa {
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        (Some(tx), Some(rx))
    } else {
        (None, None)
    };
    let self_heal = SelfHealHub::with_wa_restart(runtime.join("health"), start_wa, wa_restart_tx);

    let artifacts_dir = runtime.join("artifacts");
    let mut browser = nexus_pc::BrowserRouter::new(
        None,
        None,
        &home.root().join("sidecars/browser-ts/server.ts"),
        &runtime.join("sockets/nexus-browser.sock"),
        policy.clone(),
        dlp.clone(),
    )?;
    browser.public = browser.public.with_artifacts_dir(artifacts_dir.clone());

    let code_runners = nexus_daemon::state::CodeRunnerHub::new();
    let swarm_live = Arc::new(nexus_daemon::state::DaemonSwarmLiveSink::new(
        ledger.clone(),
        code_runners.clone(),
        dlp.clone(),
    ));
    let swarm_runner = Arc::new(SwarmRunner::new(orchestrator.clone()).with_live_sink(swarm_live));

    let state = DaemonState {
        ledger,
        router,
        memory,
        policy,
        dlp,
        watchdog,
        orchestrator,
        swarm_runner,
        pty_hub: PtyHub::new(),
        code_runners,
        browser,
        mcp: McpBridge::new(mcp_cfg),
        artifacts_dir,
        self_heal,
        stream_tickets: nexus_daemon::state::TicketStore::new(),
        tailscale_sessions: nexus_daemon::state::TailscaleSessionStore::new(),
        remote: nexus_daemon::remote::RemoteAccess::load(runtime.join("remote-access.json")),
        config_dir: home.config_dir(),
        projects,
        policies: policies.clone(),
        ipc_token: ipc_token.clone(),
        dashboard_token,
        outbound_tx,
        shutdown: shutdown_rx.clone(),
    };
    let _ = state_slot.set(state.clone());

    // Boot recovery: clean up orphaned `RUNNING` crons from any prior restart,
    // record boot heal event if any were recovered, write initial heartbeat,
    // and resume interrupted code-pipeline tasks from their last SQLite checkpoint.
    let boot_now = now_secs();
    match state.ledger.recover_stale_running_crons(boot_now).await {
        Ok(0) => {}
        Ok(n) => {
            tracing::info!(
                recovered_crons = n,
                "marked stale RUNNING crons as INTERRUPTED"
            );
            state.self_heal.append_event(nexus_daemon::self_heal::HealEvent {
                ts: boot_now,
                source: "daemon".into(),
                kind: "boot_stale_crons_recovered".into(),
                target: "scheduler".into(),
                outcome: "healed".into(),
                message: tr!(
                    "{n} routine(s) interrupted before the restart were released automatically.",
                    "{n} rotina(s) interrompida(s) antes do reinício foram destravadas automaticamente."
                ),
            });
        }
        Err(e) => tracing::warn!(error = %e, "failed to recover stale RUNNING crons"),
    }
    let orphaned = nexus_daemon::agent::fail_orphaned_tasks_at_boot(&state, boot_now).await;
    if orphaned > 0 {
        tracing::info!(
            failed_tasks = orphaned,
            "marked orphaned RUNNING tasks as FAILED"
        );
        state.self_heal.append_event(nexus_daemon::self_heal::HealEvent {
            ts: boot_now,
            source: "daemon".into(),
            kind: "boot_orphaned_tasks_failed".into(),
            target: "tasks".into(),
            outcome: "healed".into(),
            message: tr!(
                "{orphaned} task(s) stuck running since before the restart were marked as failed.",
                "{orphaned} tarefa(s) presa(s) em execução desde antes do reinício foram marcadas como falha."
            ),
        });
    }
    match state.ledger.pause_active_swarms_at_boot(boot_now).await {
        Ok(ids) if !ids.is_empty() => {
            let count = ids.len();
            tracing::info!(
                paused_swarms = count,
                "marked active swarms as PAUSED at boot"
            );
            state.self_heal.append_event(nexus_daemon::self_heal::HealEvent {
                ts: boot_now,
                source: "daemon".into(),
                kind: "boot_active_swarms_paused".into(),
                target: "swarms".into(),
                outcome: "healed".into(),
                message: tr!(
                    "{count} swarm(s) running before the restart were paused safely.",
                    "{count} swarm(s) em execução antes do reinício foram pausados com segurança."
                ),
            });
        }
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, "failed to pause active swarms at boot"),
    }
    state.self_heal.record_tick(boot_now);
    state.self_heal.write_heartbeat(&state, boot_now).await;
    let loops = nexus_daemon::agent::resume_interrupted_loops_at_boot(&state, boot_now).await;
    if loops > 0 {
        tracing::info!(
            resumed_loops = loops,
            "relaunched agent loops interrupted by the restart"
        );
    }
    spawn_recovery_sweep(state.clone(), "boot", shutdown_rx.clone());

    let socket_path = runtime.join("sockets/nexus-ipc.sock");
    let ipc_state = state.clone();
    let ipc_sock = socket_path.clone();
    let ipc_rx = shutdown_rx.clone();
    let ipc_task = tokio::spawn(async move {
        if let Err(e) = serve_ipc(&ipc_sock, ipc_state, ipc_rx).await {
            tracing::error!(error = %e, "ipc server stopped with error");
        }
    });

    let bind_addr = policies.network.bind_addr.clone();
    let ready_file = runtime.join("daemon.ready");
    let http_state = state.clone();
    let http_rx = shutdown_rx.clone();
    let http_task = tokio::spawn(async move {
        if let Err(e) = serve_http(&bind_addr, &ready_file, http_state, http_rx).await {
            tracing::error!(error = %e, "http server stopped with error");
        }
    });

    // Warm the workspace project/session index immediately after starting listeners
    // so the first dashboard request resolves from memory instead of cold-scanning disk.
    let warm_projects = state.projects.clone();
    tokio::spawn(async move {
        let _ = nexus_daemon::sessions::get_workspace_index(&warm_projects).await;
    });

    // Durable cron watchdog tick loop (every 30s) + internal self-heal sweep (every 60s).
    // Jobs are dispatched onto bounded background tasks so one slow script never blocks
    // other crons, failure alerts are deduplicated per cron_id (6h cooldown), and
    // transient failures on read-only crons get 1 conservative auto-retry before buzzing.
    let cron_state = state.clone();
    let mut cron_rx = shutdown_rx.clone();
    let alert_limiter = Arc::new(Mutex::new(CronAlertLimiter::new(CRON_ALERT_COOLDOWN)));
    let cron_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        let mut tick_count: u64 = 0;
        loop {
            tokio::select! {
                _ = cron_rx.changed() => break,
                _ = interval.tick() => {
                    tick_count = tick_count.wrapping_add(1);
                    let tick_now = now_secs();
                    cron_state.self_heal.record_tick(tick_now);

                    let notify_state = cron_state.clone();
                    let limiter = Arc::clone(&alert_limiter);
                    if let Err(e) = cron_state
                        .watchdog
                        .dispatch_due(tick_now, move |rep| {
                            let retry_scheduled =
                                notify_state.self_heal.on_cron_report(&rep, now_secs());
                            if retry_scheduled {
                                // Give the 90s transient auto-retry a chance to heal silently.
                                return;
                            }
                            if let Ok(mut l) = limiter.lock() {
                                l.handle_report(&rep, Instant::now(), &notify_state.dlp, |text| {
                                    let payload = json!({
                                        "jsonrpc": "2.0",
                                        "method": "whatsapp.send_message",
                                        "params": { "text": text },
                                    })
                                    .to_string();
                                    let sent = notify_state.outbound_tx.send(payload).is_ok();
                                    if sent {
                                        notify_state.record_whatsapp_outbound_bg(
                                            "cron_watchdog",
                                            text.to_owned(),
                                        );
                                    }
                                    sent
                                });
                            }
                        })
                        .await
                    {
                        tracing::warn!(error = %e, "cron watchdog tick failed");
                    }
                    // Every 60s run internal self-heal sweep (also refreshes heartbeat.json);
                    // on alternate 30s ticks refresh heartbeat.json directly.
                    if tick_count.is_multiple_of(2) {
                        let _ = cron_state
                            .self_heal
                            .run_sweep(&cron_state, "daemon", tick_now)
                            .await;
                        nexus_daemon::companion::dispatch_scheduled_pulse(&cron_state).await;
                    } else {
                        cron_state.self_heal.write_heartbeat(&cron_state, tick_now).await;
                    }
                    // Also wake any `SUSPENDED_QUOTA` tasks, due autonomous `goals`,
                    // and event-driven `command_watch` triggers.
                    spawn_recovery_sweep(cron_state.clone(), "quota_wakeup", cron_rx.clone());
                    nexus_daemon::agent::dispatch_due_goals(&cron_state).await;
                    nexus_daemon::agent::dispatch_command_triggers(&cron_state).await;
                }
            }
        }
    });

    // Optional WhatsApp Go sidecar supervision when `NEXUS_START_WHATSAPP=1`.
    let wa_task = if let Some(restart_rx) = wa_restart_rx {
        let bin = home.root().join("sidecars/whatsapp-go/nexus-whatsapp");
        let rx = shutdown_rx.clone();
        Some(tokio::spawn(supervise_sidecar_with_restart(
            "whatsapp-go",
            bin,
            socket_path.clone(),
            ipc_token,
            rx,
            restart_rx,
        )))
    } else {
        None
    };

    tracing::info!(
        db = %db_path.display(),
        http = %policies.network.bind_addr,
        socket = %socket_path.display(),
        whatsapp_sidecar = start_wa,
        "nexus-daemon ready; press Ctrl-C to stop"
    );

    wait_for_shutdown_signal().await;
    tracing::info!("shutting down nexus-daemon");
    let _ = shutdown_tx.send(true);
    let _ = cron_task.await;
    let active_external_ids = state.code_runners.abort_all_external_ids();
    tokio::task::yield_now().await;
    let parked = nexus_daemon::external_resume::park_active_turns_for_restart(
        &state,
        &active_external_ids,
        now_secs(),
    )
    .await;
    if parked > 0 {
        tracing::info!(
            parked_external_turns = parked,
            "parked active external turns for automatic resume after restart"
        );
    }
    state.pty_hub.kill_all();
    state.browser.public.shutdown().await;

    let _ = ipc_task.await;
    let _ = http_task.await;
    let still_running = state.watchdog.drain(CRON_SHUTDOWN_DRAIN_TIMEOUT).await;
    if still_running > 0 {
        tracing::warn!(
            still_running,
            "shutdown timed out waiting for in-flight cron jobs"
        );
    }
    if let Some(t) = wa_task {
        let _ = t.await;
    }
    Ok(())
}

fn spawn_recovery_sweep(
    state: DaemonState,
    trigger: &'static str,
    shutdown_rx: tokio::sync::watch::Receiver<bool>,
) {
    tokio::spawn(async move {
        if *shutdown_rx.borrow() {
            return;
        }
        let agent_resumed = nexus_daemon::agent::sweep_recoverable_agents(&state).await;
        if agent_resumed > 0 {
            tracing::info!(trigger, agent_resumed, "resumed autonomous agent task(s)");
        }
        if *shutdown_rx.borrow() {
            return;
        }
        let items = match state.orchestrator.boot_recovery(now_secs()).await {
            Ok(items) => items,
            Err(e) => {
                tracing::warn!(trigger, error = %e, "recovery scan failed");
                return;
            }
        };
        for item in items {
            if *shutdown_rx.borrow() {
                break;
            }
            // Only auto-resume tasks that have a structured code-pipeline checkpoint
            // and a configured project in `projects.toml`.
            let Some(cp) = item.checkpoint else {
                continue;
            };
            // Swarm worker tasks are managed strictly by SwarmRunner (paused on reboot
            // until explicit resume) and must never be relaunched by generic recovery.
            match state
                .ledger
                .get_swarm_node_by_task_id(&item.task.task_id)
                .await
            {
                Ok(None) => {}
                Ok(Some(node)) => {
                    if trigger == "quota_wakeup"
                        && item.task.status == nexus_protocol::TaskStatus::SuspendedQuota
                        && let Some(id) = item.task.project_id.as_deref()
                        && let Some(project) = state.resolve_project_spec(id).await
                        && let Err(e) = state.swarm_runner.wake_due_node(&node, &project).await
                    {
                        tracing::warn!(error = %e, "swarm quota recovery failed");
                    }
                    continue;
                }
                Err(e) => {
                    tracing::warn!(
                        task_id = %item.task.task_id,
                        error = %e,
                        "skipping recovery: failed to check swarm membership"
                    );
                    continue;
                }
            }
            let Some(proj_id) = item.task.project_id.as_deref() else {
                continue;
            };
            let Some(proj) = state.resolve_project_spec(proj_id).await else {
                tracing::warn!(
                    task_id = %item.task.task_id,
                    project_id = proj_id,
                    "skipping recovery: project not found in config or workspace index"
                );
                continue;
            };
            if trigger == "quota_wakeup" {
                if item.task.status != nexus_protocol::TaskStatus::SuspendedQuota {
                    continue;
                }
                // Atomic claim prevents overlapping sweeps from running two workers
                // on the same worktree.
                match state
                    .ledger
                    .claim_suspended_task(&item.task.task_id, now_secs())
                    .await
                {
                    Ok(true) => {}
                    Ok(false) | Err(_) => continue,
                }
            }
            tracing::info!(
                trigger,
                task_id = %item.task.task_id,
                stage = ?cp.stage,
                "resuming task from checkpoint"
            );
            let _ = state
                .orchestrator
                .run_code_task(&item.task.task_id, &proj, cp.require_merge_approval)
                .await;
        }
    });
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        let watch_parent = std::env::var("NEXUS_WATCH_PARENT_PID")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let initial_ppid = std::os::unix::process::parent_id();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(ref mut s) = sigterm {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
            _ = async {
                if watch_parent && initial_ppid > 1 {
                    let mut check = tokio::time::interval(Duration::from_secs(1));
                    loop {
                        check.tick().await;
                        if std::os::unix::process::parent_id() != initial_ppid {
                            tracing::info!(initial_ppid, "parent process exited; triggering graceful shutdown");
                            break;
                        }
                    }
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        // An error here means nobody can send Ctrl-C, not that somebody did.
        if let Err(e) = tokio::signal::ctrl_c().await {
            tracing::warn!(error = %e, "no Ctrl-C handler");
            std::future::pending::<()>().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_protocol::{CronKind, DlpConfig};

    fn sample_report(cron_id: &str, name: &str, succeeded: bool, preview: &str) -> CronRunReport {
        CronRunReport {
            cron_id: cron_id.to_owned(),
            name: name.to_owned(),
            kind: CronKind::Script,
            task_id: "tsk_test".to_owned(),
            succeeded,
            paused: false,
            preview: preview.to_owned(),
            actionable_alert: None,
        }
    }

    #[test]
    fn cron_alert_limiter_suppresses_repeats_respects_delivery_and_reports_recovery() {
        let dlp = DlpRedactor::new(DlpConfig::default());
        let mut lim = CronAlertLimiter::new(Duration::from_secs(3600));
        let t0 = Instant::now();

        let fail = sample_report("c1", "disk-space-watch", false, "exit 1: db locked");

        // Undelivered alert (e.g. sidecar not connected yet) must NOT start cooldown.
        let mut sent = Vec::new();
        lim.handle_report(&fail, t0, &dlp, |_| false);
        assert!(lim.failing.is_empty());

        // First delivered failure starts cooldown.
        lim.handle_report(&fail, t0 + Duration::from_secs(10), &dlp, |m| {
            sent.push(m);
            true
        });
        assert_eq!(sent.len(), 1);
        assert!(sent[0].contains("failed"));

        // Repeated failures inside the cooldown window must stay silent.
        lim.handle_report(&fail, t0 + Duration::from_secs(480), &dlp, |m| {
            sent.push(m);
            true
        });
        lim.handle_report(&fail, t0 + Duration::from_secs(1200), &dlp, |m| {
            sent.push(m);
            true
        });
        assert_eq!(sent.len(), 1);

        // After cooldown elapses, emit a single reminder with suppressed count.
        lim.handle_report(&fail, t0 + Duration::from_secs(3700), &dlp, |m| {
            sent.push(m);
            true
        });
        assert_eq!(sent.len(), 2);
        assert!(sent[1].contains("+2 hidden"));

        // Recovery clears state and notifies once; subsequent successes are silent.
        let ok = sample_report("c1", "disk-space-watch", true, "(no output)");
        lim.handle_report(&ok, t0 + Duration::from_secs(4000), &dlp, |m| {
            sent.push(m);
            true
        });
        assert_eq!(sent.len(), 3);
        assert!(sent[2].contains("back to normal"));
        lim.handle_report(&ok, t0 + Duration::from_secs(4500), &dlp, |m| {
            sent.push(m);
            true
        });
        assert_eq!(sent.len(), 3);
    }
}
