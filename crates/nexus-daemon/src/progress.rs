//! Durable milestones for the internal agent loop, kept by the daemon in
//! `runtime/progress/<task_id>/progress.md` (same layout as R4's external turns,
//! see [`crate::external_resume::progress_path_for`]).
//!
//! The file is the source of truth for two recoveries:
//! - **Loop compaction**: when the loop transcript nears the context ceiling, the
//!   middle turns are replaced by this file (no model call, nothing invented).
//! - **Restart resume**: a task left `RUNNING` with no live worker (daemon restart)
//!   is relaunched from this file, which lists side effects that must not repeat.
//!
//! The markdown is for people; the trailing JSON comment is what the daemon parses.

use std::path::{Path, PathBuf};

use nexus_protocol::AutonomyMode;
use nexus_security::DlpRedactor;
use serde::{Deserialize, Serialize};

use crate::state::now_secs;

/// `kind` of a checkpoint written by the internal agent loop.
pub const LOOP_PROGRESS_KIND: &str = "agent_loop";
/// Restart resumes allowed per task before it is failed honestly.
pub const MAX_RESTART_RESUMES: u32 = 2;
/// Most recent steps kept in the file. Side effects have their own, larger cap;
/// once any is dropped the task is no longer resumed automatically.
const MAX_STEPS_KEPT: usize = 60;
const MAX_SIDE_EFFECTS_KEPT: usize = 200;
const MAX_LINE_CHARS: usize = 240;
const JSON_MARKER: &str = "<!-- NEXUS_PROGRESS_JSON:";

/// How a tool call ended, as recorded in the milestones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepOutcome {
    Ok,
    /// The tool ran but reported an error (`error: …` output).
    Error,
    Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProgressStatus {
    InProgress,
    Done,
    WaitingApproval,
    Blocked,
}

impl ProgressStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InProgress => "IN_PROGRESS",
            Self::Done => "DONE",
            Self::WaitingApproval => "WAITING_APPROVAL",
            Self::Blocked => "BLOCKED",
        }
    }
}

/// Everything needed to relaunch the loop after a restart, plus the milestones.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoopProgress {
    pub kind: String,
    pub task_id: String,
    pub root_task_id: String,
    pub depth: i64,
    pub thread_id: Option<String>,
    pub role: String,
    pub autonomy: AutonomyMode,
    #[serde(default)]
    pub goal_id: Option<String>,
    pub notify_whatsapp: bool,
    pub persist_to_thread: bool,
    pub max_steps: usize,
    /// Slots the run was restricted to (kept on resume).
    #[serde(default)]
    pub explicit_slots: Vec<String>,
    /// The original user message is already in the thread (resume must not add one).
    #[serde(default)]
    pub user_message_persisted: bool,
    /// Loop step of the last recorded milestone (resume continues the step budget).
    #[serde(default)]
    pub loop_step: usize,
    /// DLP-redacted objective.
    pub objective: String,
    pub status: ProgressStatus,
    /// `step N: tool(target) → ok|error|denied`, newest last, capped.
    #[serde(default)]
    pub steps: Vec<String>,
    #[serde(default)]
    pub steps_dropped: u32,
    /// Completed non-read-only tool calls: already done, never repeat.
    #[serde(default)]
    pub side_effects: Vec<String>,
    /// Side effects that no longer fit the file: resume is unsafe once this is > 0.
    #[serde(default)]
    pub side_effects_dropped: u32,
    /// A mutating call that started but has no recorded outcome yet. After a
    /// crash it may or may not have happened.
    #[serde(default)]
    pub in_flight: Option<String>,
    #[serde(default)]
    pub restarts: u32,
    pub updated_at: i64,
}

impl LoopProgress {
    /// Records a mutating call before it runs, so a crash mid-call still leaves
    /// a trace. `target` must already be DLP-redacted.
    pub fn begin_side_effect(&mut self, step: usize, tool: &str, target: Option<&str>) {
        if is_read_only_tool(tool) {
            return;
        }
        self.loop_step = step;
        self.in_flight = Some(clip(
            &format!("step {step}: {}", describe(tool, target)),
            MAX_LINE_CHARS,
        ));
        self.updated_at = now_secs();
    }

    /// `target` must already be DLP-redacted (clipping happens here).
    pub fn record_step(
        &mut self,
        step: usize,
        tool: &str,
        target: Option<&str>,
        outcome: StepOutcome,
    ) {
        let line = format!(
            "step {step}: {} → {}",
            describe(tool, target),
            match outcome {
                StepOutcome::Ok => "ok",
                StepOutcome::Error => "error",
                StepOutcome::Denied => "denied",
            }
        );
        self.loop_step = step;
        // A failed mutating call may still have changed something (timeout
        // after the write): it stays on the do-not-repeat list too.
        if outcome != StepOutcome::Denied && !is_read_only_tool(tool) {
            self.in_flight = None;
            self.side_effects.push(clip(&line, MAX_LINE_CHARS));
            if self.side_effects.len() > MAX_SIDE_EFFECTS_KEPT {
                let extra = self.side_effects.len() - MAX_SIDE_EFFECTS_KEPT;
                self.side_effects.drain(..extra);
                self.side_effects_dropped = self.side_effects_dropped.saturating_add(extra as u32);
            }
        }
        self.steps.push(clip(&line, MAX_LINE_CHARS));
        if self.steps.len() > MAX_STEPS_KEPT {
            let extra = self.steps.len() - MAX_STEPS_KEPT;
            self.steps.drain(..extra);
            self.steps_dropped = self.steps_dropped.saturating_add(extra as u32);
        }
        self.updated_at = now_secs();
    }

    /// Before a relaunch: a call that was in flight when the daemon died becomes
    /// a permanent "may have happened" side effect, so a later call cannot erase it.
    pub fn settle_interrupted(&mut self) {
        if let Some(f) = self.in_flight.take() {
            self.side_effects.push(clip(
                &format!("{f} → INTERRUPTED: it may have run; check before repeating"),
                MAX_LINE_CHARS,
            ));
            if self.side_effects.len() > MAX_SIDE_EFFECTS_KEPT {
                self.side_effects.remove(0);
                self.side_effects_dropped = self.side_effects_dropped.saturating_add(1);
            }
        }
    }

    /// Markdown for people, followed by the JSON the daemon parses back.
    pub fn render_markdown(&self) -> String {
        let mut md = format!(
            "# Progress of task {}\n\n- Status: {}\n- Objective: {}\n- Resumes after restart: {}\n- Updated at (unix): {}\n",
            self.task_id,
            self.status.as_str(),
            self.objective.trim(),
            self.restarts,
            self.updated_at,
        );
        md.push_str("\n## Side effects already carried out (do NOT repeat)\n");
        if self.side_effects_dropped > 0 {
            md.push_str(&format!(
                "- (+{} earlier side effects omitted)\n",
                self.side_effects_dropped
            ));
        }
        if let Some(f) = &self.in_flight {
            md.push_str(&format!(
                "- {f} → INTERRUPTED: it may have run; check before repeating\n"
            ));
        }
        if self.side_effects.is_empty() && self.in_flight.is_none() {
            md.push_str("- (none)\n");
        }
        for s in &self.side_effects {
            md.push_str(&format!("- {s}\n"));
        }
        md.push_str("\n## Completed steps\n");
        if self.steps_dropped > 0 {
            md.push_str(&format!(
                "- (+{} earlier steps omitted)\n",
                self.steps_dropped
            ));
        }
        if self.steps.is_empty() {
            md.push_str("- (none)\n");
        }
        for s in &self.steps {
            md.push_str(&format!("- {s}\n"));
        }
        if let Ok(json) = serde_json::to_string(self) {
            // Escaping `<` and `>` keeps both the marker and `-->` out of the
            // JSON, so neither can appear inside a string value.
            md.push_str(&format!(
                "\n{JSON_MARKER}{} -->\n",
                json.replace('<', "\\u003c").replace('>', "\\u003e")
            ));
        }
        md
    }

    /// Markdown without the machine JSON, for prompts.
    pub fn render_for_prompt(&self) -> String {
        let md = self.render_markdown();
        match md.rfind(JSON_MARKER) {
            Some(i) => md[..i].trim_end().to_owned(),
            None => md,
        }
    }

    pub fn parse_markdown(md: &str) -> Option<Self> {
        let start = md.rfind(JSON_MARKER)? + JSON_MARKER.len();
        let rest = &md[start..];
        let end = rest.find(" -->")?;
        serde_json::from_str::<Self>(rest[..end].trim())
            .ok()
            .filter(|p| p.kind == LOOP_PROGRESS_KIND)
    }
}

/// Read-only tools never count as side effects (mirrors the policy exemption list).
pub(crate) fn is_read_only_tool(tool: &str) -> bool {
    matches!(
        tool,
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

fn describe(tool: &str, target: Option<&str>) -> String {
    match target {
        Some(t) if !t.trim().is_empty() => format!("{tool}({})", clip(t.trim(), 120)),
        _ => tool.to_owned(),
    }
}

fn clip(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// `runtime/progress/<task_id>/progress.md` for this daemon's artifacts dir.
pub fn loop_progress_path(artifacts_dir: &Path, task_id: &str) -> Option<PathBuf> {
    crate::external_resume::progress_path_for(
        &crate::external_resume::progress_dir(artifacts_dir),
        task_id,
    )
}

fn is_symlink(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

/// The file, its task dir and the `progress/` root must not be symlinks.
fn path_has_symlink(path: &Path) -> bool {
    path.ancestors().take(3).any(is_symlink)
}

pub fn load(path: &Path) -> Option<LoopProgress> {
    if path_has_symlink(path) {
        return None;
    }
    LoopProgress::parse_markdown(&std::fs::read_to_string(path).ok()?)
}

/// DLP-redacts and writes atomically (temp file + rename, never through a symlink).
pub fn save(path: &Path, dlp: &DlpRedactor, p: &LoopProgress) -> Result<(), String> {
    let dir = path.parent().ok_or("progress path has no parent")?;
    if dir.parent().is_some_and(is_symlink) {
        return Err("progress root is a symlink".to_owned());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("create progress dir: {e}"))?;
    if path_has_symlink(path) {
        return Err("progress path goes through a symlink".to_owned());
    }
    let safe = dlp
        .redact(&p.render_markdown())
        .map_err(|e| format!("DLP blocked progress file: {e}"))?
        .text;
    let tmp = path.with_extension("md.tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    {
        use std::io::Write;
        let mut f = opts
            .open(&tmp)
            .map_err(|e| format!("open temp progress file: {e}"))?;
        f.write_all(safe.as_bytes())
            .map_err(|e| format!("write temp progress file: {e}"))?;
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("rename progress file: {e}"))
}

/// Prompt for relaunching a task interrupted by a daemon restart.
pub fn restart_resume_objective(p: &LoopProgress) -> String {
    format!(
        "{}\n\n[nexus] Automatic resume {}/{} after a daemon restart: this task was interrupted midway. The milestones below were recorded by the daemon at each step. Do not repeat any listed side effect; check the state before acting. End with an honest status: DONE (with evidence), WAITING_APPROVAL or BLOCKED (concrete reason).\n\n{}",
        p.objective.trim(),
        p.restarts,
        MAX_RESTART_RESUMES,
        p.render_for_prompt()
    )
}

#[cfg(test)]
mod tests {
    use nexus_protocol::DlpConfig;

    use super::*;

    fn sample() -> LoopProgress {
        LoopProgress {
            kind: LOOP_PROGRESS_KIND.to_owned(),
            task_id: "tsk_p1".into(),
            root_task_id: "tsk_p1".into(),
            depth: 0,
            thread_id: Some("thr_1".into()),
            role: "chat".into(),
            autonomy: AutonomyMode::Balanced,
            goal_id: None,
            notify_whatsapp: true,
            persist_to_thread: true,
            max_steps: 12,
            explicit_slots: Vec::new(),
            user_message_persisted: true,
            loop_step: 0,
            objective: "Arrumar o build --> e avisar".into(),
            status: ProgressStatus::InProgress,
            steps: Vec::new(),
            steps_dropped: 0,
            side_effects: Vec::new(),
            side_effects_dropped: 0,
            in_flight: None,
            restarts: 0,
            updated_at: 1,
        }
    }

    #[test]
    fn round_trips_and_tracks_side_effects() {
        let tmp = tempfile::tempdir().unwrap();
        let path = loop_progress_path(&tmp.path().join("artifacts"), "tsk_p1").unwrap();
        assert!(path.ends_with("progress/tsk_p1/progress.md"));
        let dlp = DlpRedactor::new(DlpConfig::default());

        let mut p = sample();
        p.record_step(1, "fs.read", Some("main.rs"), StepOutcome::Ok);
        p.begin_side_effect(2, "shell.exec", Some("cargo build"));
        p.record_step(2, "shell.exec", Some("cargo build"), StepOutcome::Ok);
        p.record_step(3, "whatsapp.send_message", None, StepOutcome::Denied);
        p.record_step(4, "session.handoff", None, StepOutcome::Error);
        p.begin_side_effect(5, "git.push", Some("origin main"));
        save(&path, &dlp, &p).unwrap();

        let back = load(&path).unwrap();
        assert_eq!(back, p);
        assert_eq!(
            back.side_effects,
            vec![
                "step 2: shell.exec(cargo build) → ok",
                "step 4: session.handoff → error"
            ]
        );
        assert_eq!(back.loop_step, 5);
        let md = std::fs::read_to_string(&path).unwrap();
        assert!(md.contains("do NOT repeat"));
        assert!(md.contains("step 4: session.handoff → error"));
        assert!(
            back.side_effects
                .iter()
                .any(|l| l.contains("session.handoff → error"))
        );
        assert!(md.contains("step 5: git.push(origin main) → INTERRUPTED"));

        // A read after the crash cannot erase the interrupted mutation.
        let mut resumed = back.clone();
        resumed.record_step(6, "fs.read", Some("x"), StepOutcome::Ok);
        assert!(resumed.in_flight.is_some());
        resumed.settle_interrupted();
        resumed.begin_side_effect(7, "fs.write", Some("y"));
        resumed.record_step(7, "fs.write", Some("y"), StepOutcome::Ok);
        assert!(
            resumed
                .side_effects
                .iter()
                .any(|l| l.contains("git.push(origin main) → INTERRUPTED"))
        );
        assert!(!p.render_for_prompt().contains(JSON_MARKER));
    }

    #[test]
    fn caps_steps_but_keeps_side_effects() {
        let mut p = sample();
        for i in 0..(MAX_STEPS_KEPT + 5) {
            p.record_step(i, "fs.write", Some("a.txt"), StepOutcome::Ok);
        }
        assert_eq!(p.steps.len(), MAX_STEPS_KEPT);
        assert_eq!(p.steps_dropped, 5);
        assert_eq!(p.side_effects.len(), MAX_STEPS_KEPT + 5);
        for i in 0..MAX_SIDE_EFFECTS_KEPT {
            p.record_step(i, "fs.write", Some("b.txt"), StepOutcome::Ok);
        }
        assert_eq!(p.side_effects.len(), MAX_SIDE_EFFECTS_KEPT);
        assert_eq!(p.side_effects_dropped, (MAX_STEPS_KEPT + 5) as u32);
        assert!(p.side_effects.last().unwrap().contains("b.txt"));
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinked_file_and_foreign_json() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real.md");
        std::fs::write(&real, sample().render_markdown()).unwrap();
        let link = tmp.path().join("link.md");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(load(&real).is_some());
        assert!(load(&link).is_none());

        // Symlinked task dir or progress root is refused too.
        let root = tmp.path().join("real_root");
        std::fs::create_dir_all(root.join("tsk_x")).unwrap();
        std::fs::write(root.join("tsk_x/progress.md"), sample().render_markdown()).unwrap();
        let linked_root = tmp.path().join("progress");
        std::os::unix::fs::symlink(&root, &linked_root).unwrap();
        let via_link = linked_root.join("tsk_x/progress.md");
        assert!(load(&via_link).is_none());
        let dlp = DlpRedactor::new(DlpConfig::default());
        assert!(save(&via_link, &dlp, &sample()).is_err());

        // The marker inside the objective cannot hijack the footer.
        let mut tricky = sample();
        tricky.objective = format!("explique {JSON_MARKER} e -->");
        assert_eq!(
            LoopProgress::parse_markdown(&tricky.render_markdown()),
            Some(tricky)
        );

        let mut other = sample();
        other.kind = "external_turn_resume".into();
        assert!(LoopProgress::parse_markdown(&other.render_markdown()).is_none());
    }

    #[test]
    fn resume_objective_lists_side_effects() {
        let mut p = sample();
        p.restarts = 1;
        p.record_step(4, "git.commit", Some("abc123"), StepOutcome::Ok);
        let o = restart_resume_objective(&p);
        assert!(o.starts_with("Arrumar o build"));
        assert!(o.contains("1/2"));
        assert!(o.contains("git.commit(abc123)"));
        assert!(!o.contains(JSON_MARKER));
    }
}
