//! Review rounds build on each other: the next reviewer settles the open
//! findings, the worker goes on in its own conversation, and a reviewer that
//! dies halfway is replaced.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use nexus_harness::{WorktreeManager, register_cli_drivers};
use nexus_ledger::{Ledger, NewTask};
use nexus_orchestrator::{CodeTaskOutcome, DagOrchestrator, PipelineStage, TaskCheckpoint};
use nexus_protocol::{Config, DlpConfig, ProjectSpec, Sensitivity, TaskStatus};
use nexus_router::Router;
use nexus_security::{DlpRedactor, MemoryStore};

const TASK: &str = "tsk_rounds";
const OBJECTIVE: &str = "Write the welcome banner. Owned paths (confine edits to these paths): game";
const FINDING: &str = "docs/limits.md still says 3,50 s and the code uses 4,20 s.";
const LIMIT: &str = "You have hit your usage limit. Resets in 3h5m.";
const REPLY: &str = "docs/plan.md is outside my owned paths, so I left it.";

/// Run `n` writes `game-n.txt`; what it says before its last tool is not its answer.
const CODER: &str = r#"input=$(cat)
if [ -e "$DIR/$NAME-limited" ]; then
  [ -s "$DIR/$NAME-limited" ] && cp "$DIR/$NAME-limited" half-done.txt
  echo "You have hit your usage limit. Resets in 3h5m." >&2; exit 1
fi
echo run >> "$DIR/coder-runs"
n=$(wc -l < "$DIR/coder-runs" | tr -d ' ')
printf '%s\n' "$input" > "$DIR/coder-prompt-$n"
printf '%s\n' "$*" > "$DIR/coder-args-$n"
if [ -e "$DIR/resume-fails" ] && printf '%s' "$*" | grep -q -- --resume; then
  echo "Prompt is too long" >&2; exit 1
fi
id=$(printf '%s' "$*" | sed -n 's/.*--session-id \([^ ]*\).*/\1/p')
[ -n "$id" ] && mkdir -p "$CLAUDE_CONFIG_DIR/projects/wt" && : > "$CLAUDE_CONFIG_DIR/projects/wt/$id.jsonl"
say() { printf '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"%s"}}}\n' "$1"; }
say "Looking around first."
printf '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{}}]}}\n'
rm -rf nested
[ -e "$DIR/$NAME-only-looks" ] || echo "content of run $n" > "game-$n.txt"
if [ -e "$DIR/writes-env" ] && [ "$n" = 1 ]; then
  for i in 1 2 3 4; do yes "filler of run 1" | head -c 17000 > "big-$i.txt"; done
  mkdir -p zone && cp "$DIR/writes-env" zone/.env.é
  echo '.env* binary' > .gitattributes
fi
rm -f broken
[ -e "$DIR/breaks-$n" ] && echo broken > broken
say "$(cat "$DIR/reply")"
printf '{"type":"result","subtype":"success","is_error":false,"usage":{"input_tokens":5,"output_tokens":3}}\n'"#;

/// Answers with `verdict-n` (default: approval) for its run `n`, or dies halfway.
const REVIEWER: &str = r#"input=$(cat)
echo run >> "$DIR/$NAME-runs"
n=$(wc -l < "$DIR/$NAME-runs" | tr -d ' ')
printf '%s\n' "$input" > "$DIR/$NAME-prompt-$n"
say() { printf '{"type":"item.completed","item":{"type":"agent_message","text":"%s"}}\n' "$1"; }
ls > "$DIR/$NAME-files-$n"
[ -e "$DIR/lose-conversation" ] && rm -rf "$DIR/profile/projects"
[ -e "$DIR/last-used" ] && touch -t "$(cat "$DIR/last-used")" "$DIR"/profile/projects/wt/*
if [ -e "$DIR/$NAME-dies" ]; then
  say "Reading the files."
  echo leftover > leftover.txt
  cat "$DIR/$NAME-dies" >&2
  exit 1
fi
if [ -e "$DIR/verdict-$n" ]; then say "$(cat "$DIR/verdict-$n")"; else say "APPROVED"; fi
printf '{"type":"turn.completed","usage":{"input_tokens":7,"output_tokens":3}}\n'"#;

struct Rig {
    tmp: tempfile::TempDir,
    ledger: Ledger,
    orch: DagOrchestrator,
    project: ProjectSpec,
}

fn script(dir: &Path, name: &str, body: &str) -> String {
    let path = dir.join(name);
    let text = format!(
        "#!/bin/sh\nDIR='{}'\nNAME='{name}'\n{body}\n",
        dir.display()
    );
    std::fs::write(&path, text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.display().to_string()
}

async fn rig() -> Rig {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let repo = dir.join("repo");
    std::fs::create_dir(&repo).unwrap();
    std::fs::write(repo.join("base.txt"), "base\n").unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.email", "test@nexus.local"],
        &["config", "user.name", "Nexus Test"],
        &["add", "-A"],
        &["commit", "-q", "-m", "initial"],
    ] {
        let git = Command::new("git").arg("-C").arg(&repo).args(args).status();
        assert!(git.unwrap().success());
    }
    std::fs::write(dir.join("reply"), REPLY).unwrap();
    let coder = script(dir, "coder", CODER);
    let helper = script(dir, "helper", CODER);
    let spare = script(dir, "spare", CODER);
    let first = script(dir, "first", REVIEWER);
    let second = script(dir, "second", REVIEWER);
    let cfg = dir.join("config");
    std::fs::create_dir(&cfg).unwrap();
    let slot = |id: &str, driver: &str, family: &str, binary: &str| {
        format!(
            "[slots.{id}]\nkind=\"cli_sub\"\ndriver=\"{driver}\"\nmodel_family=\"{family}\"\nmodel=\"default\"\nbinary=\"{binary}\"\nprofile_dir=\"{}\"\n",
            dir.join("profile").display()
        )
    };
    std::fs::write(
        cfg.join("accounts.toml"),
        slot("author", "claude-code", "claude", &coder)
            + &slot("helper", "claude-code", "openai", &helper)
            + &slot("spare", "claude-code", "openai", &spare)
            + &slot("first", "codex-cli", "openai", &first)
            + &slot("second", "codex-cli", "grok", &second),
    )
    .unwrap();
    std::fs::write(
        cfg.join("routing.toml"),
        "[global]\nmax_delegation_depth=2\nmax_review_rounds=3\ndefault_task_budget_usd=0.0\n\
         [roles.coder]\nstrategy=\"subscription_first\"\nchain=[\"author\",\"helper\",\"spare\"]\n\
         [roles.reviewer]\nstrategy=\"different_family_than_author\"\nchain=[\"first\",\"second\"]\n",
    )
    .unwrap();
    let ledger = Ledger::open(dir.join("ledger.db")).await.unwrap();
    let mut router = Router::new(
        Config::load(&cfg).unwrap(),
        ledger.clone(),
        Arc::new(MemoryStore::default()),
    )
    .await
    .unwrap();
    register_cli_drivers(&mut router);
    let orch = DagOrchestrator::new(
        ledger.clone(),
        Arc::new(router),
        WorktreeManager::new(dir.join("worktrees")),
        DlpRedactor::new(DlpConfig::default()),
    );
    ledger
        .insert_task(&NewTask {
            task_id: TASK,
            root_task_id: TASK,
            parent_task_id: None,
            role: "coder",
            objective: OBJECTIVE,
            status: TaskStatus::Queued,
            sensitivity: Sensitivity::Standard,
        })
        .await
        .unwrap();
    let project = ProjectSpec {
        repo_path: repo.display().to_string(),
        test_cmd: Some("! test -e broken".into()),
        lint_cmd: None,
        role_overrides: BTreeMap::new(),
    };
    Rig {
        tmp,
        ledger,
        orch,
        project,
    }
}

impl Rig {
    fn set(&self, file: &str, text: &str) {
        std::fs::write(self.tmp.path().join(file), text).unwrap();
    }

    fn rejects(&self, round: u32) {
        let text = format!("CHANGES_REQUESTED\\n{FINDING}");
        self.set(&format!("verdict-{round}"), &text);
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.tmp.path().join(file)).unwrap_or_default()
    }

    /// Takes a program off the machine, or puts it back.
    fn installed(&self, who: &str, yes: bool) {
        let (here, away) = (self.tmp.path().join(who), self.tmp.path().join("away"));
        let (from, to) = if yes { (away, here) } else { (here, away) };
        std::fs::rename(from, to).unwrap();
    }

    fn runs(&self, who: &str) -> usize {
        self.read(&format!("{who}-runs")).lines().count()
    }

    async fn run(&self) -> CodeTaskOutcome {
        self.orch
            .run_code_task(TASK, &self.project, true)
            .await
            .unwrap()
    }

    async fn checkpoint(&self) -> TaskCheckpoint {
        let task = self.ledger.get_task(TASK).await.unwrap().unwrap();
        serde_json::from_str(task.checkpoint_json.as_deref().unwrap()).unwrap()
    }

    /// What a person's Retry does to the saved state.
    async fn retry(&self, mut cp: TaskCheckpoint) -> CodeTaskOutcome {
        cp.round = 0;
        let saved = serde_json::to_string(&cp).unwrap();
        self.ledger
            .save_task_checkpoint(TASK, TaskStatus::Queued, 0, &saved, None)
            .await
            .unwrap();
        self.run().await
    }

    /// Keeps a prompt for whoever judges its wording.
    fn keep(&self, file: &str, name: &str) {
        if let Some(dir) = std::env::var_os("NEXUS_TEST_EVIDENCE") {
            std::fs::write(Path::new(&dir).join(name), self.read(file)).unwrap();
        }
    }
}

fn approved(outcome: &CodeTaskOutcome) -> bool {
    matches!(outcome, CodeTaskOutcome::WaitingApproval { .. })
}

#[tokio::test]
async fn the_next_reviewer_settles_the_findings_instead_of_starting_over() {
    let r = rig().await;
    r.rejects(1);
    let outcome = r.run().await;
    assert!(approved(&outcome), "{outcome:?}");

    let first = r.read("first-prompt-1");
    assert!(first.contains("every blocking finding"), "{first}");
    assert!(first.contains("content of run 1"), "{first}");

    let second = r.read("first-prompt-2");
    assert!(second.contains(FINDING), "{second}");
    assert!(second.contains(REPLY), "{second}");
    assert!(!second.contains("Looking around first"), "{second}");
    assert!(second.contains("content of run 2"), "{second}");
    assert!(
        !second.contains("content of run 1"),
        "the part already reviewed is sent again: {second}"
    );
    r.keep("first-prompt-1", "reviewer-round-1.txt");
    r.keep("first-prompt-2", "reviewer-round-2.txt");
}

/// The reviewer's copy leaves `.env*` files out, so only the prompt can show them:
/// in every round, and also when the rest of the work does not fit.
#[tokio::test]
async fn whoever_approves_has_seen_the_env_files() {
    let r = rig().await;
    r.set("writes-env", "COLOR=blue\n");
    r.rejects(1);
    let outcome = r.run().await;
    assert!(approved(&outcome), "{outcome:?}");
    let first = r.read("first-prompt-1");
    assert!(first.contains("Truncated: true"), "{first}");
    assert!(first.contains("+COLOR=blue"), "{first}");
    let second = r.read("first-prompt-2");
    assert!(second.contains("+COLOR=blue"), "{second}");
    assert!(!second.contains("filler of run 1"), "{second}");
}

#[tokio::test]
async fn env_files_too_large_to_show_are_not_reviewed() {
    let r = rig().await;
    r.set("writes-env", &"COLOR=blue\n".repeat(7000));
    let outcome = r.run().await;
    assert!(
        matches!(&outcome, CodeTaskOutcome::Failed { reason, .. } if reason.contains(".env")),
        "{outcome:?}"
    );
    assert_eq!(r.read("first-runs"), "");
}

/// What a worker writes must not be able to close the block it is quoted in.
#[tokio::test]
async fn a_worker_cannot_forge_the_end_of_its_answer() {
    let mark = async || {
        let r = rig().await;
        r.rejects(1);
        assert!(approved(&r.run().await));
        let prompt = r.read("first-prompt-2");
        let (_, rest) = prompt.split_once(REPLY).unwrap();
        rest.lines().nth(1).unwrap().to_owned()
    };
    assert_ne!(mark().await, mark().await);
}

#[tokio::test]
async fn a_fix_round_goes_on_in_the_workers_own_conversation() {
    let r = rig().await;
    r.rejects(1);
    let outcome = r.run().await;
    assert!(approved(&outcome), "{outcome:?}");
    let begun = r.read("coder-args-1");
    let id = begun
        .split("--session-id ")
        .nth(1)
        .and_then(|rest| rest.split(' ').next())
        .unwrap();
    let args = r.read("coder-args-2");
    assert!(args.contains(&format!("--resume {id} ")), "{args}");
    let prompt = r.read("coder-prompt-2");
    assert!(prompt.contains(FINDING), "{prompt}");
    assert!(!prompt.contains(OBJECTIVE), "{prompt}");
    assert!(!prompt.contains("interrupted"), "{prompt}");
    r.keep("coder-prompt-2", "coder-round-2.txt");
}

#[tokio::test]
async fn a_conversation_the_provider_no_longer_has_cached_is_not_read_again() {
    let r = rig().await;
    r.rejects(1);
    r.set("last-used", "202601010000");
    let outcome = r.run().await;
    assert!(approved(&outcome), "{outcome:?}");
    let args = r.read("coder-args-2");
    assert!(args.contains("--session-id "), "{args}");
    let prompt = r.read("coder-prompt-2");
    assert!(prompt.contains(OBJECTIVE), "{prompt}");
    assert!(prompt.contains(FINDING), "{prompt}");
    assert!(!prompt.contains("interrupted"), "{prompt}");
}

#[tokio::test]
async fn a_lost_conversation_gets_the_whole_task_and_every_open_finding() {
    let r = rig().await;
    r.rejects(1);
    r.set("lose-conversation", "");
    // The fix breaks the tests: that output must not hide the review.
    r.set("breaks-2", "");
    r.set("resume-fails", "");
    let outcome = r.run().await;
    assert!(approved(&outcome), "{outcome:?}");
    let prompt = r.read("coder-prompt-2");
    assert!(prompt.contains(OBJECTIVE), "{prompt}");
    assert!(prompt.contains(FINDING), "{prompt}");
    // Run 3 could not continue run 2, run 4 took over from the start.
    assert_eq!(r.runs("coder"), 4);
    let prompt = r.read("coder-prompt-4");
    assert!(prompt.contains(OBJECTIVE), "{prompt}");
    assert!(prompt.contains("Verification command"), "{prompt}");
    assert!(prompt.contains(FINDING), "{prompt}");
    assert!(!prompt.contains("interrupted"), "{prompt}");
}

#[tokio::test]
async fn a_reviewer_that_dies_halfway_is_replaced_by_the_next_one() {
    let r = rig().await;
    r.set("first-dies", LIMIT);
    let outcome = r.run().await;
    assert!(approved(&outcome), "{outcome:?}");
    assert_eq!((r.runs("first"), r.runs("second")), (1, 1));
    assert_eq!(r.runs("coder"), 1);
    let files = r.read("second-files-1");
    assert!(files.contains("game-1.txt"), "{files}");
    assert!(!files.contains("leftover"), "copy used twice: {files}");
}

#[tokio::test]
async fn the_review_waits_when_every_reviewer_died_halfway() {
    let r = rig().await;
    r.set("first-dies", LIMIT);
    r.set("second-dies", LIMIT);
    match r.run().await {
        CodeTaskOutcome::SuspendedQuota {
            stage,
            resume_at,
            attempts,
            ..
        } => {
            assert_eq!(stage, PipelineStage::Reviewing);
            assert!(resume_at.is_some());
            assert_eq!(attempts.len(), 2, "{attempts:?}");
        }
        other => panic!("expected to wait for a reviewer, got {other:?}"),
    }
}

#[tokio::test]
async fn a_retry_continues_the_review_where_it_stopped() {
    let r = rig().await;
    (1..=3).for_each(|round| r.rejects(round));
    match r.run().await {
        CodeTaskOutcome::Failed { reason, .. } => {
            assert!(reason.contains("3,50 s"), "{reason}");
            assert!(!reason.contains("CHANGES_REQUESTED"), "{reason}");
        }
        other => panic!("expected a failure, got {other:?}"),
    }
    let outcome = r.retry(r.checkpoint().await).await;
    assert!(approved(&outcome), "{outcome:?}");
    assert!(r.read("coder-args-4").contains("--resume "));
    let prompt = r.read("first-prompt-4");
    assert!(prompt.contains(FINDING), "{prompt}");
    assert!(!prompt.contains("content of run 3"), "{prompt}");
}

#[tokio::test]
async fn the_reviewer_that_knows_the_work_is_asked_first() {
    let r = rig().await;
    (1..=3).for_each(|round| r.rejects(round));
    r.run().await;
    let mut cp = r.checkpoint().await;
    cp.reviewer_slot = Some("second".into());
    r.set("verdict-1", "APPROVED");
    let outcome = r.retry(cp).await;
    assert!(approved(&outcome), "{outcome:?}");
    assert_eq!((r.runs("first"), r.runs("second")), (3, 1));
}

#[tokio::test]
async fn whoever_worked_on_it_before_may_not_review_it() {
    let r = rig().await;
    (1..=3).for_each(|round| r.rejects(round));
    // `helper` is of the same family as the reviewer `first`.
    r.installed("coder", false);
    r.run().await;
    assert_eq!((r.runs("first"), r.runs("second")), (0, 3));
    r.installed("coder", true);
    std::fs::remove_file(r.tmp.path().join("helper")).unwrap();
    let outcome = r.retry(r.checkpoint().await).await;
    assert!(approved(&outcome), "{outcome:?}");
    assert_eq!(
        r.checkpoint().await.author_family.as_deref(),
        Some("claude")
    );
    assert_eq!((r.runs("first"), r.runs("second")), (0, 4));
}

/// A file written while the commit is being made, here by a hook of the repository.
#[tokio::test]
async fn a_change_during_the_commit_is_reviewed_before_the_merge() {
    let r = rig().await;
    let hooks = Path::new(&r.project.repo_path).join(".git/test-hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let git = Command::new("git")
        .args(["-C", &r.project.repo_path, "config", "core.hooksPath"])
        .arg(&hooks)
        .status();
    assert!(git.unwrap().success());
    let hook = hooks.join("pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho late > late.txt && git add late.txt\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let outcome = r.run().await;
    assert!(approved(&outcome), "{outcome:?}");
    assert_eq!(r.runs("first"), 2);
    assert!(r.read("first-prompt-2").contains("late.txt"));
}

/// What goes to the merge is what was approved, not what the folder holds later.
#[tokio::test]
async fn a_change_after_the_approval_is_reviewed_before_it_is_committed() {
    let r = rig().await;
    assert!(approved(&r.run().await));
    let reviews = r.runs("first");
    // The daemon died between the verdict and the commit.
    let mut cp = r.checkpoint().await;
    cp.stage = PipelineStage::Finalizing;
    assert!(approved(&r.retry(cp.clone()).await));
    assert_eq!(r.runs("first"), reviews, "nothing changed meanwhile");
    let late = Path::new(cp.worktree_path.as_deref().unwrap()).join("late.txt");
    std::fs::write(late, "late\n").unwrap();
    assert!(approved(&r.retry(cp.clone()).await));
    assert_eq!(r.runs("first"), reviews + 1);
    // Saved by a version that did not note what was approved: nobody can tell.
    let old = TaskCheckpoint {
        approved_tree: None,
        ..cp.clone()
    };
    assert!(approved(&r.retry(old).await));
    assert_eq!(r.runs("first"), reviews + 2);
    // Something keeps writing: it stops and says so instead of reviewing forever.
    cp.approved_tree = Some("another tree".into());
    cp.round = 2;
    let saved = serde_json::to_string(&cp).unwrap();
    r.ledger
        .save_task_checkpoint(TASK, TaskStatus::Queued, 2, &saved, None)
        .await
        .unwrap();
    match r.run().await {
        CodeTaskOutcome::Failed { reason, .. } => assert!(reason.contains("Retry"), "{reason}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(r.runs("first"), reviews + 2);
    // What changed was never tested: a retry starts there, not at the review.
    assert_eq!(r.checkpoint().await.stage, PipelineStage::Verifying);
    let prompt = r.read(&format!("first-prompt-{}", reviews + 1));
    assert!(prompt.contains("late.txt"), "{prompt}");
}

#[tokio::test]
async fn whoever_only_looked_at_it_may_still_review_it() {
    let r = rig().await;
    (1..=3).for_each(|round| r.rejects(round));
    r.run().await;
    r.installed("coder", false);
    r.set("helper-only-looks", "");
    let outcome = r.retry(r.checkpoint().await).await;
    assert!(approved(&outcome), "{outcome:?}");
    assert_eq!(
        r.checkpoint().await.author_family.as_deref(),
        Some("claude")
    );
    assert_eq!((r.runs("first"), r.runs("second")), (4, 0));
}

#[tokio::test]
async fn half_done_work_stays_with_the_family_that_did_it() {
    let r = rig().await;
    (1..=3).for_each(|round| r.rejects(round));
    r.run().await;
    r.installed("coder", false);
    // `helper` edits before its limit; `spare`, of the same family, does nothing.
    r.set("helper-limited", "half of the fix");
    r.set("spare-limited", "");
    let outcome = r.retry(r.checkpoint().await).await;
    assert!(
        matches!(outcome, CodeTaskOutcome::SuspendedQuota { .. }),
        "{outcome:?}"
    );
    let cp = r.checkpoint().await;
    let own = cp.coder_session.unwrap();
    assert_eq!((own.slot_id.as_str(), own.finished), ("helper", false));
    assert_eq!(cp.author_family.as_deref(), Some("openai"));
    assert_eq!(cp.earlier_authors, ["claude"]);
}

#[tokio::test]
async fn a_worker_may_clean_up_a_repository_git_cannot_add() {
    let r = rig().await;
    (1..=3).for_each(|round| r.rejects(round));
    r.run().await;
    let cp = r.checkpoint().await;
    let nested = Path::new(cp.worktree_path.as_deref().unwrap()).join("nested");
    let git = Command::new("git")
        .args(["init", "-q"])
        .arg(nested)
        .status();
    assert!(git.unwrap().success());
    let outcome = r.retry(cp).await;
    assert!(approved(&outcome), "{outcome:?}");
}

#[tokio::test]
async fn a_worker_that_could_not_start_its_fix_keeps_its_conversation() {
    let r = rig().await;
    (1..=3).for_each(|round| r.rejects(round));
    r.run().await;
    let before = r.checkpoint().await.coder_session.unwrap();
    assert!(before.finished && before.conversation.is_some());
    r.set("coder-limited", "");
    r.set("helper-limited", "");
    r.set("spare-limited", "");
    let outcome = r.retry(r.checkpoint().await).await;
    assert!(
        matches!(outcome, CodeTaskOutcome::SuspendedQuota { .. }),
        "{outcome:?}"
    );
    assert_eq!(r.checkpoint().await.coder_session, Some(before));
}

#[tokio::test]
async fn a_missing_reviewer_is_waited_for_after_another_one_died() {
    let r = rig().await;
    // A program in the middle of an update is back long before a login is.
    r.set("first-dies", "401 Unauthorized");
    std::fs::remove_file(r.tmp.path().join("second")).unwrap();
    match r.run().await {
        CodeTaskOutcome::SuspendedQuota {
            resume_at,
            attempts,
            ..
        } => {
            assert_eq!(attempts.len(), 2, "{attempts:?}");
            assert!(
                resume_at < attempts[0].retry_at,
                "{resume_at:?} {attempts:?}"
            );
        }
        other => panic!("expected to wait for the missing reviewer, got {other:?}"),
    }
}

#[test]
fn a_checkpoint_saved_by_an_older_build_still_loads() {
    let raw = r#"{"stage":"reviewing","round":1,"repo_path":"/r","base_sha":"abc","worktree_path":null,
        "branch_name":null,"author_slot":null,"author_family":null,"last_feedback":null,
        "coder_session":{"slot_id":"s","family":"claude","conversation":"c"}}"#;
    let cp: TaskCheckpoint = serde_json::from_str(raw).unwrap();
    assert!(cp.last_review.is_none());
    assert!(!cp.coder_session.unwrap().finished);
}
