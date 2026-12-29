//! R4 (docs/context-compaction-strategy.md §7.4): persistence for external Claude
//! Code turns. When the daemon kills a `claude -p` turn on its idle/hard timeout and
//! the session id is known, the task hibernates in `SUSPENDED_QUOTA` with an
//! [`ExternalResumeCheckpoint`] instead of turning `FAILED`. The periodic recovery
//! sweep (`agent::sweep_recoverable_agents_at`) relaunches it with `--resume <sid>`
//! and a short continuation prompt pointing at the per-task progress file, within a
//! budget of [`MAX_ATTEMPTS`] attempts or [`MAX_ELAPSED_SECS`] since the first start.

use std::io::Write;
use std::path::{Path, PathBuf};

use nexus_protocol::EventType;
use nexus_protocol::{lang::pick, tr};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::state::{ActiveExternalTurn, DaemonState, ExternalTurnRun, run_external_turn_worker};

/// `checkpoint_json.kind` marking a resumable external turn.
pub const EXTERNAL_RESUME_KIND: &str = "external_turn_resume";
/// Total attempts per task, counting the original launch.
pub const MAX_ATTEMPTS: u32 = 6;
/// Wall-clock budget measured from the first attempt's start.
pub const MAX_ELAPSED_SECS: i64 = 12 * 3600;
const MAX_REASON_CHARS: usize = 300;

/// One finished (timed-out) attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalAttempt {
    pub attempt: u32,
    pub started_at: i64,
    pub ended_at: i64,
    pub reason: String,
}

/// Stored in `tasks.checkpoint_json` while an external turn waits to be resumed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalResumeCheckpoint {
    pub kind: String,
    pub source: String,
    pub project_id: String,
    pub repo_path: String,
    pub session_id: String,
    #[serde(default)]
    pub handed_off_from: Option<String>,
    #[serde(default)]
    pub notify_whatsapp: bool,
    pub first_started_at: i64,
    #[serde(default)]
    pub progress_path: Option<String>,
    /// `--model` / `--effort` of the original claude-code launch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Every attempt so far, all of which ended in a daemon timeout.
    pub attempts: Vec<ExternalAttempt>,
}

impl ExternalResumeCheckpoint {
    /// Parses `raw` only when it is an external-resume checkpoint.
    pub fn parse(raw: &str) -> Option<Self> {
        serde_json::from_str::<Self>(raw)
            .ok()
            .filter(|cp| cp.kind == EXTERNAL_RESUME_KIND)
    }

    pub fn attempts_done(&self) -> u32 {
        u32::try_from(self.attempts.len()).unwrap_or(u32::MAX)
    }
}

/// Builds or updates the resumable checkpoint for an in-flight `claude-code`
/// turn as soon as its `session_id` is known, so a daemon restart (graceful
/// or crash) can resume the session instead of marking the task `FAILED`.
#[allow(clippy::too_many_arguments)]
pub fn checkpoint_for_running_turn(
    prev: Option<&ExternalResumeCheckpoint>,
    source: &str,
    project_id: &str,
    repo_path: &str,
    session_id: &str,
    handed_off_from: Option<&str>,
    notify_whatsapp: bool,
    progress_path: Option<&Path>,
    started_at: i64,
    model: Option<&str>,
    effort: Option<&str>,
) -> ExternalResumeCheckpoint {
    let mut cp = prev.cloned().unwrap_or_else(|| ExternalResumeCheckpoint {
        kind: EXTERNAL_RESUME_KIND.to_owned(),
        source: source.to_owned(),
        project_id: project_id.to_owned(),
        repo_path: repo_path.to_owned(),
        session_id: session_id.to_owned(),
        handed_off_from: handed_off_from.map(str::to_owned),
        notify_whatsapp,
        first_started_at: started_at,
        progress_path: progress_path.and_then(Path::to_str).map(str::to_owned),
        model: model.map(str::to_owned),
        effort: effort.map(str::to_owned),
        attempts: Vec::new(),
    });
    cp.session_id = session_id.to_owned();
    if cp.model.is_none() {
        cp.model = model.map(str::to_owned);
    }
    if cp.effort.is_none() {
        cp.effort = effort.map(str::to_owned);
    }
    cp
}

/// Identity of the turn that just timed out.
pub struct TimedOutTurn<'a> {
    pub source: &'a str,
    pub project_id: &'a str,
    pub repo_path: &'a str,
    pub session_id: &'a str,
    pub handed_off_from: Option<&'a str>,
    pub notify_whatsapp: bool,
    pub progress_path: Option<&'a Path>,
    pub started_at: i64,
    pub ended_at: i64,
    pub reason: &'a str,
}

/// Appends the attempt that just timed out to `prev` (or starts a new checkpoint).
pub fn record_timeout(
    prev: Option<ExternalResumeCheckpoint>,
    turn: &TimedOutTurn<'_>,
) -> ExternalResumeCheckpoint {
    let reason: String = turn.reason.chars().take(MAX_REASON_CHARS).collect();
    let mut cp = prev.unwrap_or_else(|| ExternalResumeCheckpoint {
        kind: EXTERNAL_RESUME_KIND.to_owned(),
        source: turn.source.to_owned(),
        project_id: turn.project_id.to_owned(),
        repo_path: turn.repo_path.to_owned(),
        session_id: turn.session_id.to_owned(),
        handed_off_from: turn.handed_off_from.map(str::to_owned),
        notify_whatsapp: turn.notify_whatsapp,
        first_started_at: turn.started_at,
        progress_path: turn.progress_path.and_then(Path::to_str).map(str::to_owned),
        model: None,
        effort: None,
        attempts: Vec::new(),
    });
    // Always resume the latest bound session (a resume may fork a new id).
    cp.session_id = turn.session_id.to_owned();
    let attempt = cp.attempts_done().saturating_add(1);
    cp.attempts.push(ExternalAttempt {
        attempt,
        started_at: turn.started_at,
        ended_at: turn.ended_at,
        reason,
    });
    cp
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumeDecision {
    /// Schedule attempt `next_attempt` at `resume_at`.
    Resume { next_attempt: u32, resume_at: i64 },
    /// Budget exhausted: the task must end `FAILED` with an honest message.
    Exhausted,
}

/// Backoff before the next attempt: 1 min, 5 min, then 15 min.
pub fn backoff_secs(attempts_done: u32) -> i64 {
    match attempts_done {
        0 | 1 => 60,
        2 => 300,
        _ => 900,
    }
}

/// Decides whether a task whose `attempts_done` attempts all timed out may run again.
pub fn decide_resume(attempts_done: u32, first_started_at: i64, now: i64) -> ResumeDecision {
    let next_attempt = attempts_done.saturating_add(1);
    let resume_at = now.saturating_add(backoff_secs(attempts_done));
    if next_attempt > MAX_ATTEMPTS || resume_at.saturating_sub(first_started_at) > MAX_ELAPSED_SECS
    {
        ResumeDecision::Exhausted
    } else {
        ResumeDecision::Resume {
            next_attempt,
            resume_at,
        }
    }
}

/// Honest final error once the resume budget is spent, listing every attempt.
pub fn exhausted_message(cp: &ExternalResumeCheckpoint, now: i64) -> String {
    let hours = now.saturating_sub(cp.first_started_at) as f64 / 3600.0;
    let mut out = tr!(
        "session {} `{}` did not finish: resume budget spent ({} attempt(s) in {:.1} h; limit {} attempts / {} h). No attempt completed.",
        "sessão {} `{}` não terminou: orçamento de retomada esgotado ({} tentativa(s) em {:.1} h; limite {} tentativas / {} h). Nenhuma tentativa concluiu.",
        cp.source,
        cp.session_id,
        cp.attempts.len(),
        hours,
        MAX_ATTEMPTS,
        MAX_ELAPSED_SECS / 3600,
    );
    for a in &cp.attempts {
        out.push_str(&tr!(
            "\n- attempt {}: {} min, {}",
            "\n- tentativa {}: {} min, {}",
            a.attempt,
            a.ended_at.saturating_sub(a.started_at) / 60,
            a.reason
        ));
    }
    if let Some(p) = &cp.progress_path {
        out.push_str(&tr!("\nPartial progress: {p}", "\nProgresso parcial: {p}"));
    }
    out
}

/// Instruction appended to the first prompt of a claude-code turn.
pub fn progress_instruction(path: &Path) -> String {
    format!(
        "\n\n[nexus] Keep a progress checkpoint in `{}`: objective, checklist, what is already done with evidence, side effects already carried out (sends, commits, IDs) and the next step. Update it after each relevant step. If this turn is cut off by a timeout, it will be resumed automatically from that file.",
        path.display()
    )
}

/// Short continuation prompt for an automatic `--resume`.
pub fn resume_prompt(progress_path: Option<&str>, attempt: u32) -> String {
    let source = match progress_path {
        Some(p) => format!("the progress file `{p}`"),
        None => "where it stopped".to_owned(),
    };
    format!(
        "[nexus] Automatic resume (attempt {attempt}/{MAX_ATTEMPTS}): the previous turn was cut off by a timeout. Continue from {source}; read it before acting and do not repeat side effects already recorded in it. Update the file at each step. End with an honest status: DONE (with evidence), WAITING_APPROVAL (what needs approval) or BLOCKED (concrete reason)."
    )
}

/// Short continuation prompt tailored to whether the previous attempt ended
/// because of a daemon restart or a timeout.
pub fn resume_prompt_for(cp: &ExternalResumeCheckpoint, attempt: u32) -> String {
    let was_restart = cp.attempts.last().is_some_and(|a| {
        a.reason.contains("daemon restarted") || a.reason.contains("daemon reiniciado")
    });
    if !was_restart {
        return resume_prompt(cp.progress_path.as_deref(), attempt);
    }
    let source = match cp.progress_path.as_deref() {
        Some(p) => format!("the progress file `{p}`"),
        None => "where it stopped".to_owned(),
    };
    format!(
        "[nexus] Automatic resume (attempt {attempt}/{MAX_ATTEMPTS}): the previous turn was interrupted by a daemon restart. Continue from {source}; read it before acting and do not repeat side effects already recorded in it. Update the file at each step. End with an honest status: DONE (with evidence), WAITING_APPROVAL (what needs approval) or BLOCKED (concrete reason)."
    )
}

/// Marker in the error returned to a synchronous caller when the turn timed out
/// but was parked for automatic resume (the task is still alive).
const RESUME_SCHEDULED_MARKERS: [&str; 2] =
    ["automatic resume scheduled", "retomada automática agendada"];

/// The marker in the current language, for the error text.
pub fn resume_scheduled_marker() -> &'static str {
    pick(RESUME_SCHEDULED_MARKERS[0], RESUME_SCHEDULED_MARKERS[1])
}

/// Whether `err` carries the marker. Accepts both languages, so a switch while
/// the turn was running does not turn a parked task into an error.
pub fn is_resume_scheduled(err: &str) -> bool {
    RESUME_SCHEDULED_MARKERS.iter().any(|m| err.contains(m))
}

/// Whether the final reply reports a non-completed status asked for in [`resume_prompt`].
pub fn reply_reports_unfinished(reply: &str) -> bool {
    let tail: String = reply
        .chars()
        .rev()
        .take(400)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    tail.contains("BLOCKED") || tail.contains("WAITING_APPROVAL")
}

/// `<runtime>/progress`, a sibling of `runtime/artifacts`.
pub fn progress_dir(artifacts_dir: &Path) -> PathBuf {
    artifacts_dir
        .parent()
        .unwrap_or(artifacts_dir)
        .join("progress")
}

/// Per-task progress file `<dir>/<task_id>/progress.md`. Each task gets its own
/// directory so `--add-dir` exposes only that task's checkpoint to the session.
/// Returns `None` for task ids unsafe as path components.
pub fn progress_path_for(dir: &Path, task_id: &str) -> Option<PathBuf> {
    let safe = !task_id.is_empty()
        && task_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    safe.then(|| dir.join(task_id).join("progress.md"))
}

/// Folder holding every progress dir of one resumed external session,
/// `<dir>/session-<sid>`. A live Claude process keeps one `--add-dir` for its
/// whole life, so a session's turns share this folder: each still writes only
/// to its own `<task_id>/progress.md`, and other sessions stay out of reach.
/// Returns `None` for session ids unsafe as path components.
pub fn session_progress_dir(dir: &Path, session_id: &str) -> Option<PathBuf> {
    let safe = !session_id.is_empty()
        && session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    safe.then(|| dir.join(format!("session-{session_id}")))
}

/// The directory to hand to `--add-dir` for a progress file: its
/// `session-<sid>` folder when it has one, otherwise its own task dir.
pub fn progress_add_dir(progress_path: &Path) -> Option<&Path> {
    let task_dir = progress_path.parent()?;
    match task_dir.parent() {
        Some(p)
            if p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("session-")) =>
        {
            Some(p)
        }
        _ => Some(task_dir),
    }
}

/// Creates the task's progress dir and seeds the file with a header (never
/// overwrites). Returns the absolute path to hand to the session.
pub fn seed_progress_file(path: &Path, task_id: &str, objective: &str) -> std::io::Result<PathBuf> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("progress path has no parent"))?;
    std::fs::create_dir_all(dir)?;
    let abs = nexus_protocol::os::canonicalize(dir)?.join(
        path.file_name()
            .ok_or_else(|| std::io::Error::other("progress path has no file name"))?,
    );
    if std::fs::symlink_metadata(&abs).is_ok() {
        return Ok(abs);
    }
    std::fs::write(
        &abs,
        format!("# Progress of task {task_id}\n\nObjective: {objective}\n\n"),
    )?;
    Ok(abs)
}

/// Best-effort daemon note appended to the progress file. Never follows a symlink
/// planted in place of the file.
pub fn append_progress_note(path: &Path, line: &str) {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        tracing::warn!(path = %path.display(), "progress file is a symlink; skipping note");
        return;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NOFOLLOW closes the check-then-open race.
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(not(windows))]
    let opened = opts.open(path);
    #[cfg(windows)]
    let opened = nexus_protocol::os::open_nofollow(&mut opts, path);
    let res = opened.and_then(|mut f| writeln!(f, "\n> [nexus-daemon] {line}"));
    if let Err(e) = res {
        tracing::warn!(path = %path.display(), error = %e, "failed to append progress note");
    }
}

/// Ends a resumable task honestly once its budget is spent (or it can no longer run).
async fn fail_exhausted(
    state: &DaemonState,
    task_id: &str,
    cp: &ExternalResumeCheckpoint,
    now: i64,
) {
    let msg = crate::state::redact_for_whatsapp(&state.dlp, &exhausted_message(cp, now));
    let _ = state
        .ledger
        .append_event(
            task_id,
            EventType::Error,
            &json!({ "error": msg, "resumable": false }).to_string(),
        )
        .await;
    if let Some(p) = cp.progress_path.as_deref() {
        append_progress_note(Path::new(p), "resume budget spent; task marked FAILED");
    }
    if cp.notify_whatsapp {
        let snippet: String = msg.chars().take(600).collect();
        let wa_text = tr!(
            "❌ `[{}]` `{}` failed: {snippet}",
            "❌ `[{}]` `{}` falhou: {snippet}",
            cp.source,
            cp.project_id
        );
        state
            .record_whatsapp_outbound("external_session", &wa_text)
            .await;
        state.push_notification("whatsapp.send_message", json!({ "text": wa_text }));
    }
    tracing::warn!(task_id, "external resume budget exhausted; task FAILED");
}

/// Handles a resumable task found `RUNNING` with no live worker in this process
/// (the daemon restarted mid-attempt): counts the lost attempt and re-parks or fails it.
pub async fn recover_orphaned_resume(
    state: &DaemonState,
    task_id: &str,
    claimed_at: i64,
    cp: ExternalResumeCheckpoint,
    now: i64,
) -> bool {
    if state.code_runners.is_external_turn_active(task_id) {
        return false;
    }
    let sid = cp.session_id.clone();
    let progress = cp.progress_path.clone();
    let cp = record_timeout(
        Some(cp.clone()),
        &TimedOutTurn {
            source: &cp.source,
            project_id: &cp.project_id,
            repo_path: &cp.repo_path,
            session_id: &sid,
            handed_off_from: cp.handed_off_from.as_deref(),
            notify_whatsapp: cp.notify_whatsapp,
            progress_path: progress.as_deref().map(Path::new),
            started_at: claimed_at,
            ended_at: now,
            reason: pick(
                "daemon restarted during the attempt",
                "daemon reiniciado durante a tentativa",
            ),
        },
    );
    match decide_resume(cp.attempts_done(), cp.first_started_at, now) {
        ResumeDecision::Resume { resume_at, .. } => {
            let effective_resume_at = if cp.attempts_done() == 1 {
                now.saturating_add(5)
            } else {
                resume_at
            };
            let Ok(raw) = serde_json::to_string(&cp) else {
                return false;
            };
            let parked = state
                .ledger
                .park_running_task_checkpoint(
                    task_id,
                    nexus_protocol::TaskStatus::SuspendedQuota,
                    0,
                    &raw,
                    Some(effective_resume_at),
                )
                .await
                .unwrap_or(false);
            if parked && let Some(p) = cp.progress_path.as_deref() {
                append_progress_note(
                    Path::new(p),
                    "interrupted by daemon restart; automatic resume scheduled",
                );
            }
            parked
        }
        ResumeDecision::Exhausted => {
            let failed = state
                .ledger
                .update_task_status_unless_cancelled(task_id, nexus_protocol::TaskStatus::Failed)
                .await
                .unwrap_or(false);
            if failed {
                fail_exhausted(state, task_id, &cp, now).await;
            }
            failed
        }
    }
}

/// Parks any in-flight checkpointed `claude-code` turns as `SUSPENDED_QUOTA`
/// during graceful daemon shutdown so the new daemon resumes them at boot.
/// Leaves tasks without a checkpoint or already finalized (`DONE`/`FAILED`/`CANCELLED`)
/// untouched.
pub async fn park_active_turns_for_restart(
    state: &DaemonState,
    task_ids: &[String],
    now: i64,
) -> usize {
    let mut parked = 0usize;
    for task_id in task_ids {
        let Ok(Some(task)) = state.ledger.get_task(task_id).await else {
            continue;
        };
        if task.status != nexus_protocol::TaskStatus::Running {
            continue;
        }
        let Some(orig_cp) = task
            .checkpoint_json
            .as_deref()
            .and_then(ExternalResumeCheckpoint::parse)
        else {
            continue;
        };
        let cp = record_timeout(
            Some(orig_cp.clone()),
            &TimedOutTurn {
                source: &orig_cp.source,
                project_id: &orig_cp.project_id,
                repo_path: &orig_cp.repo_path,
                session_id: &orig_cp.session_id,
                handed_off_from: orig_cp.handed_off_from.as_deref(),
                notify_whatsapp: orig_cp.notify_whatsapp,
                progress_path: orig_cp.progress_path.as_deref().map(Path::new),
                started_at: task.updated_at,
                ended_at: now,
                reason: pick(
                    "daemon restarted (graceful shutdown)",
                    "daemon reiniciado (desligamento limpo)",
                ),
            },
        );
        match decide_resume(cp.attempts_done(), cp.first_started_at, now) {
            ResumeDecision::Resume {
                next_attempt,
                resume_at,
            } => {
                let effective_resume_at = if cp.attempts_done() <= 1 {
                    now
                } else {
                    resume_at
                };
                let Ok(raw) = serde_json::to_string(&cp) else {
                    continue;
                };
                if state
                    .ledger
                    .park_running_task_checkpoint(
                        task_id,
                        nexus_protocol::TaskStatus::SuspendedQuota,
                        0,
                        &raw,
                        Some(effective_resume_at),
                    )
                    .await
                    .unwrap_or(false)
                {
                    parked += 1;
                    if let Some(p) = cp.progress_path.as_deref() {
                        append_progress_note(
                            Path::new(p),
                            &format!(
                                "daemon restarting; automatic resume scheduled (attempt {next_attempt}/{MAX_ATTEMPTS})"
                            ),
                        );
                    }
                    let _ = state
                        .ledger
                        .append_event(
                            task_id,
                            EventType::ThoughtSummary,
                            &json!({
                                "stage": "restart_parked",
                                "attempt": next_attempt,
                                "max_attempts": MAX_ATTEMPTS,
                                "resume_at": effective_resume_at,
                                "session_id": cp.session_id,
                            })
                            .to_string(),
                        )
                        .await;
                }
            }
            ResumeDecision::Exhausted => {
                if state
                    .ledger
                    .update_task_status_unless_cancelled(
                        task_id,
                        nexus_protocol::TaskStatus::Failed,
                    )
                    .await
                    .unwrap_or(false)
                {
                    fail_exhausted(state, task_id, &cp, now).await;
                }
            }
        }
    }
    parked
}

/// Claims a due resumable external turn and relaunches it with `--resume <sid>`.
/// Returns `false` (task stays suspended for the next sweep) when no external-turn
/// slot is free or another sweep already claimed it. A task whose 12 h budget ran
/// out while waiting (e.g. the daemon was down) ends `FAILED` instead.
pub async fn resume_external_turn(
    state: &DaemonState,
    task_id: &str,
    raw_cp: &str,
    cp: ExternalResumeCheckpoint,
    now: i64,
) -> bool {
    if now.saturating_sub(cp.first_started_at) > MAX_ELAPSED_SECS
        || cp.attempts_done() >= MAX_ATTEMPTS
    {
        if state
            .ledger
            .fail_suspended_task(task_id, now)
            .await
            .unwrap_or(false)
        {
            fail_exhausted(state, task_id, &cp, now).await;
        }
        return false;
    }
    let index = crate::sessions::get_workspace_index(&state.projects).await;
    let disk_claude_profile = if cp.source == "claude-code" {
        crate::sessions::lookup_claude_session_profile(&cp.session_id).await
    } else {
        None
    };
    let bucket_key = match disk_claude_profile {
        Some(p) => format!("claude-code:{p}"),
        None => crate::sessions::external_turn_bucket_key(
            &cp.source,
            &index,
            Some(&cp.session_id),
            None,
        ),
    };
    let Some(permit) = crate::sessions::try_acquire_external_turn_permit(&bucket_key) else {
        return false;
    };
    let attempt = cp.attempts_done().saturating_add(1);
    let prompt_text = resume_prompt_for(&cp, attempt);
    let progress_path = cp.progress_path.as_deref().map(PathBuf::from);
    let meta = ActiveExternalTurn {
        task_id: task_id.to_owned(),
        source: cp.source.clone(),
        project_id: cp.project_id.clone(),
        session_id: Some(cp.session_id.clone()),
        handed_off_from: cp.handed_off_from.clone(),
        prompt_snippet: tr!(
            "automatic resume {attempt}/{MAX_ATTEMPTS}",
            "retomada automática {attempt}/{MAX_ATTEMPTS}"
        ),
        stage: "starting".to_owned(),
        bucket: Some(bucket_key),
        last_tool: None,
        steps: Vec::new(),
        steps_dropped: 0,
        partial_reply: None,
        started_at: now,
        updated_at: now,
    };
    let event = json!({
        "stage": "auto_resume",
        "source": cp.source,
        "project_id": cp.project_id,
        "session_id": cp.session_id,
        "attempt": attempt,
        "max_attempts": MAX_ATTEMPTS,
    });
    let run = ExternalTurnRun {
        task_id: task_id.to_owned(),
        source: cp.source.clone(),
        project_id: cp.project_id.clone(),
        repo_path: cp.repo_path.clone(),
        session_id: Some(cp.session_id.clone()),
        handed_off_from: cp.handed_off_from.clone(),
        notify_whatsapp: cp.notify_whatsapp,
        prompt_text,
        progress_path: progress_path.clone(),
        claude: crate::sessions::ClaudeOverrides {
            model: cp.model.clone(),
            effort: cp.effort.clone(),
            profile: None,
        },
        resume: Some(cp),
        started_at: now,
    };
    let (start_tx, start_rx) = tokio::sync::oneshot::channel::<()>();
    let st = state.clone();
    let join = tokio::spawn(async move {
        // Run only after registration and the ledger claim both succeeded.
        if start_rx.await.is_err() {
            return;
        }
        run_external_turn_worker(st, run, permit, None).await;
    });
    // Register BEFORE claiming so a `/cancel` racing the claim always finds the
    // handle (and a cancelled row then makes the claim below fail).
    if !state
        .code_runners
        .try_start_external_turn(meta, join.abort_handle())
    {
        join.abort();
        return false;
    }
    if !state
        .ledger
        .claim_suspended_task_matching(task_id, raw_cp, now)
        .await
        .unwrap_or(false)
    {
        state.code_runners.discard_external_turn(task_id);
        join.abort();
        return false;
    }
    if let Some(p) = &progress_path {
        append_progress_note(
            p,
            &format!("attempt {attempt}/{MAX_ATTEMPTS} started (automatic resume)"),
        );
    }
    tracing::info!(
        task_id,
        attempt,
        "resuming timed-out external claude-code turn"
    );
    let _ = state
        .ledger
        .append_event(task_id, EventType::ThoughtSummary, &event.to_string())
        .await;
    let _ = start_tx.send(());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn<'a>(sid: &'a str, started_at: i64, ended_at: i64) -> TimedOutTurn<'a> {
        TimedOutTurn {
            source: "claude-code",
            project_id: "theonebot",
            repo_path: "/home/dev/theonebot",
            session_id: sid,
            handed_off_from: None,
            notify_whatsapp: true,
            progress_path: Some(Path::new("/rt/progress/tsk_1.md")),
            started_at,
            ended_at,
            reason: "sessão claude-code ficou 1800s sem nenhuma saída",
        }
    }

    #[test]
    fn first_timeout_becomes_resumable_checkpoint() {
        let cp = record_timeout(None, &turn("sid-1", 1_000, 2_800));
        assert_eq!(cp.kind, EXTERNAL_RESUME_KIND);
        assert_eq!(cp.attempts_done(), 1);
        assert_eq!(cp.first_started_at, 1_000);
        assert_eq!(cp.progress_path.as_deref(), Some("/rt/progress/tsk_1.md"));
        assert_eq!(
            decide_resume(cp.attempts_done(), cp.first_started_at, 2_800),
            ResumeDecision::Resume {
                next_attempt: 2,
                resume_at: 2_860
            }
        );
        // Round-trips through `checkpoint_json` and is not mistaken for other kinds.
        let raw = serde_json::to_string(&cp).unwrap();
        assert_eq!(ExternalResumeCheckpoint::parse(&raw), Some(cp));
        assert!(ExternalResumeCheckpoint::parse(r#"{"kind":"agent_quota_suspended"}"#).is_none());
        assert!(serde_json::from_str::<nexus_orchestrator::TaskCheckpoint>(&raw).is_err());
    }

    #[test]
    fn later_timeouts_accumulate_and_track_latest_session() {
        let cp1 = record_timeout(None, &turn("sid-1", 0, 100));
        let cp2 = record_timeout(Some(cp1), &turn("sid-2", 200, 300));
        assert_eq!(cp2.attempts_done(), 2);
        assert_eq!(cp2.first_started_at, 0);
        assert_eq!(cp2.session_id, "sid-2");
        assert_eq!(cp2.attempts[1].attempt, 2);
    }

    #[test]
    fn budget_caps_attempts_at_six() {
        let now = 10_000;
        assert!(matches!(
            decide_resume(5, now - 3_600, now),
            ResumeDecision::Resume {
                next_attempt: 6,
                ..
            }
        ));
        // A 7th attempt is never scheduled.
        assert_eq!(
            decide_resume(6, now - 3_600, now),
            ResumeDecision::Exhausted
        );
    }

    #[test]
    fn budget_caps_elapsed_time_at_twelve_hours() {
        let first = 0;
        // Next start would land past 12 h since the first start.
        let now = MAX_ELAPSED_SECS - 30;
        assert_eq!(decide_resume(1, first, now), ResumeDecision::Exhausted);
        assert_eq!(
            decide_resume(1, first, MAX_ELAPSED_SECS + 1),
            ResumeDecision::Exhausted
        );
        assert!(matches!(
            decide_resume(1, first, 11 * 3600),
            ResumeDecision::Resume {
                next_attempt: 2,
                ..
            }
        ));
    }

    #[test]
    fn backoff_is_one_five_fifteen_minutes() {
        assert_eq!(backoff_secs(1), 60);
        assert_eq!(backoff_secs(2), 300);
        assert_eq!(backoff_secs(3), 900);
        assert_eq!(backoff_secs(5), 900);
    }

    #[test]
    fn exhausted_message_lists_every_attempt_honestly() {
        let mut cp = record_timeout(None, &turn("sid-1", 0, 1_800));
        for i in 1..6 {
            cp = record_timeout(Some(cp), &turn("sid-1", i * 2_000, i * 2_000 + 1_800));
        }
        let msg = exhausted_message(&cp, 12_000);
        assert!(msg.contains("6 attempt(s)"), "{msg}");
        assert!(msg.contains("No attempt completed"), "{msg}");
        for i in 1..=6 {
            assert!(msg.contains(&format!("attempt {i}:")), "{msg}");
        }
        assert!(msg.contains("/rt/progress/tsk_1.md"), "{msg}");
    }

    #[test]
    fn resume_prompt_points_at_progress_file_and_honest_statuses() {
        let p = resume_prompt(Some("/rt/progress/tsk_1.md"), 3);
        assert!(p.contains("attempt 3/6"));
        assert!(p.contains("/rt/progress/tsk_1.md"));
        for s in ["DONE", "WAITING_APPROVAL", "BLOCKED"] {
            assert!(p.contains(s), "{p}");
        }
    }

    #[test]
    fn progress_paths_live_under_runtime_and_reject_unsafe_ids() {
        let dir = progress_dir(Path::new("/rt/artifacts"));
        assert_eq!(dir, PathBuf::from("/rt/progress"));
        assert_eq!(
            progress_path_for(&dir, "tsk_abc-1"),
            Some(PathBuf::from("/rt/progress/tsk_abc-1/progress.md"))
        );
        assert_eq!(progress_path_for(&dir, "../etc"), None);
        assert_eq!(progress_path_for(&dir, ""), None);

        let sdir = session_progress_dir(&dir, "78a57eac-ebcf").unwrap();
        assert_eq!(sdir, PathBuf::from("/rt/progress/session-78a57eac-ebcf"));
        assert_eq!(session_progress_dir(&dir, "../x"), None);
        let in_session = progress_path_for(&sdir, "tsk_1").unwrap();
        assert_eq!(progress_add_dir(&in_session), Some(sdir.as_path()));
        let plain = progress_path_for(&dir, "tsk_1").unwrap();
        assert_eq!(
            progress_add_dir(&plain),
            Some(Path::new("/rt/progress/tsk_1"))
        );
    }

    #[test]
    fn seed_and_append_progress_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = progress_path_for(&tmp.path().join("progress"), "tsk_x").unwrap();
        let abs = seed_progress_file(&path, "tsk_x", "objetivo").unwrap();
        assert!(abs.is_absolute());
        append_progress_note(&abs, "tentativa 1/6 excedeu o tempo");
        // Re-seeding never clobbers what the session wrote.
        seed_progress_file(&path, "tsk_x", "outro").unwrap();
        let body = std::fs::read_to_string(&abs).unwrap();
        assert!(body.starts_with("# Progress of task tsk_x"));
        assert!(body.contains("Objective: objetivo"));
        assert!(body.contains("tentativa 1/6 excedeu o tempo"));
    }

    #[cfg(unix)]
    #[test]
    fn progress_note_never_follows_a_symlink() {
        let tmp = tempfile::tempdir().unwrap();
        let victim = tmp.path().join("victim.txt");
        std::fs::write(&victim, "intact").unwrap();
        let link = tmp.path().join("progress.md");
        std::os::unix::fs::symlink(&victim, &link).unwrap();
        append_progress_note(&link, "should not land");
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "intact");
    }

    #[test]
    fn unfinished_status_in_reply_tail_is_detected() {
        assert!(reply_reports_unfinished(
            "fiz X e Y.\n\nStatus: BLOCKED (falta token)"
        ));
        assert!(reply_reports_unfinished("Status: WAITING_APPROVAL"));
        assert!(!reply_reports_unfinished("Status: DONE, testes passaram"));
    }

    #[test]
    fn checkpoint_for_running_turn_keeps_model_effort_and_updates_session() {
        let cp = checkpoint_for_running_turn(
            None,
            "claude-code",
            "demo",
            "/tmp/demo-repo",
            "sid-1",
            Some("thr_1"),
            true,
            Some(Path::new("/rt/progress/tsk_1/progress.md")),
            1_000,
            Some("claude-opus-5-6"),
            Some("xhigh"),
        );
        assert_eq!(cp.kind, EXTERNAL_RESUME_KIND);
        assert_eq!(cp.session_id, "sid-1");
        assert_eq!(cp.model.as_deref(), Some("claude-opus-5-6"));
        assert_eq!(cp.effort.as_deref(), Some("xhigh"));
        assert_eq!(cp.attempts_done(), 0);
        assert!(ExternalResumeCheckpoint::parse(&serde_json::to_string(&cp).unwrap()).is_some());

        let updated = checkpoint_for_running_turn(
            Some(&cp),
            "claude-code",
            "demo",
            "/tmp/demo-repo",
            "sid-2",
            None,
            false,
            None,
            2_000,
            None,
            None,
        );
        assert_eq!(updated.session_id, "sid-2");
        assert_eq!(updated.first_started_at, 1_000);
        assert_eq!(updated.model.as_deref(), Some("claude-opus-5-6"));
        assert_eq!(updated.effort.as_deref(), Some("xhigh"));
        assert!(updated.notify_whatsapp);
    }

    #[test]
    fn resume_prompt_for_distinguishes_restart_from_timeout() {
        let timeout_cp = record_timeout(None, &turn("sid-1", 1_000, 2_800));
        let p_timeout = resume_prompt_for(&timeout_cp, 2);
        assert!(p_timeout.contains("cut off by a timeout"), "{p_timeout}");

        let restart_cp = record_timeout(
            None,
            &TimedOutTurn {
                reason: "daemon restarted (graceful shutdown)",
                ..turn("sid-1", 1_000, 1_200)
            },
        );
        let p_restart = resume_prompt_for(&restart_cp, 2);
        assert!(
            p_restart.contains("interrupted by a daemon restart"),
            "{p_restart}"
        );
        assert!(p_restart.contains("/rt/progress/tsk_1.md"), "{p_restart}");
    }
}
