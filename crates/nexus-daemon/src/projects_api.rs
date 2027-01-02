//! Folderless managed workspaces, custom project registry, and 0-token
//! deterministic repository matching for Projects, Swarms, and WhatsApp dispatch.
//!
//! Custom projects created from the UI or WhatsApp auto-dispatch are persisted in
//! SQLite `ui_preferences` under `custom_projects_v1` so they survive restarts
//! without schema migrations and take effect immediately across all endpoints.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use nexus_ledger::Ledger;
use nexus_protocol::os::{self, expand_tilde};
use nexus_protocol::{ProjectSpec, ProjectsConfig, SwarmStatus};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::Mutex as AsyncMutex;

use crate::sessions::{
    DiscoveredProject, WorkspaceIndex, invalidate_workspace_index, slugify_project_id,
    validate_project_dir,
};
use crate::state::{DaemonState, now_secs};

const CUSTOM_PROJECTS_PREF_KEY: &str = "custom_projects_v1";
const MAX_CUSTOM_PROJECTS: usize = 200;

fn custom_projects_lock() -> &'static AsyncMutex<()> {
    static LOCK: OnceLock<AsyncMutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| AsyncMutex::new(()))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CustomProjectEntry {
    pub project_id: String,
    pub name: String,
    pub repo_path: String,
    #[serde(default)]
    pub managed: bool,
    #[serde(default)]
    pub test_cmd: Option<String>,
    #[serde(default)]
    pub lint_cmd: Option<String>,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct CustomProjectsDoc {
    #[serde(default)]
    projects: Vec<CustomProjectEntry>,
    /// Deleted project IDs are retired so new projects never inherit old Swarms or checkpoints.
    #[serde(default)]
    retired_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateProjectReq {
    pub name: String,
    /// Optional existing folder inside `$HOME`. When omitted/blank, creates a
    /// managed folderless workspace ready for both Chat and Swarms.
    #[serde(default)]
    pub repo_path: Option<String>,
    #[serde(default = "default_true")]
    pub init_git: bool,
    #[serde(default)]
    pub test_cmd: Option<String>,
    #[serde(default)]
    pub lint_cmd: Option<String>,
}

fn default_true() -> bool {
    true
}

pub async fn load_custom_projects(ledger: &Ledger) -> Vec<CustomProjectEntry> {
    let Ok(Some((raw, _))) = ledger.get_ui_preferences(CUSTOM_PROJECTS_PREF_KEY).await else {
        return Vec::new();
    };
    serde_json::from_str::<CustomProjectsDoc>(&raw)
        .map(|d| d.projects)
        .unwrap_or_default()
}

/// Strict read used on write paths so transient SQLite or decode failures never
/// overwrite existing custom projects with an empty list.
async fn load_custom_projects_doc_strict(
    ledger: &Ledger,
) -> Result<CustomProjectsDoc, (StatusCode, String)> {
    let raw_opt = ledger
        .get_ui_preferences(CUSTOM_PROJECTS_PREF_KEY)
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to read custom projects registry: {e}"),
            )
        })?;
    let Some((raw, _)) = raw_opt else {
        return Ok(CustomProjectsDoc::default());
    };
    serde_json::from_str::<CustomProjectsDoc>(&raw).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("corrupted custom projects registry: {e}"),
        )
    })
}

async fn save_custom_projects_doc(
    ledger: &Ledger,
    doc: &CustomProjectsDoc,
) -> Result<(), (StatusCode, String)> {
    let payload = serde_json::to_string(doc)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    ledger
        .upsert_ui_preferences(CUSTOM_PROJECTS_PREF_KEY, &payload, now_secs())
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(())
}

/// Builds an effective `ProjectsConfig` merging static `projects.local.toml`
/// entries with UI/WhatsApp-created custom projects from SQLite.
pub async fn merged_projects_config(
    base: &ProjectsConfig,
    ledger: &Ledger,
) -> (ProjectsConfig, HashMap<String, CustomProjectEntry>) {
    let custom = load_custom_projects(ledger).await;
    if custom.is_empty() {
        return (base.clone(), HashMap::new());
    }
    let mut merged = base.clone();
    let mut by_id = HashMap::with_capacity(custom.len());
    for entry in custom {
        if !merged.projects.contains_key(&entry.project_id) {
            merged.projects.insert(
                entry.project_id.clone(),
                ProjectSpec {
                    repo_path: entry.repo_path.clone(),
                    test_cmd: entry.test_cmd.clone(),
                    lint_cmd: entry.lint_cmd.clone(),
                    role_overrides: BTreeMap::new(),
                },
            );
        }
        by_id.insert(entry.project_id.clone(), entry);
    }
    (merged, by_id)
}

/// Applies friendly display names and `managed` flags from SQLite onto a built
/// `WorkspaceIndex` so folderless workspaces render with their chosen title.
pub fn overlay_custom_metadata(
    index: &WorkspaceIndex,
    custom_by_id: &HashMap<String, CustomProjectEntry>,
) -> WorkspaceIndex {
    if custom_by_id.is_empty() {
        return index.clone();
    }
    let mut out = index.clone();
    for p in &mut out.projects {
        if let Some(meta) = custom_by_id.get(&p.project_id) {
            if !meta.name.trim().is_empty() {
                p.name = meta.name.clone();
            }
            p.managed = meta.managed;
            if p.last_activity_at == 0 {
                p.last_activity_at = meta.created_at;
            }
        }
    }
    out.rebuild_project_map();
    out
}

/// Ensures `candidate` stays confined under `$HOME` BEFORE creating any missing
/// subdirectories (preventing symlink escapes and out-of-home `mkdir`).
fn ensure_confined_workspace_root(candidate: &Path) -> Result<PathBuf, (StatusCode, String)> {
    if candidate
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err((
            StatusCode::FORBIDDEN,
            "workspace root cannot contain parent-directory traversal".to_owned(),
        ));
    }
    let home_raw = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .map(PathBuf::from)
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "cannot resolve user home directory".to_owned(),
            )
        })?;
    let canon_home = os::canonicalize(&home_raw)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // Walk up to the nearest existing ancestor and verify it stays inside $HOME.
    let mut existing = candidate;
    let mut missing_tail: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            return Err((
                StatusCode::FORBIDDEN,
                "workspace root must be inside $HOME".to_owned(),
            ));
        };
        missing_tail.push(name.to_os_string());
        let Some(parent) = existing.parent() else {
            return Err((
                StatusCode::FORBIDDEN,
                "workspace root must be inside $HOME".to_owned(),
            ));
        };
        existing = parent;
    }
    let canon_existing = os::canonicalize(existing).map_err(|_| {
        (
            StatusCode::FORBIDDEN,
            "workspace root must be inside $HOME".to_owned(),
        )
    })?;
    if !canon_existing.starts_with(&canon_home) {
        return Err((
            StatusCode::FORBIDDEN,
            "workspace root escapes $HOME".to_owned(),
        ));
    }

    let mut target = canon_existing;
    for part in missing_tail.into_iter().rev() {
        target.push(part);
    }
    std::fs::create_dir_all(&target).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("cannot create managed workspaces directory: {e}"),
        )
    })?;
    validate_project_dir(&target.to_string_lossy()).ok_or_else(|| {
        (
            StatusCode::FORBIDDEN,
            "workspace root must resolve to a valid directory inside $HOME".to_owned(),
        )
    })
}

fn workspaces_root() -> Result<PathBuf, (StatusCode, String)> {
    if let Ok(custom) = std::env::var("NEXUS_WORKSPACES_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            let expanded = PathBuf::from(expand_tilde(trimmed));
            return ensure_confined_workspace_root(&expanded);
        }
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .map(PathBuf::from)
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "cannot resolve user home directory".to_owned(),
            )
        })?;
    let root = home.join(".theonebot").join("workspaces");
    ensure_confined_workspace_root(&root)
}

async fn init_git_workspace(dir: &Path, title: &str) -> Result<(), (StatusCode, String)> {
    if dir.join(".git").exists() {
        return Ok(());
    }
    let git_env = [
        ("GIT_AUTHOR_NAME", "theONEBOT"),
        ("GIT_AUTHOR_EMAIL", "workspace@theonebot.local"),
        ("GIT_COMMITTER_NAME", "theONEBOT"),
        ("GIT_COMMITTER_EMAIL", "workspace@theonebot.local"),
    ];
    let run = |args: &[&str]| {
        let mut cmd = Command::new("git");
        cmd.args(args).current_dir(dir);
        for (k, v) in git_env {
            cmd.env(k, v);
        }
        cmd
    };

    let init = run(&["init", "-b", "main"]).output().await.map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("git init failed: {e}"),
        )
    })?;
    if !init.status.success() {
        // Fallback for older git without `-b`.
        let init2 = run(&["init"]).output().await.map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("git init failed: {e}"),
            )
        })?;
        if !init2.status.success() {
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                format!(
                    "git init failed: {}",
                    String::from_utf8_lossy(&init2.stderr)
                ),
            ));
        }
    }

    // Ensure at least one commit exists so `git worktree add` works immediately for Swarms.
    let head = run(&["rev-parse", "--verify", "HEAD"]).output().await;
    let has_head = head.is_ok_and(|o| o.status.success());
    if !has_head {
        let readme = dir.join("README.md");
        // Use symlink_metadata + create_new so a dangling README.md symlink outside $HOME is never followed.
        if tokio::fs::symlink_metadata(&readme).await.is_err() {
            let safe_title = title.replace(['\r', '\n'], " ");
            let mut f = tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&readme)
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            f.write_all(
                format!("# {safe_title}\n\nManaged workspace initialized by theONEBOT.\n")
                    .as_bytes(),
            )
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            let _ = run(&["add", "README.md"]).output().await;
        }
        // Disable GPG signing locally so user signing config never breaks initial workspace commit.
        let commit = run(&[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "init workspace",
        ])
        .output()
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("git commit failed: {e}"),
            )
        })?;
        if !commit.status.success() {
            let _ = run(&[
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--allow-empty",
                "-m",
                "init workspace",
            ])
            .output()
            .await;
        }
        let verified_head = run(&["rev-parse", "--verify", "HEAD"])
            .output()
            .await
            .map_err(|e| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("git verify HEAD failed: {e}"),
                )
            })?;
        if !verified_head.status.success() {
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                format!(
                    "failed to create initial git commit: {}",
                    String::from_utf8_lossy(&verified_head.stderr)
                ),
            ));
        }
    }
    Ok(())
}

/// Internal creation helper shared by `POST /api/v1/projects` and WhatsApp/Swarm
/// auto-dispatch when a request has no matching local repository.
pub async fn create_project_internal(
    st: &DaemonState,
    req: CreateProjectReq,
) -> Result<DiscoveredProject, (StatusCode, String)> {
    let raw_name = req.name.trim();
    if raw_name.is_empty() || raw_name.chars().count() > 80 {
        return Err((
            StatusCode::BAD_REQUEST,
            "project name must be 1..=80 characters".to_owned(),
        ));
    }
    let safe_name = match st.dlp.redact(raw_name) {
        Ok(res) if res.redactions == 0 => raw_name.to_owned(),
        _ => {
            return Err((
                StatusCode::BAD_REQUEST,
                "project name rejected by DLP".to_owned(),
            ));
        }
    };

    let clean_opt = |opt: Option<String>| -> Result<Option<String>, (StatusCode, String)> {
        let Some(val) = opt.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        if val.chars().count() > 240 {
            return Err((
                StatusCode::BAD_REQUEST,
                "command must be <= 240 characters".to_owned(),
            ));
        }
        match st.dlp.redact(&val) {
            Ok(res) if res.redactions == 0 => Ok(Some(val)),
            _ => Err((
                StatusCode::BAD_REQUEST,
                "command rejected by DLP".to_owned(),
            )),
        }
    };
    // Validate optional commands BEFORE touching the filesystem or initializing git.
    let test_cmd = clean_opt(req.test_cmd)?;
    let lint_cmd = clean_opt(req.lint_cmd)?;

    let _guard = custom_projects_lock().lock().await;
    let mut doc = load_custom_projects_doc_strict(&st.ledger).await?;
    if doc.projects.len() >= MAX_CUSTOM_PROJECTS {
        return Err((
            StatusCode::CONFLICT,
            format!("custom project limit ({MAX_CUSTOM_PROJECTS}) reached"),
        ));
    }

    let current_index = st.workspace_index().await;
    let mut used_ids: HashSet<String> = current_index
        .projects
        .iter()
        .map(|p| p.project_id.clone())
        .collect();
    for c in &doc.projects {
        used_ids.insert(c.project_id.clone());
    }
    for retired in &doc.retired_ids {
        used_ids.insert(retired.clone());
    }

    let base_slug = slugify_project_id(&safe_name);
    let mut project_id = base_slug.clone();
    let mut suffix = 2usize;
    loop {
        let already_used = used_ids.contains(&project_id);
        let has_historical_swarms = !already_used
            && st
                .ledger
                .list_swarms_for_project(&project_id, 1)
                .await
                .map(|v| !v.is_empty())
                .unwrap_or(false);
        if !already_used && !has_historical_swarms {
            used_ids.insert(project_id.clone());
            break;
        }
        project_id = format!("{base_slug}-{suffix}");
        suffix += 1;
    }

    let raw_path = req
        .repo_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let (canon_path, managed) = if let Some(raw) = raw_path {
        let expanded = expand_tilde(raw);
        let Some(valid) = validate_project_dir(&expanded) else {
            return Err((
                StatusCode::BAD_REQUEST,
                "folder path must be an existing directory inside $HOME".to_owned(),
            ));
        };
        let valid_str = valid.to_string_lossy().into_owned();
        // Reject folders already registered by another project to prevent index shadowing.
        let duplicate = current_index
            .projects
            .iter()
            .find(|p| p.repo_path == valid_str)
            .map(|p| p.project_id.clone())
            .or_else(|| {
                doc.projects
                    .iter()
                    .find(|p| p.repo_path == valid_str)
                    .map(|p| p.project_id.clone())
            });
        if let Some(existing_id) = duplicate {
            return Err((
                StatusCode::CONFLICT,
                format!("folder is already registered as project `{existing_id}`"),
            ));
        }
        if req.init_git && !valid.join(".git").exists() {
            init_git_workspace(&valid, &safe_name).await?;
        }
        (valid_str, false)
    } else {
        let root = workspaces_root()?;
        let mut dir = root.join(&project_id);
        let mut n = 2usize;
        while dir.exists() {
            dir = root.join(format!("{project_id}-{n}"));
            n += 1;
        }
        tokio::fs::create_dir_all(&dir).await.map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to create workspace directory: {e}"),
            )
        })?;
        if req.init_git {
            init_git_workspace(&dir, &safe_name).await?;
        }
        let canon = os::canonicalize(&dir)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        (canon.to_string_lossy().into_owned(), true)
    };

    let now = now_secs();

    let entry = CustomProjectEntry {
        project_id: project_id.clone(),
        name: safe_name.clone(),
        repo_path: canon_path.clone(),
        managed,
        test_cmd: test_cmd.clone(),
        lint_cmd: lint_cmd.clone(),
        created_at: now,
    };
    doc.projects.push(entry);
    save_custom_projects_doc(&st.ledger, &doc).await?;
    invalidate_workspace_index();

    let is_git_repo = Path::new(&canon_path).join(".git").exists();
    Ok(DiscoveredProject {
        project_id,
        name: safe_name,
        repo_path: canon_path,
        configured: true,
        is_git_repo,
        managed,
        test_cmd,
        lint_cmd,
        last_activity_at: now,
        counts: Default::default(),
        sources: Vec::new(),
    })
}

pub async fn http_create_project(
    State(st): State<DaemonState>,
    Json(body): Json<CreateProjectReq>,
) -> Result<(StatusCode, Json<Value>), (StatusCode, String)> {
    let project = create_project_internal(&st, body).await?;
    Ok((StatusCode::CREATED, Json(json!({ "project": project }))))
}

pub async fn http_delete_custom_project(
    State(st): State<DaemonState>,
    AxumPath(project_id): AxumPath<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let _guard = custom_projects_lock().lock().await;
    let mut doc = load_custom_projects_doc_strict(&st.ledger).await?;
    if !doc.projects.iter().any(|e| e.project_id == project_id) {
        return Err((
            StatusCode::NOT_FOUND,
            format!("custom project `{project_id}` not found"),
        ));
    }
    let swarms = st
        .ledger
        .list_swarms_for_project(&project_id, 50)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if swarms.iter().any(|s| {
        matches!(
            s.status,
            SwarmStatus::Planning
                | SwarmStatus::AwaitingPlan
                | SwarmStatus::Running
                | SwarmStatus::Paused
        )
    }) {
        return Err((
            StatusCode::CONFLICT,
            format!("cannot delete project `{project_id}` while an active Swarm exists"),
        ));
    }
    doc.projects.retain(|e| e.project_id != project_id);
    if !doc.retired_ids.iter().any(|r| r == &project_id) {
        doc.retired_ids.push(project_id.clone());
    }
    save_custom_projects_doc(&st.ledger, &doc).await?;
    invalidate_workspace_index();
    Ok(Json(json!({ "deleted": project_id })))
}

fn fold_ascii_lower(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let mapped = match ch {
            'á' | 'à' | 'ã' | 'â' | 'ä' | 'Á' | 'À' | 'Ã' | 'Â' | 'Ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'i',
            'ó' | 'ò' | 'õ' | 'ô' | 'ö' | 'Ó' | 'Ò' | 'Õ' | 'Ô' | 'Ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => 'u',
            'ç' | 'Ç' => 'c',
            'ñ' | 'Ñ' => 'n',
            other => other.to_ascii_lowercase(),
        };
        out.push(mapped);
    }
    out
}

fn tokenize_alnum(folded: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in folded.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            cur.push(ch);
        } else if !cur.is_empty() {
            tokens.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

const GENERIC_REPO_STOPWORDS: &[&str] = &[
    "app", "web", "api", "site", "bot", "dev", "src", "docs", "test", "tests", "proj", "project",
    "projeto", "repo", "code", "codigo", "main", "work", "home", "mac", "new", "novo", "swarm",
];

fn contains_word_bounded(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let mut offset = 0usize;
    while let Some(pos) = haystack[offset..].find(needle) {
        let start = offset + pos;
        let end = start + needle.len();
        let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        offset = start + 1;
    }
    false
}

/// Checks whether a compact alphanumeric name matches a contiguous sequence of
/// whole tokens in the goal (e.g. `["acme", "web"]` -> `"acmeweb"`), without
/// matching substrings inside unrelated words (e.g. `"market"` inside `"supermarket"`).
fn matches_adjacent_tokens(tokens: &[String], compact_target: &str) -> bool {
    if compact_target.is_empty() || tokens.is_empty() {
        return false;
    }
    let clean_tokens: Vec<String> = tokens
        .iter()
        .map(|t| t.chars().filter(|c| c.is_ascii_alphanumeric()).collect())
        .filter(|s: &String| !s.is_empty())
        .collect();
    for i in 0..clean_tokens.len() {
        let mut buf = String::new();
        for tok in &clean_tokens[i..clean_tokens.len().min(i + 4)] {
            buf.push_str(tok);
            if buf.len() > compact_target.len() {
                break;
            }
            if buf == compact_target {
                return true;
            }
        }
    }
    false
}

/// Deterministic 0-token repository matcher for WhatsApp messages and Swarm auto-dispatch.
/// Scores known git projects against the goal text and returns the strongest clear match.
pub fn match_project_for_goal(
    index: &WorkspaceIndex,
    goal: &str,
) -> Option<(DiscoveredProject, String)> {
    let folded_goal = fold_ascii_lower(goal);
    if folded_goal.trim().is_empty() {
        return None;
    }
    let goal_tokens = tokenize_alnum(&folded_goal);
    let goal_token_set: HashSet<&str> = goal_tokens.iter().map(String::as_str).collect();

    let mut best: Option<(i64, DiscoveredProject, String)> = None;

    for proj in &index.projects {
        if proj.project_id.starts_with("tsk_")
            || proj.repo_path.contains("/runtime/worktrees/")
            || !proj.is_git_repo
        {
            continue;
        }
        let pid_low = fold_ascii_lower(&proj.project_id);
        let name_low = fold_ascii_lower(&proj.name);
        let leaf_low = Path::new(&proj.repo_path)
            .file_name()
            .and_then(|s| s.to_str())
            .map(fold_ascii_lower)
            .unwrap_or_default();

        let mut score: i64 = 0;
        let mut reason = String::new();

        // 1. Exact token match on project_id (e.g. `acme-web`, `billing-api`).
        if pid_low.len() >= 3
            && !GENERIC_REPO_STOPWORDS.contains(&pid_low.as_str())
            && goal_token_set.contains(pid_low.as_str())
        {
            score += 120;
            reason = format!("matched project id `{}`", proj.project_id);
        }

        // 2. Word-bounded phrase match on multi-word name or hyphenated id.
        let spaced_pid = pid_low.replace(['-', '_'], " ");
        if spaced_pid.len() >= 5
            && !GENERIC_REPO_STOPWORDS.contains(&spaced_pid.as_str())
            && contains_word_bounded(&folded_goal, &spaced_pid)
        {
            score += 95;
            if reason.is_empty() {
                reason = format!("matched project name `{}`", proj.name);
            }
        }
        if name_low.len() >= 4
            && name_low != pid_low
            && !GENERIC_REPO_STOPWORDS.contains(&name_low.as_str())
            && contains_word_bounded(&folded_goal, &name_low)
        {
            score += 95;
            if reason.is_empty() {
                reason = format!("matched project name `{}`", proj.name);
            }
        }

        // 3. Adjacent-token compact match (e.g. "acme web" -> `acmeweb`, never "supermarket" -> `market`).
        let compact_pid: String = pid_low
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        if compact_pid.len() >= 6
            && !GENERIC_REPO_STOPWORDS.contains(&compact_pid.as_str())
            && matches_adjacent_tokens(&goal_tokens, &compact_pid)
        {
            score += 80;
            if reason.is_empty() {
                reason = format!("matched repository `{}`", proj.project_id);
            }
        }

        // 4. Leaf directory name exact token match.
        if leaf_low.len() >= 4
            && leaf_low != pid_low
            && !GENERIC_REPO_STOPWORDS.contains(&leaf_low.as_str())
            && goal_token_set.contains(leaf_low.as_str())
        {
            score += 75;
            if reason.is_empty() {
                reason = format!("matched folder `{leaf_low}`");
            }
        }

        if score >= 75 {
            if proj.configured {
                score += 10;
            }
            if proj.last_activity_at > 0 {
                score += 5;
            }
            let replace = best.as_ref().is_none_or(|(bs, bp, _)| {
                score > *bs || (score == *bs && proj.last_activity_at > bp.last_activity_at)
            });
            if replace {
                best = Some((score, proj.clone(), reason));
            }
        }
    }

    best.map(|(_, proj, reason)| (proj, reason))
}

/// Derives a concise workspace title from a free-form goal when creating a
/// folderless workspace on the fly.
pub fn workspace_name_from_goal(goal: &str) -> String {
    let cleaned: String = goal
        .trim()
        .lines()
        .next()
        .unwrap_or("Workspace")
        .split_whitespace()
        .filter(|tok| !tok.starts_with('@'))
        .take(6)
        .collect::<Vec<_>>()
        .join(" ");
    let trimmed: String = cleaned.chars().take(48).collect();
    if trimmed.trim().is_empty() {
        "Novo Workspace".to_owned()
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::ProjectCounts;

    fn sample_proj(id: &str, name: &str, path: &str, git: bool) -> DiscoveredProject {
        DiscoveredProject {
            project_id: id.to_owned(),
            name: name.to_owned(),
            repo_path: path.to_owned(),
            configured: true,
            is_git_repo: git,
            managed: false,
            test_cmd: None,
            lint_cmd: None,
            last_activity_at: 1_700_000_000,
            counts: ProjectCounts::default(),
            sources: Vec::new(),
        }
    }

    #[test]
    fn repo_matcher_finds_exact_and_spaced_names_and_ignores_unrelated_goals() {
        let mut idx = WorkspaceIndex::default();
        idx.projects = vec![
            sample_proj("acme-web", "Acme Web", "/home/u/acme-web", true),
            sample_proj("billing-api", "Billing API", "/home/u/billing-api", true),
            sample_proj("market", "Market", "/home/u/market", true),
            sample_proj("notes", "Notes", "/home/u/notes", false),
        ];
        idx.rebuild_project_map();

        let (m1, _) = match_project_for_goal(&idx, "Arruma o checkout no acme-web em paralelo")
            .expect("should match acme-web");
        assert_eq!(m1.project_id, "acme-web");

        let (m2, _) = match_project_for_goal(&idx, "Criar testes de faturamento na billing api")
            .expect("should match billing-api");
        assert_eq!(m2.project_id, "billing-api");

        // Substring inside a longer word must NOT false-match (`market` vs `supermarket`).
        assert!(match_project_for_goal(&idx, "Fix supermarket checkout flow").is_none());

        // Non-git project or completely unrelated prompt should not false-match.
        assert!(
            match_project_for_goal(&idx, "Faz um checkup completo do meu computador").is_none()
        );
    }
}
