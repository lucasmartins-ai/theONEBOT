//! Isolated Git Worktree lifecycle manager so parallel coding agents never
//! collide on working-tree files.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

const MAX_DIFF_BYTES: usize = 64 * 1024;
const MAX_UNTRACKED_LINES: usize = 120;

#[derive(Debug, thiserror::Error)]
pub enum WorktreeError {
    #[error("invalid task id for worktree `{0}`: must match [A-Za-z0-9_-]{{1,64}}")]
    InvalidTaskId(String),
    #[error("repository path is not a git work tree: {}", .0.display())]
    NotAGitRepo(PathBuf),
    #[error("existing worktree path belongs to a different repo or branch: {}", .0.display())]
    WorktreeMismatch(PathBuf),
    #[error("git command failed: {0}")]
    Git(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeHandle {
    pub task_id: String,
    pub repo_path: PathBuf,
    pub worktree_path: PathBuf,
    pub branch_name: String,
    pub base_sha: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeDiff {
    pub files_changed: Vec<String>,
    pub patch: String,
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub struct WorktreeManager {
    worktrees_root: PathBuf,
}

impl WorktreeManager {
    pub fn new(worktrees_root: PathBuf) -> Self {
        Self { worktrees_root }
    }

    pub fn worktrees_root(&self) -> &Path {
        &self.worktrees_root
    }

    /// Creates (or idempotently reuses on crash recovery after verifying repo
    /// common dir + expected branch) a dedicated git worktree at
    /// `<worktrees_root>/<task_id>` on branch `nexus/<task_id>`.
    pub async fn create(
        &self,
        repo_path: &Path,
        task_id: &str,
    ) -> Result<WorktreeHandle, WorktreeError> {
        validate_task_id(task_id)?;
        let repo_canon = nexus_protocol::os::canonicalize(repo_path)
            .map_err(|_| WorktreeError::NotAGitRepo(repo_path.to_path_buf()))?;
        let is_repo = run_git(&repo_canon, &["rev-parse", "--is-inside-work-tree"]).await;
        if !is_repo.is_ok_and(|s| s.trim() == "true") {
            return Err(WorktreeError::NotAGitRepo(repo_canon));
        }
        let repo_common = git_common_dir(&repo_canon).await?;
        let base_sha = run_git(&repo_canon, &["rev-parse", "HEAD"])
            .await?
            .trim()
            .to_owned();

        tokio::fs::create_dir_all(&self.worktrees_root).await?;
        let root_canon = nexus_protocol::os::canonicalize(&self.worktrees_root)?;
        let wt_path = root_canon.join(task_id);
        let branch_name = format!("nexus/{task_id}");

        if wt_path.exists() {
            // Verify the existing directory actually belongs to this repo AND branch.
            let wt_common = git_common_dir(&wt_path).await.ok();
            let wt_branch = run_git(&wt_path, &["rev-parse", "--abbrev-ref", "HEAD"])
                .await
                .ok()
                .map(|s| s.trim().to_owned());
            if wt_common.as_deref() == Some(repo_common.as_path())
                && wt_branch.as_deref() == Some(branch_name.as_str())
            {
                return Ok(WorktreeHandle {
                    task_id: task_id.to_owned(),
                    repo_path: repo_canon,
                    worktree_path: wt_path,
                    branch_name,
                    base_sha,
                });
            }
            return Err(WorktreeError::WorktreeMismatch(wt_path));
        }

        let wt_str = wt_path.to_string_lossy().into_owned();
        let branch_exists = run_git(
            &repo_canon,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/heads/{branch_name}"),
            ],
        )
        .await
        .is_ok();

        if branch_exists {
            run_git(
                &repo_canon,
                &["worktree", "add", "--", &wt_str, &branch_name],
            )
            .await?;
        } else {
            run_git(
                &repo_canon,
                &["worktree", "add", "-b", &branch_name, "--", &wt_str, "HEAD"],
            )
            .await?;
        }

        Ok(WorktreeHandle {
            task_id: task_id.to_owned(),
            repo_path: repo_canon,
            worktree_path: wt_path,
            branch_name,
            base_sha,
        })
    }

    /// Collects all files changed since `base_ref` (both committed on the
    /// worktree branch and uncommitted/untracked) plus a bounded unified diff.
    /// Symlinks in untracked files are never dereferenced outside the worktree.
    pub async fn diff(wt_path: &Path, base_ref: &str) -> Result<WorktreeDiff, WorktreeError> {
        validate_git_ref(base_ref)?;
        // Tracked files changed since base_ref (covers worker commits + working tree).
        let name_only = run_git(wt_path, &["diff", "--name-only", base_ref, "--"]).await?;
        let mut files: Vec<String> = name_only
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();

        // Untracked files enumerated individually and unquoted (`-uall -z`).
        let status_z = run_git(wt_path, &["status", "--porcelain=v1", "-uall", "-z"]).await?;
        let mut untracked = Vec::new();
        for entry in status_z.split('\0') {
            if let Some(rel) = entry.strip_prefix("?? ")
                && !rel.is_empty()
            {
                untracked.push(rel.to_owned());
                if !files.iter().any(|f| f == rel) {
                    files.push(rel.to_owned());
                }
            }
        }

        // Bounded read of `git diff <base_ref>` so massive diffs never exhaust RAM.
        let (mut patch, mut truncated) =
            run_git_capped(wt_path, &["diff", base_ref, "--"], MAX_DIFF_BYTES).await?;

        for rel in &untracked {
            if patch.len() >= MAX_DIFF_BYTES {
                truncated = true;
                break;
            }
            let full = wt_path.join(rel);
            let Ok(meta) = tokio::fs::symlink_metadata(&full).await else {
                continue;
            };
            if meta.file_type().is_symlink() {
                let target = tokio::fs::read_link(&full)
                    .await
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| "<unreadable>".into());
                patch.push_str(&format!(
                    "\n--- /dev/null\n+++ b/{rel}\n+[symlink -> {target}]\n"
                ));
                continue;
            }
            if !meta.file_type().is_file() {
                continue;
            }
            let remaining = MAX_DIFF_BYTES.saturating_sub(patch.len());
            if let Ok(mut f) = tokio::fs::File::open(&full).await {
                let mut raw = vec![0u8; remaining.min(16 * 1024) + 1];
                let n = f.read(&mut raw).await.unwrap_or(0);
                if n > remaining.min(16 * 1024) {
                    truncated = true;
                }
                raw.truncate(n.min(remaining.min(16 * 1024)));
                let text = String::from_utf8_lossy(&raw);
                patch.push_str(&format!("\n--- /dev/null\n+++ b/{rel}\n"));
                for (line_count, l) in text.lines().enumerate() {
                    if line_count >= MAX_UNTRACKED_LINES {
                        truncated = true;
                        break;
                    }
                    patch.push('+');
                    patch.push_str(l);
                    patch.push('\n');
                }
            }
        }

        if patch.len() > MAX_DIFF_BYTES {
            truncated = true;
            let mut end = MAX_DIFF_BYTES;
            while end > 0 && !patch.is_char_boundary(end) {
                end -= 1;
            }
            patch.truncate(end);
        }
        if truncated {
            patch.push_str("\n... [diff truncated] ...\n");
        }

        Ok(WorktreeDiff {
            files_changed: files,
            patch,
            truncated,
        })
    }

    /// Resets a dirty worktree back to `base_sha` and removes untracked files
    /// (used when a coder slot fails mid-edit before falling back to another family).
    pub async fn reset_clean(wt_path: &Path, base_sha: &str) -> Result<(), WorktreeError> {
        validate_git_ref(base_sha)?;
        run_git(wt_path, &["reset", "--hard", base_sha]).await?;
        run_git(wt_path, &["clean", "-fd"]).await?;
        Ok(())
    }

    /// Stages all worktree changes and commits with `message` (never adding AI
    /// attribution). Returns `Ok(None)` when the worktree is clean.
    pub async fn commit_all(
        wt_path: &Path,
        message: &str,
    ) -> Result<Option<String>, WorktreeError> {
        let status = run_git(wt_path, &["status", "--porcelain=v1"]).await?;
        if status.trim().is_empty() {
            return Ok(None);
        }
        run_git(wt_path, &["add", "-A"]).await?;
        run_git(wt_path, &["commit", "-m", message]).await?;
        let sha = run_git(wt_path, &["rev-parse", "HEAD"]).await?;
        Ok(Some(sha.trim().to_owned()))
    }

    /// Returns the exact current `HEAD` commit SHA in `path`.
    pub async fn head_sha(path: &Path) -> Result<String, WorktreeError> {
        let sha = run_git(path, &["rev-parse", "HEAD"]).await?;
        Ok(sha.trim().to_owned())
    }

    /// Returns the short name of the attached branch on `repo_path` (e.g. `main`).
    pub async fn current_branch(repo_path: &Path) -> Result<String, WorktreeError> {
        let name = run_git(repo_path, &["symbolic-ref", "--short", "HEAD"]).await?;
        Ok(name.trim().to_owned())
    }

    /// Safely merges a `nexus/*` branch into the main repository's current HEAD
    /// branch (`--no-ff`, never adding AI attribution).
    pub async fn merge_branch(
        repo_path: &Path,
        branch_name: &str,
        commit_message: &str,
    ) -> Result<String, WorktreeError> {
        Self::merge_branch_verified(repo_path, branch_name, commit_message, None, None).await
    }

    /// Like [`Self::merge_branch`], additionally verifying `expected_head_sha`
    /// (preventing post-approval TOCTOU commits from sneaking into the merge) and
    /// `expected_target_branch` (preventing merges onto a different checked-out branch).
    pub async fn merge_branch_verified(
        repo_path: &Path,
        branch_name: &str,
        commit_message: &str,
        expected_head_sha: Option<&str>,
        expected_target_branch: Option<&str>,
    ) -> Result<String, WorktreeError> {
        let Some(suffix) = branch_name.strip_prefix("nexus/") else {
            return Err(WorktreeError::Git(format!(
                "refusing to merge non-nexus branch `{branch_name}`"
            )));
        };
        validate_task_id(suffix)?;

        let repo_canon = nexus_protocol::os::canonicalize(repo_path)
            .map_err(|_| WorktreeError::NotAGitRepo(repo_path.to_path_buf()))?;
        let repo_lock = merge_lock_for(&repo_canon);
        let _guard = repo_lock.lock().await;

        // Require an attached branch HEAD (never orphan merge commits on detached HEAD).
        let current_sym = run_git(&repo_canon, &["symbolic-ref", "-q", "HEAD"])
            .await
            .map_err(|_| {
                WorktreeError::Git(format!(
                    "target repository `{}` is in detached HEAD state; checkout a branch before merging `{branch_name}`",
                    repo_canon.display()
                ))
            })?;
        let current_sym = current_sym.trim();
        if let Some(expected_target) = expected_target_branch {
            let expected_ref = format!("refs/heads/{expected_target}");
            if current_sym != expected_ref {
                return Err(WorktreeError::Git(format!(
                    "target repository `{}` is on `{current_sym}`, expected `{expected_ref}`",
                    repo_canon.display()
                )));
            }
        }

        // Refuse if a previous merge is already in progress.
        if run_git(&repo_canon, &["rev-parse", "-q", "--verify", "MERGE_HEAD"])
            .await
            .is_ok()
        {
            return Err(WorktreeError::Git(format!(
                "target repository `{}` already has an unfinished merge (MERGE_HEAD present)",
                repo_canon.display()
            )));
        }
        // Verify exact local branch exists and resolve its exact tip SHA.
        let full_ref = format!("refs/heads/{branch_name}");
        let actual_sha = run_git(&repo_canon, &["rev-parse", "--verify", &full_ref])
            .await
            .map_err(|_| WorktreeError::Git(format!("branch `{branch_name}` does not exist")))?;
        let actual_sha = actual_sha.trim().to_owned();
        if let Some(expected_sha) = expected_head_sha
            && actual_sha != expected_sha
        {
            return Err(WorktreeError::Git(format!(
                "branch `{branch_name}` moved after approval (expected `{expected_sha}`, found `{actual_sha}`)"
            )));
        }

        let status = run_git(&repo_canon, &["status", "--porcelain=v1"]).await?;
        if !status.trim().is_empty() {
            return Err(WorktreeError::Git(format!(
                "target repository `{}` has uncommitted changes; clean or stash before merging `{branch_name}`",
                repo_canon.display()
            )));
        }
        if let Err(err) = run_git(
            &repo_canon,
            &["merge", "--no-ff", "-m", commit_message, "--", &actual_sha],
        )
        .await
        {
            if let Err(abort_err) = run_git(&repo_canon, &["merge", "--abort"]).await {
                return Err(WorktreeError::Git(format!(
                    "{err}; additionally `git merge --abort` failed: {abort_err}"
                )));
            }
            return Err(err);
        }
        let sha = run_git(&repo_canon, &["rev-parse", "HEAD"]).await?;
        Ok(sha.trim().to_owned())
    }

    /// Removes the worktree directory and optionally deletes its `nexus/<id>` branch,
    /// propagating failures if removal or branch deletion fails.
    pub async fn remove(
        repo_path: &Path,
        wt_path: &Path,
        branch_name: Option<&str>,
        delete_branch: bool,
    ) -> Result<(), WorktreeError> {
        let wt_str = wt_path.to_string_lossy().into_owned();
        if wt_path.exists() {
            run_git(repo_path, &["worktree", "remove", "--force", "--", &wt_str]).await?;
        }
        run_git(repo_path, &["worktree", "prune"]).await?;
        if delete_branch
            && let Some(branch) = branch_name
            && branch.starts_with("nexus/")
        {
            let exists = run_git(
                repo_path,
                &[
                    "show-ref",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{branch}"),
                ],
            )
            .await
            .is_ok();
            if exists {
                run_git(repo_path, &["branch", "-D", "--", branch]).await?;
            }
        }
        Ok(())
    }

    /// Lists active worktree directories managed under `worktrees_root`.
    pub fn list_active(&self) -> Vec<PathBuf> {
        let Ok(rd) = std::fs::read_dir(&self.worktrees_root) else {
            return Vec::new();
        };
        let mut out: Vec<PathBuf> = rd
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|ft| ft.is_dir()))
            .map(|e| e.path())
            .collect();
        out.sort();
        out
    }
}

fn validate_git_ref(git_ref: &str) -> Result<(), WorktreeError> {
    if git_ref.is_empty()
        || git_ref.starts_with('-')
        || git_ref.chars().any(|c| c.is_whitespace() || c == '\0')
    {
        return Err(WorktreeError::Git(format!("invalid git ref `{git_ref}`")));
    }
    Ok(())
}

fn merge_lock_for(repo_canon: &Path) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    let map = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .entry(repo_canon.to_path_buf())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

fn validate_task_id(task_id: &str) -> Result<(), WorktreeError> {
    if task_id.is_empty()
        || task_id.len() > 64
        || task_id.starts_with('-')
        || !task_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(WorktreeError::InvalidTaskId(task_id.to_owned()));
    }
    Ok(())
}

async fn git_common_dir(dir: &Path) -> Result<PathBuf, WorktreeError> {
    let raw = run_git(dir, &["rev-parse", "--git-common-dir"]).await?;
    let p = PathBuf::from(raw.trim());
    let abs = if p.is_absolute() { p } else { dir.join(p) };
    Ok(nexus_protocol::os::canonicalize(&abs).unwrap_or(abs))
}

fn git_cmd(cwd: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::from(nexus_protocol::os::command("git"));
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_COMMON_DIR",
    ] {
        cmd.env_remove(var);
    }
    cmd.arg("-C")
        .arg(cwd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    cmd
}

async fn run_git(cwd: &Path, args: &[&str]) -> Result<String, WorktreeError> {
    let out = git_cmd(cwd, args).output().await?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        Err(WorktreeError::Git(format!(
            "git {} failed ({:?}): {} {}",
            args.join(" "),
            out.status.code(),
            stderr.trim(),
            stdout.trim()
        )))
    }
}

async fn run_git_capped(
    cwd: &Path,
    args: &[&str],
    cap: usize,
) -> Result<(String, bool), WorktreeError> {
    let mut child = git_cmd(cwd, args).spawn()?;
    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");

    let out_task = tokio::spawn(async move {
        let mut kept = Vec::new();
        let mut truncated = false;
        let mut buf = [0u8; 4096];
        loop {
            match stdout.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if kept.len() < cap {
                        let take = (cap - kept.len()).min(n);
                        kept.extend_from_slice(&buf[..take]);
                        if take < n {
                            truncated = true;
                        }
                    } else {
                        truncated = true;
                    }
                }
            }
        }
        (String::from_utf8_lossy(&kept).into_owned(), truncated)
    });
    let err_task = tokio::spawn(async move {
        let mut kept = Vec::new();
        let mut buf = [0u8; 2048];
        loop {
            match stderr.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) if kept.len() < 4096 => {
                    let take = (4096 - kept.len()).min(n);
                    kept.extend_from_slice(&buf[..take]);
                }
                Ok(_) => {}
            }
        }
        String::from_utf8_lossy(&kept).into_owned()
    });

    let status = child.wait().await?;
    let (out_s, truncated) = out_task.await.unwrap_or_default();
    let err_s = err_task.await.unwrap_or_default();
    if status.success() {
        Ok((out_s, truncated))
    } else {
        Err(WorktreeError::Git(format!(
            "git {} failed ({:?}): {}",
            args.join(" "),
            status.code(),
            err_s.trim()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn init_repo(dir: &Path) {
        run_git(dir, &["init"]).await.unwrap();
        run_git(dir, &["config", "core.autocrlf", "false"]).await.unwrap();
        run_git(dir, &["config", "user.email", "test@nexus.local"])
            .await
            .unwrap();
        run_git(dir, &["config", "user.name", "Nexus Test"])
            .await
            .unwrap();
        std::fs::write(dir.join("hello.txt"), "v1\n").unwrap();
        run_git(dir, &["add", "hello.txt"]).await.unwrap();
        run_git(dir, &["commit", "-m", "initial"]).await.unwrap();
    }

    #[tokio::test]
    async fn parallel_worktrees_isolate_edits_preserve_base_diff_and_skip_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let outside = tmp.path().join("secret.txt");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(&outside, "TOP_SECRET_OUTSIDE_REPO\n").unwrap();
        init_repo(&repo).await;

        let mgr = WorktreeManager::new(tmp.path().join("worktrees"));
        assert!(mgr.create(&repo, "../escape").await.is_err());
        assert!(mgr.create(&repo, "-bad").await.is_err());

        let w1 = mgr.create(&repo, "tsk_a").await.unwrap();
        let w2 = mgr.create(&repo, "tsk_b").await.unwrap();
        assert_ne!(w1.worktree_path, w2.worktree_path);

        // Idempotent reuse on recovery validates repo + branch.
        let w1_again = mgr.create(&repo, "tsk_a").await.unwrap();
        assert_eq!(w1.worktree_path, w1_again.worktree_path);

        std::fs::write(w1.worktree_path.join("hello.txt"), "from-a\n").unwrap();
        std::fs::write(w2.worktree_path.join("hello.txt"), "from-b\n").unwrap();

        // Untracked symlink pointing outside worktree must NOT leak target contents.
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, w1.worktree_path.join("leak_link")).unwrap();

        // Even after committing inside w1, diff against `base_sha` still shows `from-a`!
        let sha = WorktreeManager::commit_all(&w1.worktree_path, "update from a")
            .await
            .unwrap();
        assert!(sha.is_some());

        let d1 = WorktreeManager::diff(&w1.worktree_path, &w1.base_sha)
            .await
            .unwrap();
        assert!(d1.patch.contains("from-a"), "{}", d1.patch);
        assert!(!d1.patch.contains("TOP_SECRET_OUTSIDE_REPO"));

        let d2 = WorktreeManager::diff(&w2.worktree_path, &w2.base_sha)
            .await
            .unwrap();
        assert!(d2.patch.contains("from-b") && !d2.patch.contains("from-a"));
        assert_eq!(
            std::fs::read_to_string(repo.join("hello.txt")).unwrap(),
            "v1\n"
        );

        WorktreeManager::remove(&repo, &w1.worktree_path, Some(&w1.branch_name), true)
            .await
            .unwrap();
        WorktreeManager::remove(&repo, &w2.worktree_path, Some(&w2.branch_name), true)
            .await
            .unwrap();
        assert!(!w1.worktree_path.exists());
        assert!(!w2.worktree_path.exists());
    }

    #[tokio::test]
    async fn merge_branch_merges_clean_nexus_branch_and_rejects_dirty_or_foreign_branches() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        init_repo(&repo).await;

        let mgr = WorktreeManager::new(tmp.path().join("worktrees"));
        let wt = mgr.create(&repo, "tsk_merge_ok").await.unwrap();
        std::fs::write(wt.worktree_path.join("feature.txt"), "autonomous feature\n").unwrap();
        let sha = WorktreeManager::commit_all(&wt.worktree_path, "add feature")
            .await
            .unwrap();
        assert!(sha.is_some());

        // Rejects non-nexus branches.
        assert!(
            WorktreeManager::merge_branch(&repo, "main", "bad")
                .await
                .is_err()
        );

        // Rejects dirty target repo.
        std::fs::write(repo.join("untracked.tmp"), "dirty\n").unwrap();
        assert!(
            WorktreeManager::merge_branch(&repo, &wt.branch_name, "merge blocked")
                .await
                .is_err()
        );
        std::fs::remove_file(repo.join("untracked.tmp")).unwrap();

        // Clean merge succeeds and lands the file in the main repo.
        let merge_sha = WorktreeManager::merge_branch(&repo, &wt.branch_name, "merge tsk_merge_ok")
            .await
            .unwrap();
        assert!(!merge_sha.is_empty());
        assert_eq!(
            std::fs::read_to_string(repo.join("feature.txt")).unwrap(),
            "autonomous feature\n"
        );

        WorktreeManager::remove(&repo, &wt.worktree_path, Some(&wt.branch_name), true)
            .await
            .unwrap();
        assert!(!wt.worktree_path.exists());
    }
}
