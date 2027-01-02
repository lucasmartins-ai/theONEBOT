//! Deterministic `0`-token Project Radar, reversible Claude Desktop-style
//! project archiving, and evidence-backed fuzzy-word follow-up engine.
//!
//! Endpoints:
//! - `GET /api/v1/projects/radar`
//! - `POST /api/v1/projects/{id}/archive`
//! - `POST /api/v1/projects/{id}/archive-suggestion/dismiss`

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use axum::Json;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use nexus_ledger::{CompanionIdea, Goal, Ledger, SwarmNodeRecord, SwarmRecord, Task};
use nexus_memory::{content_hash, prune_output};
use nexus_protocol::{
    EventType, GoalStatus, IdeaStatus, SwarmNodeStage, SwarmStatus, TaskStatus, os, tr,
};
use nexus_security::DlpRedactor;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::Row;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::{Mutex as AsyncMutex, Semaphore};
use tokio::task::JoinSet;

use crate::sessions::{DiscoveredProject, ExternalSession, validate_project_dir};
use crate::state::{DaemonState, now_secs};

pub const PROJECT_ARCHIVE_KEY: &str = "project_archive:v1";
pub const MAX_ARCHIVED_PROJECTS: usize = 150;
pub const MAX_DISMISSED_SUGGESTIONS: usize = 150;
pub const DEFAULT_DISMISS_DAYS: i64 = 14;
pub const ARCHIVE_AFTER_DONE_QUIET_SECS: i64 = 3_600;
pub const ARCHIVE_STALE_SECS: i64 = 7 * 86_400;
const RECENT_DONE_WINDOW_SECS: i64 = 14 * 86_400;
const RECENT_FAILURE_WINDOW_SECS: i64 = 7 * 86_400;
const RECENT_CONTEXT_WINDOW_SECS: i64 = 72 * 3_600;
const POST_DONE_WINDOW_SECS: i64 = 48 * 3_600;
const GIT_PROBE_TTL: Duration = Duration::from_secs(5);
const GIT_STATUS_TIMEOUT: Duration = Duration::from_millis(1_500);
const GIT_LOG_TIMEOUT: Duration = Duration::from_millis(1_000);
const GIT_REMOTE_TIMEOUT: Duration = Duration::from_millis(750);
const GIT_KILL_WAIT_TIMEOUT: Duration = Duration::from_millis(250);
const GIT_STATUS_MAX_BYTES: u64 = 64 * 1024;
const GIT_LOG_MAX_BYTES: u64 = 4 * 1024;
const MAX_GIT_PROBES_PER_CALL: usize = 24;
const MAX_CONCURRENT_GIT_PROBES: usize = 6;
const MAX_PROJECT_ID_BYTES: usize = 512;
#[cfg(not(windows))]
const SAFE_SUBPROC_ENV: &[&str] = &["PATH", "HOME", "USER", "LANG", "LC_ALL", "TMPDIR"];
#[cfg(windows)]
const SAFE_SUBPROC_ENV: &[&str] = &[
    "PATH",
    "PATHEXT",
    "SYSTEMROOT",
    "WINDIR",
    "COMSPEC",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "HOME",
    "TEMP",
    "TMP",
    "LANG",
    "LC_ALL",
];

const STOPWORDS: &[&str] = &[
    "de", "da", "do", "dos", "das", "para", "com", "que", "por", "em", "no", "na", "nos", "nas",
    "os", "as", "um", "uma", "the", "and", "for", "with", "from", "this", "that", "into", "your",
    "our", "are", "was",
];

/// Bilingual deterministic domain vocabulary used both to classify context evidence
/// and to expand typo-tolerant fuzzy queries without spending LLM tokens.
const DOMAIN_LEXICON: &[(&str, &[&str])] = &[
    (
        "security",
        &[
            "seguranca",
            "ciberseguranca",
            "security",
            "auth",
            "oauth",
            "token",
            "secret",
            "vuln",
            "audit",
            "rls",
            "jwt",
            "xss",
            "csrf",
            "dlp",
            "cve",
            "permissao",
            "privacidade",
        ],
    ),
    (
        "bugs",
        &[
            "bug",
            "bugs",
            "erro",
            "error",
            "falha",
            "fail",
            "crash",
            "fix",
            "corrigir",
            "quebrado",
            "teste",
            "test",
            "ci",
            "regressao",
            "panic",
            "flaky",
        ],
    ),
    (
        "performance",
        &[
            "perf",
            "performance",
            "lento",
            "slow",
            "velocidade",
            "speed",
            "latencia",
            "latency",
            "memoria",
            "memory",
            "travando",
            "lag",
            "cache",
            "otimiz",
            "bundle",
            "stream",
            "responsivo",
        ],
    ),
    (
        "release",
        &[
            "release",
            "deploy",
            "pr",
            "merge",
            "tag",
            "build",
            "publicar",
            "publish",
            "versao",
            "version",
            "installer",
            "dmg",
            "spotlight",
        ],
    ),
    (
        "content",
        &[
            "marketing",
            "social",
            "post",
            "reel",
            "reels",
            "video",
            "conteudo",
            "content",
            "copy",
            "thread",
            "threads",
            "linkedin",
            "instagram",
            "youtube",
            "ads",
            "lancamento",
        ],
    ),
    (
        "followup",
        &[
            "followup",
            "follow",
            "continuar",
            "pendente",
            "pending",
            "todo",
            "proximo",
            "next",
            "revisar",
            "review",
            "validar",
            "qa",
            "terminar",
            "finish",
            "arquivar",
            "archive",
        ],
    ),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchivedProjectEntry {
    pub archived_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// SHA-256 of canonical `repo_path` so two folders with the same leaf name
    /// never swap archive state if activity changes their derived slug.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_hash: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectArchiveState {
    #[serde(default)]
    pub archived: BTreeMap<String, ArchivedProjectEntry>,
    #[serde(default)]
    pub dismissed_suggestions: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitProbe {
    pub branch: Option<String>,
    pub dirty_files: usize,
    pub untracked_files: usize,
    pub ahead_commits: usize,
    pub has_unpushed_commits: bool,
    pub sample_paths: Vec<String>,
    pub last_commit_at: Option<i64>,
    pub last_commit_subject: Option<String>,
    pub probe_ok: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveSuggestion {
    pub project_id: String,
    pub project_name: String,
    pub reason_code: String,
    pub reason: String,
    pub evidence: Vec<String>,
    pub last_activity_at: i64,
    pub completed_swarms: usize,
    pub completed_tasks: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FollowUpSuggestion {
    pub suggestion_id: String,
    pub project_id: String,
    pub project_name: String,
    pub kind: String,
    pub domain: String,
    pub recommended_mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swarm_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node_key: Option<String>,
    pub title: String,
    pub reason: String,
    pub action_prompt: String,
    pub evidence: Vec<String>,
    pub matched_keywords: Vec<String>,
    pub base_score: f64,
    pub fuzzy_score: f64,
    pub final_score: f64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRadarResponse {
    pub generated_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    pub archived: BTreeMap<String, ArchivedProjectEntry>,
    pub archive_suggestions: Vec<ArchiveSuggestion>,
    pub follow_ups: Vec<FollowUpSuggestion>,
}

#[derive(Debug, Deserialize, Default)]
pub struct ProjectRadarQuery {
    pub q: Option<String>,
    pub project_id: Option<String>,
    pub limit: Option<usize>,
    pub fresh: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct SetProjectArchiveReq {
    pub archived: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
pub struct DismissArchiveSuggestionReq {
    pub days: Option<i64>,
}

pub fn validate_project_id(id: &str) -> Result<(), &'static str> {
    let b = id.as_bytes();
    if b.is_empty() || b.len() > MAX_PROJECT_ID_BYTES {
        return Err("project_id must be 1..=512 characters");
    }
    if !b
        .iter()
        .all(|&c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_' || c == b'.')
    {
        return Err("project_id contains invalid characters");
    }
    if id == "." || id == ".." {
        return Err("project_id cannot be relative dot segment");
    }
    Ok(())
}

fn archive_write_lock() -> &'static AsyncMutex<()> {
    static LOCK: OnceLock<AsyncMutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| AsyncMutex::new(()))
}

fn global_git_probe_sem() -> &'static Arc<Semaphore> {
    static SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEM.get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_GIT_PROBES)))
}

pub async fn try_load_archive_state(ledger: &Ledger) -> anyhow::Result<ProjectArchiveState> {
    match ledger.get_ui_preferences(PROJECT_ARCHIVE_KEY).await? {
        Some((raw, _)) => Ok(serde_json::from_str::<ProjectArchiveState>(&raw)?),
        None => Ok(ProjectArchiveState::default()),
    }
}

pub async fn load_archive_state(ledger: &Ledger) -> ProjectArchiveState {
    match try_load_archive_state(ledger).await {
        Ok(st) => st,
        Err(e) => {
            tracing::warn!(error = %e, "failed to load project_archive:v1; falling back to empty");
            ProjectArchiveState::default()
        }
    }
}

pub async fn save_archive_state(
    ledger: &Ledger,
    state: &mut ProjectArchiveState,
    ts: i64,
) -> anyhow::Result<()> {
    state.dismissed_suggestions.retain(|_, &mut until| until > ts);
    while state.dismissed_suggestions.len() > MAX_DISMISSED_SUGGESTIONS {
        let earliest = state
            .dismissed_suggestions
            .iter()
            .min_by_key(|(_, until)| **until)
            .map(|(k, _)| k.clone());
        match earliest {
            Some(k) => {
                state.dismissed_suggestions.remove(&k);
            }
            None => break,
        }
    }
    let raw = serde_json::to_string(state)?;
    if raw.len() > crate::preferences::MAX_PREFERENCES_BYTES {
        anyhow::bail!(
            "project archive payload exceeds {} bytes",
            crate::preferences::MAX_PREFERENCES_BYTES
        );
    }
    ledger
        .upsert_ui_preferences(PROJECT_ARCHIVE_KEY, &raw, ts)
        .await?;
    Ok(())
}

#[derive(Clone)]
struct CachedGitProbe {
    probed_at: Instant,
    index_mtime: Option<u128>,
    head_mtime: Option<u128>,
    probe: GitProbe,
}

fn git_probe_cache() -> &'static Mutex<HashMap<String, CachedGitProbe>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CachedGitProbe>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn path_mtime_nanos(path: &Path) -> Option<u128> {
    std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_nanos())
}

fn git_marker_mtimes(repo: &Path) -> (Option<u128>, Option<u128>) {
    let git_dir = repo.join(".git");
    if git_dir.is_dir() {
        (
            path_mtime_nanos(&git_dir.join("index")),
            path_mtime_nanos(&git_dir.join("HEAD")),
        )
    } else {
        (path_mtime_nanos(&git_dir), None)
    }
}

fn is_confined_git_target(path: &Path, canon_home: &Path) -> bool {
    let Ok(canon) = os::canonicalize(path) else {
        return false;
    };
    let canon_str = canon.to_string_lossy();
    if canon_str.contains("/Library/Application Support/")
        || canon_str.contains("/.Trash/")
        || canon_str.starts_with("/tmp")
        || canon_str.starts_with("/private/tmp")
        || canon_str.starts_with("/private/var")
        || (cfg!(windows) && canon_str.contains(r"\AppData\"))
    {
        return false;
    }
    canon != canon_home && canon.starts_with(canon_home)
}

const MAX_GIT_FILTER_OVERRIDES: usize = 16;

#[derive(Debug, Clone)]
struct ValidatedGitPaths {
    work_tree: std::path::PathBuf,
    git_dir: std::path::PathBuf,
    common_dir: Option<std::path::PathBuf>,
    filter_names: Vec<String>,
}

fn validate_git_metadata_confined(canon_repo: &Path) -> Option<ValidatedGitPaths> {
    let Ok(home_raw) = os::home_var() else {
        return None;
    };
    let home = std::path::PathBuf::from(home_raw);
    let canon_home = os::canonicalize(&home).unwrap_or(home);
    validate_git_metadata_confined_in(canon_repo, &canon_home)
}

fn validate_git_metadata_confined_in(canon_repo: &Path, canon_home: &Path) -> Option<ValidatedGitPaths> {
    if !is_confined_git_target(canon_repo, canon_home) {
        return None;
    }

    let dot_git = canon_repo.join(".git");
    let meta = std::fs::symlink_metadata(&dot_git).ok()?;

    let resolved_gitdir = if meta.file_type().is_symlink() || meta.is_dir() {
        let c = os::canonicalize(&dot_git).ok()?;
        if !c.is_dir() || !is_confined_git_target(&c, canon_home) {
            return None;
        }
        c
    } else if meta.is_file() {
        if meta.len() > 2048 {
            return None;
        }
        let raw = std::fs::read_to_string(&dot_git).ok()?;
        let first = raw.lines().next()?;
        let spec = first.trim().strip_prefix("gitdir:")?;
        let target = spec.trim();
        if target.is_empty() {
            return None;
        }
        let candidate = Path::new(target);
        let joined = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            canon_repo.join(candidate)
        };
        let canon_dir = os::canonicalize(&joined).ok()?;
        if !canon_dir.is_dir() || !is_confined_git_target(&canon_dir, canon_home) {
            return None;
        }
        canon_dir
    } else {
        return None;
    };

    let mut common_dir: Option<std::path::PathBuf> = None;
    let commondir_file = resolved_gitdir.join("commondir");
    if let Ok(cm_meta) = std::fs::symlink_metadata(&commondir_file) {
        if cm_meta.file_type().is_symlink() || !cm_meta.is_file() || cm_meta.len() > 1024 {
            return None;
        }
        let raw_cm = std::fs::read_to_string(&commondir_file).ok()?;
        let target = raw_cm.trim();
        if target.is_empty() {
            return None;
        }
        let p = Path::new(target);
        let joined = if p.is_absolute() {
            p.to_path_buf()
        } else {
            resolved_gitdir.join(p)
        };
        let canon_cm = os::canonicalize(&joined).ok()?;
        if !canon_cm.is_dir() || !is_confined_git_target(&canon_cm, canon_home) {
            return None;
        }
        common_dir = Some(canon_cm);
    }

    // Read repo config bounded (regular non-symlink file) to strip external `[filter "..."]` drivers.
    let mut filter_names = Vec::new();
    let cfg_path = common_dir
        .as_deref()
        .unwrap_or(&resolved_gitdir)
        .join("config");
    if let Ok(cfg_meta) = std::fs::symlink_metadata(&cfg_path) {
        if cfg_meta.file_type().is_symlink() || !cfg_meta.is_file() || cfg_meta.len() > 128 * 1024 {
            return None;
        }
        let raw_cfg = std::fs::read_to_string(&cfg_path).ok()?;
        for line in raw_cfg.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("[include") {
                return None;
            }
            if let Some(rest) = trimmed.strip_prefix("[filter \"")
                && let Some((name, _)) = rest.split_once("\"]")
            {
                let valid_name = !name.is_empty()
                    && name.len() <= 64
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.');
                if !valid_name || filter_names.len() >= MAX_GIT_FILTER_OVERRIDES {
                    return None;
                }
                if !filter_names.iter().any(|existing| existing == name) {
                    filter_names.push(name.to_owned());
                }
            }
        }
    }

    Some(ValidatedGitPaths {
        work_tree: canon_repo.to_path_buf(),
        git_dir: resolved_gitdir,
        common_dir,
        filter_names,
    })
}

async fn run_git_bounded(
    git_paths: &ValidatedGitPaths,
    args: &[&str],
    timeout: Duration,
    max_bytes: u64,
) -> Option<String> {
    let mut cmd = Command::from(os::command("git"));
    let null_cfg = if cfg!(windows) { "nul" } else { "/dev/null" };
    cmd.arg("-C")
        .arg(&git_paths.work_tree)
        .arg("--no-optional-locks")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "fsmonitor.allowRemote=false",
            "-c",
            "submodule.recurse=false",
            "-c",
            "diff.external=",
            "-c",
            "safe.bareRepository=explicit",
            "-c",
            &format!("core.hooksPath={null_cfg}"),
            "-c",
            &format!("core.attributesfile={null_cfg}"),
            "-c",
            "filter.lfs.clean=",
            "-c",
            "filter.lfs.smudge=",
            "-c",
            "filter.lfs.process=",
            "-c",
            "filter.lfs.required=false",
        ]);
    for fname in &git_paths.filter_names {
        if fname != "lfs" {
            cmd.args([
                "-c",
                &format!("filter.{fname}.clean="),
                "-c",
                &format!("filter.{fname}.smudge="),
                "-c",
                &format!("filter.{fname}.process="),
                "-c",
                &format!("filter.{fname}.required=false"),
            ]);
        }
    }
    cmd.args(args)
        .env_clear()
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", null_cfg)
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_DIR", &git_paths.git_dir)
        .env("GIT_WORK_TREE", &git_paths.work_tree)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if let Some(ref cm) = git_paths.common_dir {
        cmd.env("GIT_COMMON_DIR", cm);
    }
    for key in SAFE_SUBPROC_ENV.iter().chain(os::EXTRA_ENV) {
        if let Ok(val) = std::env::var(key) {
            cmd.env(key, val);
        }
    }

    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let mut buf = Vec::new();
    let res = tokio::time::timeout(timeout, async {
        stdout.take(max_bytes).read_to_end(&mut buf).await?;
        let status = child.wait().await?;
        Ok::<std::process::ExitStatus, std::io::Error>(status)
    })
    .await;

    let status = match res {
        Ok(Ok(st)) => st,
        _ => {
            let _ = child.start_kill();
            let _ = tokio::time::timeout(GIT_KILL_WAIT_TIMEOUT, child.wait()).await;
            return None;
        }
    };
    if !status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// Parses `git status --porcelain=v1 -b` output into `(branch, dirty, untracked, ahead, sample_paths)`.
pub fn parse_git_status_porcelain_b(stdout: &str) -> (Option<String>, usize, usize, usize, Vec<String>) {
    let mut branch: Option<String> = None;
    let mut ahead: usize = 0;
    let mut dirty: usize = 0;
    let mut untracked: usize = 0;
    let mut sample_paths: Vec<String> = Vec::new();

    for line in stdout.lines() {
        if let Some(hdr) = line.strip_prefix("## ") {
            let mut b = hdr.trim();
            if let Some(rest) = b.strip_prefix("No commits yet on ") {
                branch = Some(rest.trim().to_owned());
                continue;
            }
            if let Some(rest) = b.strip_prefix("Initial commit on ") {
                branch = Some(rest.trim().to_owned());
                continue;
            }
            if let Some((head_part, bracket_part)) = b.split_once(" [") {
                b = head_part.trim();
                let inside = bracket_part.trim_end_matches(']');
                for seg in inside.split(',') {
                    if let Some(num) = seg.trim().strip_prefix("ahead ")
                        && let Ok(n) = num.trim().parse::<usize>()
                    {
                        ahead = n;
                    }
                }
            }
            let clean_branch = b
                .split("...")
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "HEAD (no branch)");
            branch = clean_branch.map(str::to_owned);
            continue;
        }

        if let Some(path) = line.strip_prefix("?? ") {
            untracked += 1;
            let trimmed = path.trim().trim_matches('"');
            if !trimmed.is_empty() && sample_paths.len() < 5 {
                sample_paths.push(trimmed.to_owned());
            }
        } else if line.len() >= 4 {
            dirty += 1;
            let raw_path = &line[3..];
            let target = raw_path
                .split_once(" -> ")
                .map(|(_, rhs)| rhs)
                .unwrap_or(raw_path)
                .trim()
                .trim_matches('"');
            if !target.is_empty() && sample_paths.len() < 5 {
                sample_paths.push(target.to_owned());
            }
        }
    }

    (branch, dirty, untracked, ahead, sample_paths)
}

async fn probe_git_repo(repo_path: &str, force_fresh: bool) -> GitProbe {
    let Some(canon_repo) = validate_project_dir(repo_path) else {
        return GitProbe::default();
    };
    let Some(git_paths) = validate_git_metadata_confined(&canon_repo) else {
        return GitProbe::default();
    };
    let (idx_mt, head_mt) = git_marker_mtimes(&canon_repo);
    if !force_fresh
        && let Ok(guard) = git_probe_cache().lock()
        && let Some(hit) = guard.get(repo_path)
        && hit.probed_at.elapsed() < GIT_PROBE_TTL
        && hit.index_mtime == idx_mt
        && hit.head_mtime == head_mt
    {
        return hit.probe.clone();
    }

    let Some(status_out) = run_git_bounded(
        &git_paths,
        &[
            "-c",
            "status.showUntrackedFiles=all",
            "status",
            "--porcelain=v1",
            "-b",
            "--untracked-files=all",
        ],
        GIT_STATUS_TIMEOUT,
        GIT_STATUS_MAX_BYTES,
    )
    .await
    else {
        return GitProbe::default();
    };

    let is_unborn = status_out.lines().next().is_some_and(|hdr| {
        hdr.starts_with("## No commits yet on ") || hdr.starts_with("## Initial commit on ")
    });

    let (branch, dirty_files, untracked_files, ahead_commits, sample_paths) =
        parse_git_status_porcelain_b(&status_out);

    let (last_commit_at, last_commit_subject) = if is_unborn {
        (None, None)
    } else {
        let Some(raw) = run_git_bounded(
            &git_paths,
            &["log", "-1", "--format=%ct%x1f%s"],
            GIT_LOG_TIMEOUT,
            GIT_LOG_MAX_BYTES,
        )
        .await
        else {
            // Fail safe: repository has commits, so failing to inspect HEAD must block auto-archive.
            return GitProbe::default();
        };
        let trimmed = raw.trim();
        if let Some((ts_str, subj)) = trimmed.split_once('\x1f') {
            (
                ts_str.trim().parse::<i64>().ok(),
                Some(subj.trim().to_owned()).filter(|s| !s.is_empty()),
            )
        } else {
            return GitProbe::default();
        }
    };

    let mut has_unpushed_commits = ahead_commits > 0;
    let Some(remotes_raw) = run_git_bounded(
        &git_paths,
        &["remote"],
        GIT_REMOTE_TIMEOUT,
        GIT_LOG_MAX_BYTES,
    )
    .await
    else {
        return GitProbe::default();
    };
    if !remotes_raw.trim().is_empty() && !has_unpushed_commits {
        let Some(unpushed_raw) = run_git_bounded(
            &git_paths,
            &["rev-list", "--count", "--branches", "--not", "--remotes"],
            GIT_REMOTE_TIMEOUT,
            GIT_LOG_MAX_BYTES,
        )
        .await
        else {
            return GitProbe::default();
        };
        if unpushed_raw.trim().parse::<usize>().unwrap_or(1) > 0 {
            has_unpushed_commits = true;
        }
    }

    let probe = GitProbe {
        branch,
        dirty_files,
        untracked_files,
        ahead_commits,
        has_unpushed_commits,
        sample_paths,
        last_commit_at,
        last_commit_subject,
        probe_ok: true,
    };

    if let Ok(mut guard) = git_probe_cache().lock() {
        if guard.len() >= 256 {
            guard.clear();
        }
        guard.insert(
            repo_path.to_owned(),
            CachedGitProbe {
                probed_at: Instant::now(),
                index_mtime: idx_mt,
                head_mtime: head_mt,
                probe: probe.clone(),
            },
        );
    }

    probe
}

pub fn fold_accents_ascii(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let mapped = match ch {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' | 'Á' | 'À' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'ø' | 'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => 'o',
            'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => 'u',
            'ç' | 'Ç' => 'c',
            'ñ' | 'Ñ' => 'n',
            other => other.to_ascii_lowercase(),
        };
        out.push(mapped);
    }
    out
}

pub fn tokenize_fuzzy(input: &str) -> Vec<String> {
    let folded = fold_accents_ascii(input);
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in folded.chars() {
        if ch.is_ascii_alphanumeric() {
            cur.push(ch);
        } else if !cur.is_empty() {
            if cur.len() >= 2 && !STOPWORDS.contains(&cur.as_str()) {
                tokens.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
    if cur.len() >= 2 && !STOPWORDS.contains(&cur.as_str()) {
        tokens.push(cur);
    }
    tokens
}

const LONGEST_COMPARED_WORD: usize = 32;

/// Edit distance between two words of at most `LONGEST_COMPARED_WORD` bytes.
fn damerau_levenshtein(a: &str, b: &str) -> usize {
    let a = a.as_bytes();
    let b = b.as_bytes();
    let mut d = [[0u8; LONGEST_COMPARED_WORD + 1]; LONGEST_COMPARED_WORD + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            if i == 0 || j == 0 {
                d[i][j] = (i + j) as u8;
                continue;
            }
            let cost = u8::from(a[i - 1] != b[j - 1]);
            let mut best = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = best;
        }
    }
    d[a.len()][b.len()].into()
}

fn trigram_jaccard(a: &str, b: &str) -> f64 {
    fn distinct(word: &[u8]) -> impl Iterator<Item = &[u8]> {
        word.windows(3)
            .enumerate()
            .filter(|(i, t)| !word.windows(3).take(*i).any(|earlier| earlier == *t))
            .map(|(_, t)| t)
    }
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let inter = distinct(a)
        .filter(|t| b.windows(3).any(|u| u == *t))
        .count();
    let union = distinct(a).count() + distinct(b).count() - inter;
    if union == 0 {
        0.0
    } else {
        inter as f64 / union as f64
    }
}

pub fn fuzzy_word_similarity(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    let min_len = a.len().min(b.len());
    let max_len = a.len().max(b.len());
    if min_len == 0 {
        return 0.0;
    }
    if min_len >= 4 && (a.starts_with(b) || b.starts_with(a)) {
        return 0.90;
    }
    // The distance is never below the difference in length, and only 1 and 2 count.
    if min_len >= 4 && max_len <= LONGEST_COMPARED_WORD && max_len - min_len <= 2 {
        let dist = damerau_levenshtein(a, b);
        if dist == 1 {
            return 0.85;
        }
        if dist == 2 && min_len >= 7 {
            return 0.72;
        }
    }
    if min_len >= 5 {
        let jac = trigram_jaccard(a, b);
        if jac >= 0.45 {
            return 0.60 * jac;
        }
    }
    0.0
}

fn matching_domains_for_token(tok: &str) -> Vec<(&'static str, f64)> {
    let mut hits = Vec::new();
    for &(domain, syns) in DOMAIN_LEXICON {
        let mut best = 0.0f64;
        for &syn in syns {
            best = best.max(fuzzy_word_similarity(tok, syn));
        }
        if best >= 0.80 {
            hits.push((domain, best));
        }
    }
    hits
}

pub fn score_fuzzy_match(
    query_or_context_tokens: &[String],
    candidate_tokens: &[String],
    candidate_domain: &str,
) -> (f64, Vec<String>) {
    if query_or_context_tokens.is_empty() || candidate_tokens.is_empty() {
        return (0.0, Vec::new());
    }

    let mut hit_scores = Vec::new();
    let mut matched_keywords = Vec::new();
    let mut seen_kw = HashSet::new();
    let mut candidate_in_domain: HashMap<&str, bool> = HashMap::new();

    for qt in query_or_context_tokens {
        let mut best = 0.0f64;
        let mut best_label: Option<&str> = None;

        for ct in candidate_tokens {
            let sim = fuzzy_word_similarity(qt, ct);
            if sim > best {
                best = sim;
                best_label = Some(ct.as_str());
            }
        }

        for (dom, dom_sim) in matching_domains_for_token(qt) {
            if dom == candidate_domain {
                let weighted = dom_sim * 0.95;
                if weighted > best {
                    best = weighted;
                    best_label = Some(dom);
                }
            } else {
                // Also allow matching synonym expansion inside candidate domain lexicon.
                if let Some((_, syns)) = DOMAIN_LEXICON.iter().find(|(d, _)| *d == dom) {
                    let cand_hits_dom = *candidate_in_domain.entry(dom).or_insert_with(|| {
                        candidate_tokens
                            .iter()
                            .any(|ct| syns.iter().any(|s| fuzzy_word_similarity(ct, s) >= 0.85))
                    });
                    if cand_hits_dom {
                        let weighted = dom_sim * 0.88;
                        if weighted > best {
                            best = weighted;
                            best_label = Some(dom);
                        }
                    }
                }
            }
        }

        if best >= 0.45 {
            hit_scores.push(best);
            if let Some(lbl) = best_label
                && seen_kw.insert(lbl.to_owned())
                && matched_keywords.len() < 4
            {
                matched_keywords.push(lbl.to_owned());
            }
        }
    }

    if hit_scores.is_empty() {
        return (0.0, Vec::new());
    }

    hit_scores.sort_by(|a, b| b.total_cmp(a));
    let top_n = hit_scores.len().min(3);
    let avg_top = hit_scores[..top_n].iter().sum::<f64>() / top_n as f64;
    let denom = query_or_context_tokens.len().min(6) as f64;
    let coverage = (hit_scores.len() as f64 / denom).min(1.0);
    let score = (0.70 * avg_top + 0.30 * coverage).clamp(0.0, 1.0);

    (score, matched_keywords)
}

fn swarm_is_active(status: SwarmStatus) -> bool {
    matches!(
        status,
        SwarmStatus::Planning
            | SwarmStatus::AwaitingPlan
            | SwarmStatus::Running
            | SwarmStatus::Paused
    )
}

fn task_is_active(status: TaskStatus) -> bool {
    !matches!(
        status,
        TaskStatus::Done | TaskStatus::Failed | TaskStatus::Cancelled
    )
}

fn is_project_archived_entry(proj: &DiscoveredProject, state: &ProjectArchiveState) -> Option<ArchivedProjectEntry> {
    let rhash = content_hash(proj.repo_path.as_bytes());
    if let Some(entry) = state.archived.get(&rhash) {
        return Some(entry.clone());
    }
    if let Some((_, entry)) = state
        .archived
        .iter()
        .find(|(_, e)| e.repo_hash.as_deref() == Some(rhash.as_str()))
    {
        return Some(entry.clone());
    }
    if let Some(entry) = state.archived.get(&proj.project_id)
        && entry.repo_hash.is_none()
    {
        return Some(entry.clone());
    }
    None
}

fn resolve_archived_for_response(
    projects: &[DiscoveredProject],
    state: &ProjectArchiveState,
) -> BTreeMap<String, ArchivedProjectEntry> {
    let mut out = BTreeMap::new();
    let mut matched_keys = HashSet::new();
    for proj in projects {
        let rhash = content_hash(proj.repo_path.as_bytes());
        if let Some(entry) = state.archived.get(&rhash) {
            matched_keys.insert(rhash);
            out.insert(proj.project_id.clone(), entry.clone());
        } else if let Some((k, entry)) = state
            .archived
            .iter()
            .find(|(_, e)| e.repo_hash.as_deref() == Some(rhash.as_str()))
        {
            matched_keys.insert(k.clone());
            out.insert(proj.project_id.clone(), entry.clone());
        } else if let Some(entry) = state.archived.get(&proj.project_id)
            && entry.repo_hash.is_none()
        {
            matched_keys.insert(proj.project_id.clone());
            out.insert(proj.project_id.clone(), entry.clone());
        }
    }
    for (k, entry) in &state.archived {
        if !matched_keys.contains(k) {
            out.entry(k.clone()).or_insert_with(|| entry.clone());
        }
    }
    out
}

fn is_suggestion_dismissed(proj: &DiscoveredProject, state: &ProjectArchiveState, now: i64) -> bool {
    let rhash = content_hash(proj.repo_path.as_bytes());
    state
        .dismissed_suggestions
        .get(&rhash)
        .or_else(|| state.dismissed_suggestions.get(&proj.project_id))
        .is_some_and(|&until| until > now)
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_archive_suggestion(
    now: i64,
    proj: &DiscoveredProject,
    probe: Option<&GitProbe>,
    project_swarms: &[&SwarmRecord],
    nodes_by_swarm: &HashMap<String, Vec<SwarmNodeRecord>>,
    project_tasks: &[&Task],
    has_live_external_turn: bool,
    has_global_pending_work: bool,
    archive_state: &ProjectArchiveState,
) -> Option<ArchiveSuggestion> {
    if is_project_archived_entry(proj, archive_state).is_some() {
        return None;
    }
    if is_suggestion_dismissed(proj, archive_state, now) {
        return None;
    }
    if has_live_external_turn || has_global_pending_work {
        return None;
    }
    if project_swarms.iter().any(|s| swarm_is_active(s.status)) {
        return None;
    }
    for sw in project_swarms {
        if sw.status == SwarmStatus::Cancelled {
            continue;
        }
        let Some(nodes) = nodes_by_swarm.get(&sw.swarm_id) else {
            // Fail safe: if swarm node state could not be verified, never suggest archiving.
            return None;
        };
        if nodes.iter().any(|n| {
            matches!(
                n.stage,
                SwarmNodeStage::AwaitingMerge | SwarmNodeStage::Blocked | SwarmNodeStage::Failed
            )
        }) {
            return None;
        }
    }
    if project_tasks.iter().any(|t| task_is_active(t.status)) {
        return None;
    }

    if proj.is_git_repo {
        let p = probe?;
        if !p.probe_ok
            || p.dirty_files > 0
            || p.untracked_files > 0
            || p.ahead_commits > 0
            || p.has_unpushed_commits
        {
            return None;
        }
    }

    let max_swarm_ts = project_swarms.iter().map(|s| s.updated_at).max().unwrap_or(0);
    let max_task_ts = project_tasks.iter().map(|t| t.updated_at).max().unwrap_or(0);
    let commit_ts = probe.and_then(|p| p.last_commit_at).unwrap_or(0);
    let latest_activity_at = proj
        .last_activity_at
        .max(max_swarm_ts)
        .max(max_task_ts)
        .max(commit_ts);

    let completed_swarms = project_swarms
        .iter()
        .filter(|s| s.status == SwarmStatus::Done)
        .count();
    let completed_tasks = project_tasks
        .iter()
        .filter(|t| t.status == TaskStatus::Done)
        .count();

    let all_swarms_done_or_cancelled = project_swarms
        .iter()
        .all(|s| matches!(s.status, SwarmStatus::Done | SwarmStatus::Cancelled));
    let all_tasks_done_or_cancelled = project_tasks
        .iter()
        .all(|t| matches!(t.status, TaskStatus::Done | TaskStatus::Cancelled));
    let has_recent_done = project_swarms.iter().any(|s| {
        s.status == SwarmStatus::Done && now.saturating_sub(s.updated_at) <= RECENT_DONE_WINDOW_SECS
    }) || project_tasks.iter().any(|t| {
        t.status == TaskStatus::Done && now.saturating_sub(t.updated_at) <= RECENT_DONE_WINDOW_SECS
    });

    let branch_label = probe
        .and_then(|p| p.branch.as_deref())
        .map(|b| format!("git:{b} clean"))
        .unwrap_or_else(|| {
            if proj.is_git_repo {
                "git:clean".to_owned()
            } else {
                "folder:idle".to_owned()
            }
        });

    let project_name = if proj.name.trim().is_empty() {
        proj.project_id.clone()
    } else {
        proj.name.clone()
    };

    if has_recent_done
        && all_swarms_done_or_cancelled
        && all_tasks_done_or_cancelled
        && latest_activity_at > 0
        && now.saturating_sub(latest_activity_at) >= ARCHIVE_AFTER_DONE_QUIET_SECS
    {
        let mut evidence = vec![branch_label];
        if completed_swarms > 0 {
            evidence.push(format!("{completed_swarms} swarm DONE"));
        }
        if completed_tasks > 0 {
            evidence.push(format!("{completed_tasks} task DONE"));
        }
        return Some(ArchiveSuggestion {
            project_id: proj.project_id.clone(),
            project_name,
            reason_code: "finished_clean".to_owned(),
            reason: tr!(
                "Recent work finished and repository tree is clean.",
                "Trabalho recente concluído e repositório limpo."
            ),
            evidence,
            last_activity_at: latest_activity_at,
            completed_swarms,
            completed_tasks,
        });
    }

    if latest_activity_at > 0 && now.saturating_sub(latest_activity_at) >= ARCHIVE_STALE_SECS {
        let idle_days = (now - latest_activity_at) / 86_400;
        return Some(ArchiveSuggestion {
            project_id: proj.project_id.clone(),
            project_name,
            reason_code: "stale_clean".to_owned(),
            reason: tr!(
                "No pending changes and idle for {idle_days}d.",
                "Sem pendências e inativo há {idle_days}d."
            ),
            evidence: vec![branch_label, format!("idle:{idle_days}d")],
            last_activity_at: latest_activity_at,
            completed_swarms,
            completed_tasks,
        });
    }

    None
}

fn redact_opt(dlp: &DlpRedactor, raw: &str) -> Option<String> {
    dlp.redact(raw).ok().map(|r| r.text)
}

fn clean_evidence_vec(dlp: &DlpRedactor, raw: Vec<String>) -> Vec<String> {
    raw.into_iter()
        .filter(|s| !s.trim().is_empty())
        .filter_map(|s| redact_opt(dlp, &s))
        .take(4)
        .collect()
}

struct RadarInputs<'a> {
    now: i64,
    projects: &'a [DiscoveredProject],
    sessions: &'a [ExternalSession],
    swarms: &'a [SwarmRecord],
    nodes_by_swarm: &'a HashMap<String, Vec<SwarmNodeRecord>>,
    tasks: &'a [Task],
    ideas: &'a [CompanionIdea],
    goals: &'a [Goal],
    live_project_ids: &'a HashSet<String>,
    pending_work_project_ids: &'a HashSet<String>,
    archive_state: &'a ProjectArchiveState,
    probes: &'a HashMap<String, GitProbe>,
    dlp: &'a DlpRedactor,
    query: Option<&'a str>,
    project_filter: Option<&'a str>,
    limit: usize,
}

#[allow(clippy::too_many_arguments)]
fn push_candidate_if_safe(
    out: &mut Vec<FollowUpSuggestion>,
    dlp: &DlpRedactor,
    suggestion_id: String,
    project_id: &str,
    project_name: &str,
    kind: &str,
    domain: &str,
    recommended_mode: &str,
    swarm_id: Option<String>,
    node_key: Option<String>,
    title: String,
    reason: String,
    action_prompt: String,
    evidence: Vec<String>,
    matched_keywords: Vec<String>,
    base_score: f64,
    fuzzy_score: f64,
    final_score: f64,
    updated_at: i64,
) {
    let Some(safe_title) = redact_opt(dlp, &title) else {
        return;
    };
    let Some(safe_reason) = redact_opt(dlp, &reason) else {
        return;
    };
    let Some(safe_prompt) = redact_opt(dlp, &action_prompt) else {
        return;
    };
    let Some(safe_pname) = redact_opt(dlp, project_name) else {
        return;
    };
    let safe_evidence = clean_evidence_vec(dlp, evidence);
    if safe_evidence.is_empty() {
        return;
    }
    let safe_kw: Vec<String> = matched_keywords
        .into_iter()
        .filter_map(|k| redact_opt(dlp, &k))
        .take(4)
        .collect();

    out.push(FollowUpSuggestion {
        suggestion_id,
        project_id: project_id.to_owned(),
        project_name: safe_pname,
        kind: kind.to_owned(),
        domain: domain.to_owned(),
        recommended_mode: recommended_mode.to_owned(),
        swarm_id,
        node_key,
        title: prune_output(safe_title.trim(), 120),
        reason: prune_output(safe_reason.trim(), 200),
        action_prompt: prune_output(safe_prompt.trim(), 480),
        evidence: safe_evidence,
        matched_keywords: safe_kw,
        base_score,
        fuzzy_score,
        final_score,
        updated_at,
    });
}

fn build_radar_response(inputs: RadarInputs<'_>) -> ProjectRadarResponse {
    let now = inputs.now;
    let query_trimmed = inputs.query.map(str::trim).filter(|s| !s.is_empty());
    let query_tokens = query_trimmed.map(tokenize_fuzzy).unwrap_or_default();

    let mut swarms_by_project: HashMap<&str, Vec<&SwarmRecord>> = HashMap::new();
    for sw in inputs.swarms {
        swarms_by_project
            .entry(sw.project_id.as_str())
            .or_default()
            .push(sw);
    }

    let mut tasks_by_project: HashMap<&str, Vec<&Task>> = HashMap::new();
    for tk in inputs.tasks {
        if let Some(pid) = tk.project_id.as_deref() {
            tasks_by_project.entry(pid).or_default().push(tk);
        }
    }

    let mut sessions_by_project: HashMap<&str, Vec<&ExternalSession>> = HashMap::new();
    for sess in inputs.sessions {
        sessions_by_project
            .entry(sess.project_id.as_str())
            .or_default()
            .push(sess);
    }

    let mut archive_suggestions = Vec::new();
    let mut follow_ups = Vec::new();

    for proj in inputs.projects {
        if proj.project_id.starts_with("tsk_") || proj.repo_path.contains("/runtime/worktrees/") {
            continue;
        }
        if let Some(filter_pid) = inputs.project_filter
            && proj.project_id != filter_pid
        {
            continue;
        }

        let p_swarms = swarms_by_project
            .get(proj.project_id.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let p_tasks = tasks_by_project
            .get(proj.project_id.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let p_sessions = sessions_by_project
            .get(proj.project_id.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let probe = inputs.probes.get(&proj.project_id);
        let has_live = inputs.live_project_ids.contains(&proj.project_id);
        let has_global_pending = inputs.pending_work_project_ids.contains(&proj.project_id);

        if let Some(sug) = evaluate_archive_suggestion(
            now,
            proj,
            probe,
            p_swarms,
            inputs.nodes_by_swarm,
            p_tasks,
            has_live,
            has_global_pending,
            inputs.archive_state,
        ) && let (Some(safe_name), Some(safe_reason)) = (
            redact_opt(inputs.dlp, &sug.project_name),
            redact_opt(inputs.dlp, &sug.reason),
        ) {
            let safe_ev = clean_evidence_vec(inputs.dlp, sug.evidence);
            if !safe_ev.is_empty() {
                archive_suggestions.push(ArchiveSuggestion {
                    project_id: sug.project_id,
                    project_name: safe_name,
                    reason_code: sug.reason_code,
                    reason: safe_reason,
                    evidence: safe_ev,
                    last_activity_at: sug.last_activity_at,
                    completed_swarms: sug.completed_swarms,
                    completed_tasks: sug.completed_tasks,
                });
            }
        }

        if is_project_archived_entry(proj, inputs.archive_state).is_some() {
            continue;
        }

        let pname = if proj.name.trim().is_empty() {
            proj.project_id.as_str()
        } else {
            proj.name.as_str()
        };

        // Build recent context tokens (session titles + last commit subject + dirty paths) for this project.
        let mut ctx_parts = Vec::new();
        let mut newest_session_ts = 0i64;
        for sess in p_sessions.iter().take(5) {
            ctx_parts.push(sess.title.as_str());
            newest_session_ts = newest_session_ts.max(sess.updated_at);
        }
        if let Some(p) = probe {
            if let Some(subj) = p.last_commit_subject.as_deref() {
                ctx_parts.push(subj);
            }
            for sp in &p.sample_paths {
                ctx_parts.push(sp.as_str());
            }
        }
        let ctx_tokens = tokenize_fuzzy(&ctx_parts.join(" "));
        let recent_ts = proj
            .last_activity_at
            .max(newest_session_ts)
            .max(probe.and_then(|p| p.last_commit_at).unwrap_or(0));
        let is_recent_72h = recent_ts > 0 && now.saturating_sub(recent_ts) <= RECENT_CONTEXT_WINDOW_SECS;

        let mut push_scored = |suggestion_id: String,
                               kind: &str,
                               domain: &str,
                               recommended_mode: &str,
                               swarm_id: Option<String>,
                               node_key: Option<String>,
                               title: String,
                               reason: String,
                               action_prompt: String,
                               evidence: Vec<String>,
                               base_score: f64,
                               updated_at: i64| {
            let cand_text = format!(
                "{} {} {title} {reason} {} {domain}",
                proj.project_id,
                pname,
                evidence.join(" ")
            );
            let cand_tokens = tokenize_fuzzy(&cand_text);
            let (ctx_fuzzy, ctx_kw) = score_fuzzy_match(&ctx_tokens, &cand_tokens, domain);
            let (fuzzy_score, matched_keywords, final_score) = if !query_tokens.is_empty() {
                let (q_score, q_kw) = score_fuzzy_match(&query_tokens, &cand_tokens, domain);
                if q_score < 0.25 {
                    return;
                }
                (q_score, q_kw, 0.70 * q_score + 0.30 * base_score)
            } else {
                (ctx_fuzzy, ctx_kw, 0.65 * base_score + 0.35 * ctx_fuzzy)
            };

            push_candidate_if_safe(
                &mut follow_ups,
                inputs.dlp,
                suggestion_id,
                &proj.project_id,
                pname,
                kind,
                domain,
                recommended_mode,
                swarm_id,
                node_key,
                title,
                reason,
                action_prompt,
                evidence,
                matched_keywords,
                base_score,
                fuzzy_score,
                final_score,
                updated_at,
            );
        };

        // 1. Swarm AwaitingPlan or Blocked/Failed nodes -> unblock_swarm
        for sw in p_swarms {
            if sw.status == SwarmStatus::Cancelled || sw.status == SwarmStatus::Done {
                continue;
            }
            let nodes = inputs
                .nodes_by_swarm
                .get(&sw.swarm_id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if sw.status == SwarmStatus::AwaitingPlan {
                push_scored(
                    format!("unblock:{}:plan", sw.swarm_id),
                    "unblock_swarm",
                    "followup",
                    "review",
                    Some(sw.swarm_id.clone()),
                    None,
                    tr!(
                        "Approve Swarm plan: {}",
                        "Aprovar plano do Swarm: {}",
                        prune_output(&sw.title, 70)
                    ),
                    tr!(
                        "Plan waiting for approval with {} worker(s).",
                        "Plano aguardando aprovação com {} worker(s).",
                        nodes.len()
                    ),
                    tr!(
                        "Review and approve Swarm `{}` plan.",
                        "Revise e aprove o plano do Swarm `{}`.",
                        sw.title
                    ),
                    vec![
                        format!("swarm:{}", sw.swarm_id),
                        format!("workers:{}", nodes.len()),
                    ],
                    0.96,
                    sw.updated_at,
                );
            }
            if let Some(blocked_node) = nodes.iter().find(|n| {
                matches!(
                    n.stage,
                    SwarmNodeStage::Blocked | SwarmNodeStage::Failed
                )
            }) {
                let stage_tag = blocked_node.stage.as_str();
                push_scored(
                    format!("unblock:{}:{}", sw.swarm_id, blocked_node.node_key),
                    "unblock_swarm",
                    "followup",
                    "review",
                    Some(sw.swarm_id.clone()),
                    Some(blocked_node.node_key.clone()),
                    tr!(
                        "Unblock worker {} in {}",
                        "Destravar worker {} em {}",
                        blocked_node.title,
                        pname
                    ),
                    tr!(
                        "Worker {} stopped in stage {}.",
                        "Worker {} parou em {}.",
                        blocked_node.node_key,
                        stage_tag
                    ),
                    tr!(
                        "Inspect worker `{}` output and steer or retry.",
                        "Inspecione a saída de `{}` e reoriente ou retente.",
                        blocked_node.node_key
                    ),
                    vec![
                        format!("swarm:{}", sw.swarm_id),
                        format!("node:{}:{stage_tag}", blocked_node.node_key),
                    ],
                    0.95,
                    blocked_node.updated_at.max(sw.updated_at),
                );
            }
            if let Some(merge_node) = nodes
                .iter()
                .find(|n| n.stage == SwarmNodeStage::AwaitingMerge)
            {
                // 2. review_merge
                push_scored(
                    format!("merge:{}:{}", sw.swarm_id, merge_node.node_key),
                    "review_merge",
                    "release",
                    "review",
                    Some(sw.swarm_id.clone()),
                    Some(merge_node.node_key.clone()),
                    tr!(
                        "Review & merge {}",
                        "Revisar e fazer merge de {}",
                        merge_node.title
                    ),
                    tr!(
                        "Worker finished tests and waits for merge approval.",
                        "Worker concluiu validação e aguarda aprovação de merge."
                    ),
                    tr!(
                        "Inspect diff for `{}` and merge into main if clean.",
                        "Revise o diff de `{}` e aplique o merge se estiver limpo.",
                        merge_node.node_key
                    ),
                    vec![
                        format!("swarm:{}", sw.swarm_id),
                        format!("merge:{}", merge_node.node_key),
                    ],
                    0.92,
                    merge_node.updated_at.max(sw.updated_at),
                );
            }
        }

        // 3. fix_failure: recent FAILED task/swarm not superseded by newer DONE run
        let newest_done_ts = p_swarms
            .iter()
            .filter(|s| s.status == SwarmStatus::Done)
            .map(|s| s.updated_at)
            .chain(
                p_tasks
                    .iter()
                    .filter(|t| t.status == TaskStatus::Done)
                    .map(|t| t.updated_at),
            )
            .max()
            .unwrap_or(0);
        let latest_failed_swarm = p_swarms
            .iter()
            .filter(|s| {
                s.status == SwarmStatus::Failed
                    && now.saturating_sub(s.updated_at) <= RECENT_FAILURE_WINDOW_SECS
                    && s.updated_at > newest_done_ts
            })
            .max_by_key(|s| s.updated_at);
        let latest_failed_task = p_tasks
            .iter()
            .filter(|t| {
                t.status == TaskStatus::Failed
                    && t.role != "script"
                    && now.saturating_sub(t.updated_at) <= RECENT_FAILURE_WINDOW_SECS
                    && t.updated_at > newest_done_ts
            })
            .max_by_key(|t| t.updated_at);

        if let Some(fsw) = latest_failed_swarm {
            push_scored(
                format!("fix_fail:swm:{}", fsw.swarm_id),
                "fix_failure",
                "bugs",
                "swarm",
                Some(fsw.swarm_id.clone()),
                None,
                tr!(
                    "Fix failed Swarm in {}",
                    "Corrigir falha de Swarm em {}",
                    pname
                ),
                tr!(
                    "Swarm `{}` failed with no newer successful run.",
                    "Swarm `{}` falhou sem execução posterior concluída.",
                    prune_output(&fsw.title, 70)
                ),
                tr!(
                    "Reproduce failure of `{}` with a failing test first, fix root cause, and run cross-review.",
                    "Reproduza a falha de `{}` com um teste falhando antes, corrija a causa raiz e rode o revisor.",
                    fsw.title
                ),
                vec![format!("swarm_failed:{}", fsw.swarm_id)],
                0.88,
                fsw.updated_at,
            );
        } else if let Some(ftk) = latest_failed_task {
            push_scored(
                format!("fix_fail:tsk:{}", ftk.task_id),
                "fix_failure",
                "bugs",
                "swarm",
                None,
                None,
                tr!(
                    "Investigate failed task in {}",
                    "Investigar tarefa que falhou em {}",
                    pname
                ),
                tr!(
                    "Recent task `{}` failed ({})",
                    "Tarefa recente `{}` falhou ({})",
                    prune_output(&ftk.objective, 65),
                    ftk.task_id
                ),
                tr!(
                    "Investigate why task `{}` failed, write regression test first, and fix smallest scope.",
                    "Investigue por que `{}` falhou, escreva teste de regressão antes e aplique a menor correção.",
                    prune_output(&ftk.objective, 120)
                ),
                vec![format!("task_failed:{}", ftk.task_id)],
                0.88,
                ftk.updated_at,
            );
        }

        // 4 & 5. Git uncommitted changes + unpushed ahead commits
        if let Some(p) = probe
            && p.probe_ok
        {
            let total_changed = p.dirty_files + p.untracked_files;
            if total_changed > 0 {
                let br = p.branch.as_deref().unwrap_or("HEAD");
                let sample_list: Vec<String> = p.sample_paths.iter().take(3).cloned().collect();
                let sample_joined = if sample_list.is_empty() {
                    format!("{total_changed} file(s)")
                } else {
                    sample_list.join(", ")
                };
                let mut evidence = vec![
                    format!("git:{br}"),
                    format!("changed:{total_changed}"),
                ];
                for sp in &sample_list {
                    evidence.push(format!("file:{sp}"));
                }
                let dirty_title = if total_changed == 1 {
                    tr!(
                        "Verify 1 uncommitted change in {}",
                        "Revisar 1 alteração local em {}",
                        pname
                    )
                } else {
                    tr!(
                        "Verify {} uncommitted changes in {}",
                        "Revisar {} alterações locais em {}",
                        total_changed,
                        pname
                    )
                };
                let dirty_reason = if total_changed == 1 {
                    tr!(
                        "Branch {} has 1 modified file: {}.",
                        "Branch {} tem 1 arquivo pendente: {}.",
                        br,
                        sample_joined
                    )
                } else {
                    tr!(
                        "Branch {} has {} modified files: {}.",
                        "Branch {} tem {} arquivos pendentes: {}.",
                        br,
                        total_changed,
                        sample_joined
                    )
                };
                push_scored(
                    format!("dirty:{}", proj.project_id),
                    "verify_uncommitted",
                    "followup",
                    "chat",
                    None,
                    None,
                    dirty_title,
                    dirty_reason,
                    tr!(
                        "Inspect uncommitted changes ({}) on branch `{}`, run tests/typecheck, and decide what to keep or commit.",
                        "Inspecione as alterações locais ({}) na branch `{}`, rode testes/typecheck e decida o que commitar.",
                        sample_joined,
                        br
                    ),
                    evidence,
                    0.80,
                    now.max(recent_ts),
                );
            }

            if p.ahead_commits > 0 {
                let br = p.branch.as_deref().unwrap_or("HEAD");
                let subj = p.last_commit_subject.as_deref().unwrap_or("commit");
                let ahead_title = if p.ahead_commits == 1 {
                    tr!(
                        "Review & push 1 local commit in {}",
                        "Revisar e subir 1 commit local em {}",
                        pname
                    )
                } else {
                    tr!(
                        "Review & push {} local commits in {}",
                        "Revisar e subir {} commits locais em {}",
                        p.ahead_commits,
                        pname
                    )
                };
                let ahead_reason = if p.ahead_commits == 1 {
                    tr!(
                        "Branch {} is ahead by 1 commit; latest: {}.",
                        "Branch {} está 1 commit à frente; último: {}.",
                        br,
                        prune_output(subj, 70)
                    )
                } else {
                    tr!(
                        "Branch {} is ahead by {} commits; latest: {}.",
                        "Branch {} está {} commits à frente; último: {}.",
                        br,
                        p.ahead_commits,
                        prune_output(subj, 70)
                    )
                };
                push_scored(
                    format!("ahead:{}", proj.project_id),
                    "push_release",
                    "release",
                    "chat",
                    None,
                    None,
                    ahead_title,
                    ahead_reason,
                    tr!(
                        "Verify branch `{}` ({} unpushed commit(s): \"{}\"), run tests, and prepare PR/push when approved.",
                        "Verifique a branch `{}` ({} commit(s) locais: \"{}\"), valide os testes e prepare o push/PR se aprovado.",
                        br,
                        p.ahead_commits,
                        prune_output(subj, 90)
                    ),
                    vec![
                        format!("git:{br}"),
                        format!("ahead:{}", p.ahead_commits),
                    ],
                    0.75,
                    p.last_commit_at.unwrap_or(recent_ts).max(recent_ts),
                );
            }
        }

        // 6. Fuzzy-context domain follow-ups anchored in real 72h activity
        let has_git_delta = probe.is_some_and(|p| p.probe_ok && (p.dirty_files + p.untracked_files > 0 || p.ahead_commits > 0));
        if is_recent_72h || has_git_delta {
            let (sec_score, sec_kw) = score_fuzzy_match(&ctx_tokens, &["security".into(), "auth".into(), "token".into(), "audit".into()], "security");
            if sec_score >= 0.80 && !sec_kw.is_empty() {
                let mut evidence: Vec<String> = sec_kw.iter().map(|k| format!("signal:{k}")).collect();
                if let Some(p) = probe
                    && let Some(sp) = p.sample_paths.first()
                {
                    evidence.push(format!("file:{sp}"));
                }
                push_scored(
                    format!("sec_ctx:{}", proj.project_id),
                    "security_audit",
                    "security",
                    "swarm",
                    None,
                    None,
                    tr!(
                        "Security check on recent {} work",
                        "Revisão de segurança em {}",
                        pname
                    ),
                    tr!(
                        "Recent changes/sessions touched security-sensitive topics ({}).",
                        "Atividade recente envolveu áreas sensíveis de segurança ({}).",
                        sec_kw.join(", ")
                    ),
                    tr!(
                        "Run deterministic scans (`cargo audit`/`rg` for secrets/auth) then read-only cross-model security review of recent {} changes before merge.",
                        "Rode varreduras determinísticas (`cargo audit`/`rg` de segredos e auth) e revisão de segurança read-only nas mudanças recentes de {}.",
                        pname
                    ),
                    evidence,
                    0.74,
                    recent_ts,
                );
            }
        }

        if is_recent_72h {
            let (perf_score, perf_kw) = score_fuzzy_match(
                &ctx_tokens,
                &["performance".into(), "latency".into(), "memory".into(), "cache".into(), "stream".into()],
                "performance",
            );
            if perf_score >= 0.80 && !perf_kw.is_empty() {
                let evidence: Vec<String> = perf_kw.iter().map(|k| format!("signal:{k}")).collect();
                push_scored(
                    format!("perf_ctx:{}", proj.project_id),
                    "perf_check",
                    "performance",
                    "chat",
                    None,
                    None,
                    tr!(
                        "Measure baseline before optimizing {}",
                        "Medir baseline de performance em {}",
                        pname
                    ),
                    tr!(
                        "Recent activity touched speed/latency ({}); measure before editing.",
                        "Atividade recente tratou de velocidade/latência ({}); meça antes de alterar.",
                        perf_kw.join(", ")
                    ),
                    tr!(
                        "Measure baseline timing/memory for `{}` first, then assign 1 single writer per bottleneck and compare before/after numbers.",
                        "Meça primeiro o baseline de tempo/memória em `{}`, atue com 1 único escritor por gargalo e compare antes/depois.",
                        pname
                    ),
                    evidence,
                    0.72,
                    recent_ts,
                );
            }
        }

        // 7. post_done_followup (48h)
        let recent_done_ts = p_swarms
            .iter()
            .filter(|s| s.status == SwarmStatus::Done && now.saturating_sub(s.updated_at) <= POST_DONE_WINDOW_SECS)
            .map(|s| s.updated_at)
            .chain(
                p_tasks
                    .iter()
                    .filter(|t| t.status == TaskStatus::Done && now.saturating_sub(t.updated_at) <= POST_DONE_WINDOW_SECS)
                    .map(|t| t.updated_at),
            )
            .max();
        if let Some(done_ts) = recent_done_ts
            && (has_git_delta || inputs.ideas.iter().any(|i| matches!(i.status, IdeaStatus::Open | IdeaStatus::Ready)))
        {
            let matching_idea_title = inputs.ideas.iter().find(|i| {
                matches!(i.status, IdeaStatus::Open | IdeaStatus::Ready)
                    && score_fuzzy_match(
                        &tokenize_fuzzy(&format!("{} {}", proj.project_id, pname)),
                        &tokenize_fuzzy(&format!("{} {}", i.title, i.source_refs_json)),
                        &i.category,
                    )
                    .0 >= 0.85
            });
            if has_git_delta || matching_idea_title.is_some() {
                let mut evidence = vec!["done:48h".to_owned()];
                if has_git_delta {
                    evidence.push("git:pending".to_owned());
                }
                if let Some(id_ref) = matching_idea_title {
                    evidence.push(format!("idea:{}", id_ref.idea_id));
                }
                push_scored(
                    format!("post_done:{}", proj.project_id),
                    "post_done_followup",
                    "followup",
                    "chat",
                    None,
                    None,
                    tr!(
                        "Post-delivery check for {}",
                        "Revisão pós-entrega em {}",
                        pname
                    ),
                    tr!(
                        "Recent work finished within 48h with open signals or local changes to close.",
                        "Entrega recente nas últimas 48h ainda tem sinais ou pendências locais para fechar."
                    ),
                    tr!(
                        "Review what shipped recently in `{}`, close any remaining follow-ups, and archive the project if finished.",
                        "Revise o que foi entregue recentemente em `{}`, feche pendências finais e arquive o projeto se estiver concluído.",
                        pname
                    ),
                    evidence,
                    0.68,
                    done_ts,
                );
            }
        }

        // 8. Companion ideas & active goals linked to this project
        let proj_tokens = tokenize_fuzzy(&format!("{} {}", proj.project_id, pname));
        for idea in inputs.ideas {
            if !matches!(idea.status, IdeaStatus::Open | IdeaStatus::Ready) {
                continue;
            }
            let idea_tokens = tokenize_fuzzy(&format!("{} {} {}", idea.title, idea.summary, idea.source_refs_json));
            let (sim, kw) = score_fuzzy_match(&proj_tokens, &idea_tokens, &idea.category);
            if sim >= 0.85 && !kw.is_empty() {
                let domain = match idea.category.as_str() {
                    "content" | "sales" => "content",
                    "product" => "followup",
                    _ => "followup",
                };
                push_scored(
                    format!("idea:{}:{}", proj.project_id, idea.idea_id),
                    "companion_signal",
                    domain,
                    "chat",
                    None,
                    None,
                    idea.title.clone(),
                    idea.summary.clone(),
                    idea.action_prompt.clone(),
                    vec![format!("idea:{}", idea.idea_id), format!("cat:{}", idea.category)],
                    0.70,
                    idea.updated_at,
                );
            }
        }

        for goal in inputs.goals {
            if goal.status != GoalStatus::Active {
                continue;
            }
            let explicitly_linked = goal.project_id.as_deref() == Some(proj.project_id.as_str());
            let goal_tokens = tokenize_fuzzy(&format!("{} {}", goal.title, goal.description));
            let (sim, _) = score_fuzzy_match(&proj_tokens, &goal_tokens, &goal.category);
            if explicitly_linked || sim >= 0.85 {
                let domain = match goal.category.as_str() {
                    "content" | "sales" => "content",
                    _ => "followup",
                };
                let next_hint = goal
                    .next_action
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&goal.description);
                push_scored(
                    format!("goal:{}:{}", proj.project_id, goal.goal_id),
                    "companion_signal",
                    domain,
                    "chat",
                    None,
                    None,
                    goal.title.clone(),
                    prune_output(next_hint.trim(), 180),
                    tr!(
                        "Continue goal `{}` for `{}`: {}",
                        "Continuar objetivo `{}` para `{}`: {}",
                        goal.title,
                        pname,
                        prune_output(next_hint.trim(), 220)
                    ),
                    vec![format!("goal:{}", goal.goal_id)],
                    0.70,
                    goal.updated_at,
                );
            }
        }
    }

    archive_suggestions.sort_by(|a, b| {
        b.last_activity_at
            .cmp(&a.last_activity_at)
            .then_with(|| a.project_id.cmp(&b.project_id))
    });

    follow_ups.sort_by(|a, b| {
        b.final_score
            .total_cmp(&a.final_score)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.suggestion_id.cmp(&b.suggestion_id))
    });
    follow_ups.truncate(inputs.limit);

    let archived = resolve_archived_for_response(inputs.projects, inputs.archive_state);

    ProjectRadarResponse {
        generated_at: now,
        query: query_trimmed.map(str::to_owned),
        archived,
        archive_suggestions,
        follow_ups,
    }
}

async fn query_global_pending_work_projects(ledger: &Ledger) -> anyhow::Result<HashSet<String>> {
    let mut set = HashSet::new();
    for row in sqlx::query(
        "SELECT DISTINCT project_id FROM tasks WHERE project_id IS NOT NULL AND status NOT IN ('DONE', 'FAILED', 'CANCELLED')",
    )
    .fetch_all(ledger.pool())
    .await?
    {
        let pid: String = row.try_get("project_id")?;
        set.insert(pid);
    }
    for row in sqlx::query(
        "SELECT DISTINCT project_id FROM swarms WHERE status NOT IN ('DONE', 'CANCELLED', 'FAILED')",
    )
    .fetch_all(ledger.pool())
    .await?
    {
        let pid: String = row.try_get("project_id")?;
        set.insert(pid);
    }
    for row in sqlx::query(
        "SELECT DISTINCT s.project_id FROM swarm_nodes n INNER JOIN swarms s ON s.swarm_id = n.swarm_id WHERE s.status != 'CANCELLED' AND n.stage NOT IN ('queued', 'coding', 'verifying', 'reviewing', 'done')",
    )
    .fetch_all(ledger.pool())
    .await?
    {
        let pid: String = row.try_get("project_id")?;
        set.insert(pid);
    }
    Ok(set)
}

pub async fn http_project_radar(
    State(st): State<DaemonState>,
    Query(q): Query<ProjectRadarQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if let Some(pid) = q.project_id.as_deref()
        && let Err(msg) = validate_project_id(pid)
    {
        return Err((StatusCode::BAD_REQUEST, msg.to_owned()));
    }

    let now = now_secs();
    let limit = q.limit.unwrap_or(24).clamp(1, 50);
    let fresh = q.fresh.unwrap_or(false);

    let index = st.workspace_index().await;
    let swarms = st
        .ledger
        .list_recent_swarms(60)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let tasks = st
        .ledger
        .recent_tasks(80)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let ideas = st
        .ledger
        .list_companion_ideas(None, None, 20)
        .await
        .unwrap_or_default();
    let goals = st.ledger.list_goals(20).await.unwrap_or_default();
    let archive_state = load_archive_state(&st.ledger).await;

    let mut pending_work_project_ids = query_global_pending_work_projects(&st.ledger)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let (active_turns, _) = st.code_runners.list_external_turns();
    let live_project_ids: HashSet<String> = active_turns
        .into_iter()
        .map(|t| t.project_id)
        .collect();

    // Load nodes for every non-cancelled swarm in list; mark fail-safe if lookup fails.
    let mut nodes_by_swarm: HashMap<String, Vec<SwarmNodeRecord>> = HashMap::new();
    for sw in &swarms {
        if sw.status == SwarmStatus::Cancelled {
            continue;
        }
        if let Some(filter_pid) = q.project_id.as_deref()
            && sw.project_id != filter_pid
        {
            continue;
        }
        match st.ledger.list_swarm_nodes(&sw.swarm_id).await {
            Ok(nodes) => {
                nodes_by_swarm.insert(sw.swarm_id.clone(), nodes);
            }
            Err(_) => {
                pending_work_project_ids.insert(sw.project_id.clone());
            }
        }
    }

    // Prioritize top 24 non-archived git projects for bounded status probes using daemon-wide cap.
    let active_swarm_pids: HashSet<&str> = swarms
        .iter()
        .filter(|s| swarm_is_active(s.status))
        .map(|s| s.project_id.as_str())
        .collect();
    let active_task_pids: HashSet<&str> = tasks
        .iter()
        .filter(|t| task_is_active(t.status))
        .filter_map(|t| t.project_id.as_deref())
        .collect();

    let mut probe_targets: Vec<&DiscoveredProject> = index
        .projects
        .iter()
        .filter(|p| {
            p.is_git_repo
                && !p.project_id.starts_with("tsk_")
                && !p.repo_path.contains("/runtime/worktrees/")
                && is_project_archived_entry(p, &archive_state).is_none()
                && validate_project_dir(&p.repo_path).is_some()
                && q.project_id
                    .as_deref()
                    .is_none_or(|pid| p.project_id == pid)
        })
        .collect();

    probe_targets.sort_by(|a, b| {
        let a_sw = active_swarm_pids.contains(a.project_id.as_str());
        let b_sw = active_swarm_pids.contains(b.project_id.as_str());
        let a_tk = active_task_pids.contains(a.project_id.as_str());
        let b_tk = active_task_pids.contains(b.project_id.as_str());
        b_sw.cmp(&a_sw)
            .then_with(|| b_tk.cmp(&a_tk))
            .then_with(|| b.last_activity_at.cmp(&a.last_activity_at))
            .then_with(|| a.project_id.cmp(&b.project_id))
    });
    probe_targets.truncate(MAX_GIT_PROBES_PER_CALL);

    let sem = global_git_probe_sem();
    let mut join_set = JoinSet::new();
    for proj in probe_targets {
        let sem_c = Arc::clone(sem);
        let pid = proj.project_id.clone();
        let rpath = proj.repo_path.clone();
        join_set.spawn(async move {
            let Ok(_permit) = sem_c.acquire().await else {
                return (pid, GitProbe::default());
            };
            let probe = probe_git_repo(&rpath, fresh).await;
            (pid, probe)
        });
    }

    let mut probes = HashMap::new();
    while let Some(res) = join_set.join_next().await {
        if let Ok((pid, probe)) = res {
            probes.insert(pid, probe);
        }
    }

    let resp = build_radar_response(RadarInputs {
        now,
        projects: &index.projects,
        sessions: &index.sessions,
        swarms: &swarms,
        nodes_by_swarm: &nodes_by_swarm,
        tasks: &tasks,
        ideas: &ideas,
        goals: &goals,
        live_project_ids: &live_project_ids,
        pending_work_project_ids: &pending_work_project_ids,
        archive_state: &archive_state,
        probes: &probes,
        dlp: &st.dlp,
        query: q.q.as_deref(),
        project_filter: q.project_id.as_deref(),
        limit,
    });

    Ok(Json(serde_json::to_value(resp).map_err(|e| {
        (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    })?))
}

pub async fn http_set_project_archive(
    State(st): State<DaemonState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<SetProjectArchiveReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if let Err(msg) = validate_project_id(&id) {
        return Err((StatusCode::BAD_REQUEST, msg.to_owned()));
    }
    match st.dlp.redact(&id) {
        Ok(res) if res.redactions == 0 => {}
        _ => return Err((StatusCode::BAD_REQUEST, "project_id rejected by DLP".to_owned())),
    }

    let index = st.workspace_index().await;
    let known_proj = index.find_project(&id).cloned();

    let _guard = archive_write_lock().lock().await;
    let now = now_secs();
    let mut state = try_load_archive_state(&st.ledger).await.map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("cannot load archive state safely: {e}"),
        )
    })?;

    if body.archived {
        let Some(proj) = known_proj else {
            return Err((StatusCode::NOT_FOUND, "project not found".to_owned()));
        };
        let repo_hash = content_hash(proj.repo_path.as_bytes());
        state.dismissed_suggestions.remove(&repo_hash);
        state.dismissed_suggestions.remove(&id);

        let existing_legacy_key = state
            .archived
            .get(&id)
            .is_some_and(|e| e.repo_hash.is_none())
            .then(|| id.clone());

        let already_exists =
            state.archived.contains_key(&repo_hash) || existing_legacy_key.is_some();
        if !already_exists && state.archived.len() >= MAX_ARCHIVED_PROJECTS {
            return Err((
                StatusCode::CONFLICT,
                format!("archived project limit ({MAX_ARCHIVED_PROJECTS}) reached; restore older projects first"),
            ));
        }

        let safe_reason = body
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| {
                st.dlp
                    .redact(raw)
                    .map(|r| prune_output(r.text.trim(), 140))
                    .map_err(|_| (StatusCode::BAD_REQUEST, "archive reason blocked by DLP".to_owned()))
            })
            .transpose()?;

        if let Some(leg_key) = existing_legacy_key
            && leg_key != repo_hash
        {
            state.archived.remove(&leg_key);
        }
        state.archived.insert(
            repo_hash.clone(),
            ArchivedProjectEntry {
                archived_at: now,
                reason: safe_reason,
                repo_hash: Some(repo_hash),
            },
        );
    } else if let Some(proj) = known_proj {
        let repo_hash = content_hash(proj.repo_path.as_bytes());
        state.dismissed_suggestions.remove(&repo_hash);
        state.dismissed_suggestions.remove(&id);
        let removed_hash = state.archived.remove(&repo_hash).is_some();
        let removed_legacy = if !removed_hash
            && state
                .archived
                .get(&id)
                .is_some_and(|e| e.repo_hash.is_none())
        {
            state.archived.remove(&id).is_some()
        } else {
            false
        };
        if !removed_hash && !removed_legacy {
            return Ok(Json(json!({
                "project_id": id,
                "archived": false,
                "state": state,
            })));
        }
    } else if state.archived.remove(&id).is_none() {
        return Err((StatusCode::NOT_FOUND, "project not found".to_owned()));
    }

    save_archive_state(&st.ledger, &mut state, now)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    crate::companion::emit_companion_event(
        &st,
        None,
        EventType::CompanionPulse,
        json!({ "project_archive_updated": id, "archived": body.archived }),
    )
    .await;

    Ok(Json(json!({
        "project_id": id,
        "archived": body.archived,
        "state": state,
    })))
}

pub async fn http_dismiss_archive_suggestion(
    State(st): State<DaemonState>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<DismissArchiveSuggestionReq>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if let Err(msg) = validate_project_id(&id) {
        return Err((StatusCode::BAD_REQUEST, msg.to_owned()));
    }
    match st.dlp.redact(&id) {
        Ok(res) if res.redactions == 0 => {}
        _ => return Err((StatusCode::BAD_REQUEST, "project_id rejected by DLP".to_owned())),
    }

    let index = st.workspace_index().await;
    let Some(proj) = index.find_project(&id).cloned() else {
        return Err((StatusCode::NOT_FOUND, "project not found".to_owned()));
    };
    let dismiss_key = content_hash(proj.repo_path.as_bytes());

    let _guard = archive_write_lock().lock().await;
    let now = now_secs();
    let days = body
        .and_then(|b| b.days)
        .unwrap_or(DEFAULT_DISMISS_DAYS)
        .clamp(1, 90);
    let until = now + days * 86_400;

    let mut state = try_load_archive_state(&st.ledger).await.map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("cannot load archive state safely: {e}"),
        )
    })?;
    state.dismissed_suggestions.retain(|_, &mut u| u > now);
    if !state.dismissed_suggestions.contains_key(&dismiss_key)
        && state.dismissed_suggestions.len() >= MAX_DISMISSED_SUGGESTIONS
    {
        return Err((
            StatusCode::CONFLICT,
            format!("dismissed suggestions limit ({MAX_DISMISSED_SUGGESTIONS}) reached"),
        ));
    }
    state.dismissed_suggestions.insert(dismiss_key, until);

    save_archive_state(&st.ledger, &mut state, now)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    crate::companion::emit_companion_event(
        &st,
        None,
        EventType::CompanionPulse,
        json!({ "project_archive_dismissed": id, "dismissed_until": until }),
    )
    .await;

    Ok(Json(json!({
        "project_id": id,
        "dismissed_until": until,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::ProjectCounts;
    use nexus_protocol::{DlpConfig, Sensitivity, SwarmAutonomyMode};

    fn make_project(id: &str, name: &str, is_git: bool, last_activity_at: i64) -> DiscoveredProject {
        DiscoveredProject {
            project_id: id.to_owned(),
            name: name.to_owned(),
            repo_path: format!("/tmp/dummy/{id}"),
            configured: true,
            is_git_repo: is_git,
            managed: false,
            test_cmd: None,
            lint_cmd: None,
            last_activity_at,
            counts: ProjectCounts::default(),
            sources: vec![],
        }
    }

    fn make_swarm(id: &str, pid: &str, status: SwarmStatus, updated_at: i64) -> SwarmRecord {
        SwarmRecord {
            swarm_id: id.to_owned(),
            project_id: pid.to_owned(),
            root_task_id: format!("tsk_{id}"),
            title: format!("Swarm {id}"),
            goal: "Ship feature".to_owned(),
            autonomy_mode: SwarmAutonomyMode::Assisted,
            status,
            max_concurrency: 2,
            plan_json: None,
            summary_md: None,
            created_at: updated_at - 100,
            updated_at,
        }
    }

    fn make_task(id: &str, pid: &str, status: TaskStatus, updated_at: i64) -> Task {
        Task {
            task_id: id.to_owned(),
            root_task_id: id.to_owned(),
            parent_task_id: None,
            project_id: Some(pid.to_owned()),
            role: "coder".to_owned(),
            objective: "Fix auth validation".to_owned(),
            assigned_slot: None,
            author_family: None,
            status,
            sensitivity: Sensitivity::Standard,
            depth: 0,
            worktree_path: None,
            branch_name: None,
            review_round: 0,
            budget_usd: None,
            spent_usd: 0.0,
            checkpoint_json: None,
            resume_at: None,
            created_at: updated_at - 60,
            updated_at,
        }
    }

    #[test]
    fn fuzzy_matching_handles_accents_typos_and_bilingual_synonyms() {
        assert_eq!(fold_accents_ascii("Segurança & Revisão!"), "seguranca & revisao!");

        for (typo, domain) in [
            ("segurnaca", "security"),
            ("segurança", "security"),
            ("performace", "performance"),
            ("travando", "performance"),
            ("folowup", "followup"),
            ("arquviar", "followup"),
        ] {
            let q = tokenize_fuzzy(typo);
            let cand = tokenize_fuzzy("auth audit performance cache follow archive");
            let (score, kw) = score_fuzzy_match(&q, &cand, domain);
            assert!(score >= 0.70, "expected hit for `{typo}` ({domain}), got {score}");
            assert!(!kw.is_empty(), "expected matched keywords for `{typo}`");
        }
    }

    #[test]
    fn parses_git_porcelain_branch_ahead_dirty_and_untracked() {
        let out = "\
## main...origin/main [ahead 2, behind 1]
 M crates/nexus-daemon/src/lib.rs
R  old name.txt -> \"new name.txt\"
?? notes.txt
";
        let (branch, dirty, untracked, ahead, paths) = parse_git_status_porcelain_b(out);
        assert_eq!(branch.as_deref(), Some("main"));
        assert_eq!(dirty, 2);
        assert_eq!(untracked, 1);
        assert_eq!(ahead, 2);
        assert_eq!(
            paths,
            vec!["crates/nexus-daemon/src/lib.rs", "new name.txt", "notes.txt"]
        );

        let clean = "## feat/radar\n";
        let (br2, d2, u2, a2, p2) = parse_git_status_porcelain_b(clean);
        assert_eq!(br2.as_deref(), Some("feat/radar"));
        assert_eq!((d2, u2, a2), (0, 0, 0));
        assert!(p2.is_empty());

        let detached = "## HEAD (no branch)\n M foo.rs\n";
        let (br3, d3, u3, a3, p3) = parse_git_status_porcelain_b(detached);
        assert_eq!(br3, None);
        assert_eq!((d3, u3, a3), (1, 0, 0));
        assert_eq!(p3, vec!["foo.rs"]);
    }

    #[test]
    fn archive_eligibility_blocks_dirty_unpushed_active_and_dismissed_and_accepts_clean_finished_or_stale() {
        let now = 1_700_000_000i64;
        let mut nodes = HashMap::new();
        nodes.insert("sw1".to_owned(), Vec::new());
        let archive = ProjectArchiveState::default();

        let proj_done = make_project("p_done", "Done App", true, now - 7_200);
        let sw_done = make_swarm("sw1", "p_done", SwarmStatus::Done, now - 7_200);
        let tk_done = make_task("tk1", "p_done", TaskStatus::Done, now - 7_200);
        let clean_probe = GitProbe {
            branch: Some("main".into()),
            probe_ok: true,
            ..GitProbe::default()
        };

        // Fail safe when swarm nodes are missing/unavailable.
        assert!(
            evaluate_archive_suggestion(
                now,
                &proj_done,
                Some(&clean_probe),
                &[&sw_done],
                &HashMap::new(),
                &[&tk_done],
                false,
                false,
                &archive,
            )
            .is_none()
        );

        // Positive: finished_clean
        let ok_done = evaluate_archive_suggestion(
            now,
            &proj_done,
            Some(&clean_probe),
            &[&sw_done],
            &nodes,
            &[&tk_done],
            false,
            false,
            &archive,
        )
        .expect("clean finished project must be suggested");
        assert_eq!(ok_done.reason_code, "finished_clean");

        // Blockers: dirty, untracked, ahead, unpushed branches, probe_ok=false
        for bad_probe in [
            GitProbe { dirty_files: 1, probe_ok: true, ..GitProbe::default() },
            GitProbe { untracked_files: 1, probe_ok: true, ..GitProbe::default() },
            GitProbe { ahead_commits: 1, probe_ok: true, ..GitProbe::default() },
            GitProbe { has_unpushed_commits: true, probe_ok: true, ..GitProbe::default() },
            GitProbe { probe_ok: false, ..GitProbe::default() },
        ] {
            assert!(
                evaluate_archive_suggestion(
                    now,
                    &proj_done,
                    Some(&bad_probe),
                    &[&sw_done],
                    &nodes,
                    &[&tk_done],
                    false,
                    false,
                    &archive
                )
                .is_none()
            );
        }

        // Blocker: live external turn or global pending DB work
        assert!(
            evaluate_archive_suggestion(
                now,
                &proj_done,
                Some(&clean_probe),
                &[&sw_done],
                &nodes,
                &[&tk_done],
                true,
                false,
                &archive
            )
            .is_none()
        );
        assert!(
            evaluate_archive_suggestion(
                now,
                &proj_done,
                Some(&clean_probe),
                &[&sw_done],
                &nodes,
                &[&tk_done],
                false,
                true,
                &archive
            )
            .is_none()
        );

        // Blocker: dismissed
        let mut dismissed_state = ProjectArchiveState::default();
        dismissed_state
            .dismissed_suggestions
            .insert("p_done".into(), now + 3_600);
        assert!(
            evaluate_archive_suggestion(
                now,
                &proj_done,
                Some(&clean_probe),
                &[&sw_done],
                &nodes,
                &[&tk_done],
                false,
                false,
                &dismissed_state
            )
            .is_none()
        );

        // Blocker: active swarm
        let sw_run = make_swarm("sw2", "p_done", SwarmStatus::Running, now - 7_200);
        assert!(
            evaluate_archive_suggestion(
                now,
                &proj_done,
                Some(&clean_probe),
                &[&sw_run],
                &nodes,
                &[&tk_done],
                false,
                false,
                &archive
            )
            .is_none()
        );

        // Positive: stale_clean on non-git folder
        let proj_stale = make_project("p_stale", "Old Folder", false, now - 8 * 86_400);
        let ok_stale = evaluate_archive_suggestion(
            now,
            &proj_stale,
            None,
            &[],
            &nodes,
            &[],
            false,
            false,
            &archive,
        )
        .expect("stale non-git folder must be suggested");
        assert_eq!(ok_stale.reason_code, "stale_clean");

        // Long IDs up to 512 chars accepted; > 512 rejected.
        assert!(validate_project_id(&"a".repeat(129)).is_ok());
        assert!(validate_project_id(&"a".repeat(513)).is_err());

        // Stable repo_hash matching works even if project_id slug flips.
        let mut hash_state = ProjectArchiveState::default();
        hash_state.archived.insert(
            "old_slug".into(),
            ArchivedProjectEntry {
                archived_at: now,
                reason: Some("Done".into()),
                repo_hash: Some(content_hash(proj_done.repo_path.as_bytes())),
            },
        );
        assert!(is_project_archived_entry(&proj_done, &hash_state).is_some());
        let resolved_map = resolve_archived_for_response(std::slice::from_ref(&proj_done), &hash_state);
        assert!(resolved_map.contains_key("p_done"));
    }

    #[test]
    fn follow_up_ranking_anchors_evidence_and_redacts_secrets() {
        let now = 1_700_000_000i64;
        let dlp = DlpRedactor::new(DlpConfig::default());
        let proj = make_project("theonebot", "theONEBOT", true, now - 300);
        let fake_aws = format!("{}{}", "AKIA", "IOSFODNN7EXAMPLE");

        let sessions = vec![ExternalSession {
            source: "claude-code".into(),
            session_id: "sess1".into(),
            project_id: "theonebot".into(),
            project: "theONEBOT".into(),
            repo_path: proj.repo_path.clone(),
            title: "Audit oauth token flow and rls security".into(),
            updated_at: now - 200,
            size_bytes: 1200,
            message_count: Some(4),
            resumable: true,
            profile: None,
        }];

        let mut probes = HashMap::new();
        probes.insert(
            "theonebot".to_owned(),
            GitProbe {
                branch: Some("feat/security".into()),
                dirty_files: 1,
                untracked_files: 0,
                ahead_commits: 1,
                has_unpushed_commits: true,
                sample_paths: vec!["src/auth.rs".into()],
                last_commit_at: Some(now - 250),
                last_commit_subject: Some(format!("fix auth with {fake_aws}")),
                probe_ok: true,
            },
        );

        let archive = ProjectArchiveState::default();
        let live = HashSet::new();
        let pending_work = HashSet::new();
        let nodes = HashMap::new();
        let resp = build_radar_response(RadarInputs {
            now,
            projects: std::slice::from_ref(&proj),
            sessions: &sessions,
            swarms: &[],
            nodes_by_swarm: &nodes,
            tasks: &[],
            ideas: &[],
            goals: &[],
            live_project_ids: &live,
            pending_work_project_ids: &pending_work,
            archive_state: &archive,
            probes: &probes,
            dlp: &dlp,
            query: None,
            project_filter: None,
            limit: 24,
        });

        assert!(resp.follow_ups.len() >= 2);
        for item in &resp.follow_ups {
            assert!(!item.evidence.is_empty(), "every item must anchor evidence");
            assert!(!item.reason.contains(&fake_aws));
            assert!(!item.action_prompt.contains(&fake_aws));
        }
        assert!(resp.follow_ups.iter().any(|f| f.kind == "security_audit"));

        // Typo query filters accurately.
        let filtered = build_radar_response(RadarInputs {
            now,
            projects: std::slice::from_ref(&proj),
            sessions: &sessions,
            swarms: &[],
            nodes_by_swarm: &nodes,
            tasks: &[],
            ideas: &[],
            goals: &[],
            live_project_ids: &live,
            pending_work_project_ids: &pending_work,
            archive_state: &archive,
            probes: &probes,
            dlp: &dlp,
            query: Some("segurnaca"),
            project_filter: None,
            limit: 24,
        });
        assert!(!filtered.follow_ups.is_empty());
        assert_eq!(filtered.follow_ups[0].domain, "security");
    }

    #[test]
    fn git_metadata_confinement_rejects_external_gitdir_and_commondir() {
        let target_parent = crate::home_fixture_parent();
        let confined = tempfile::Builder::new()
            .prefix(".nexus_git_confine_")
            .tempdir_in(&target_parent)
            .unwrap();
        let outside = tempfile::tempdir().unwrap();

        let fake_home = confined.path().join("home");
        std::fs::create_dir_all(&fake_home).unwrap();
        let canon_fake_home = os::canonicalize(&fake_home).unwrap();

        let repo_ok = fake_home.join("repo_ok");
        std::fs::create_dir_all(repo_ok.join(".git")).unwrap();
        std::fs::write(
            repo_ok.join(".git/config"),
            "[core]\n\tbare = false\n[filter \"custom\"]\n\tclean = /usr/bin/false\n",
        )
        .unwrap();
        let validated = validate_git_metadata_confined_in(
            &os::canonicalize(&repo_ok).unwrap(),
            &canon_fake_home,
        )
        .expect("confined repo must pass");
        assert_eq!(validated.filter_names, vec!["custom"]);

        let outside_git = outside.path().join("real.git");
        std::fs::create_dir_all(&outside_git).unwrap();
        let repo_escape = fake_home.join("repo_escape");
        std::fs::create_dir_all(&repo_escape).unwrap();
        std::fs::write(
            repo_escape.join(".git"),
            format!("gitdir: {}\n", outside_git.display()),
        )
        .unwrap();
        assert!(validate_git_metadata_confined_in(
            &os::canonicalize(&repo_escape).unwrap(),
            &canon_fake_home,
        )
        .is_none());

        let wt_git = fake_home.join("wt_git");
        std::fs::create_dir_all(&wt_git).unwrap();
        std::fs::write(wt_git.join("commondir"), format!("{}\n", outside_git.display())).unwrap();
        let repo_commondir_escape = fake_home.join("repo_cm_escape");
        std::fs::create_dir_all(&repo_commondir_escape).unwrap();
        std::fs::write(
            repo_commondir_escape.join(".git"),
            format!("gitdir: {}\n", wt_git.display()),
        )
        .unwrap();
        assert!(validate_git_metadata_confined_in(
            &os::canonicalize(&repo_commondir_escape).unwrap(),
            &canon_fake_home,
        )
        .is_none());

        // Archived entry with missing repo stays visible in response map so it can be restored.
        let mut orphan_state = ProjectArchiveState::default();
        orphan_state.archived.insert(
            "deadbeef_hash".into(),
            ArchivedProjectEntry {
                archived_at: 100,
                reason: Some("Moved".into()),
                repo_hash: Some("deadbeef_hash".into()),
            },
        );
        let orphan_res = resolve_archived_for_response(&[], &orphan_state);
        assert!(orphan_res.contains_key("deadbeef_hash"));
    }
}
