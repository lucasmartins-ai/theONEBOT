//! Project rules API (`GET/POST /api/v1/projects/{id}/rules`).
//!
//! Reads and appends concise guidelines to a confined repository's `AGENTS.md`
//! or `CLAUDE.md`, surfacing the 80-line guidance recommendation and blocking any
//! secret/credential patterns via `DlpRedactor`.

use std::collections::HashMap;
use std::fs::{OpenOptions, Permissions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use nexus_ledger::NewTask;
use nexus_protocol::{EventType, Sensitivity, TaskStatus, new_id, os};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::state::DaemonState;

const MAX_RULES_READ_BYTES: u64 = 128 * 1024;
const MAX_RULE_CHARS: usize = 400;
const MAX_RULE_LINES: usize = 3;
const RULES_AUDIT_TASK_ID: &str = "tsk_rules_audit";

static RULES_WRITE_LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

async fn lock_rules_target(key: &Path) -> tokio::sync::OwnedMutexGuard<()> {
    let entry = {
        let mut map = RULES_WRITE_LOCKS.lock().await;
        Arc::clone(
            map.entry(key.to_path_buf())
                .or_insert_with(|| Arc::new(Mutex::new(()))),
        )
    };
    entry.lock_owned().await
}

#[derive(Deserialize)]
pub struct AppendRuleReq {
    pub rule: String,
    pub target: Option<String>,
}

struct ConfinedRulesFile {
    canon: PathBuf,
    content: String,
    permissions: Permissions,
}

fn open_regular_confined(
    repo_canon: &Path,
    target: &Path,
    filename: &'static str,
) -> Result<Option<ConfinedRulesFile>, (StatusCode, String)> {
    if std::fs::symlink_metadata(target).is_err() {
        return Ok(None);
    }
    let canon = os::canonicalize(target).map_err(|e| {
        (
            StatusCode::FORBIDDEN,
            format!("cannot canonicalize `{filename}`: {e}"),
        )
    })?;
    if !canon.starts_with(repo_canon) {
        return Err((
            StatusCode::FORBIDDEN,
            format!("`{filename}` symlink escapes repository root"),
        ));
    }

    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = opts.open(&canon).map_err(|e| {
        #[cfg(unix)]
        let is_eloop = e.raw_os_error() == Some(libc::ELOOP);
        #[cfg(not(unix))]
        let is_eloop = false;
        if e.kind() == std::io::ErrorKind::InvalidInput || is_eloop {
            (
                StatusCode::FORBIDDEN,
                format!("`{filename}` cannot be opened safely: {e}"),
            )
        } else {
            (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
        }
    })?;

    let meta = file
        .metadata()
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if !meta.is_file() {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("`{filename}` is not a regular file"),
        ));
    }
    if meta.len() > MAX_RULES_READ_BYTES {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("`{filename}` exceeds {MAX_RULES_READ_BYTES} bytes"),
        ));
    }

    let mut buf = Vec::new();
    file.take(MAX_RULES_READ_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if (buf.len() as u64) > MAX_RULES_READ_BYTES {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("`{filename}` exceeds {MAX_RULES_READ_BYTES} bytes"),
        ));
    }
    let content = String::from_utf8(buf).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            format!("`{filename}` must be valid UTF-8"),
        )
    })?;
    Ok(Some(ConfinedRulesFile {
        canon,
        content,
        permissions: meta.permissions(),
    }))
}

async fn resolve_confined_project_dir(
    st: &DaemonState,
    project_id: &str,
) -> Result<PathBuf, (StatusCode, String)> {
    let Some(spec) = st.resolve_project_spec(project_id).await else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("project `{project_id}` not found"),
        ));
    };
    let Some(canon) = crate::sessions::validate_project_dir(&spec.repo_path) else {
        return Err((
            StatusCode::FORBIDDEN,
            format!("project directory for `{project_id}` is invalid or outside HOME"),
        ));
    };
    Ok(canon)
}

fn pick_rules_filename(
    repo_canon: &Path,
    requested: Option<&str>,
) -> Result<&'static str, (StatusCode, String)> {
    if let Some(raw) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        return match raw {
            "AGENTS.md" => Ok("AGENTS.md"),
            "CLAUDE.md" => Ok("CLAUDE.md"),
            other => Err((
                StatusCode::BAD_REQUEST,
                format!("unsupported rules target `{other}` (expected AGENTS.md or CLAUDE.md)"),
            )),
        };
    }
    if repo_canon.join("AGENTS.md").exists() {
        Ok("AGENTS.md")
    } else if repo_canon.join("CLAUDE.md").exists() {
        Ok("CLAUDE.md")
    } else {
        Ok("AGENTS.md")
    }
}

async fn read_confined_rules_file(
    st: &DaemonState,
    repo_canon: &Path,
    filename: &'static str,
) -> Result<Value, (StatusCode, String)> {
    let repo_c = repo_canon.to_path_buf();
    let target = repo_canon.join(filename);
    let target_c = target.clone();
    let loaded =
        tokio::task::spawn_blocking(move || open_regular_confined(&repo_c, &target_c, filename))
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;

    if let Some(file) = loaded {
        let content = st
            .dlp
            .redact(&file.content)
            .map(|r| r.text)
            .unwrap_or_else(|_| "[content blocked by DLP]".to_owned());
        let line_count = content.lines().count();
        return Ok(json!({
            "path": file.canon.to_string_lossy(),
            "filename": filename,
            "exists": true,
            "line_count": line_count,
            "over_80_lines": line_count > 80,
            "content": content,
        }));
    }

    Ok(json!({
        "path": target.to_string_lossy(),
        "filename": filename,
        "exists": false,
        "line_count": 0,
        "over_80_lines": false,
        "content": "",
    }))
}

pub async fn get_project_rules(
    State(st): State<DaemonState>,
    AxumPath(project_id): AxumPath<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let repo_canon = resolve_confined_project_dir(&st, &project_id).await?;
    let filename = pick_rules_filename(&repo_canon, None)?;
    let info = read_confined_rules_file(&st, &repo_canon, filename).await?;
    Ok(Json(info))
}

pub async fn append_project_rule(
    State(st): State<DaemonState>,
    AxumPath(project_id): AxumPath<String>,
    Json(body): Json<AppendRuleReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let repo_canon = resolve_confined_project_dir(&st, &project_id).await?;
    let trimmed = body.rule.trim();
    if trimmed.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "rule cannot be empty".into()));
    }
    if trimmed.chars().count() > MAX_RULE_CHARS {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("rule exceeds {MAX_RULE_CHARS} characters"),
        ));
    }
    let lines: Vec<&str> = trimmed.lines().collect();
    if lines.len() > MAX_RULE_LINES {
        return Err((
            StatusCode::BAD_REQUEST,
            format!(
                "rule must be 1..={MAX_RULE_LINES} lines (received {})",
                lines.len()
            ),
        ));
    }
    let redacted = st.dlp.redact(trimmed).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            "rule rejected by DLP: secret material detected".to_owned(),
        )
    })?;
    if redacted.text != trimmed {
        return Err((
            StatusCode::BAD_REQUEST,
            "rule rejected by DLP: sensitive pattern detected".to_owned(),
        ));
    }

    let filename = pick_rules_filename(&repo_canon, body.target.as_deref())?;
    let target = repo_canon.join(filename);
    let _write_guard = lock_rules_target(&target).await;

    let repo_c = repo_canon.clone();
    let target_c = target.clone();
    let trimmed_c = trimmed.to_owned();
    tokio::task::spawn_blocking(move || -> Result<(), (StatusCode, String)> {
        let existing = open_regular_confined(&repo_c, &target_c, filename)?;
        let (dest_path, mut next_content, existing_perms) = match existing {
            Some(f) => (f.canon, f.content, Some(f.permissions)),
            None => (target_c.clone(), String::new(), None),
        };
        if !next_content.is_empty() && !next_content.ends_with('\n') {
            next_content.push('\n');
        }
        next_content.push_str(&trimmed_c);
        next_content.push('\n');

        if (next_content.len() as u64) > MAX_RULES_READ_BYTES {
            return Err((
                StatusCode::PAYLOAD_TOO_LARGE,
                format!("`{filename}` would exceed {MAX_RULES_READ_BYTES} bytes"),
            ));
        }

        let parent = dest_path.parent().unwrap_or(&repo_c);
        let parent_canon = os::canonicalize(parent).map_err(|e| {
            (
                StatusCode::FORBIDDEN,
                format!("cannot resolve parent directory for `{filename}`: {e}"),
            )
        })?;
        if !parent_canon.starts_with(&repo_c) {
            return Err((
                StatusCode::FORBIDDEN,
                format!("`{filename}` destination escapes repository root"),
            ));
        }

        let tmp_name = format!(".{filename}.{}", new_id("tmp"));
        let tmp_path = parent_canon.join(tmp_name);
        {
            use std::io::Write;
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            f.write_all(next_content.as_bytes())
                .and_then(|_| f.sync_all())
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        }
        if let Some(perms) = existing_perms
            && let Err(err) = std::fs::set_permissions(&tmp_path, perms)
        {
            let _ = std::fs::remove_file(&tmp_path);
            return Err((StatusCode::INTERNAL_SERVER_ERROR, err.to_string()));
        }
        if let Err(err) = std::fs::rename(&tmp_path, &dest_path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err((StatusCode::INTERNAL_SERVER_ERROR, err.to_string()));
        }
        Ok(())
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;

    if st
        .ledger
        .get_task(RULES_AUDIT_TASK_ID)
        .await
        .ok()
        .flatten()
        .is_none()
    {
        let _ = st
            .ledger
            .insert_task(&NewTask {
                task_id: RULES_AUDIT_TASK_ID,
                root_task_id: RULES_AUDIT_TASK_ID,
                parent_task_id: None,
                role: "system",
                objective: "Project rules audit log",
                status: TaskStatus::Done,
                sensitivity: Sensitivity::Standard,
            })
            .await;
    }
    let _ = st
        .ledger
        .append_event(
            RULES_AUDIT_TASK_ID,
            EventType::LearningUpdated,
            &json!({
                "project_id": project_id,
                "filename": filename,
                "chars": trimmed.chars().count(),
            })
            .to_string(),
        )
        .await;

    let info = read_confined_rules_file(&st, &repo_canon, filename).await?;
    Ok(Json(info))
}
