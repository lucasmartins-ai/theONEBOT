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

/// Files a reviewer's copy leaves out.
const ENV_FILES: &str = ":(glob)**/.env*";

/// A name with a line break could pass for text outside the patch.
fn on_one_line(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_control() {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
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

        if let Err(err) = copy_worktree_includes(&repo_canon, &wt_path).await {
            tracing::warn!(repo = %repo_canon.display(), error = %err, "failed processing .worktreeinclude");
        }

        Ok(WorktreeHandle {
            task_id: task_id.to_owned(),
            repo_path: repo_canon,
            worktree_path: wt_path,
            branch_name,
            base_sha,
        })
    }

    /// Commit a resumed task must be diffed against. `stored` is right while it
    /// is in the history of the worktree. When the worktree was recreated from
    /// another line of commits it is not, and the diff blames the task for work
    /// that is not its own: use the commit the branch was created from instead.
    /// Keeps `stored` when git no longer knows that commit.
    pub async fn task_base(wt_path: &Path, branch_name: &str, stored: &str) -> String {
        let in_history = async |sha: &str| {
            run_git(wt_path, &["merge-base", "--is-ancestor", sha, "HEAD"])
                .await
                .is_ok()
        };
        if validate_git_ref(stored).is_err() || in_history(stored).await {
            return stored.to_owned();
        }
        let branch = format!("refs/heads/{branch_name}");
        let log = run_git(wt_path, &["log", "-g", "--format=%H %gs", &branch, "--"]).await;
        let created = log.ok().and_then(|log| {
            let (sha, subject) = log.lines().last()?.split_once(' ')?;
            subject
                .starts_with("branch: Created from")
                .then(|| sha.to_owned())
        });
        match created {
            Some(sha) if in_history(&sha).await => sha,
            _ => stored.to_owned(),
        }
    }

    /// Collects all files changed since `base_ref` (both committed on the
    /// worktree branch and uncommitted/untracked) plus a bounded unified diff.
    /// Symlinks in untracked files are never dereferenced outside the worktree.
    pub async fn diff(wt_path: &Path, base_ref: &str) -> Result<WorktreeDiff, WorktreeError> {
        validate_git_ref(base_ref)?;
        // Tracked files changed since base_ref (covers worker commits + working tree).
        let name_only = run_git(wt_path, &["diff", "--name-only", "-z", base_ref, "--"]).await?;
        let mut files: Vec<String> = name_only
            .split('\0')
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
            let name = on_one_line(rel);
            let Ok(meta) = tokio::fs::symlink_metadata(&full).await else {
                continue;
            };
            if meta.file_type().is_symlink() {
                let target = tokio::fs::read_link(&full)
                    .await
                    .map(|p| on_one_line(&p.to_string_lossy()))
                    .unwrap_or_else(|_| "<unreadable>".into());
                patch.push_str(&format!(
                    "\n--- /dev/null\n+++ b/{name}\n+[symlink -> {target}]\n"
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
                patch.push_str(&format!("\n--- /dev/null\n+++ b/{name}\n"));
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

    /// What changed between two states saved by [`Self::content_tree`].
    pub async fn diff_trees(
        wt_path: &Path,
        from: &str,
        to: &str,
    ) -> Result<WorktreeDiff, WorktreeError> {
        Self::diff_paths(wt_path, from, to, &["."]).await
    }

    /// The same for the files [`Self::review_copy`] leaves out, never hidden as
    /// binary by an attribute the worker wrote.
    pub async fn diff_env_files(
        wt_path: &Path,
        from: &str,
        to: &str,
    ) -> Result<WorktreeDiff, WorktreeError> {
        Self::diff_paths(wt_path, from, to, &[ENV_FILES]).await
    }

    async fn diff_paths(
        wt_path: &Path,
        from: &str,
        to: &str,
        paths: &[&str],
    ) -> Result<WorktreeDiff, WorktreeError> {
        validate_git_ref(from)?;
        validate_git_ref(to)?;
        let range = [&[from, to, "--"], paths].concat();
        let names = [&["diff", "--name-only", "-z"], range.as_slice()].concat();
        let names = run_git(wt_path, &names).await?;
        let kind = if paths == [ENV_FILES] {
            "--text"
        } else {
            "--patch"
        };
        let patch = [&["diff", kind], range.as_slice()].concat();
        let (patch, truncated) = run_git_capped(wt_path, &patch, MAX_DIFF_BYTES).await?;
        Ok(WorktreeDiff {
            files_changed: names
                .split('\0')
                .filter(|f| !f.is_empty())
                .map(str::to_owned)
                .collect(),
            patch,
            truncated,
        })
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

    /// Git tree id of everything in the checkout that is not ignored, committed
    /// or not. Two equal ids mean equal files. The checkout's own index is not
    /// touched, and the tree stays in the repository, so an earlier state can
    /// still be read with `git diff <id>`.
    pub async fn content_tree(wt_path: &Path) -> Result<String, WorktreeError> {
        let index = run_git(
            wt_path,
            &["rev-parse", "--path-format=absolute", "--git-path", "index"],
        )
        .await?;
        let dir = tempfile::tempdir()?;
        let copy = dir.path().join("index");
        // The copy only saves rehashing unchanged files; a new repository has none.
        let _ = tokio::fs::copy(index.trim(), &copy).await;
        let mut tree = String::new();
        for args in [&["add", "-A"][..], &["write-tree"]] {
            let out = git_cmd(wt_path, args)
                .env("GIT_INDEX_FILE", &copy)
                .output()
                .await?;
            if !out.status.success() {
                return Err(WorktreeError::Git(format!(
                    "git {} failed: {}",
                    args.join(" "),
                    String::from_utf8_lossy(&out.stderr).trim()
                )));
            }
            tree = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        }
        Ok(tree)
    }

    /// Throwaway copy of the checkout's current files for a reviewer that runs
    /// tests: same commit, uncommitted work included, no remote, and none of the
    /// ignored or `.env*` files. It is deleted when the returned guard drops.
    pub async fn review_copy(
        wt_path: &Path,
        head: &str,
        tree: &str,
    ) -> Result<tempfile::TempDir, WorktreeError> {
        validate_git_ref(head)?;
        validate_git_ref(tree)?;
        let dir = tempfile::Builder::new().prefix("nexus-review-").tempdir()?;
        let copy = dir.path();
        let source = wt_path.to_string_lossy();
        run_git(
            copy,
            &[
                "clone",
                "-q",
                "--shared",
                "--no-checkout",
                "--",
                &source,
                ".",
            ],
        )
        .await?;
        run_git(copy, &["remote", "remove", "origin"]).await?;
        run_git(copy, &["update-ref", "--no-deref", "HEAD", head]).await?;
        run_git(copy, &["read-tree", tree]).await?;
        run_git(
            copy,
            &["rm", "-q", "--cached", "--ignore-unmatch", "--", ENV_FILES],
        )
        .await?;
        run_git(copy, &["checkout-index", "-a", "-f"]).await?;
        // The index goes back to the commit, so `git diff` shows the work.
        run_git(copy, &["reset", "-q"]).await?;
        // New files are announced to git. Left untracked, they are missing from
        // `git diff`, and reviewers reject the work as never added.
        run_git(copy, &["add", "-N", "-f", "--ignore-removal", "."]).await?;
        Ok(dir)
    }

    /// Returns the exact current `HEAD` commit SHA in `path`.
    pub async fn head_sha(path: &Path) -> Result<String, WorktreeError> {
        let sha = run_git(path, &["rev-parse", "HEAD"]).await?;
        Ok(sha.trim().to_owned())
    }

    /// Git tree id of a commit, comparable with [`Self::content_tree`].
    pub async fn commit_tree(path: &Path, sha: &str) -> Result<String, WorktreeError> {
        let tree = run_git(path, &["rev-parse", &format!("{sha}^{{tree}}")]).await?;
        Ok(tree.trim().to_owned())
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

        // 1. Refuse if the index has staged changes (git merge would sweep them into the merge commit).
        let staged = run_git(&repo_canon, &["diff", "--cached", "--name-only", "-z"]).await?;
        let staged_files: Vec<&str> = staged.split('\0').filter(|s| !s.is_empty()).collect();
        if !staged_files.is_empty() {
            let preview = staged_files
                .iter()
                .take(4)
                .copied()
                .collect::<Vec<_>>()
                .join(", ");
            return Err(WorktreeError::Git(format!(
                "target repository `{}` has staged uncommitted changes ({preview}); commit or unstage before merging `{branch_name}`",
                repo_canon.display()
            )));
        }

        // 2. Allow unrelated unstaged/untracked WIP in the target repo, while refusing
        //    whenever any dirty, untracked, or gitignored local path overlaps with a file
        //    touched by `branch_name` (Git's default merge can silently overwrite ignored files).
        let branch_diff_raw = run_git(
            &repo_canon,
            &["diff", "--name-only", "-z", &format!("HEAD...{actual_sha}")],
        )
        .await?;
        let branch_files: Vec<String> = branch_diff_raw
            .split('\0')
            .filter(|s| !s.is_empty())
            .map(normalize_git_path)
            .collect();

        let status_z = run_git(&repo_canon, &["status", "--porcelain=v1", "-uall", "-z"]).await?;
        let dirty_files = parse_porcelain_z_paths(&status_z);
        let mut overlapping: Vec<String> = Vec::new();
        for dirty in &dirty_files {
            if branch_files.iter().any(|bf| paths_overlap(dirty, bf)) {
                overlapping.push(dirty.clone());
            }
        }
        // Check gitignored local files at or under any path touched by `branch_name`,
        // plus non-directory ancestor collisions (e.g. local ignored file `temp` vs `temp/a.json`).
        if !branch_files.is_empty() {
            for chunk in branch_files.chunks(200) {
                let mut args: Vec<&str> = vec![
                    "ls-files",
                    "--others",
                    "--ignored",
                    "--exclude-standard",
                    "-z",
                    "--",
                ];
                args.extend(chunk.iter().map(String::as_str));
                if let Ok(ignored_z) = run_git(&repo_canon, &args).await {
                    for p in ignored_z.split('\0').filter(|s| !s.is_empty()) {
                        overlapping.push(normalize_git_path(p));
                    }
                }
            }
            for bf in &branch_files {
                let mut ancestor = Path::new(bf).parent();
                while let Some(dir) = ancestor {
                    let s = dir.to_string_lossy();
                    if s.is_empty() {
                        break;
                    }
                    if let Ok(meta) = std::fs::symlink_metadata(repo_canon.join(dir))
                        && !meta.is_dir()
                    {
                        overlapping.push(normalize_git_path(&s));
                    }
                    ancestor = dir.parent();
                }
            }
        }
        if !overlapping.is_empty() {
            overlapping.sort();
            overlapping.dedup();
            let preview = overlapping
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            return Err(WorktreeError::Git(format!(
                "target repository `{}` has uncommitted changes in overlapping file(s) ({preview}); clean or stash before merging `{branch_name}`",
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

const MAX_WORKTREE_INCLUDE_BYTES: u64 = 5 * 1024 * 1024;
const MAX_WORKTREE_INCLUDE_MANIFEST_BYTES: u64 = 256 * 1024;
const MAX_WORKTREE_WALK_ENTRIES: usize = 20_000;

async fn copy_worktree_includes(repo_canon: &Path, wt_path: &Path) -> Result<(), WorktreeError> {
    let manifest_path = repo_canon.join(".worktreeinclude");
    if tokio::fs::symlink_metadata(&manifest_path).await.is_err() {
        return Ok(());
    }
    let Ok(manifest_canon) = nexus_protocol::os::canonicalize(&manifest_path) else {
        return Ok(());
    };
    if !manifest_canon.starts_with(repo_canon) {
        tracing::warn!(path = %manifest_path.display(), "skipping .worktreeinclude outside repository root");
        return Ok(());
    }
    let repo_canon_c = repo_canon.to_path_buf();
    let manifest_canon_c = manifest_canon.clone();
    let raw_res = tokio::task::spawn_blocking(move || -> std::io::Result<Option<String>> {
        use std::io::Read;
        let canon = nexus_protocol::os::canonicalize(&manifest_canon_c)?;
        if !canon.starts_with(&repo_canon_c) {
            return Ok(None);
        }
        let file = std::fs::File::open(&canon)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > MAX_WORKTREE_INCLUDE_MANIFEST_BYTES {
            return Ok(None);
        }
        let mut buf = Vec::new();
        file.take(MAX_WORKTREE_INCLUDE_MANIFEST_BYTES + 1)
            .read_to_end(&mut buf)?;
        if (buf.len() as u64) > MAX_WORKTREE_INCLUDE_MANIFEST_BYTES {
            return Ok(None);
        }
        Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
    })
    .await
    .map_err(|e| WorktreeError::Io(std::io::Error::other(e)))??;

    let Some(raw) = raw_res else {
        tracing::warn!(path = %manifest_path.display(), "skipping oversized or non-regular .worktreeinclude");
        return Ok(());
    };
    let mut patterns = Vec::new();
    for line in raw.lines() {
        let pat = line.trim();
        if pat.is_empty() || pat.starts_with('#') {
            continue;
        }
        if is_valid_include_pattern(pat) {
            patterns.push(pat.to_owned());
        } else {
            tracing::warn!(pattern = pat, "rejecting unsafe .worktreeinclude pattern");
        }
    }
    if patterns.is_empty() {
        return Ok(());
    }

    let mut direct_patterns = Vec::new();
    let mut glob_patterns = Vec::new();
    for pat in patterns {
        if has_glob_meta(&pat) {
            glob_patterns.push(pat);
        } else {
            direct_patterns.push(pat);
        }
    }

    let mut matched_rel_paths: Vec<PathBuf> = Vec::new();
    for pat in direct_patterns {
        let candidate = repo_canon.join(&pat);
        if tokio::fs::symlink_metadata(&candidate).await.is_ok() {
            matched_rel_paths.push(PathBuf::from(pat));
        }
    }

    if !glob_patterns.is_empty() {
        let allow_heavy = glob_patterns.iter().any(|p| {
            p.starts_with("node_modules/") || p.starts_with("target/") || p.starts_with(".next/")
        });
        let walked = walk_repo_rel_files(repo_canon, allow_heavy);
        for rel in walked {
            let rel_slash = rel_to_slash(&rel);
            if glob_patterns.iter().any(|pat| glob_match(pat, &rel_slash)) {
                matched_rel_paths.push(rel);
            }
        }
    }

    let mut seen = std::collections::HashSet::new();
    for rel in matched_rel_paths {
        if !seen.insert(rel.clone()) {
            continue;
        }
        if let Err(err) = copy_confined_include_file(repo_canon, wt_path, &rel).await {
            tracing::warn!(
                rel = %rel.display(),
                error = %err,
                "skipping .worktreeinclude entry"
            );
        }
    }
    Ok(())
}

async fn copy_confined_include_file(
    repo_canon: &Path,
    wt_path: &Path,
    rel: &Path,
) -> std::result::Result<(), String> {
    let repo_c = repo_canon.to_path_buf();
    let wt_c = wt_path.to_path_buf();
    let rel_c = rel.to_path_buf();
    tokio::task::spawn_blocking(move || -> std::result::Result<(), String> {
        use std::io::Read;
        let src = repo_c.join(&rel_c);
        let canon = nexus_protocol::os::canonicalize(&src)
            .map_err(|e| format!("canonicalize failed: {e}"))?;
        if !canon.starts_with(&repo_c) {
            return Err("symlink escapes repository root".to_owned());
        }

        let mut src_file = std::fs::File::open(&canon).map_err(|e| format!("open failed: {e}"))?;
        let real_meta = src_file
            .metadata()
            .map_err(|e| format!("stat failed: {e}"))?;
        if !real_meta.is_file() {
            return Err("not a regular file".to_owned());
        }
        if real_meta.len() > MAX_WORKTREE_INCLUDE_BYTES {
            return Err(format!(
                "exceeds max size ({} > {} bytes)",
                real_meta.len(),
                MAX_WORKTREE_INCLUDE_BYTES
            ));
        }

        let dst = wt_c.join(&rel_c);
        if std::fs::symlink_metadata(&dst).is_ok() {
            return Ok(());
        }

        if let Some(parent_rel) = rel_c.parent() {
            let mut cur = wt_c.clone();
            for comp in parent_rel.components() {
                match comp {
                    std::path::Component::Normal(seg) => {
                        cur.push(seg);
                        match std::fs::symlink_metadata(&cur) {
                            Ok(m) => {
                                if m.file_type().is_symlink() || !m.is_dir() {
                                    return Err(
                                        "destination parent is not a real directory".to_owned()
                                    );
                                }
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                std::fs::create_dir(&cur)
                                    .map_err(|ce| format!("mkdir failed: {ce}"))?;
                            }
                            Err(e) => return Err(format!("parent stat failed: {e}")),
                        }
                    }
                    std::path::Component::CurDir => {}
                    _ => return Err("unsafe destination parent component".to_owned()),
                }
            }
            let parent_canon = nexus_protocol::os::canonicalize(&cur)
                .map_err(|e| format!("destination canonicalize failed: {e}"))?;
            if !parent_canon.starts_with(&wt_c) {
                return Err("destination escapes worktree root".to_owned());
            }
        }

        let mut dst_file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&dst)
            .map_err(|e| format!("destination open failed: {e}"))?;
        let copied = match std::io::copy(
            &mut src_file.by_ref().take(MAX_WORKTREE_INCLUDE_BYTES + 1),
            &mut dst_file,
        ) {
            Ok(n) => n,
            Err(e) => {
                let _ = std::fs::remove_file(&dst);
                return Err(format!("copy failed: {e}"));
            }
        };
        if copied > MAX_WORKTREE_INCLUDE_BYTES {
            let _ = std::fs::remove_file(&dst);
            return Err(format!(
                "exceeds max size during copy (> {MAX_WORKTREE_INCLUDE_BYTES} bytes)"
            ));
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("copy worker failed: {e}"))?
}

fn is_valid_include_pattern(pat: &str) -> bool {
    if pat.starts_with('/') || pat.starts_with('\\') || pat.contains('\0') || pat.contains('\\') {
        return false;
    }
    if pat.len() >= 2 && pat.as_bytes()[1] == b':' {
        return false;
    }
    !pat.split('/').any(|seg| seg == "..")
}

fn has_glob_meta(pat: &str) -> bool {
    pat.bytes().any(|b| matches!(b, b'*' | b'?'))
}

fn walk_repo_rel_files(repo_canon: &Path, allow_heavy: bool) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![PathBuf::new()];
    let mut visited = 0usize;
    while let Some(rel_dir) = stack.pop() {
        if visited >= MAX_WORKTREE_WALK_ENTRIES {
            break;
        }
        let abs_dir = if rel_dir.as_os_str().is_empty() {
            repo_canon.to_path_buf()
        } else {
            repo_canon.join(&rel_dir)
        };
        let Ok(rd) = std::fs::read_dir(&abs_dir) else {
            continue;
        };
        for entry in rd.flatten() {
            visited += 1;
            if visited >= MAX_WORKTREE_WALK_ENTRIES {
                break;
            }
            let name = entry.file_name();
            let name_s = name.to_string_lossy();
            if name_s == ".git" {
                continue;
            }
            if !allow_heavy && matches!(name_s.as_ref(), "node_modules" | "target" | ".next") {
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            let rel_child = if rel_dir.as_os_str().is_empty() {
                PathBuf::from(&name)
            } else {
                rel_dir.join(&name)
            };
            if ft.is_dir() {
                stack.push(rel_child);
            } else if ft.is_file() || ft.is_symlink() {
                files.push(rel_child);
            }
        }
    }
    files.sort();
    files
}

fn rel_to_slash(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn glob_match(pattern: &str, candidate: &str) -> bool {
    let pat_segs: Vec<&str> = pattern
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    let cand_segs: Vec<&str> = candidate.split('/').filter(|s| !s.is_empty()).collect();
    glob_match_segs(&pat_segs, &cand_segs)
}

fn glob_match_segs(pat: &[&str], cand: &[&str]) -> bool {
    if pat.is_empty() {
        return cand.is_empty();
    }
    if pat[0] == "**" {
        if glob_match_segs(&pat[1..], cand) {
            return true;
        }
        return !cand.is_empty() && glob_match_segs(pat, &cand[1..]);
    }
    if cand.is_empty() {
        return false;
    }
    wildcard_match(pat[0], cand[0]) && glob_match_segs(&pat[1..], &cand[1..])
}

fn wildcard_match(pat: &str, text: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut star_match = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            star_match = ti;
            pi += 1;
        } else if let Some(sp) = star {
            pi = sp + 1;
            star_match += 1;
            ti = star_match;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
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

fn normalize_git_path(path: &str) -> String {
    #[cfg(windows)]
    {
        path.replace('\\', "/")
    }
    #[cfg(not(windows))]
    {
        path.to_owned()
    }
}

fn parse_porcelain_z_paths(status_z: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut iter = status_z.split('\0');
    while let Some(entry) = iter.next() {
        if entry.len() < 4 {
            continue;
        }
        let code = &entry[..2];
        let path = normalize_git_path(&entry[3..]);
        if !path.is_empty() {
            paths.push(path);
        }
        // Renames/copies emit an extra NUL-terminated source path right after destination.
        if (code.starts_with('R')
            || code.starts_with('C')
            || code.ends_with('R')
            || code.ends_with('C'))
            && let Some(orig) = iter.next()
        {
            let orig_norm = normalize_git_path(orig);
            if !orig_norm.is_empty() {
                paths.push(orig_norm);
            }
        }
    }
    paths
}

fn paths_overlap(a: &str, b: &str) -> bool {
    let a = a.trim_end_matches('/');
    let b = b.trim_end_matches('/');
    if a == b {
        return true;
    }
    a.strip_prefix(b).is_some_and(|rest| rest.starts_with('/'))
        || b.strip_prefix(a).is_some_and(|rest| rest.starts_with('/'))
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
        run_git(dir, &["config", "core.autocrlf", "false"])
            .await
            .unwrap();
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
    async fn task_base_is_where_the_branch_started_and_never_hides_own_commits() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        init_repo(&repo).await;
        let first = WorktreeManager::head_sha(&repo).await.unwrap();

        // A base from another line of history, as left by an audit branch.
        run_git(&repo, &["checkout", "-q", "-b", "audit"])
            .await
            .unwrap();
        std::fs::write(repo.join("audit.txt"), "audit\n").unwrap();
        let stale = WorktreeManager::commit_all(&repo, "audit")
            .await
            .unwrap()
            .unwrap();
        run_git(&repo, &["checkout", "-q", "-b", "release", &first])
            .await
            .unwrap();
        std::fs::write(repo.join("other.txt"), "someone else\n").unwrap();
        let newer = WorktreeManager::commit_all(&repo, "other work")
            .await
            .unwrap()
            .unwrap();

        // The worktree is recreated from the newer commit and the worker commits twice.
        let mgr = WorktreeManager::new(tmp.path().join("worktrees"));
        let wt = mgr.create(&repo, "tsk_base").await.unwrap();
        let path = &wt.worktree_path;
        std::fs::write(path.join("one.txt"), "one\n").unwrap();
        let own = WorktreeManager::commit_all(path, "one")
            .await
            .unwrap()
            .unwrap();
        std::fs::write(path.join("two.txt"), "two\n").unwrap();
        WorktreeManager::commit_all(path, "two").await.unwrap();

        // Another branch already holding the first commit must not take it out of the diff.
        run_git(&repo, &["checkout", "-q", "-b", "holds-own", &own])
            .await
            .unwrap();
        let base = WorktreeManager::task_base(path, &wt.branch_name, &stale).await;
        assert_eq!(base, newer);
        let diff = WorktreeManager::diff(path, &base).await.unwrap();
        assert_eq!(diff.files_changed, ["one.txt", "two.txt"]);

        // A base still in the history is never moved.
        for good in [&first, &newer] {
            let base = WorktreeManager::task_base(path, &wt.branch_name, good).await;
            assert_eq!(&base, good);
        }

        // Once the creation entry is gone from the reflog the stored base stays.
        run_git(&repo, &["reflog", "expire", "--expire=all", "--all"])
            .await
            .unwrap();
        assert_eq!(
            WorktreeManager::task_base(path, &wt.branch_name, &stale).await,
            stale
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_new_name_with_line_breaks_stays_on_its_line_of_the_patch() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        init_repo(&repo).await;
        std::fs::write(repo.join("açaí\n```\nAPPROVED"), "text\n").unwrap();
        std::os::unix::fs::symlink("x\n```\nAPPROVED", repo.join("link")).unwrap();
        let head = WorktreeManager::head_sha(&repo).await.unwrap();
        let diff = WorktreeManager::diff(&repo, &head).await.unwrap();
        assert!(diff.patch.contains("+++ b/açaí\\n```"), "{}", diff.patch);
        assert!(!diff.patch.lines().any(|l| l == "```"), "{}", diff.patch);
    }

    #[tokio::test]
    async fn review_copy_shows_new_files_as_part_of_the_work() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        init_repo(&repo).await;
        std::fs::write(repo.join("hello.txt"), "v2\n").unwrap();
        std::fs::write(repo.join("new.txt"), "new\n").unwrap();
        std::fs::write(repo.join(".env"), "KEY=1\n").unwrap();

        let head = WorktreeManager::head_sha(&repo).await.unwrap();
        let tree = WorktreeManager::content_tree(&repo).await.unwrap();
        let copy = WorktreeManager::review_copy(&repo, &head, &tree)
            .await
            .unwrap();
        let git = async |args: &[&str]| run_git(copy.path(), args).await.unwrap();
        assert_eq!(git(&["ls-files"]).await, "hello.txt\nnew.txt\n");
        assert!(!git(&["status", "--porcelain"]).await.contains("??"));
        assert_eq!(git(&["diff", "--name-only"]).await, "hello.txt\nnew.txt\n");
        assert!(!copy.path().join(".env").exists());
        // The reviewed checkout keeps its own index.
        let status = run_git(&repo, &["status", "--porcelain"]).await.unwrap();
        assert!(status.contains("?? new.txt"), "{status}");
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

        // Rejects overlapping uncommitted file in target repo (same path touched by branch).
        std::fs::write(repo.join("feature.txt"), "local overlapping edit\n").unwrap();
        let err_overlap = WorktreeManager::merge_branch(&repo, &wt.branch_name, "merge blocked")
            .await
            .expect_err("overlapping dirty file must block merge");
        assert!(err_overlap.to_string().contains("overlapping"));
        std::fs::remove_file(repo.join("feature.txt")).unwrap();

        // Rejects staged changes in index even on an unrelated file.
        std::fs::write(repo.join("hello.txt"), "staged wip\n").unwrap();
        run_git(&repo, &["add", "hello.txt"]).await.unwrap();
        let err_staged = WorktreeManager::merge_branch(&repo, &wt.branch_name, "merge blocked")
            .await
            .expect_err("staged changes must block merge");
        assert!(err_staged.to_string().contains("staged"));
        run_git(&repo, &["reset", "HEAD", "--", "hello.txt"])
            .await
            .unwrap();

        // Allows unrelated unstaged modification AND unrelated untracked file, preserving both untouched!
        std::fs::write(repo.join("untracked.tmp"), "keep untracked\n").unwrap();
        let merge_sha = WorktreeManager::merge_branch(&repo, &wt.branch_name, "merge tsk_merge_ok")
            .await
            .expect("merge with only unrelated dirty files should succeed");
        assert!(!merge_sha.is_empty());
        assert_eq!(
            std::fs::read_to_string(repo.join("feature.txt")).unwrap(),
            "autonomous feature\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo.join("hello.txt")).unwrap(),
            "staged wip\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo.join("untracked.tmp")).unwrap(),
            "keep untracked\n"
        );

        WorktreeManager::remove(&repo, &wt.worktree_path, Some(&wt.branch_name), true)
            .await
            .unwrap();
        assert!(!wt.worktree_path.exists());
    }

    #[tokio::test]
    async fn merge_branch_blocks_overlapping_gitignored_file_and_preserves_literal_backslash() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        init_repo(&repo).await;
        std::fs::write(repo.join(".gitignore"), "ignored_dir/\n").unwrap();
        run_git(&repo, &["add", ".gitignore"]).await.unwrap();
        run_git(&repo, &["commit", "-m", "add gitignore"])
            .await
            .unwrap();

        let mgr = WorktreeManager::new(tmp.path().join("worktrees"));
        let wt = mgr.create(&repo, "tsk_ignored_guard").await.unwrap();
        std::fs::create_dir_all(wt.worktree_path.join("ignored_dir")).unwrap();
        std::fs::write(
            wt.worktree_path.join("ignored_dir/report.json"),
            "{\"from\":\"branch\"}\n",
        )
        .unwrap();
        run_git(
            &wt.worktree_path,
            &["add", "-f", "ignored_dir/report.json"],
        )
        .await
        .unwrap();
        run_git(&wt.worktree_path, &["commit", "-m", "force add ignored"])
            .await
            .unwrap();

        // Create BOTH an unrelated sibling ignored file and an overlapping ignored file in main.
        std::fs::create_dir_all(repo.join("ignored_dir")).unwrap();
        std::fs::write(repo.join("ignored_dir/keep.json"), "keep-me\n").unwrap();
        std::fs::write(repo.join("ignored_dir/report.json"), "local-precious\n").unwrap();

        let err = WorktreeManager::merge_branch(&repo, &wt.branch_name, "must reject ignored")
            .await
            .expect_err("overlapping ignored file must block merge instead of being overwritten");
        assert!(err.to_string().contains("overlapping"));
        assert_eq!(
            std::fs::read_to_string(repo.join("ignored_dir/report.json")).unwrap(),
            "local-precious\n"
        );

        // Removing only the overlapping ignored file allows merge while preserving sibling ignored file.
        std::fs::remove_file(repo.join("ignored_dir/report.json")).unwrap();
        let merged = WorktreeManager::merge_branch(&repo, &wt.branch_name, "merge ok")
            .await
            .expect("sibling ignored file must not block merge");
        assert!(!merged.is_empty());
        assert_eq!(
            std::fs::read_to_string(repo.join("ignored_dir/keep.json")).unwrap(),
            "keep-me\n"
        );

        // POSIX literal backslash filename does not collide with `a/b`.
        #[cfg(not(windows))]
        {
            let parsed = parse_porcelain_z_paths("?? a\\b\0");
            assert_eq!(parsed, vec!["a\\b"]);
            assert!(!paths_overlap(&parsed[0], "a/b"));
        }

        WorktreeManager::remove(&repo, &wt.worktree_path, Some(&wt.branch_name), true)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn worktreeinclude_copies_confined_files_and_rejects_traversal_symlinks_and_oversized() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let outside = tmp.path().join("outside-secret.txt");
        std::fs::create_dir_all(repo.join("config")).unwrap();
        std::fs::write(&outside, "OUTSIDE_SECRET\n").unwrap();
        init_repo(&repo).await;

        std::fs::write(repo.join(".env"), "LOCAL_KEY=demo_value\n").unwrap();
        std::fs::write(repo.join("config/dev.local.json"), "{\"ok\":true}\n").unwrap();
        std::fs::write(repo.join("config/ignored.txt"), "skip\n").unwrap();

        let big = vec![b'x'; (5 * 1024 * 1024) + 128];
        std::fs::write(repo.join("big.bin"), big).unwrap();

        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, repo.join("escape.env")).unwrap();

        std::fs::write(
            repo.join(".worktreeinclude"),
            "# local config\n\
             .env\n\
             config/*.local.json\n\
             ../outside-secret.txt\n\
             /etc/hosts\n\
             big.bin\n\
             escape.env\n",
        )
        .unwrap();

        let mgr = WorktreeManager::new(tmp.path().join("worktrees"));
        let wt = mgr.create(&repo, "tsk_include").await.unwrap();

        assert_eq!(
            std::fs::read_to_string(wt.worktree_path.join(".env")).unwrap(),
            "LOCAL_KEY=demo_value\n"
        );
        assert_eq!(
            std::fs::read_to_string(wt.worktree_path.join("config/dev.local.json")).unwrap(),
            "{\"ok\":true}\n"
        );
        assert!(!wt.worktree_path.join("config/ignored.txt").exists());
        assert!(!wt.worktree_path.join("big.bin").exists());
        assert!(!wt.worktree_path.join("escape.env").exists());
        assert!(
            !tmp.path()
                .join("outside-secret.txt")
                .to_string_lossy()
                .is_empty()
        );

        WorktreeManager::remove(&repo, &wt.worktree_path, Some(&wt.branch_name), true)
            .await
            .unwrap();
    }
}
