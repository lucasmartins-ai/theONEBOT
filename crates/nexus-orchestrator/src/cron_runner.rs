//! Durable Cron Watchdog executing both 0-token deterministic scripts and
//! subscription-routed agent prompts with idempotency keys.

use std::collections::HashSet;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nexus_ledger::{CronJob, Ledger, NewTask};
use nexus_memory::prune_output;
use nexus_protocol::{CronKind, EventType, TaskStatus, new_id};
use nexus_router::{ChatRequest, Message, RouteQuery, Router};
use nexus_security::DlpRedactor;
use serde_json::json;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::{Notify, Semaphore};

use crate::schedule::Schedule;
use crate::{OrchestratorError, Result};

const DEFAULT_SCRIPT_TIMEOUT_SECS: u64 = 2400;
const OUTPUT_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_SCRIPT_OUTPUT_BYTES: usize = 64 * 1024;
const PREVIEW_CHARS: usize = 400;
const MAX_CONCURRENT_CRONS: usize = 8;

fn script_timeout() -> Duration {
    let secs = std::env::var("NEXUS_CRON_SCRIPT_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|s| s.clamp(30, 7200))
        .unwrap_or(DEFAULT_SCRIPT_TIMEOUT_SECS);
    Duration::from_secs(secs)
}

struct InFlightGuard {
    set: Arc<Mutex<HashSet<String>>>,
    active: Arc<AtomicUsize>,
    idle_notify: Arc<Notify>,
    cron_id: String,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.set.lock() {
            guard.remove(&self.cron_id);
        }
        if self.active.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.idle_notify.notify_waiters();
        }
    }
}

#[derive(Debug, Clone)]
pub struct CronRunReport {
    pub cron_id: String,
    pub name: String,
    pub kind: CronKind,
    pub task_id: String,
    pub succeeded: bool,
    pub paused: bool,
    pub preview: String,
    pub actionable_alert: Option<String>,
}

fn extract_actionable_alert(output: &str) -> Option<String> {
    let lines: Vec<&str> = output
        .lines()
        .map(str::trim)
        .filter(|l| l.to_ascii_uppercase().contains("ACTION NEEDED"))
        .collect();
    if lines.is_empty() {
        return None;
    }
    let joined = lines.join("\n");
    Some(joined.chars().take(1500).collect())
}

/// Result returned by [`AgentCronRunner`] distinguishing completed runs from
/// asynchronously paused/resumable runs so the watchdog never overwrites an
/// active or paused task status.
#[derive(Debug, Clone)]
pub enum AgentCronOutcome {
    Completed(String),
    Paused {
        status: TaskStatus,
        message: String,
    },
}

/// Optional hook injected by `nexus-daemon` so agent crons run through the full
/// autonomous multi-step tool loop instead of a single-shot prompt.
pub type AgentCronRunner = Arc<
    dyn Fn(
            CronJob,
            String,
            String,
        ) -> Pin<Box<dyn Future<Output = std::result::Result<AgentCronOutcome, String>> + Send>>
        + Send
        + Sync,
>;

#[derive(Clone)]
pub struct CronWatchdog {
    ledger: Ledger,
    router: Arc<Router>,
    dlp: DlpRedactor,
    agent_runner: Option<AgentCronRunner>,
    semaphore: Arc<Semaphore>,
    in_flight: Arc<Mutex<HashSet<String>>>,
    active: Arc<AtomicUsize>,
    idle_notify: Arc<Notify>,
}

impl CronWatchdog {
    pub fn new(ledger: Ledger, router: Arc<Router>, dlp: DlpRedactor) -> Self {
        Self {
            ledger,
            router,
            dlp,
            agent_runner: None,
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_CRONS)),
            in_flight: Arc::new(Mutex::new(HashSet::new())),
            active: Arc::new(AtomicUsize::new(0)),
            idle_notify: Arc::new(Notify::new()),
        }
    }

    pub fn with_agent_runner(mut self, runner: AgentCronRunner) -> Self {
        self.agent_runner = Some(runner);
        self
    }

    /// Snapshot of cron IDs currently executing inside this watchdog process.
    pub fn in_flight_ids(&self) -> HashSet<String> {
        self.in_flight
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Number of cron jobs currently executing in-flight.
    pub fn in_flight_count(&self) -> usize {
        self.active.load(Ordering::Acquire)
    }

    /// Configured script execution timeout in seconds.
    pub fn script_timeout_secs(&self) -> u64 {
        script_timeout().as_secs()
    }

    fn try_enter_in_flight(&self, cron_id: &str) -> Option<InFlightGuard> {
        let mut set = self.in_flight.lock().ok()?;
        if !set.insert(cron_id.to_owned()) {
            return None;
        }
        self.active.fetch_add(1, Ordering::AcqRel);
        Some(InFlightGuard {
            set: Arc::clone(&self.in_flight),
            active: Arc::clone(&self.active),
            idle_notify: Arc::clone(&self.idle_notify),
            cron_id: cron_id.to_owned(),
        })
    }

    /// Waits up to `timeout` for all dispatched in-flight cron jobs to finish
    /// (used during daemon shutdown so claimed jobs don't stay stuck in `RUNNING`).
    /// Returns the number of jobs still running if the timeout elapsed.
    pub async fn drain(&self, timeout: Duration) -> usize {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let remaining = self.active.load(Ordering::Acquire);
            if remaining == 0 {
                return 0;
            }
            let notified = self.idle_notify.notified();
            if self.active.load(Ordering::Acquire) == 0 {
                return 0;
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return self.active.load(Ordering::Acquire);
            }
            if tokio::time::timeout(deadline - now, notified).await.is_err() {
                return self.active.load(Ordering::Acquire);
            }
        }
    }

    /// Runs every enabled cron job whose `next_run_at <= now` with bounded
    /// concurrency (`MAX_CONCURRENT_CRONS`), isolating per-job schedule errors
    /// so one slow or invalid job never blocks others. A concurrency permit is
    /// acquired before claiming a job so cancelled ticks never advance
    /// `next_run_at` without executing. Reports are returned in due order.
    pub async fn tick(&self, now: i64) -> Result<Vec<CronRunReport>> {
        let due = self.ledger.due_cron_jobs(now).await?;
        let mut join_set = tokio::task::JoinSet::new();
        for (idx, job) in due.into_iter().enumerate() {
            let Ok(permit) = Arc::clone(&self.semaphore).acquire_owned().await else {
                break;
            };
            let Some((run_key, guard)) = self.claim_due_job(&job, now).await else {
                drop(permit);
                continue;
            };
            let this = self.clone();
            join_set.spawn(async move {
                let _permit = permit;
                let _guard = guard;
                match this.run_claimed_job(&job, run_key, false).await {
                    Ok(rep) => Some((idx, rep)),
                    Err(e) => {
                        tracing::error!(cron_id = %job.cron_id, name = %job.name, error = %e, "cron job execution failed");
                        None
                    }
                }
            });
        }
        let mut indexed = Vec::new();
        while let Some(res) = join_set.join_next().await {
            if let Ok(Some(pair)) = res {
                indexed.push(pair);
            }
        }
        indexed.sort_by_key(|(idx, _)| *idx);
        Ok(indexed.into_iter().map(|(_, rep)| rep).collect())
    }

    /// Claims due cron jobs only while concurrency permits are available and
    /// dispatches them onto background tasks bounded by `MAX_CONCURRENT_CRONS`,
    /// invoking `on_report` as each finishes. Unclaimed jobs remain due in
    /// SQLite for the next tick so shutdown never loses queued occurrences.
    pub async fn dispatch_due<F>(&self, now: i64, on_report: F) -> Result<usize>
    where
        F: Fn(CronRunReport) + Send + Sync + 'static,
    {
        let due = self.ledger.due_cron_jobs(now).await?;
        let callback = Arc::new(on_report);
        let mut dispatched = 0usize;
        for job in due {
            let Ok(permit) = Arc::clone(&self.semaphore).try_acquire_owned() else {
                break;
            };
            let Some((run_key, guard)) = self.claim_due_job(&job, now).await else {
                drop(permit);
                continue;
            };
            dispatched += 1;
            let this = self.clone();
            let cb = Arc::clone(&callback);
            tokio::spawn(async move {
                let _permit = permit;
                let _guard = guard;
                match this.run_claimed_job(&job, run_key, false).await {
                    Ok(rep) => cb(rep),
                    Err(e) => {
                        tracing::error!(cron_id = %job.cron_id, name = %job.name, error = %e, "cron job execution failed");
                    }
                }
            });
        }
        Ok(dispatched)
    }

    /// Triggers one cron job immediately (manual run from CLI / Dashboard / WhatsApp).
    /// Acquires the per-cron in-flight guard so concurrent runs never overlap and
    /// `in_flight_ids()` stays accurate for self-heal orphan detection.
    pub async fn run_now(&self, cron_id: &str, now: i64) -> Result<CronRunReport> {
        let job = self
            .ledger
            .get_cron_job(cron_id)
            .await?
            .ok_or_else(|| OrchestratorError::CronNotFound(cron_id.to_owned()))?;
        let Some(_guard) = self.try_enter_in_flight(&job.cron_id) else {
            return Err(OrchestratorError::CronAlreadyRunning(job.cron_id));
        };
        self.execute_job(&job, now, true)
            .await?
            .ok_or_else(|| OrchestratorError::CronNotFound(cron_id.to_owned()))
    }

    /// Starts one cron job immediately on a detached background task and returns
    /// as soon as the run is claimed. Lookup and the in-flight guard are taken
    /// synchronously so callers still get `CronNotFound` / `CronAlreadyRunning`
    /// right away, but the run itself is no longer tied to the caller's future:
    /// a dropped HTTP request (dashboard closed, proxy timeout) can't kill the
    /// script mid-run and leave the row stuck in `RUNNING`.
    pub async fn spawn_now(
        &self,
        cron_id: &str,
        now: i64,
    ) -> Result<tokio::task::JoinHandle<Result<CronRunReport>>> {
        let job = self
            .ledger
            .get_cron_job(cron_id)
            .await?
            .ok_or_else(|| OrchestratorError::CronNotFound(cron_id.to_owned()))?;
        let Some(guard) = self.try_enter_in_flight(&job.cron_id) else {
            return Err(OrchestratorError::CronAlreadyRunning(job.cron_id));
        };
        // Claim in SQLite before returning so a caller never reports "started"
        // for a run that was never reserved (e.g. SQLITE_BUSY on the claim).
        let next_run_at = Schedule::parse(&job.schedule_expr)?.next_after(now, &job.timezone)?;
        let run_key = format!("{}:manual:{}", job.cron_id, new_id("run"));
        if !self
            .ledger
            .claim_cron_run(&job.cron_id, &run_key, next_run_at, now)
            .await?
        {
            return Err(OrchestratorError::CronAlreadyRunning(job.cron_id));
        }
        let this = self.clone();
        Ok(tokio::spawn(async move {
            let _guard = guard;
            this.run_claimed_job(&job, run_key, true).await
        }))
    }

    /// Runs an automatic retry only when the cron is still enabled, not already
    /// in-flight, and a scheduler concurrency permit is immediately available.
    /// Returns `Ok(None)` when skipped (disabled, busy, or concurrency full).
    pub async fn try_run_auto_retry(
        &self,
        cron_id: &str,
        now: i64,
    ) -> Result<Option<CronRunReport>> {
        let Some(job) = self.ledger.get_cron_job(cron_id).await? else {
            return Ok(None);
        };
        if !job.enabled {
            return Ok(None);
        }
        let Ok(_permit) = Arc::clone(&self.semaphore).try_acquire_owned() else {
            return Ok(None);
        };
        let Some(_guard) = self.try_enter_in_flight(&job.cron_id) else {
            return Ok(None);
        };
        self.execute_job(&job, now, true).await
    }

    async fn claim_due_job(&self, job: &CronJob, now: i64) -> Option<(String, InFlightGuard)> {
        let guard = self.try_enter_in_flight(&job.cron_id)?;
        let sched = match Schedule::parse(&job.schedule_expr) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!(cron_id = %job.cron_id, name = %job.name, error = %e, "cron job schedule parse failed");
                return None;
            }
        };
        let next_run_at = match sched.next_after(now, &job.timezone) {
            Ok(t) => t,
            Err(e) => {
                tracing::error!(cron_id = %job.cron_id, name = %job.name, error = %e, "cron job next_after failed");
                return None;
            }
        };
        let run_key = format!("{}:due:{}", job.cron_id, job.next_run_at);
        match self
            .ledger
            .claim_cron_run(&job.cron_id, &run_key, next_run_at, now)
            .await
        {
            Ok(true) => Some((run_key, guard)),
            Ok(false) => None,
            Err(e) => {
                tracing::error!(cron_id = %job.cron_id, name = %job.name, error = %e, "cron job claim failed");
                None
            }
        }
    }

    async fn execute_job(
        &self,
        job: &CronJob,
        now: i64,
        manual: bool,
    ) -> Result<Option<CronRunReport>> {
        let sched = Schedule::parse(&job.schedule_expr)?;
        let next_run_at = sched.next_after(now, &job.timezone)?;
        // Scheduled key uses the due timestamp (second precision) so two ticks
        // reading the same due slot never duplicate and sub-minute intervals work.
        let run_key = if manual {
            format!("{}:manual:{}", job.cron_id, new_id("run"))
        } else {
            format!("{}:due:{}", job.cron_id, job.next_run_at)
        };

        // Atomic idempotency claim before launching any side effect.
        if !self
            .ledger
            .claim_cron_run(&job.cron_id, &run_key, next_run_at, now)
            .await?
        {
            return Ok(None);
        }

        self.run_claimed_job(job, run_key, manual).await.map(Some)
    }

    async fn run_claimed_job(
        &self,
        job: &CronJob,
        run_key: String,
        manual: bool,
    ) -> Result<CronRunReport> {

        let task_id = new_id("tsk");
        self.ledger
            .insert_task(&NewTask {
                task_id: &task_id,
                root_task_id: &task_id,
                parent_task_id: None,
                role: &job.role_profile,
                objective: &format!("cron:{}:{}", job.name, job.kind),
                status: TaskStatus::Running,
                sensitivity: job.sensitivity,
            })
            .await?;

        let created_payload = json!({
            "cron_id": job.cron_id,
            "name": job.name,
            "kind": job.kind,
            "run_key": run_key,
            "manual": manual,
        });
        self.ledger
            .append_event(
                &task_id,
                EventType::TaskCreated,
                &created_payload.to_string(),
            )
            .await?;

        let outcome = match job.kind {
            CronKind::Script => self.run_script_job(job).await.map(AgentCronOutcome::Completed),
            CronKind::Agent => self.run_agent_job(job, &task_id).await,
        };

        // Saved and shown on paired phones, so it gets the redaction WhatsApp gets.
        let clean = |text: String| match self.dlp.redact(&text) {
            Ok(r) => r.text,
            Err(e) => format!("[output withheld: {e}]"),
        };
        let outcome = match outcome {
            Ok(AgentCronOutcome::Completed(output)) => Ok(AgentCronOutcome::Completed(clean(output))),
            Ok(AgentCronOutcome::Paused { status, message }) => {
                Ok(AgentCronOutcome::Paused { status, message: clean(message) })
            }
            Err(e) => Err(clean(e)),
        };

        let (succeeded, paused, status_str, preview, actionable_alert) = match outcome {
            Ok(AgentCronOutcome::Paused { status, message }) => {
                // Never overwrite `tasks.status`: the task is either paused in SQLite or
                // already resumed asynchronously in the background.
                let alert = extract_actionable_alert(&message);
                let preview = prune_output(&message, PREVIEW_CHARS);
                let cron_status = status.as_str();
                let _ = self
                    .ledger
                    .finish_cron_run(&job.cron_id, &run_key, cron_status, &preview)
                    .await;
                (false, true, cron_status, preview, alert)
            }
            Ok(AgentCronOutcome::Completed(output)) => {
                let current_status = self
                    .ledger
                    .get_task(&task_id)
                    .await
                    .ok()
                    .flatten()
                    .map(|t| t.status);
                let (succeeded, paused, cron_status) = match current_status {
                    Some(TaskStatus::Running | TaskStatus::Queued) => {
                        let _ = self
                            .ledger
                            .update_task_status_unless_cancelled(&task_id, TaskStatus::Done)
                            .await;
                        (true, false, "DONE")
                    }
                    Some(TaskStatus::Cancelled) => (false, true, "CANCELLED"),
                    Some(
                        s @ (TaskStatus::WaitingApproval
                        | TaskStatus::WaitingChildren
                        | TaskStatus::SuspendedQuota),
                    ) => (false, true, s.as_str()),
                    _ => (true, false, "DONE"),
                };
                let alert = extract_actionable_alert(&output);
                let preview = prune_output(&output, PREVIEW_CHARS);
                let _ = self
                    .ledger
                    .finish_cron_run(&job.cron_id, &run_key, cron_status, &preview)
                    .await;
                (succeeded, paused, cron_status, preview, alert)
            }
            Err(err_msg) => {
                let current_status = self
                    .ledger
                    .get_task(&task_id)
                    .await
                    .ok()
                    .flatten()
                    .map(|t| t.status);
                if matches!(current_status, Some(TaskStatus::Running | TaskStatus::Queued)) {
                    let _ = self
                        .ledger
                        .update_task_status_unless_cancelled(&task_id, TaskStatus::Failed)
                        .await;
                }
                let alert = extract_actionable_alert(&err_msg);
                let preview = prune_output(&err_msg, PREVIEW_CHARS);
                let (succeeded, paused, cron_status) = match current_status {
                    Some(TaskStatus::Cancelled) => (false, true, "CANCELLED"),
                    Some(
                        s @ (TaskStatus::WaitingApproval
                        | TaskStatus::WaitingChildren
                        | TaskStatus::SuspendedQuota),
                    ) => (false, true, s.as_str()),
                    _ => {
                        let _ = self
                            .ledger
                            .append_event(
                                &task_id,
                                EventType::Error,
                                &json!({"cron_id": job.cron_id, "error": preview}).to_string(),
                            )
                            .await;
                        (false, false, "FAILED")
                    }
                };
                let _ = self
                    .ledger
                    .finish_cron_run(&job.cron_id, &run_key, cron_status, &preview)
                    .await;
                (succeeded, paused, cron_status, preview, alert)
            }
        };

        tracing::info!(
            cron_id = %job.cron_id,
            name = %job.name,
            kind = %job.kind,
            status = status_str,
            "cron job finished"
        );

        Ok(CronRunReport {
            cron_id: job.cron_id.clone(),
            name: job.name.clone(),
            kind: job.kind,
            task_id,
            succeeded,
            paused,
            preview,
            actionable_alert,
        })
    }

    async fn run_script_job(&self, job: &CronJob) -> std::result::Result<String, String> {
        let Some(script) = job
            .script_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Err("script cron missing script_path".into());
        };
        let raw_path = Path::new(script);
        let resolved_path = if raw_path.is_absolute() {
            raw_path.to_path_buf()
        } else if let Some(wd) = job.working_dir.as_deref().filter(|s| !s.trim().is_empty()) {
            Path::new(wd).join(raw_path)
        } else {
            raw_path.to_path_buf()
        };
        let path = nexus_protocol::os::canonicalize(&resolved_path)
            .map_err(|_| format!("script not found: {}", resolved_path.display()))?;
        if !path.is_file() {
            return Err(format!("script is not a file: {}", path.display()));
        }

        let mut cmd = match path.extension().and_then(|e| e.to_str()) {
            Some("sh") => {
                // On Windows this is Git Bash or WSL, when one is installed.
                let mut c = Command::from(nexus_protocol::os::command("bash"));
                c.arg(&path);
                c
            }
            Some("py") => {
                // The python.org installer for Windows has no `python3`, and the one
                // Windows ships only opens the Microsoft Store.
                let python = if cfg!(windows) { "python" } else { "python3" };
                let mut c = Command::from(nexus_protocol::os::command(python));
                c.arg(&path);
                c
            }
            _ => Command::from(nexus_protocol::os::command(&path)),
        };
        if let Some(wd) = job.working_dir.as_deref().filter(|s| !s.trim().is_empty()) {
            cmd.current_dir(wd);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for key in [
            "ANTHROPIC_API_KEY",
            "OPENAI_API_KEY",
            "CODEX_API_KEY",
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
            "AWS_SECRET_ACCESS_KEY",
        ] {
            cmd.env_remove(key);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("cannot spawn `{}`: {e}", path.display()))?;
        let mut tree = nexus_protocol::os::ProcessTree::adopt(child.id());
        let mut stdout = child.stdout.take().expect("piped stdout");
        let mut stderr = child.stderr.take().expect("piped stderr");

        let mut out_task = tokio::spawn(async move { read_capped(&mut stdout).await });
        let mut err_task = tokio::spawn(async move { read_capped(&mut stderr).await });

        let timeout = script_timeout();
        let status = match tokio::time::timeout(timeout, child.wait()).await {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                out_task.abort();
                err_task.abort();
                return Err(format!("script wait failed: {e}"));
            }
            Err(_) => {
                tree.kill();
                let _ = child.start_kill();
                let _ = child.wait().await;
                out_task.abort();
                err_task.abort();
                return Err(format!(
                    "script timed out after {}s",
                    timeout.as_secs()
                ));
            }
        };
        let out_str = match tokio::time::timeout(OUTPUT_DRAIN_TIMEOUT, &mut out_task).await {
            Ok(Ok(s)) => s,
            _ => {
                out_task.abort();
                String::new()
            }
        };
        let err_str = match tokio::time::timeout(OUTPUT_DRAIN_TIMEOUT, &mut err_task).await {
            Ok(Ok(s)) => s,
            _ => {
                err_task.abort();
                String::new()
            }
        };
        let combined = match (out_str.trim(), err_str.trim()) {
            ("", "") => "(no output)".to_owned(),
            (o, "") => o.to_owned(),
            ("", e) => e.to_owned(),
            (o, e) => format!("{o}\n--- stderr ---\n{e}"),
        };

        if status.success() {
            Ok(combined)
        } else {
            Err(format!("exit {:?}: {combined}", status.code()))
        }
    }

    async fn run_agent_job(
        &self,
        job: &CronJob,
        task_id: &str,
    ) -> std::result::Result<AgentCronOutcome, String> {
        let prompt = if job
            .script_path
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
        {
            let pre_out = self
                .run_script_job(job)
                .await
                .map_err(|pre_err| format!("pre-script failed: {pre_err}"))?;
            format!(
                "Pre-script output:\n{pre_out}\n\n---\n\n{}",
                job.prompt_template
            )
        } else {
            job.prompt_template.clone()
        };
        let redacted = self
            .dlp
            .redact(&prompt)
            .map_err(|e| format!("DLP blocked cron prompt: {e}"))?;
        if let Some(ref runner) = self.agent_runner {
            return (runner)(job.clone(), task_id.to_owned(), redacted.text).await;
        }
        let system = match job.working_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(wd) => {
                let safe_wd = self
                    .dlp
                    .redact(wd)
                    .map_err(|e| format!("DLP blocked cron working_dir: {e}"))?;
                format!(
                    "You are running a scheduled nexus-os automation. Working directory: {}. Be concise and report exact status.",
                    safe_wd.text
                )
            }
            None => "You are running a scheduled nexus-os automation. Be concise and report exact status."
                .to_owned(),
        };
        let req = ChatRequest {
            system: Some(system),
            messages: vec![Message::user(redacted.text)],
            ..ChatRequest::default()
        };
        let query = RouteQuery {
            sensitivity: job.sensitivity,
            ..RouteQuery::role(&job.role_profile)
        };
        let resp = self
            .router
            .call(task_id, &query, &req, &mut |_| {})
            .await
            .map_err(|e| e.to_string())?;
        Ok(AgentCronOutcome::Completed(resp.response.text()))
    }
}

async fn read_capped<R: tokio::io::AsyncRead + Unpin>(reader: &mut R) -> String {
    let mut kept = Vec::new();
    let mut buf = [0u8; 2048];
    loop {
        match reader.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if kept.len() < MAX_SCRIPT_OUTPUT_BYTES {
                    let take = (MAX_SCRIPT_OUTPUT_BYTES - kept.len()).min(n);
                    kept.extend_from_slice(&buf[..take]);
                }
            }
        }
    }
    String::from_utf8_lossy(&kept).into_owned()
}

// The fake CLIs below are `#!/bin/sh` scripts.
#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use nexus_harness::register_cli_drivers;
    use nexus_ledger::UpsertCronJob;
    use nexus_protocol::{Config, DlpConfig, Sensitivity};
    use nexus_security::MemoryStore;

    #[tokio::test]
    async fn watchdog_runs_script_and_agent_crons_idempotently() {
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("hello.sh");
        std::fs::write(&script, "#!/bin/sh\necho 'deterministic-ok'\n").unwrap();

        let fake_gemini = tmp.path().join("fake-gemini");
        std::fs::write(
            &fake_gemini,
            "#!/bin/sh\ncat >/dev/null\nprintf '{\"type\":\"message\",\"role\":\"assistant\",\"content\":\"agent-cron-ok\"}\\n'\nprintf '{\"type\":\"result\",\"status\":\"success\",\"stats\":{\"input_tokens\":4,\"output_tokens\":2}}\\n'\n",
        )
        .unwrap();
        let mut perms = std::fs::metadata(&fake_gemini).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake_gemini, perms).unwrap();

        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                "[slots.gemini-sub]\nkind = \"cli_sub\"\ndriver = \"gemini-cli\"\nmodel_family = \"gemini\"\nmodel = \"default\"\nbinary = \"{}\"\n",
                fake_gemini.display()
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            "[global]\nmax_delegation_depth = 2\nmax_review_rounds = 3\ndefault_task_budget_usd = 0.0\n[roles.automation]\nstrategy = \"subscription_first\"\nchain = [\"gemini-sub\"]\n",
        )
        .unwrap();

        let cfg = Config::load(&cfg_dir).unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let mut router = Router::new(cfg, ledger.clone(), Arc::new(MemoryStore::default()))
            .await
            .unwrap();
        register_cli_drivers(&mut router);

        let now = 1_700_000_000i64;
        ledger
            .upsert_cron_job(&UpsertCronJob {
                cron_id: "c_script",
                name: "script-check",
                kind: CronKind::Script,
                schedule_expr: "every 30m",
                timezone: "UTC",
                project_id: None,
                role_profile: "script",
                prompt_template: "",
                script_path: Some(script.to_str().unwrap()),
                working_dir: None,
                sensitivity: Sensitivity::Standard,
                missed_policy: "skip_missed",
                next_run_at: now - 10,
                enabled: true,
            })
            .await
            .unwrap();
        ledger
            .upsert_cron_job(&UpsertCronJob {
                cron_id: "c_agent",
                name: "agent-check",
                kind: CronKind::Agent,
                schedule_expr: "every 1h",
                timezone: "UTC",
                project_id: None,
                role_profile: "automation",
                prompt_template: "Run daily digest",
                script_path: None,
                working_dir: None,
                sensitivity: Sensitivity::Standard,
                missed_policy: "skip_missed",
                next_run_at: now - 5,
                enabled: true,
            })
            .await
            .unwrap();

        let watchdog = CronWatchdog::new(
            ledger.clone(),
            Arc::new(router),
            DlpRedactor::new(DlpConfig::default()),
        );
        let ran = watchdog.tick(now).await.unwrap();
        assert_eq!(ran.len(), 2);
        assert!(ran[0].succeeded && ran[0].preview.contains("deterministic-ok"));
        assert!(ran[1].succeeded && ran[1].preview.contains("agent-cron-ok"));

        // Second tick at the same timestamp must not re-fire anything.
        assert!(watchdog.tick(now).await.unwrap().is_empty());

        // Verify dispatch_due returns promptly without blocking on a slow script
        // and invokes the callback upon completion.
        let slow_script = tmp.path().join("slow.sh");
        std::fs::write(&slow_script, concat!("#!/bin/sh\nsleep 0.2\necho 'bg-ok'\necho 'OPENAI_API_KEY=sk-", "proj-secret1234567890abcdef'\n")).unwrap();
        ledger
            .upsert_cron_job(&UpsertCronJob {
                cron_id: "c_bg",
                name: "bg-check",
                kind: CronKind::Script,
                schedule_expr: "every 30m",
                timezone: "UTC",
                project_id: None,
                role_profile: "script",
                prompt_template: "",
                script_path: Some(slow_script.to_str().unwrap()),
                working_dir: None,
                sensitivity: Sensitivity::Standard,
                missed_policy: "skip_missed",
                next_run_at: now - 1,
                enabled: true,
            })
            .await
            .unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let count = watchdog
            .dispatch_due(now, move |rep| {
                let _ = tx.send(rep);
            })
            .await
            .unwrap();
        assert_eq!(count, 1);
        // Immediate second dispatch while in-flight must not duplicate.
        assert_eq!(watchdog.dispatch_due(now + 1, |_| {}).await.unwrap(), 0);
        assert_eq!(watchdog.drain(Duration::from_secs(5)).await, 0);
        let rep = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("bg cron timed out")
            .expect("bg cron report missing");
        assert!(rep.succeeded && rep.preview.contains("bg-ok"));

        // spawn_now: the run survives the caller dropping its handle (dashboard
        // request going away) and concurrent manual runs are rejected while in flight.
        let handle = watchdog.spawn_now("c_bg", now + 2).await.unwrap();
        assert!(watchdog.in_flight_ids().contains("c_bg"));
        assert!(matches!(
            watchdog.spawn_now("c_bg", now + 3).await,
            Err(OrchestratorError::CronAlreadyRunning(_))
        ));
        assert!(matches!(
            watchdog.spawn_now("missing", now + 3).await,
            Err(OrchestratorError::CronNotFound(_))
        ));
        // Claimed synchronously: the manual run key is recorded before spawn_now returns.
        let claimed = ledger.get_cron_job("c_bg").await.unwrap().unwrap();
        let manual_key = claimed.last_run_key.clone().unwrap_or_default();
        assert!(manual_key.contains(":manual:"));
        assert_eq!(claimed.last_status.as_deref(), Some("RUNNING"));
        drop(handle);
        assert_eq!(watchdog.drain(Duration::from_secs(5)).await, 0);
        let job = ledger.get_cron_job("c_bg").await.unwrap().unwrap();
        assert_eq!(job.last_run_key.as_deref(), Some(manual_key.as_str()));
        assert_eq!(job.last_status.as_deref(), Some("DONE"));
        let shown = job.last_output_preview.unwrap_or_default();
        assert!(shown.contains("bg-ok") && !shown.contains("secret1234567890"), "{shown}");
    }
}
