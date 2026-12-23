//! R4 (docs/context-compaction-strategy.md §7.4): persistence for external Claude
//! Code turns. When the daemon kills a `claude -p` turn on its idle/hard timeout and
//! the session id is known, the task hibernates in `SUSPENDED_QUOTA` with an
//! [`ExternalResumeCheckpoint`] instead of turning `FAILED`. The periodic recovery
//! sweep (`agent::sweep_recoverable_agents_at`) relaunches it with `--resume <sid>`
//! and a short continuation prompt pointing at the per-task progress file, within a
//! budget of [`MAX_ATTEMPTS`] attempts or [`MAX_ELAPSED_SECS`] since the first start.

use std::io::Write;
use std::path::{Path, PathBuf};

use nexus_protocol::{lang::pick, tr};
use nexus_protocol::EventType;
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
    let res = opened
        .and_then(|mut f| writeln!(f, "\n> [nexus-daemon] {line}"));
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
        append_progress_note(
            Path::new(p),
            "resume budget spent; task marked FAILED",
        );
    }
    if cp.notify_whatsapp {
        let snippet: String = msg.chars().take(600).collect();
        let wa_text = tr!("❌ `[{}]` `{}` failed: {snippet}", "❌ `[{}]` `{}` falhou: {snippet}", cp.source, cp.project_id);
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
            reason: pick("daemon restarted during the attempt", "daemon reiniciado durante a tentativa"),
        },
    );
    match decide_resume(cp.attempts_done(), cp.first_started_at, now) {
        ResumeDecision::Resume { resume_at, .. } => {
            let Ok(raw) = serde_json::to_string(&cp) else {
                return false;
            };
            state
                .ledger
                .save_task_checkpoint(
                    task_id,
                    nexus_protocol::TaskStatus::SuspendedQuota,
                    0,
                    &raw,
                    Some(resume_at),
                )
                .await
                .unwrap_or(false)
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
    let Some(permit) = crate::sessions::try_acquire_external_turn_permit() else {
        return false;
    };
    let attempt = cp.attempts_done().saturating_add(1);
    let prompt_text = resume_prompt(cp.progress_path.as_deref(), attempt);
    let progress_path = cp.progress_path.as_deref().map(PathBuf::from);
    let meta = ActiveExternalTurn {
        task_id: task_id.to_owned(),
        source: cp.source.clone(),
        project_id: cp.project_id.clone(),
        session_id: Some(cp.session_id.clone()),
        handed_off_from: cp.handed_off_from.clone(),
        prompt_snippet: tr!("automatic resume {attempt}/{MAX_ATTEMPTS}", "retomada automática {attempt}/{MAX_ATTEMPTS}"),
        stage: "starting".to_owned(),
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
}
