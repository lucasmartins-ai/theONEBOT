//! `session.handoff`: sugar over `session.send` with `background: true` for
//! "one request per session". The bot writes a structured brief to
//! `runtime/handoffs/<id>.md`, opens a new external session with it, records the
//! parent → child link in `agent_messages`, and tells the thread what it opened.

use std::path::{Path, PathBuf};

use nexus_ledger::{NewAgentMessage, NewThreadMessage};
use nexus_protocol::{EventType, ThreadRole};
use nexus_protocol::{lang::pick, tr};
use serde_json::{Value, json};

use crate::state::{DaemonState, redact_for_whatsapp};
use crate::tools::ToolContext;

/// At most this many Claude Code sessions at once: each one can use a lot of quota.
pub const MAX_CONCURRENT_OPUS_SESSIONS: usize = 2;
/// External prompts stay well under the launcher's limits.
const MAX_BRIEF_CHARS: usize = 12_000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HandoffBrief {
    pub handoff_id: String,
    pub parent_task_id: String,
    pub project_id: String,
    pub source: String,
    pub objective: String,
    pub done_criteria: Option<String>,
    pub decisions: Vec<String>,
    pub open_items: Vec<String>,
    pub ids: Vec<String>,
    pub approvals: Vec<String>,
    pub invariants: Vec<String>,
    /// claude-code only: `--model` / `--effort` for the new session.
    pub model: Option<String>,
    pub effort: Option<String>,
}

impl HandoffBrief {
    /// Parses tool args; `None` with an error message when required ones are missing.
    pub fn from_args(
        handoff_id: String,
        parent_task_id: &str,
        source: &str,
        args: &Value,
    ) -> Result<Self, String> {
        let text = |k: &str| {
            args.get(k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let list = |k: &str| -> Vec<String> {
            match args.get(k) {
                Some(Value::Array(a)) => a
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
                Some(Value::String(s)) if !s.trim().is_empty() => vec![s.trim().to_owned()],
                _ => Vec::new(),
            }
        };
        let project_id = text("project_id").ok_or(pick(
            "`project_id` is required",
            "`project_id` é obrigatório",
        ))?;
        let objective = text("objective")
            .ok_or(pick("`objective` is required", "`objective` é obrigatório"))?;
        let overrides = crate::sessions::ClaudeOverrides::from_tool_args(args)?;
        Ok(Self {
            handoff_id,
            parent_task_id: parent_task_id.to_owned(),
            project_id,
            source: source.to_owned(),
            objective,
            done_criteria: text("done_criteria"),
            decisions: list("decisions"),
            open_items: list("open_items"),
            ids: list("ids"),
            approvals: list("approvals"),
            invariants: list("invariants"),
            model: overrides.model,
            effort: overrides.effort,
        })
    }

    /// Same shape as the hand-written briefs in `runtime/handoffs/`.
    pub fn render(&self) -> String {
        let mut md = format!(
            "# Handoff: {}\n\nOpened by theONEBOT (task `{}`).\n\n## Objective and definition of done\n\n{}\n",
            first_line(&self.objective, 80),
            self.parent_task_id,
            self.objective
        );
        if let Some(dc) = &self.done_criteria {
            md.push_str(&format!("\nDone when: {dc}\n"));
        }
        let mut section = |title: &str, items: &[String]| {
            if !items.is_empty() {
                md.push_str(&format!("\n## {title}\n\n"));
                for i in items {
                    md.push_str(&format!("- {i}\n"));
                }
            }
        };
        section("Decisions already made", &self.decisions);
        section("Open items and risks", &self.open_items);
        section("IDs and paths", &self.ids);
        section(
            "Approvals (reported by the chat, not checked)",
            &self.approvals,
        );
        section("Invariants", &self.invariants);
        md.push_str(
            "\n## Rules for this session\n\n\
             - Work until the definition of done is met, with evidence (test, output, readback).\n\
             - Keep milestones in the progress file named below at each relevant step, so that compaction and resume do not lose work.\n\
             - End with an honest status: DONE (with evidence), WAITING_APPROVAL or BLOCKED (concrete reason).\n",
        );
        md
    }
}

fn first_line(s: &str, max_chars: usize) -> String {
    let line = s.lines().next().unwrap_or("").trim();
    if line.chars().count() <= max_chars {
        line.to_owned()
    } else {
        let mut out: String = line.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}

/// `runtime/handoffs`, a sibling of `runtime/artifacts`.
pub fn handoffs_dir(artifacts_dir: &Path) -> PathBuf {
    artifacts_dir
        .parent()
        .unwrap_or(artifacts_dir)
        .join("handoffs")
}

/// Writes the DLP-redacted brief; returns `(path, redacted_text)`.
pub fn write_brief(
    artifacts_dir: &Path,
    dlp: &nexus_security::DlpRedactor,
    brief: &HandoffBrief,
) -> Result<(PathBuf, String), String> {
    let safe_id: String = brief
        .handoff_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if safe_id.is_empty() {
        return Err(pick("invalid handoff id", "handoff id inválido").to_owned());
    }
    let text = dlp
        .redact(&brief.render())
        .map_err(|e| tr!("DLP blocked the brief: {e}", "DLP bloqueou o brief: {e}"))?
        .text;
    if text.chars().count() > MAX_BRIEF_CHARS {
        return Err(tr!(
            "the brief is over {MAX_BRIEF_CHARS} characters; shorten the objective and the lists",
            "brief com mais de {MAX_BRIEF_CHARS} caracteres; resuma o objetivo e as listas"
        ));
    }
    let dir = handoffs_dir(artifacts_dir);
    let is_symlink =
        |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink());
    if dir.parent().is_some_and(is_symlink) {
        return Err(tr!(
            "{} is a symlink",
            "{} é um symlink",
            dir.parent().unwrap_or(&dir).display()
        ));
    }
    std::fs::create_dir_all(&dir)
        .map_err(|e| tr!("create {}: {e}", "criar {}: {e}", dir.display()))?;
    if is_symlink(&dir) {
        return Err(tr!("{} is a symlink", "{} é um symlink", dir.display()));
    }
    let path = dir.join(format!("{safe_id}.md"));
    // Write a temp file, then hard-link it into place: the final name either
    // holds the whole brief or does not exist, and is never overwritten.
    let tmp = dir.join(format!(".{safe_id}.md.tmp"));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let written = (|| {
        use std::io::Write;
        let mut f = opts.open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        std::fs::hard_link(&tmp, &path)
    })();
    let _ = std::fs::remove_file(&tmp);
    written.map_err(|e| tr!("write {}: {e}", "gravar {}: {e}", path.display()))?;
    Ok((path, text))
}

/// Handles the `session.handoff` tool after policy approval. Returns the tool output.
pub async fn run(state: &DaemonState, ctx: &ToolContext, source: &str, args: &Value) -> String {
    let handoff_id = nexus_protocol::new_id("hnd");
    let brief = match HandoffBrief::from_args(handoff_id.clone(), &ctx.task_id, source, args) {
        Ok(b) => b,
        Err(e) => return format!("error: {e}"),
    };
    // Check-and-launch under one lock, so two handoffs cannot both see a free
    // Opus slot.
    static LAUNCH_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _launch_guard = LAUNCH_LOCK.lock().await;
    if source == "claude-code" {
        let (active, _) = state.code_runners.list_external_turns();
        let running = active.iter().filter(|t| t.source == "claude-code").count();
        if running >= MAX_CONCURRENT_OPUS_SESSIONS {
            return tr!(
                "error: {running} Claude Code (Opus) sessions are already running; the limit is {MAX_CONCURRENT_OPUS_SESSIONS}. Wait for one to finish or use `source` codex-cli/antigravity/grok-build.",
                "error: já há {running} sessões Claude Code (Opus) rodando; o teto é {MAX_CONCURRENT_OPUS_SESSIONS}. Espere uma terminar ou use `source` codex-cli/antigravity/grok-build."
            );
        }
    }
    let (path, brief_text) = match write_brief(&state.artifacts_dir, &state.dlp, &brief) {
        Ok(v) => v,
        Err(e) => return format!("error: {e}"),
    };
    let prompt = format!("{brief_text}\n- Full brief: `{}`\n", path.display());
    let launched = match state
        .launch_external_session_turn(
            source,
            &brief.project_id,
            None,
            &prompt,
            ctx.notify_whatsapp,
            crate::sessions::ClaudeOverrides {
                model: brief.model.clone(),
                effort: brief.effort.clone(),
                profile: None,
            },
        )
        .await
    {
        Ok(l) => l,
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            return format!("error: {e}");
        }
    };
    let path_s = path.display().to_string();
    let _ = state
        .ledger
        .post_agent_message(&NewAgentMessage {
            root_task_id: &ctx.root_task_id,
            from_task_id: &ctx.task_id,
            to_task_id: Some(&launched.task_id),
            topic: "handoff",
            content: &format!(
                "{handoff_id}: {}",
                first_line(&redact_for_whatsapp(&state.dlp, &brief.objective), 200)
            ),
            artifacts_json: &json!([path_s]).to_string(),
        })
        .await;
    let objective_short = first_line(&redact_for_whatsapp(&state.dlp, &brief.objective), 160);
    let notice = tr!(
        "I opened the `{source}` session in `{}` for: {objective_short} (task `{}`, brief `{path_s}`).",
        "Abri a sessão `{source}` em `{}` para: {objective_short} (task `{}`, brief `{path_s}`).",
        launched.project_id,
        launched.task_id
    );
    if let Some(tid) = ctx.thread_id.as_deref() {
        let _ = state
            .ledger
            .append_thread_message(&NewThreadMessage {
                thread_id: tid,
                role: ThreadRole::System,
                content: &notice,
                slot_id: None,
                task_id: Some(&ctx.task_id),
                tokens_in: 0,
                tokens_out: 0,
            })
            .await;
        let _ = state
            .ledger
            .append_event(
                &ctx.task_id,
                EventType::ThoughtSummary,
                &json!({ "thread_id": tid, "stage": "handoff_opened", "child_task_id": launched.task_id }).to_string(),
            )
            .await;
    }
    notice
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use nexus_protocol::DlpConfig;
    #[cfg(unix)]
    use nexus_security::DlpRedactor;

    use super::*;

    #[test]
    fn brief_from_args_renders_handoff_sections() {
        let args = json!({
            "project_id": "theonebot",
            "objective": "Corrigir o streaming do ProjectsView\nDetalhes...",
            "done_criteria": "bolha ao vivo em 200 ms",
            "decisions": ["fila fica no cliente"],
            "open_items": "testar mobile",
            "invariants": ["não reiniciar o daemon sem avisar"],
        });
        let b =
            HandoffBrief::from_args("hnd_1".into(), "tsk_parent", "claude-code", &args).unwrap();
        assert_eq!(b.open_items, vec!["testar mobile"]);
        let md = b.render();
        assert!(md.starts_with("# Handoff: Corrigir o streaming do ProjectsView\n"));
        assert!(md.contains("task `tsk_parent`"));
        assert!(md.contains("Done when: bolha ao vivo em 200 ms"));
        assert!(md.contains("## Decisions already made\n\n- fila fica no cliente"));
        assert!(md.contains("## Invariants"));
        assert!(!md.contains("## Approvals"));

        let missing = HandoffBrief::from_args(
            "hnd_2".into(),
            "t",
            "claude-code",
            &json!({"project_id": "x"}),
        );
        assert!(missing.is_err());
    }

    #[cfg(unix)]
    #[test]
    fn write_brief_is_private_and_never_overwrites() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let artifacts = tmp.path().join("artifacts");
        let dlp = DlpRedactor::new(DlpConfig::default());
        let b = HandoffBrief {
            handoff_id: "hnd_x".into(),
            project_id: "p".into(),
            objective: "o".into(),
            ..HandoffBrief::default()
        };
        let (path, _) = write_brief(&artifacts, &dlp, &b).unwrap();
        assert_eq!(path, tmp.path().join("handoffs/hnd_x.md"));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert!(write_brief(&artifacts, &dlp, &b).is_err());

        let bad = HandoffBrief {
            handoff_id: "../..".into(),
            ..b
        };
        assert!(write_brief(&artifacts, &dlp, &bad).is_err());
    }
}
