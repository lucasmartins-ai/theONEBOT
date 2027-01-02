//! Orchestrator Self-Heal Engine:
//! - Atomic heartbeat file (`runtime/health/heartbeat.json`) for the external
//!   `launchd` watchdog (an external watchdog).
//! - Bounded self-heal event ledger (`runtime/health/heal-events.jsonl`) shared
//!   between daemon internal sweeps and the external watchdog.
//! - Runtime recovery of orphaned `RUNNING` crons, expired slot cooldowns,
//!   conservative 1x auto-retry for transient non-side-effect cron failures,
//!   and IPC-aware supervision of the `nexus-whatsapp` sidecar.
//! - Human-friendly health diagnostics for the simple and advanced dashboards.

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use nexus_ledger::CronJob;
use nexus_orchestrator::CronRunReport;
use nexus_protocol::CircuitState;
use nexus_protocol::{lang::pick, tr};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::state::{DaemonState, now_secs};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
const DAEMON_EVENTS_FILE: &str = "daemon-events.jsonl";
const WATCHDOG_EVENTS_FILE: &str = "watchdog-events.jsonl";

const MAX_HEAL_LOG_LINES: usize = 200;
const TRIM_THRESHOLD_LINES: usize = 260;
const AUTO_RETRY_DELAY_SECS: i64 = 90;
const AUTO_RETRY_COOLDOWN_SECS: i64 = 600;
const MAX_RETRIES_PER_SWEEP: usize = 2;
const OVERDUE_GRACE_SECS: i64 = 300;
const WA_BOOT_GRACE_SECS: i64 = 120;
const WA_DISCONNECT_RESTART_SECS: i64 = 180;
const WA_MANUAL_DISCONNECT_SECS: i64 = 15;
const WA_RESTART_COOLDOWN_SECS: i64 = 300;
const WA_RESTART_WINDOW_SECS: i64 = 1800;
const WA_MAX_RESTARTS_PER_WINDOW: usize = 3;
const WATCHDOG_FRESH_SECS: i64 = 180;
const WORKTREE_GC_INTERVAL_SECS: i64 = 6 * 3600;
const WORKTREE_GC_RETENTION_SECS: i64 = 24 * 3600;
const WORKTREE_GC_MAX_PER_SWEEP: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    AuthManual,
    Transient,
    Permanent,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HealEvent {
    pub ts: i64,
    pub source: String,
    pub kind: String,
    pub target: String,
    pub outcome: String,
    pub message: String,
}

#[derive(Debug, Clone)]
struct PendingRetry {
    cron_id: String,
    name: String,
    due_at: i64,
}

#[derive(Debug)]
struct SelfHealInner {
    last_tick_at: i64,
    last_sweep_at: i64,
    last_worktree_gc_at: i64,
    wa_disconnected_since: Option<i64>,
    wa_restarts: Vec<i64>,
    pending_retries: HashMap<String, PendingRetry>,
    last_retry_at: HashMap<String, i64>,
    active_retry_ids: HashSet<String>,
}

/// Shared self-heal coordinator held by [`DaemonState`].
#[derive(Clone)]
pub struct SelfHealHub {
    health_dir: PathBuf,
    started_at: i64,
    whatsapp_enabled: bool,
    wa_restart_tx: Option<mpsc::Sender<()>>,
    inner: Arc<Mutex<SelfHealInner>>,
    io_lock: Arc<Mutex<()>>,
}

impl SelfHealHub {
    pub fn new(health_dir: PathBuf, whatsapp_enabled: bool) -> Self {
        Self::with_wa_restart(health_dir, whatsapp_enabled, None)
    }

    pub fn with_wa_restart(
        health_dir: PathBuf,
        whatsapp_enabled: bool,
        wa_restart_tx: Option<mpsc::Sender<()>>,
    ) -> Self {
        let now = now_secs();
        Self {
            health_dir,
            started_at: now,
            whatsapp_enabled,
            wa_restart_tx,
            inner: Arc::new(Mutex::new(SelfHealInner {
                last_tick_at: now,
                last_sweep_at: 0,
                last_worktree_gc_at: 0,
                wa_disconnected_since: None,
                wa_restarts: Vec::new(),
                pending_retries: HashMap::new(),
                last_retry_at: HashMap::new(),
                active_retry_ids: HashSet::new(),
            })),
            io_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn health_dir(&self) -> &Path {
        &self.health_dir
    }

    pub fn record_tick(&self, now: i64) {
        if let Ok(mut g) = self.inner.lock() {
            g.last_tick_at = now;
        }
    }

    pub fn last_tick_at(&self) -> i64 {
        self.inner
            .lock()
            .map(|g| g.last_tick_at)
            .unwrap_or(self.started_at)
    }

    /// Evaluates a finished cron run report.
    /// Returns `true` if a conservative 1x auto-retry was scheduled (so callers
    /// can suppress the initial WhatsApp failure alert while recovery runs).
    pub fn on_cron_report(&self, rep: &CronRunReport, now: i64) -> bool {
        if rep.paused {
            return false;
        }
        if rep.succeeded {
            let recovered_after_retry = if let Ok(mut g) = self.inner.lock() {
                g.pending_retries.remove(&rep.cron_id);
                g.active_retry_ids.remove(&rep.cron_id)
            } else {
                false
            };
            if recovered_after_retry {
                self.append_event(HealEvent {
                    ts: now,
                    source: "daemon".into(),
                    kind: "cron_auto_retry".into(),
                    target: rep.name.clone(),
                    outcome: "healed".into(),
                    message: tr!(
                        "Routine `{}` recovered on its own after an extra attempt.",
                        "Rotina `{}` recuperada automaticamente após tentativa extra.",
                        rep.name
                    ),
                });
            }
            return false;
        }

        let kind = classify_cron_failure(&rep.preview);
        if kind != FailureKind::Transient || !is_safe_auto_retry_cron(&rep.name) {
            if let Ok(mut g) = self.inner.lock() {
                g.active_retry_ids.remove(&rep.cron_id);
            }
            return false;
        }

        let scheduled = if let Ok(mut g) = self.inner.lock() {
            // Never auto-retry a failure that came from an auto-retry itself.
            if g.active_retry_ids.remove(&rep.cron_id)
                || g.pending_retries.contains_key(&rep.cron_id)
                || g.last_retry_at
                    .get(&rep.cron_id)
                    .is_some_and(|last| now.saturating_sub(*last) < AUTO_RETRY_COOLDOWN_SECS)
            {
                false
            } else {
                g.pending_retries.insert(
                    rep.cron_id.clone(),
                    PendingRetry {
                        cron_id: rep.cron_id.clone(),
                        name: rep.name.clone(),
                        due_at: now + AUTO_RETRY_DELAY_SECS,
                    },
                );
                true
            }
        } else {
            false
        };

        if scheduled {
            self.append_event(HealEvent {
                ts: now,
                source: "daemon".into(),
                kind: "cron_auto_retry".into(),
                target: rep.name.clone(),
                outcome: "scheduled".into(),
                message: tr!(
                    "Temporary failure in `{}`; another automatic attempt is scheduled in {}s.",
                    "Falha temporária em `{}` detectada; nova tentativa automática agendada em {}s.",
                    rep.name, AUTO_RETRY_DELAY_SECS
                ),
            });
        }
        scheduled
    }

    /// Executes one full safe self-heal pass:
    /// 1. Recovers orphaned `RUNNING` crons not present in `CronWatchdog::in_flight_ids()`.
    /// 2. Runs due transient-failure auto-retries (bounded, non-side-effect crons only).
    /// 3. Clears expired slot cooldowns back to `CLOSED` (never touches `OPEN` auth circuits).
    /// 4. Checks WhatsApp sidecar IPC connectivity and triggers clean respawn if hung.
    /// 5. On manual heal, also dispatches any overdue due crons.
    /// 6. Refreshes atomic `heartbeat.json`.
    pub async fn run_sweep(&self, state: &DaemonState, source: &str, now: i64) -> Vec<HealEvent> {
        let mut actions = Vec::new();
        let is_manual = source == "manual";

        if let Ok(mut g) = self.inner.lock() {
            g.last_sweep_at = now;
        }

        // 1. Recover orphaned RUNNING crons.
        let in_flight = state.watchdog.in_flight_ids();
        let min_age = if is_manual { 45 } else { 120 };
        match state
            .ledger
            .recover_orphaned_running_crons(now, &in_flight, min_age)
            .await
        {
            Ok(recovered) => {
                for (_cron_id, name) in recovered {
                    let ev = HealEvent {
                        ts: now,
                        source: source.to_owned(),
                        kind: "orphan_cron_recovered".into(),
                        target: name.clone(),
                        outcome: "healed".into(),
                        message: tr!(
                            "Routine `{name}` was stuck while running and was released automatically.",
                            "Rotina `{name}` estava travada em execução e foi destravada automaticamente."
                        ),
                    };
                    self.append_event(ev.clone());
                    actions.push(ev);
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "self-heal orphaned cron recovery failed");
            }
        }

        // 2. Dispatch due transient auto-retries onto background tasks so slow
        // scripts NEVER block the 30s heartbeat/cron loop or `/api/v1/health/heal`.
        let due_retries = self.take_due_retries(now, &in_flight, is_manual);
        for retry in due_retries {
            // Re-verify cron is still enabled before announcing or spawning a retry.
            match state.ledger.get_cron_job(&retry.cron_id).await {
                Ok(Some(job)) if job.enabled => {}
                _ => {
                    if let Ok(mut g) = self.inner.lock() {
                        g.active_retry_ids.remove(&retry.cron_id);
                    }
                    continue;
                }
            }

            let start_ev = HealEvent {
                ts: now,
                source: source.to_owned(),
                kind: "cron_auto_retry".into(),
                target: retry.name.clone(),
                outcome: "scheduled".into(),
                message: tr!(
                    "Starting an automatic recovery attempt for `{}`.",
                    "Iniciando tentativa automática de recuperação para `{}`.",
                    retry.name
                ),
            };
            self.append_event(start_ev.clone());
            actions.push(start_ev);

            let hub = self.clone();
            let st = state.clone();
            let src = source.to_owned();
            tokio::spawn(async move {
                match st
                    .watchdog
                    .try_run_auto_retry(&retry.cron_id, now_secs())
                    .await
                {
                    Ok(Some(rep)) => {
                        if rep.succeeded {
                            let _ = hub.on_cron_report(&rep, now_secs());
                        } else {
                            if let Ok(mut g) = hub.inner.lock() {
                                g.active_retry_ids.remove(&retry.cron_id);
                            }
                            let safe_prev = redact_short(&st.dlp, &rep.preview, 140);
                            let msg = tr!(
                                "The automatic attempt on `{}` did not fix it: {safe_prev}",
                                "Tentativa automática em `{}` não resolveu: {safe_prev}",
                                retry.name
                            );
                            hub.append_event(HealEvent {
                                ts: now_secs(),
                                source: src,
                                kind: "cron_auto_retry".into(),
                                target: retry.name.clone(),
                                outcome: "failed".into(),
                                message: msg,
                            });
                            let alert_txt = tr!(
                                "⚠️ Routine `{}` failed even after automatic recovery: {safe_prev}",
                                "⚠️ Rotina `{}` falhou mesmo após auto-recuperação: {safe_prev}",
                                retry.name
                            );
                            st.push_notification(
                                "whatsapp.send_message",
                                json!({ "text": alert_txt }),
                            );
                            st.record_whatsapp_outbound_bg("cron_self_heal", alert_txt);
                        }
                    }
                    Ok(None) => {
                        // Cron was disabled, already running, or concurrency permits were full.
                        // Preserve pending retry (without burning cooldown) if still enabled.
                        let still_enabled = st
                            .ledger
                            .get_cron_job(&retry.cron_id)
                            .await
                            .ok()
                            .flatten()
                            .is_some_and(|j| j.enabled);
                        if let Ok(mut g) = hub.inner.lock() {
                            g.active_retry_ids.remove(&retry.cron_id);
                            g.last_retry_at.remove(&retry.cron_id);
                            if still_enabled {
                                g.pending_retries.insert(
                                    retry.cron_id.clone(),
                                    PendingRetry {
                                        cron_id: retry.cron_id,
                                        name: retry.name,
                                        due_at: now_secs() + 30,
                                    },
                                );
                            }
                        }
                    }
                    Err(e) => {
                        if let Ok(mut g) = hub.inner.lock() {
                            g.active_retry_ids.remove(&retry.cron_id);
                        }
                        hub.append_event(HealEvent {
                            ts: now_secs(),
                            source: src,
                            kind: "cron_auto_retry".into(),
                            target: retry.name.clone(),
                            outcome: "failed".into(),
                            message: tr!(
                                "Error running `{}` again: {e}",
                                "Erro ao reexecutar `{}`: {e}",
                                retry.name
                            ),
                        });
                    }
                }
            });
        }

        // 3. Clear expired slot cooldowns.
        match state.ledger.clear_expired_slot_cooldowns(now).await {
            Ok(cleared) if !cleared.is_empty() => {
                let joined = cleared.join(", ");
                let ev = HealEvent {
                    ts: now,
                    source: source.to_owned(),
                    kind: "slot_cooldown_cleared".into(),
                    target: joined.clone(),
                    outcome: "healed".into(),
                    message: tr!(
                        "Expired quota pause cleared on {} AI(s): {joined}.",
                        "Pausa de cota expirada liberada em {} IA(s): {joined}.",
                        cleared.len()
                    ),
                };
                self.append_event(ev.clone());
                actions.push(ev);
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, "self-heal slot cooldown clear failed");
            }
        }

        // 3b. Reconcile drifted/orphaned swarm nodes (0 LLM tokens).
        match state.swarm_runner.reconcile_swarm_states(min_age).await {
            Ok(healed) => {
                let mut to_wake: Vec<String> = healed
                    .iter()
                    .filter(|a| a.needs_wake())
                    .map(|a| a.swarm_id.clone())
                    .collect();
                to_wake.dedup();
                for swarm_id in to_wake {
                    let Ok(Some(swarm)) = state.ledger.get_swarm(&swarm_id).await else {
                        continue;
                    };
                    let Some(project) = state.resolve_project_spec(&swarm.project_id).await else {
                        continue;
                    };
                    if let Err(e) = state.swarm_runner.wake_swarm(&swarm_id, &project).await {
                        tracing::warn!(swarm_id, error = %e, "could not wake swarm");
                    }
                }
                for act in healed {
                    let ev = HealEvent {
                        ts: now,
                        source: source.to_owned(),
                        kind: act.kind.into(),
                        target: format!("{}/{}", act.swarm_id, act.node_key),
                        outcome: "healed".into(),
                        message: act.message,
                    };
                    self.append_event(ev.clone());
                    actions.push(ev);
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "self-heal swarm reconciliation failed");
            }
        }

        // 4. WhatsApp sidecar IPC connectivity check.
        if self.whatsapp_enabled {
            let connected = state.outbound_tx.receiver_count() > 0;
            if let Some(ev) = self.check_whatsapp_ipc(connected, source, now) {
                self.append_event(ev.clone());
                actions.push(ev);
            }
        }

        // 5. On manual heal, also nudge any due overdue crons immediately,
        // routing their completion reports through self-heal + alerting.
        if is_manual {
            let cb_hub = self.clone();
            let cb_state = state.clone();
            match state
                .watchdog
                .dispatch_due(now, move |rep| {
                    let retry_scheduled = cb_hub.on_cron_report(&rep, now_secs());
                    if !rep.succeeded && !rep.paused && !retry_scheduled {
                        let safe_prev = redact_short(&cb_state.dlp, &rep.preview, 140);
                        cb_hub.append_event(HealEvent {
                            ts: now_secs(),
                            source: "manual".into(),
                            kind: "overdue_cron_failed".into(),
                            target: rep.name.clone(),
                            outcome: "failed".into(),
                            message: tr!(
                                "Overdue routine `{}` failed when it was started: {safe_prev}",
                                "Rotina atrasada `{}` falhou ao ser disparada: {safe_prev}",
                                rep.name
                            ),
                        });
                    }
                })
                .await
            {
                Ok(n) if n > 0 => {
                    let ev = HealEvent {
                        ts: now,
                        source: source.to_owned(),
                        kind: "overdue_crons_dispatched".into(),
                        target: "scheduler".into(),
                        outcome: "healed".into(),
                        message: tr!(
                            "{n} overdue routine(s) started now.",
                            "{n} rotina(s) atrasada(s) colocada(s) em execução agora."
                        ),
                    };
                    self.append_event(ev.clone());
                    actions.push(ev);
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(error = %e, "manual heal dispatch_due failed");
                }
            }
        }

        // Garbage-collect terminal task worktrees (DONE/FAILED/CANCELLED older than 24h)
        // so `runtime/worktrees/tsk_*` never leaks gigabytes on disk.
        let run_gc = is_manual
            || self
                .inner
                .lock()
                .map(|g| now.saturating_sub(g.last_worktree_gc_at) >= WORKTREE_GC_INTERVAL_SECS)
                .unwrap_or(false);
        if run_gc {
            if let Ok(mut g) = self.inner.lock() {
                g.last_worktree_gc_at = now;
            }
            for ev in self.gc_terminal_worktrees(state, source, now).await {
                self.append_event(ev.clone());
                actions.push(ev);
            }
        }

        self.write_heartbeat(state, now).await;
        actions
    }

    async fn gc_terminal_worktrees(
        &self,
        state: &DaemonState,
        source: &str,
        now: i64,
    ) -> Vec<HealEvent> {
        let Some(runtime_dir) = self.health_dir.parent() else {
            return Vec::new();
        };
        let wt_root = runtime_dir.join("worktrees");
        let Ok(entries) = fs::read_dir(&wt_root) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        let mut pruned = 0usize;
        for entry in entries.flatten() {
            if pruned >= WORKTREE_GC_MAX_PER_SWEEP {
                break;
            }
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.starts_with("tsk_") {
                continue;
            }
            let Ok(Some(task)) = state.ledger.get_task(name).await else {
                continue;
            };
            let is_terminal = matches!(
                task.status,
                nexus_protocol::TaskStatus::Done
                    | nexus_protocol::TaskStatus::Failed
                    | nexus_protocol::TaskStatus::Cancelled
            );
            if !is_terminal || now.saturating_sub(task.updated_at) < WORKTREE_GC_RETENTION_SECS {
                continue;
            }
            let Some(repo_root) = Self::parent_repo_of_worktree(&path) else {
                continue;
            };
            // Zero-data-loss guard: never remove a worktree with uncommitted edits OR unmerged commits.
            let dirty_out = tokio::process::Command::new("git")
                .args(["-C", &path.to_string_lossy(), "status", "--porcelain"])
                .output()
                .await
                .ok();
            let is_dirty = match dirty_out {
                Some(ref o) if o.status.success() => {
                    !String::from_utf8_lossy(&o.stdout).trim().is_empty()
                }
                _ => true,
            };
            if is_dirty {
                continue;
            }
            let head_sha = tokio::process::Command::new("git")
                .args(["-C", &path.to_string_lossy(), "rev-parse", "HEAD"])
                .output()
                .await
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .unwrap_or_default();
            if head_sha.is_empty() {
                continue;
            }
            let mut is_merged = false;
            for target_ref in ["HEAD", "origin/main", "main"] {
                let anc = tokio::process::Command::new("git")
                    .args([
                        "-C",
                        &repo_root.to_string_lossy(),
                        "merge-base",
                        "--is-ancestor",
                        &head_sha,
                        target_ref,
                    ])
                    .status()
                    .await;
                if anc.is_ok_and(|s| s.success()) {
                    is_merged = true;
                    break;
                }
            }
            if !is_merged {
                continue;
            }
            let rm_res = tokio::process::Command::new("git")
                .args([
                    "-C",
                    &repo_root.to_string_lossy(),
                    "worktree",
                    "remove",
                    &path.to_string_lossy(),
                ])
                .output()
                .await;
            if rm_res.is_ok_and(|o| o.status.success()) {
                let _ = tokio::process::Command::new("git")
                    .args(["-C", &repo_root.to_string_lossy(), "worktree", "prune"])
                    .output()
                    .await;
                pruned += 1;
                events.push(HealEvent {
                    ts: now,
                    source: source.to_owned(),
                    kind: "worktree_gc".into(),
                    target: name.to_owned(),
                    outcome: "healed".into(),
                    message: tr!(
                        "Removed orphaned worktree `{name}` from finished task.",
                        "Worktree órfão `{name}` de tarefa finalizada removido automaticamente."
                    ),
                });
            }
        }
        events
    }

    fn parent_repo_of_worktree(wt_path: &Path) -> Option<PathBuf> {
        let raw = fs::read_to_string(wt_path.join(".git")).ok()?;
        let gitdir = raw.trim().strip_prefix("gitdir:")?.trim();
        let gitdir_path = Path::new(gitdir);
        let worktrees_dir = gitdir_path.parent()?;
        if worktrees_dir.file_name().and_then(|n| n.to_str()) != Some("worktrees") {
            return None;
        }
        let dot_git = worktrees_dir.parent()?;
        dot_git.parent().map(Path::to_path_buf)
    }

    fn take_due_retries(
        &self,
        now: i64,
        in_flight: &HashSet<String>,
        force_due: bool,
    ) -> Vec<PendingRetry> {
        let Ok(mut g) = self.inner.lock() else {
            return Vec::new();
        };
        let keys: Vec<String> = g
            .pending_retries
            .iter()
            .filter(|(cid, r)| (force_due || r.due_at <= now) && !in_flight.contains(*cid))
            .take(MAX_RETRIES_PER_SWEEP)
            .map(|(cid, _)| cid.clone())
            .collect();
        let mut out = Vec::with_capacity(keys.len());
        for cid in keys {
            if let Some(r) = g.pending_retries.remove(&cid) {
                g.last_retry_at.insert(cid.clone(), now);
                g.active_retry_ids.insert(cid);
                out.push(r);
            }
        }
        out
    }

    fn check_whatsapp_ipc(&self, connected: bool, source: &str, now: i64) -> Option<HealEvent> {
        let is_manual = source == "manual";
        let (should_restart, disconn_secs, rate_limited) = {
            let Ok(mut g) = self.inner.lock() else {
                return None;
            };
            if connected {
                let was_down = g.wa_disconnected_since.take();
                if let Some(since) = was_down {
                    let down_for = now.saturating_sub(since);
                    if down_for >= WA_DISCONNECT_RESTART_SECS {
                        return Some(HealEvent {
                            ts: now,
                            source: source.to_owned(),
                            kind: "whatsapp_reconnected".into(),
                            target: "nexus-whatsapp".into(),
                            outcome: "healed".into(),
                            message: tr!(
                                "WhatsApp connection is back after {}s offline.",
                                "Conexão do WhatsApp restabelecida após {}s fora do ar.",
                                down_for
                            ),
                        });
                    }
                }
                return None;
            }

            let since = *g.wa_disconnected_since.get_or_insert(now);
            let disconn_secs = now.saturating_sub(since);
            let uptime = now.saturating_sub(self.started_at);
            if !is_manual && uptime < WA_BOOT_GRACE_SECS {
                return None;
            }
            let threshold = if is_manual {
                WA_MANUAL_DISCONNECT_SECS
            } else {
                WA_DISCONNECT_RESTART_SECS
            };
            if disconn_secs < threshold {
                return None;
            }

            g.wa_restarts
                .retain(|&ts| now.saturating_sub(ts) <= WA_RESTART_WINDOW_SECS);
            if let Some(&last) = g.wa_restarts.last()
                && now.saturating_sub(last) < WA_RESTART_COOLDOWN_SECS
            {
                return None;
            }
            if g.wa_restarts.len() >= WA_MAX_RESTARTS_PER_WINDOW {
                (false, disconn_secs, true)
            } else {
                (true, disconn_secs, false)
            }
        };

        if rate_limited {
            return Some(HealEvent {
                ts: now,
                source: source.to_owned(),
                kind: "whatsapp_restart_capped".into(),
                target: "nexus-whatsapp".into(),
                outcome: "alert".into(),
                message: tr!(
                    "The WhatsApp sidecar has been disconnected for {}s and reached the limit of automatic restarts. Check the pairing.",
                    "Sidecar WhatsApp desconectado há {}s e atingiu o limite de reinícios automáticos. Verifique o pareamento.",
                    disconn_secs
                ),
            });
        }

        if should_restart
            && let Some(ref tx) = self.wa_restart_tx
            && tx.try_send(()).is_ok()
        {
            // Only charge restart quota & cooldown once the supervisor accepted the signal.
            if let Ok(mut g) = self.inner.lock() {
                g.wa_restarts.push(now);
            }
            return Some(HealEvent {
                ts: now,
                source: source.to_owned(),
                kind: "whatsapp_sidecar_restart".into(),
                target: "nexus-whatsapp".into(),
                outcome: "healed".into(),
                message: tr!(
                    "The WhatsApp sidecar had no IPC connection for {}s; automatic restart triggered.",
                    "Sidecar WhatsApp estava sem conexão IPC há {}s; reinício automático acionado.",
                    disconn_secs
                ),
            });
        }
        None
    }

    /// Writes `runtime/health/heartbeat.json` atomically so the external
    /// `launchd` watchdog can verify liveness without hitting SQLite directly.
    pub async fn write_heartbeat(&self, state: &DaemonState, now: i64) {
        let crons = state.ledger.list_cron_jobs().await.unwrap_or_default();
        let slots = configured_slots(state).await.unwrap_or_default();
        let in_flight = state.watchdog.in_flight_ids();

        let enabled_crons = crons.iter().filter(|c| c.enabled).count();
        let failing_crons = crons
            .iter()
            .filter(|c| c.enabled && c.last_status.as_deref() == Some("FAILED"))
            .count();
        let overdue_crons = crons
            .iter()
            .filter(|c| {
                c.enabled
                    && c.next_run_at > 0
                    && c.next_run_at < now.saturating_sub(OVERDUE_GRACE_SECS)
                    && !in_flight.contains(&c.cron_id)
            })
            .count();
        let open_slots = slots
            .iter()
            .filter(|s| s.circuit_state == CircuitState::Open)
            .count();
        let whatsapp_connected = state.outbound_tx.receiver_count() > 0;

        let payload = json!({
            "pid": std::process::id(),
            "started_at": self.started_at,
            "last_tick_at": self.last_tick_at(),
            "written_at": now,
            "whatsapp_enabled": self.whatsapp_enabled,
            "whatsapp_connected": whatsapp_connected,
            "in_flight_crons": in_flight.len(),
            "enabled_crons": enabled_crons,
            "failing_crons": failing_crons,
            "overdue_crons": overdue_crons,
            "open_slots": open_slots,
        });

        let dir = self.health_dir.clone();
        let io_lock = Arc::clone(&self.io_lock);
        let body = payload.to_string();
        let _ = tokio::task::spawn_blocking(move || {
            let _guard = io_lock.lock();
            if let Err(e) = write_atomic_private(&dir.join("heartbeat.json"), body.as_bytes()) {
                tracing::warn!(error = %e, "failed to write self-heal heartbeat.json");
            }
        })
        .await;
    }

    /// Appends one daemon heal event to `runtime/health/daemon-events.jsonl`
    /// (single-writer file, serialized by `io_lock`, created with mode `0600`)
    /// and compacts it when it grows beyond [`TRIM_THRESHOLD_LINES`].
    pub fn append_event(&self, event: HealEvent) {
        let Ok(_guard) = self.io_lock.lock() else {
            return;
        };
        if let Err(e) = ensure_private_dir(&self.health_dir) {
            tracing::warn!(error = %e, "cannot create health dir");
            return;
        }
        let path = self.health_dir.join(DAEMON_EVENTS_FILE);
        let Ok(line) = serde_json::to_string(&event) else {
            return;
        };

        if let Ok(mut f) = open_append_private(&path) {
            let _ = writeln!(f, "{line}");
        }

        // Periodically compact daemon-owned log to MAX_HEAL_LOG_LINES atomically.
        if let Ok(raw) = fs::read_to_string(&path) {
            let lines: Vec<&str> = raw.lines().filter(|l| !l.trim().is_empty()).collect();
            if lines.len() > TRIM_THRESHOLD_LINES {
                let keep = &lines[lines.len() - MAX_HEAL_LOG_LINES..];
                let mut buf = keep.join("\n");
                buf.push('\n');
                let _ = write_atomic_private(&path, buf.as_bytes());
            }
        }
    }

    /// Reads up to `limit` most recent events (newest first) merged across both
    /// `daemon-events.jsonl` and `watchdog-events.jsonl` (separate writer files
    /// eliminate cross-process compaction races).
    pub fn read_recent_events(&self, limit: usize) -> Vec<HealEvent> {
        let _guard = self.io_lock.lock();
        let mut parsed = Vec::new();
        for fname in [DAEMON_EVENTS_FILE, WATCHDOG_EVENTS_FILE] {
            let path = self.health_dir.join(fname);
            if let Ok(raw) = fs::read_to_string(&path) {
                for line in raw.lines() {
                    if let Ok(ev) = serde_json::from_str::<HealEvent>(line) {
                        parsed.push(ev);
                    }
                }
            }
        }
        // Preserve newest-first order deterministically (reverse insertion order on ties).
        parsed.reverse();
        parsed.sort_by_key(|e| std::cmp::Reverse(e.ts));
        parsed.truncate(limit);
        parsed
    }

    fn watchdog_last_seen(&self) -> Option<i64> {
        let path = self.health_dir.join("watchdog.seen");
        let meta = fs::metadata(&path).ok()?;
        let modified = meta.modified().ok()?;
        let secs = modified
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs() as i64;
        Some(secs)
    }

    /// Safe aggregate liveness summary for unauthenticated `GET /api/v1/health`.
    /// Never exposes cron names, error previews, paths, or secrets.
    pub async fn build_health_summary(
        &self,
        state: &DaemonState,
        now: i64,
    ) -> nexus_ledger::Result<Value> {
        let slots = configured_slots(state).await?;
        let approvals = state.ledger.list_pending_approvals().await?.len();
        let crons = state.ledger.list_cron_jobs().await?;
        let in_flight = state.watchdog.in_flight_ids();

        let enabled: Vec<&CronJob> = crons.iter().filter(|c| c.enabled).collect();
        let failing_crons = enabled
            .iter()
            .filter(|c| c.last_status.as_deref() == Some("FAILED"))
            .count();
        let overdue_crons = enabled
            .iter()
            .filter(|c| {
                c.next_run_at > 0
                    && c.next_run_at < now.saturating_sub(OVERDUE_GRACE_SECS)
                    && !in_flight.contains(&c.cron_id)
            })
            .count();
        let tick_age = now.saturating_sub(self.last_tick_at());
        let wa_connected = state.outbound_tx.receiver_count() > 0;
        let ready_slots = slots
            .iter()
            .filter(|s| s.circuit_state == CircuitState::Closed)
            .count();

        let (active_swarms, failed_swarm_nodes) = match state.ledger.list_recent_swarms(50).await {
            Ok(swarms) => {
                let mut active = 0usize;
                let mut failed = 0usize;
                for sw in swarms {
                    if matches!(
                        sw.status,
                        nexus_protocol::SwarmStatus::Running
                            | nexus_protocol::SwarmStatus::Planning
                            | nexus_protocol::SwarmStatus::AwaitingPlan
                    ) {
                        active += 1;
                    }
                    if sw.status != nexus_protocol::SwarmStatus::Cancelled
                        && let Ok(nodes) = state.ledger.list_swarm_nodes(&sw.swarm_id).await
                    {
                        failed += nodes
                            .iter()
                            .filter(|n| {
                                n.member_state != nexus_protocol::SwarmMemberState::Killed
                                    && n.stage == nexus_protocol::SwarmNodeStage::Failed
                            })
                            .count();
                    }
                }
                (active, failed)
            }
            Err(_) => (0, 0),
        };

        let base_overall = compute_overall(
            tick_age,
            self.whatsapp_enabled,
            wa_connected,
            failing_crons,
            overdue_crons,
            ready_slots,
            slots.len(),
        );
        let overall = if base_overall == "healthy" && failed_swarm_nodes > 0 {
            "degraded"
        } else {
            base_overall
        };

        Ok(json!({
            "status": "ok",
            "overall": overall,
            "uptime_secs": now.saturating_sub(self.started_at),
            "last_tick_age_secs": tick_age,
            "slots": slots.len(),
            "ready_slots": ready_slots,
            "pending_approvals": approvals,
            "enabled_crons": enabled.len(),
            "failing_crons": failing_crons,
            "overdue_crons": overdue_crons,
            "active_swarms": active_swarms,
            "failed_swarm_nodes": failed_swarm_nodes,
            "whatsapp_enabled": self.whatsapp_enabled,
            "whatsapp_connected": wa_connected,
        }))
    }

    /// Rich authenticated health report for `GET /api/v1/health/details` and
    /// `POST /api/v1/health/heal`.
    pub async fn build_health_details(
        &self,
        state: &DaemonState,
        now: i64,
    ) -> nexus_ledger::Result<Value> {
        let slots = configured_slots(state).await?;
        let approvals = state.ledger.list_pending_approvals().await?.len();
        let crons = state.ledger.list_cron_jobs().await?;
        let in_flight = state.watchdog.in_flight_ids();

        let enabled: Vec<&CronJob> = crons.iter().filter(|c| c.enabled).collect();
        let mut ok_count = 0usize;
        let mut running_count = 0usize;
        let mut failing_count = 0usize;
        let mut interrupted_count = 0usize;
        let mut scheduled_count = 0usize;
        let mut overdue_count = 0usize;
        let mut issues: Vec<Value> = Vec::new();

        let pending_retry_ids: HashSet<String> = self
            .inner
            .lock()
            .map(|g| g.pending_retries.keys().cloned().collect())
            .unwrap_or_default();

        for c in &enabled {
            let is_overdue = c.next_run_at > 0
                && c.next_run_at < now.saturating_sub(OVERDUE_GRACE_SECS)
                && !in_flight.contains(&c.cron_id);
            if is_overdue {
                overdue_count += 1;
            }
            match c.last_status.as_deref() {
                Some("DONE") => ok_count += 1,
                Some("RUNNING") => running_count += 1,
                Some("FAILED") => {
                    failing_count += 1;
                    let preview = c.last_output_preview.as_deref().unwrap_or("");
                    let safe_preview = redact_short(&state.dlp, preview, 260);
                    let failure_kind = classify_cron_failure(&safe_preview);
                    let (summary_pt, action_pt) =
                        humanize_cron_issue(&c.name, "FAILED", &safe_preview, failure_kind);
                    issues.push(json!({
                        "cron_id": c.cron_id,
                        "name": c.name,
                        "status": "FAILED",
                        "failure_kind": failure_kind,
                        "severity": if failure_kind == FailureKind::AuthManual { "action_required" } else { "warning" },
                        "auto_retry_pending": pending_retry_ids.contains(&c.cron_id),
                        "can_auto_retry": failure_kind == FailureKind::Transient && is_safe_auto_retry_cron(&c.name),
                        "summary": summary_pt,
                        "suggested_action": action_pt,
                        "last_run_at": c.last_run_at,
                        "next_run_at": c.next_run_at,
                        "raw_preview": safe_preview,
                    }));
                }
                Some("INTERRUPTED") => {
                    interrupted_count += 1;
                    let preview = c.last_output_preview.as_deref().unwrap_or("");
                    let safe_preview = redact_short(&state.dlp, preview, 200);
                    let (summary_pt, action_pt) = humanize_cron_issue(
                        &c.name,
                        "INTERRUPTED",
                        &safe_preview,
                        FailureKind::Transient,
                    );
                    issues.push(json!({
                        "cron_id": c.cron_id,
                        "name": c.name,
                        "status": "INTERRUPTED",
                        "failure_kind": FailureKind::Transient,
                        "severity": "info",
                        "auto_retry_pending": pending_retry_ids.contains(&c.cron_id),
                        "can_auto_retry": is_safe_auto_retry_cron(&c.name),
                        "summary": summary_pt,
                        "suggested_action": action_pt,
                        "last_run_at": c.last_run_at,
                        "next_run_at": c.next_run_at,
                        "raw_preview": safe_preview,
                    }));
                }
                _ => scheduled_count += 1,
            }

            if is_overdue && c.last_status.as_deref() != Some("FAILED") {
                issues.push(json!({
                    "cron_id": c.cron_id,
                    "name": c.name,
                    "status": "OVERDUE",
                    "failure_kind": FailureKind::Transient,
                    "severity": "warning",
                    "auto_retry_pending": false,
                    "can_auto_retry": true,
                    "summary": tr!("Routine `{}` is past its scheduled time.", "Rotina `{}` atrasou além do horário previsto.", c.name),
                    "suggested_action": pick("Tap Check and fix or Run now.", "Toque em Verificar e corrigir ou em Rodar agora."),
                    "last_run_at": c.last_run_at,
                    "next_run_at": c.next_run_at,
                    "raw_preview": "",
                }));
            }
        }

        let ready_slots = slots
            .iter()
            .filter(|s| s.circuit_state == CircuitState::Closed)
            .count();
        let cooldown_slots = slots
            .iter()
            .filter(|s| {
                matches!(
                    s.circuit_state,
                    CircuitState::Cooldown | CircuitState::HalfOpen
                )
            })
            .count();
        let open_slots = slots
            .iter()
            .filter(|s| s.circuit_state == CircuitState::Open)
            .count();

        let last_tick = self.last_tick_at();
        let tick_age = now.saturating_sub(last_tick);
        let wa_connected = state.outbound_tx.receiver_count() > 0;
        let wa_disconnected_secs = if self.whatsapp_enabled && !wa_connected {
            self.inner
                .lock()
                .ok()
                .and_then(|g| g.wa_disconnected_since)
                .map(|since| now.saturating_sub(since))
                .unwrap_or(0)
        } else {
            0
        };
        let watchdog_last_seen = self.watchdog_last_seen();
        let watchdog_active =
            watchdog_last_seen.is_some_and(|ts| now.saturating_sub(ts) <= WATCHDOG_FRESH_SECS);
        let last_sweep_at = self.inner.lock().map(|g| g.last_sweep_at).unwrap_or(0);
        let recent_heals = self.read_recent_events(20);

        let overall = compute_overall(
            tick_age,
            self.whatsapp_enabled,
            wa_connected,
            failing_count,
            overdue_count,
            ready_slots,
            slots.len(),
        );

        Ok(json!({
            "status": "ok",
            "overall": overall,
            "checked_at": now,
            "uptime_secs": now.saturating_sub(self.started_at),
            "pending_approvals": approvals,
            "daemon": {
                "pid": std::process::id(),
                "started_at": self.started_at,
                "last_tick_at": last_tick,
                "tick_age_secs": tick_age,
                "last_sweep_at": last_sweep_at,
                "watchdog_active": watchdog_active,
                "watchdog_last_seen": watchdog_last_seen,
            },
            "scheduler": {
                "enabled": enabled.len(),
                "ok": ok_count,
                "running": running_count,
                "failing": failing_count,
                "interrupted": interrupted_count,
                "overdue": overdue_count,
                "scheduled": scheduled_count,
                "in_flight": in_flight.len(),
                "pending_retries": pending_retry_ids.len(),
            },
            "whatsapp": {
                "enabled": self.whatsapp_enabled,
                "connected": wa_connected,
                "disconnected_secs": wa_disconnected_secs,
            },
            "slots_summary": {
                "ready": ready_slots,
                "cooldown": cooldown_slots,
                "open": open_slots,
                "total": slots.len(),
            },
            "issues": issues,
            "recent_heals": recent_heals,
        }))
    }
}

/// The ledger keeps a row for every account ever used; only the ones in the
/// configuration say something about health now.
async fn configured_slots(
    state: &DaemonState,
) -> nexus_ledger::Result<Vec<nexus_ledger::SlotHealth>> {
    let mut slots = state.ledger.all_slot_health().await?;
    let cfg = state.router.config();
    slots.retain(|s| cfg.accounts.slots.contains_key(&s.slot_id));
    Ok(slots)
}

fn compute_overall(
    tick_age_secs: i64,
    whatsapp_enabled: bool,
    whatsapp_connected: bool,
    failing_crons: usize,
    overdue_crons: usize,
    ready_slots: usize,
    total_slots: usize,
) -> &'static str {
    if tick_age_secs > 180 || (total_slots > 0 && ready_slots == 0) {
        return "critical";
    }
    if (whatsapp_enabled && !whatsapp_connected) || failing_crons > 0 || overdue_crons > 0 {
        return "degraded";
    }
    "healthy"
}

/// Classifies a cron failure output to decide whether conservative auto-retry is
/// appropriate or if human credential/business intervention is needed.
pub fn classify_cron_failure(output: &str) -> FailureKind {
    let lower = output.to_ascii_lowercase();
    let auth_markers = [
        "code 190",
        "(code 190",
        "error validating access token",
        "session has been invalidated",
        "token expirado",
        "token invalido",
        "token inválido",
        "not logged in",
        "login required",
        "invalid_grant",
        "authentication failed",
        "unauthorized",
        "http 401",
        "status 401",
    ];
    if auth_markers.iter().any(|m| lower.contains(m)) {
        return FailureKind::AuthManual;
    }

    let transient_markers = [
        "timed out",
        "timeout",
        "database is locked",
        "sqlite_busy",
        "connection reset",
        "connection refused",
        "broken pipe",
        "temporary failure",
        "name resolution",
        "econnreset",
        "etimedout",
        "network is unreachable",
        "http 502",
        "http 503",
        "http 504",
        "http 429",
        "502 bad gateway",
        "503 service unavailable",
        "504 gateway timeout",
        "rate limit",
        "exit some(75)",
        "exit 75",
        "tls handshake",
        "ssl",
    ];
    if transient_markers.iter().any(|m| lower.contains(m)) {
        return FailureKind::Transient;
    }

    FailureKind::Permanent
}

/// Strict opt-in allowlist for conservative automatic cron retries.
/// Only crons whose name clearly identifies an idempotent read-only/monitor/
/// backup/sync job AND contains zero mutating/outbound keywords may auto-retry.
/// Unknown or billing/send/publish crons fail closed (manual retry only).
pub fn is_safe_auto_retry_cron(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let forbidden = [
        "send",
        "outreach",
        "publish",
        "post",
        "dm",
        "reply",
        "broadcast",
        "email",
        "dispatch",
        "sdr",
        "followup",
        "follow-up",
        "briefing",
        "reminder",
        "alert",
        "charge",
        "billing",
        "pay",
        "renew",
        "renovar",
        "delete",
        "drop",
        "deploy",
        "migrate",
    ];
    if forbidden.iter().any(|k| lower.contains(k)) {
        return false;
    }
    let idempotent_allowlist = [
        "health",
        "watch",
        "check",
        "monitor",
        "prices",
        "sync",
        "backup",
        "selfheal",
        "self-heal",
        "dryrun",
        "dry-run",
        "sweep",
        "research",
        "score",
        "retention",
        "audit",
        "radar",
        "status",
    ];
    idempotent_allowlist.iter().any(|k| lower.contains(k))
}

/// Produces a concise, human-readable summary and suggested action (in the current language) for
/// non-technical users viewing the Health Hub on mobile.
pub fn humanize_cron_issue(
    name: &str,
    status: &str,
    preview: &str,
    failure_kind: FailureKind,
) -> (String, String) {
    let lower = preview.to_ascii_lowercase();
    let name_lower = name.to_ascii_lowercase();

    if status == "INTERRUPTED" {
        return (
            pick(
                "Routine interrupted by a restart or a hang, and already released.",
                "Rotina interrompida durante reinício ou travamento e já destravada.",
            )
            .into(),
            pick(
                "It runs again at the next scheduled time, or tap Run now.",
                "Roda de novo no próximo horário ou toque em Rodar agora.",
            )
            .into(),
        );
    }

    if failure_kind == FailureKind::AuthManual {
        if lower.contains("code 190")
            || name_lower.contains("ig-")
            || name_lower.contains("instagram")
            || name_lower.contains("meta")
        {
            return (
                pick("The Instagram/Meta token expired or was revoked.", "Token do Instagram/Meta expirou ou foi revogado.").into(),
                pick("Generate a new token in the Meta App Dashboard and update it in the routine's .env file.", "Gerar um novo token no Meta App Dashboard e atualizar o arquivo .env da rotina.").into(),
            );
        }
        return (
            pick(
                "A session or credential expired in this routine.",
                "Sessão ou credencial expirou nesta rotina.",
            )
            .into(),
            pick(
                "Sign in again or renew the token of this service to get back to normal.",
                "Refazer login ou renovar o token deste serviço para voltar ao normal.",
            )
            .into(),
        );
    }

    if failure_kind == FailureKind::Transient {
        return (
            pick(
                "Temporary problem: network, timeout or busy database.",
                "Oscilação temporária de rede, tempo limite ou banco ocupado.",
            )
            .into(),
            if !is_safe_auto_retry_cron(name) {
                pick(
                    "No automatic resend, for safety; tap Try again if you need it.",
                    "Sem reenvio automático por segurança; toque em Tentar novamente se precisar.",
                )
                .into()
            } else {
                pick("theONEBOT tries to recover on its own; you can also tap Try again.", "O theONEBOT tenta recuperar automaticamente; você também pode tocar em Tentar novamente.")
                    .into()
            },
        );
    }

    if lower.contains("youtube") || lower.contains("video") || lower.contains(".mp4") {
        return (
            pick(
                "Failed to publish or process a video in this routine.",
                "Falha ao publicar ou processar um vídeo nesta rotina.",
            )
            .into(),
            pick(
                "Check the details below and try running it again.",
                "Verifique os detalhes abaixo e tente rodar novamente.",
            )
            .into(),
        );
    }

    let cleaned = preview
        .trim()
        .trim_start_matches("exit Some(1):")
        .trim_start_matches("exit Some(2):")
        .trim();
    let one_line: String = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let clipped: String = one_line.chars().take(120).collect();
    if clipped.is_empty() {
        (
            pick(
                "The routine ended with an error on its last run.",
                "A rotina terminou com erro na última execução.",
            )
            .into(),
            pick(
                "Tap Try again or ask for help in Chat.",
                "Toque em Tentar novamente ou peça ajuda no Chat.",
            )
            .into(),
        )
    } else {
        (
            clipped,
            pick(
                "Tap Try again or open the technical details.",
                "Toque em Tentar novamente ou abra os detalhes técnicos.",
            )
            .into(),
        )
    }
}

fn redact_short(dlp: &nexus_security::DlpRedactor, text: &str, max_chars: usize) -> String {
    let safe = match dlp.redact(text) {
        Ok(r) => r.text,
        Err(_) => pick("[content blocked by DLP]", "[conteúdo bloqueado por DLP]").to_owned(),
    };
    let mut iter = safe.chars();
    let mut out: String = iter.by_ref().take(max_chars).collect();
    if iter.next().is_some() {
        out.push('…');
    }
    out
}

fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let mut b = fs::DirBuilder::new();
        b.recursive(true).mode(0o700);
        b.create(dir)?;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir)
    }
}

fn open_append_private(path: &Path) -> std::io::Result<fs::File> {
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

fn write_atomic_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        ensure_private_dir(parent)?;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(
        ".{}.tmp.{}.{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("health"),
        std::process::id(),
        seq
    );
    let tmp_path = path.with_file_name(tmp_name);
    {
        let mut opts = OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp_path, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_protocol::CronKind;

    fn sample_rep(cron_id: &str, name: &str, succeeded: bool, preview: &str) -> CronRunReport {
        CronRunReport {
            cron_id: cron_id.into(),
            name: name.into(),
            kind: CronKind::Script,
            task_id: "tsk_1".into(),
            succeeded,
            paused: false,
            preview: preview.into(),
            actionable_alert: None,
        }
    }

    #[test]
    fn classifies_auth_transient_and_permanent_failures() {
        assert_eq!(
            classify_cron_failure(
                "exit Some(1): could not load the page -> Error validating access token: The session has been invalidated (code 190)"
            ),
            FailureKind::AuthManual
        );
        assert_eq!(
            classify_cron_failure("exit Some(1): sqlite3.OperationalError: database is locked"),
            FailureKind::Transient
        );
        assert_eq!(
            classify_cron_failure("script timed out after 2400s"),
            FailureKind::Transient
        );
        assert_eq!(
            classify_cron_failure("exit Some(75): all slots in cooldown"),
            FailureKind::Transient
        );
        assert_eq!(
            classify_cron_failure("script not found: /missing/file.sh"),
            FailureKind::Permanent
        );
    }

    #[test]
    fn opt_in_allowlist_blocks_unknown_and_side_effect_crons() {
        assert!(!is_safe_auto_retry_cron("instagram-dm-check"));
        assert!(!is_safe_auto_retry_cron("newsletter-send"));
        assert!(!is_safe_auto_retry_cron("invoice-daily"));
        assert!(!is_safe_auto_retry_cron("support-auto-reply"));
        assert!(!is_safe_auto_retry_cron("renew-domain"));
        assert!(!is_safe_auto_retry_cron("unknown-custom-job"));
        assert!(is_safe_auto_retry_cron("backup-files"));
        assert!(is_safe_auto_retry_cron("shop-prices"));
        assert!(is_safe_auto_retry_cron("gateway-selfheal"));

        let tmp = tempfile::tempdir().unwrap();
        let hub = SelfHealHub::new(tmp.path().join("health"), false);
        let now = 1_700_000_000;

        // Side-effect or unknown cron with transient error must NOT schedule auto-retry.
        let rep_send = sample_rep("c_send", "newsletter-send", false, "connection reset");
        assert!(!hub.on_cron_report(&rep_send, now));
        let rep_unknown = sample_rep("c_bill", "renew-domain", false, "timeout");
        assert!(!hub.on_cron_report(&rep_unknown, now));

        // Read-only cron with auth error must NOT schedule auto-retry.
        let rep_auth = sample_rep(
            "c_auth",
            "instagram-token-watch",
            false,
            "code 190 token invalido",
        );
        assert!(!hub.on_cron_report(&rep_auth, now));

        // Allowlisted read-only cron with transient error schedules exactly 1 retry.
        let rep_ok_retry = sample_rep(
            "c_prices",
            "shop-prices",
            false,
            "HTTP 503 service unavailable",
        );
        assert!(hub.on_cron_report(&rep_ok_retry, now));
        // Second report while pending does not double-schedule.
        assert!(!hub.on_cron_report(&rep_ok_retry, now + 10));

        let in_flight = HashSet::new();
        assert!(hub.take_due_retries(now + 30, &in_flight, false).is_empty());
        let due = hub.take_due_retries(now + 100, &in_flight, false);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].cron_id, "c_prices");

        // If the retry itself fails, must NOT schedule another immediate retry.
        assert!(!hub.on_cron_report(&rep_ok_retry, now + 110));
    }

    #[test]
    fn whatsapp_ipc_restart_respects_grace_threshold_cooldown_and_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let (tx, mut rx) = mpsc::channel(4);
        let mut hub = SelfHealHub::with_wa_restart(tmp.path().join("health"), true, Some(tx));
        hub.started_at = 1_000;

        // Within boot grace (< 120s): never restarts.
        assert!(hub.check_whatsapp_ipc(false, "daemon", 1_050).is_none());
        assert!(rx.try_recv().is_err());

        // Past boot grace, but disconnected < 180s from first observation (1050 -> 1200 = 150s).
        assert!(hub.check_whatsapp_ipc(false, "daemon", 1_200).is_none());

        // Disconnected >= 180s (1050 -> 1250 = 200s): restarts once.
        let ev1 = hub.check_whatsapp_ipc(false, "daemon", 1_250).unwrap();
        assert_eq!(ev1.kind, "whatsapp_sidecar_restart");
        assert!(rx.try_recv().is_ok());

        // Inside 300s cooldown: suppressed.
        assert!(hub.check_whatsapp_ipc(false, "daemon", 1_400).is_none());

        // 2nd & 3rd restarts after cooldowns succeed.
        assert_eq!(
            hub.check_whatsapp_ipc(false, "daemon", 1_600).unwrap().kind,
            "whatsapp_sidecar_restart"
        );
        assert!(rx.try_recv().is_ok());
        assert_eq!(
            hub.check_whatsapp_ipc(false, "daemon", 1_950).unwrap().kind,
            "whatsapp_sidecar_restart"
        );
        assert!(rx.try_recv().is_ok());

        // 4th attempt inside 30 min window trips cap and alerts instead of looping.
        let capped = hub.check_whatsapp_ipc(false, "daemon", 2_300).unwrap();
        assert_eq!(capped.kind, "whatsapp_restart_capped");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn heal_event_log_persists_trims_and_reads_newest_first() {
        let tmp = tempfile::tempdir().unwrap();
        let hub = SelfHealHub::new(tmp.path().join("health"), false);
        for i in 0..270 {
            hub.append_event(HealEvent {
                ts: 1_700_000_000 + i,
                source: "daemon".into(),
                kind: "test".into(),
                target: format!("job-{i}"),
                outcome: "healed".into(),
                message: format!("event {i}"),
            });
        }
        let recent = hub.read_recent_events(5);
        assert_eq!(recent.len(), 5);
        assert_eq!(recent[0].target, "job-269");
        assert_eq!(recent[4].target, "job-265");

        let raw = fs::read_to_string(tmp.path().join("health/daemon-events.jsonl")).unwrap();
        assert!(raw.lines().count() <= TRIM_THRESHOLD_LINES);
    }

    #[test]
    fn humanizes_instagram_code_190_clearly() {
        let (summary, action) = humanize_cron_issue(
            "instagram-dm-check",
            "FAILED",
            "Error validating access token (code 190)",
            FailureKind::AuthManual,
        );
        assert!(summary.contains("Instagram"));
        assert!(action.contains("Meta App Dashboard"));
    }
}
