//! Recovery of swarm nodes: a missing reviewer, a model switch, a quota
//! wake-up, a long worker and a recovered dependency must not lose finished
//! work or leave the swarm stuck.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use nexus_harness::{WorktreeManager, register_cli_drivers};
use nexus_ledger::{Ledger, SwarmNodeRecord};
use nexus_orchestrator::{
    CreateSwarmRequest, DagOrchestrator, PlannedNode, SwarmRunner, SwitchModelRequest,
};
use nexus_protocol::{
    CircuitState, Config, DlpConfig, ProjectSpec, SwarmAutonomyMode, SwarmMemberState,
    SwarmNodeStage, SwarmStatus, TaskStatus,
};
use nexus_router::Router;
use nexus_security::{DlpRedactor, MemoryStore};

const CODER: &str = r#"input=$(cat)
echo run >> "$DIR/coder-runs"
runs=$(wc -l < "$DIR/coder-runs")
printf '%s\n' "$input" > "$DIR/coder-prompt"
printf '%s\n' "$*" >> "$DIR/coder-args"
# Like the real CLI: a session that may be resumed is a file in the profile.
id=$(printf '%s' "$*" | sed -n 's/.*--session-id \([^ ]*\).*/\1/p')
[ -n "$id" ] && mkdir -p "$CLAUDE_CONFIG_DIR/projects/wt" && : > "$CLAUDE_CONFIG_DIR/projects/wt/$id.jsonl"
delta() { printf '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"working"}}}\n'; }
case "$(cat "$DIR/coder-mode")" in
  chatty) while true; do delta; sleep 0.05; done ;;
  silent) sleep 30 ;;
  long) i=0; while [ $i -lt 90 ]; do delta; sleep 0.05; i=$((i+1)); done ;;
  render) delta; (end=$(($(date +%s) + 4)); while [ "$(date +%s)" -lt $end ]; do :; done) ;;
  writes) delta; for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14; do echo $i > frame.txt; sleep 0.3; done ;;
  hang-once) delta; echo partial > partial.txt
    [ "$runs" -eq 1 ] && { sleep 60 & echo $! > "$DIR/child-pid"; wait; } ;;
  hang) delta; echo partial > partial.txt; exec sleep 60 ;;
  dies-leaving-child) delta; echo partial > partial.txt
    [ "$runs" -eq 1 ] && { sleep 60 & echo $! > "$DIR/child-pid"; sleep 0.8; kill -9 $$; } ;;
  killed-once) delta; echo partial > partial.txt; [ "$runs" -eq 1 ] && kill -9 $$ ;;
  quota-*) delta; echo partial > partial.txt
    [ "$runs" -eq 1 ] && { echo "You have hit your usage limit. Resets in 3h5m." >&2; exit 1; } ;;
  empty) delta; printf '{"type":"result","subtype":"success","is_error":false,"usage":{"input_tokens":5,"output_tokens":3}}\n'; exit 0 ;;
  dirty-fail) echo partial > work.txt; echo boom >&2; exit 1 ;;
esac
echo done > work.txt
delta
printf '{"type":"result","subtype":"success","is_error":false,"usage":{"input_tokens":5,"output_tokens":3}}\n'"#;

const REVIEWER: &str = r#"cat >/dev/null
echo run >> "$DIR/reviewer-runs"
verdict="APPROVED\\nClean diff."
case "$(cat "$DIR/reviewer-mode")" in
  quota) echo "You have hit your usage limit. Resets in 3h5m." >&2; exit 1 ;;
  slow) sleep 2 ;;
  reject) verdict="CHANGES_REQUESTED\\nThe footer hides the save button." ;;
esac
printf '{"type":"item.completed","item":{"type":"agent_message","text":"%s"}}\n' "$verdict"
printf '{"type":"turn.completed","usage":{"input_tokens":7,"output_tokens":3}}\n'"#;

struct Rig {
    tmp: tempfile::TempDir,
    ledger: Ledger,
    router: Arc<Router>,
    runner: SwarmRunner,
    project: ProjectSpec,
    swarm_id: String,
}

fn write_exec(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    let script = format!("#!/bin/sh\nDIR='{}'\n{body}\n", dir.display());
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn init_repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("base.txt"), "base\n").unwrap();
    for args in [
        &["init", "-b", "main"][..],
        &["config", "user.email", "test@nexus.local"],
        &["config", "user.name", "Nexus Test"],
        &["add", "-A"],
        &["commit", "-m", "initial"],
    ] {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }
}

fn planned(key: &str, deps: &[&str]) -> PlannedNode {
    PlannedNode {
        node_key: key.into(),
        role: "coder".into(),
        fellow: None,
        title: key.into(),
        objective: format!("Write work.txt for {key}"),
        owned_paths: vec!["work.txt".into()],
        depends_on: deps.iter().map(|d| (*d).to_owned()).collect(),
        preferred_source: "claude".into(),
        workspace_mode: None,
        member_kind: None,
    }
}

async fn rig(coder_mode: &str, reviewer_mode: &str, timeout: Duration) -> Rig {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    init_repo(&repo);
    let coder = write_exec(tmp.path(), "fake-claude", CODER);
    let reviewer = write_exec(tmp.path(), "fake-codex", REVIEWER);
    std::fs::write(tmp.path().join("coder-mode"), coder_mode).unwrap();
    std::fs::write(tmp.path().join("reviewer-mode"), reviewer_mode).unwrap();

    let cfg_dir = tmp.path().join("config");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    let second_account = if coder_mode == "quota-two-accounts" {
        format!(
            "[slots.claude-two]\nkind=\"cli_sub\"\ndriver=\"claude-code\"\nmodel_family=\"claude\"\nmodel=\"default\"\nbinary=\"{}\"\nprofile_dir=\"{}\"\n",
            coder.display(),
            tmp.path().join("profile-two").display()
        )
    } else {
        String::new()
    };
    std::fs::write(
        cfg_dir.join("accounts.toml"),
        format!(
            "{second_account}[slots.claude-sub]\nkind=\"cli_sub\"\ndriver=\"claude-code\"\nmodel_family=\"claude\"\nmodel=\"default\"\nbinary=\"{}\"\nprofile_dir=\"{}\"\n\
             [slots.codex-sub]\nkind=\"cli_sub\"\ndriver=\"codex-cli\"\nmodel_family=\"openai\"\nmodel=\"default\"\nbinary=\"{}\"\n",
            coder.display(),
            tmp.path().join("profile").display(),
            reviewer.display()
        ),
    )
    .unwrap();
    std::fs::write(
        cfg_dir.join("routing.toml"),
        "[global]\nmax_delegation_depth=2\nmax_review_rounds=1\ndefault_task_budget_usd=0.0\n\
         [roles.coder]\nstrategy=\"subscription_first\"\nchain=[\"claude-sub\"]\n\
         [roles.reviewer]\nstrategy=\"different_family_than_author\"\nchain=[\"codex-sub\"]\n",
    )
    .unwrap();

    let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
    let mut router = Router::new(
        Config::load(&cfg_dir).unwrap(),
        ledger.clone(),
        Arc::new(MemoryStore::default()),
    )
    .await
    .unwrap();
    register_cli_drivers(&mut router);
    let router = Arc::new(router);
    let runner = SwarmRunner::new(
        DagOrchestrator::new(
            ledger.clone(),
            Arc::clone(&router),
            WorktreeManager::new(tmp.path().join("worktrees")),
            DlpRedactor::new(DlpConfig::default()),
        )
        .with_worker_timeout(timeout),
    );
    let project = ProjectSpec {
        repo_path: repo.to_string_lossy().into_owned(),
        test_cmd: Some(format!("echo run >> '{}/tests-runs'", tmp.path().display())),
        lint_cmd: None,
        role_overrides: BTreeMap::new(),
    };
    let snap = runner
        .create_and_plan(
            "demo",
            &project,
            CreateSwarmRequest {
                goal: "Write work.txt".into(),
                autonomy_mode: SwarmAutonomyMode::Assisted,
                max_concurrency: 2,
                auto_start: false,
                source_hint: None,
                hierarchy_prompt: None,
                regent_role: None,
            },
        )
        .await
        .unwrap();
    let swarm_id = snap.swarm.swarm_id;
    let mut plan = vec![planned("first", &[]), planned("second", &["first"])];
    if coder_mode == "hang" {
        // Listed backwards: the order of a plan must not matter.
        plan.push(planned("third", &["second"]));
        plan.reverse();
    }
    runner
        .approve_plan(&swarm_id, &project, Some(plan))
        .await
        .unwrap();
    Rig {
        tmp,
        ledger,
        router,
        runner,
        project,
        swarm_id,
    }
}

impl Rig {
    async fn node(&self, key: &str) -> SwarmNodeRecord {
        self.ledger
            .get_swarm_node(&self.swarm_id, key)
            .await
            .unwrap()
            .unwrap()
    }

    async fn wait(&self, key: &str, stage: SwarmNodeStage) -> SwarmNodeRecord {
        for _ in 0..300 {
            let n = self.node(key).await;
            if n.stage == stage {
                return n;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{key} never reached {stage:?}: {:?}", self.node(key).await);
    }

    async fn wait_paused(&self, key: &str) -> SwarmNodeRecord {
        for _ in 0..300 {
            let n = self.node(key).await;
            if n.member_state == SwarmMemberState::PausedQuota {
                return n;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{key} never paused: {:?}", self.node(key).await);
    }

    /// As a daemon that died while `first` was coding leaves it.
    async fn lose_worker(&self, task_id: &str, family: &str, conversation: &str) {
        let task = self.ledger.get_task(task_id).await.unwrap().unwrap();
        let mut cp: serde_json::Value =
            serde_json::from_str(task.checkpoint_json.as_deref().unwrap()).unwrap();
        cp["stage"] = "coding".into();
        cp["coder_session"] = serde_json::json!({
            "slot_id": "claude-sub", "family": family, "conversation": conversation
        });
        self.ledger
            .save_task_checkpoint(task_id, TaskStatus::Running, 0, &cp.to_string(), None)
            .await
            .unwrap();
        self.ledger
            .update_swarm_node_stage(&self.swarm_id, "first", SwarmNodeStage::Coding)
            .await
            .unwrap();
    }

    fn set(&self, file: &str, value: &str) {
        std::fs::write(self.tmp.path().join(file), value).unwrap();
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.tmp.path().join(file)).unwrap_or_default()
    }

    fn runs(&self, who: &str) -> usize {
        self.read(&format!("{who}-runs")).lines().count()
    }
}

/// A process that looks like a worker CLI started with `args`.
fn start(args: &str) -> String {
    let script = format!("(exec sh -c 'sleep 60; :' claude {args}) >/dev/null 2>&1 & echo $!");
    let out = Command::new("sh").args(["-c", &script]).output().unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn is_alive(pid: &str) -> bool {
    let out = Command::new("kill").args(["-0", pid]).output().unwrap();
    out.status.success()
}

const NORMAL: Duration = Duration::from_secs(30);

#[tokio::test]
async fn missing_reviewer_is_reported_as_reviewer_with_accounts_and_local_time() {
    let r = rig("ok", "quota", NORMAL).await;
    let node = r.wait_paused("first").await;
    let body = node.summary_md.unwrap();
    assert!(body.contains("waits for a reviewer"), "{body}");
    assert!(body.contains("codex-sub"), "{body}");
    assert!(!body.contains("claude-sub"), "{body}");
    assert!(!body.contains("unix"), "{body}");
    let until = r
        .ledger
        .slot_health("codex-sub")
        .await
        .unwrap()
        .unwrap()
        .cooldown_until
        .unwrap();
    let local = chrono::DateTime::from_timestamp(until, 0)
        .unwrap()
        .with_timezone(&chrono::Local)
        .format("%d/%m %H:%M")
        .to_string();
    assert!(body.contains(&local), "{body} should contain {local}");
}

#[tokio::test]
async fn switching_model_while_waiting_for_review_keeps_the_review_stage() {
    let r = rig("ok", "quota", NORMAL).await;
    r.wait_paused("first").await;
    assert_eq!(r.runs("coder"), 1);
    r.set("reviewer-mode", "approve");
    r.router.reset("codex-sub").await.unwrap();
    r.runner
        .switch_node_model(
            &r.swarm_id,
            "first",
            &r.project,
            SwitchModelRequest {
                preferred_source: "auto".into(),
                model_override: None,
                wake: true,
            },
        )
        .await
        .unwrap();
    r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    assert_eq!(r.runs("coder"), 1, "finished work was coded again");
}

#[tokio::test]
async fn a_retry_of_approved_work_tests_it_again() {
    let r = rig("ok", "quota", NORMAL).await;
    let task = r.wait_paused("first").await.task_id;
    r.set("reviewer-mode", "approve");
    r.router.reset("codex-sub").await.unwrap();
    // The daemon died between the verdict and the commit.
    let saved = r.ledger.get_task(&task).await.unwrap().unwrap();
    let mut cp: serde_json::Value =
        serde_json::from_str(saved.checkpoint_json.as_deref().unwrap()).unwrap();
    cp["stage"] = "finalizing".into();
    r.ledger
        .save_task_checkpoint(&task, TaskStatus::Failed, 0, &cp.to_string(), None)
        .await
        .unwrap();
    r.ledger
        .update_swarm_node_stage(&r.swarm_id, "first", SwarmNodeStage::Failed)
        .await
        .unwrap();
    assert_eq!(r.runs("tests"), 1);
    r.runner
        .retry_node(&r.swarm_id, "first", &r.project)
        .await
        .unwrap();
    r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    assert_eq!(r.runs("tests"), 2, "it went to the review without tests");
    assert_eq!(r.runs("coder"), 1, "finished work was coded again");
}

#[tokio::test]
async fn quota_wakeup_registers_the_live_worker_so_it_is_not_an_orphan() {
    let r = rig("ok", "quota", NORMAL).await;
    let node = r.wait_paused("first").await;
    r.set("reviewer-mode", "slow");
    r.router.reset("codex-sub").await.unwrap();
    let task = r.ledger.get_task(&node.task_id).await.unwrap().unwrap();
    r.ledger
        .save_task_checkpoint(
            &node.task_id,
            TaskStatus::SuspendedQuota,
            task.review_round,
            task.checkpoint_json.as_deref().unwrap(),
            Some(1),
        )
        .await
        .unwrap();
    let before = r.runs("reviewer");
    r.runner.wake_due_node(&node, &r.project).await.unwrap();
    for _ in 0..200 {
        if r.runs("reviewer") > before {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(r.runs("reviewer"), before + 1);
    let healed = r.runner.reconcile_swarm_states(0).await.unwrap();
    assert!(healed.is_empty(), "live worker declared orphan: {healed:?}");
    r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    assert_eq!(r.runs("coder"), 1);
}

/// Short silence limit for the tests that wait for it. Each scenario below works
/// for well over three times this, the old total limit.
const SILENCE: Duration = Duration::from_millis(1200);

/// Workers were once cut at 30 minutes while producing.
#[tokio::test]
async fn a_worker_that_keeps_producing_is_not_cut_by_a_total_time() {
    let r = rig("long", "approve", SILENCE).await;
    r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    assert_eq!(r.runs("coder"), 1);
    let slot = r.ledger.slot_health("claude-sub").await.unwrap().unwrap();
    assert_eq!(slot.circuit_state, CircuitState::Closed, "{slot:?}");
}

/// A render can write nothing to the CLI for ten minutes.
#[tokio::test]
async fn a_quiet_worker_with_a_busy_child_is_not_cut() {
    let r = rig("render", "approve", SILENCE).await;
    r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    assert_eq!(r.runs("coder"), 1);
}

#[tokio::test]
async fn a_quiet_worker_that_changes_files_is_not_cut() {
    let r = rig("writes", "approve", SILENCE).await;
    r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    assert_eq!(r.runs("coder"), 1);
}

#[tokio::test]
async fn a_hung_worker_resumes_its_session_and_worktree_and_frees_the_dependents() {
    let r = rig("hang-once", "approve", SILENCE).await;
    let first = r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    assert_eq!(r.runs("coder"), 2);
    let args = r.read("coder-args");
    let calls: Vec<&str> = args.lines().collect();
    let id = calls[0]
        .split("--session-id ")
        .nth(1)
        .and_then(|rest| rest.split(' ').next())
        .expect("first run names its session");
    assert!(calls[1].contains(&format!("--resume {id}")), "{args}");
    assert!(r.read("coder-prompt").contains("interrupted"));
    let task = r.ledger.get_task(&first.task_id).await.unwrap().unwrap();
    let kept = PathBuf::from(task.worktree_path.unwrap()).join("partial.txt");
    assert!(kept.exists(), "partial work was lost");
    // What the cut worker had started must not keep writing in the same folder.
    let child = r.read("child-pid").trim().to_owned();
    assert!(!is_alive(&child), "child {child} outlived the cut");

    assert_eq!(r.node("second").await.stage, SwarmNodeStage::Queued);
    r.ledger
        .update_task_status(&first.task_id, TaskStatus::Done)
        .await
        .unwrap();
    r.runner.reconcile_swarm_states(0).await.unwrap();
    r.runner.wake_swarm(&r.swarm_id, &r.project).await.unwrap();
    r.wait("second", SwarmNodeStage::AwaitingMerge).await;
}

#[tokio::test]
async fn a_worker_that_always_hangs_stops_after_bounded_resumes_and_says_what_to_do() {
    let r = rig("hang", "approve", Duration::from_millis(600)).await;
    let first = r.wait("first", SwarmNodeStage::Failed).await;
    assert_eq!(r.runs("coder"), 4, "one run and three resumes");
    let why = first.summary_md.unwrap();
    for part in [
        "stopped responding",
        "3 times",
        "is kept",
        "Next step",
        "use Retry",
    ] {
        assert!(why.contains(part), "missing `{part}`: {why}");
    }
    r.wait("second", SwarmNodeStage::Blocked).await;
    r.wait("third", SwarmNodeStage::Blocked).await;
    let board = r
        .ledger
        .list_swarm_messages_since(&r.swarm_id, 0, 100)
        .await
        .unwrap();
    // The whole chain is told about the worker that stopped first.
    for blocked in ["second", "third"] {
        let note = &board
            .iter()
            .rfind(|m| m.to_node == blocked)
            .expect("the blocked worker is told why")
            .body;
        for part in ["@first", "stopped responding", "Next step", "by itself"] {
            assert!(note.contains(part), "missing `{part}`: {note}");
        }
        assert_eq!(note.matches("Next step").count(), 1, "{note}");
    }

    r.set("coder-mode", "ok");
    r.router.reset("claude-sub").await.unwrap();
    r.runner
        .retry_node(&r.swarm_id, "first", &r.project)
        .await
        .unwrap();
    r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    assert_eq!(r.node("second").await.stage, SwarmNodeStage::Queued);
}

#[tokio::test]
async fn a_worker_killed_from_outside_resumes_instead_of_failing() {
    let r = rig("killed-once", "approve", SILENCE).await;
    r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    assert_eq!(r.runs("coder"), 2);
    assert!(r.read("coder-args").contains("--resume "));
}

/// The CLI died but a program it had started still holds its output open.
#[tokio::test]
async fn what_a_dead_worker_left_running_is_ended_before_the_resume() {
    let r = rig("dies-leaving-child", "approve", SILENCE).await;
    r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    assert_eq!(r.runs("coder"), 2);
    assert!(!is_alive(r.read("child-pid").trim()));
}

#[tokio::test]
async fn running_out_of_quota_with_partial_work_waits_instead_of_failing() {
    let r = rig("quota-once", "approve", NORMAL).await;
    let node = r.wait_paused("first").await;
    assert_ne!(r.node("second").await.stage, SwarmNodeStage::Blocked);
    r.router.reset("claude-sub").await.unwrap();
    r.runner
        .retry_node(&r.swarm_id, "first", &r.project)
        .await
        .unwrap();
    r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    assert!(r.read("coder-args").contains("--resume "), "{node:?}");
}

#[tokio::test]
async fn another_account_of_the_same_family_continues_work_cut_by_the_quota() {
    let r = rig("quota-two-accounts", "approve", NORMAL).await;
    let first = r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    assert_eq!(r.runs("coder"), 2);
    // Its profile does not have the conversation of the first account.
    assert!(!r.read("coder-args").contains("--resume "));
    assert!(r.read("coder-prompt").contains("interrupted"));
    let task = r.ledger.get_task(&first.task_id).await.unwrap().unwrap();
    assert_eq!(task.assigned_slot.as_deref(), Some("claude-two"));
}

/// A daemon restart leaves the task RUNNING with nobody working on it.
#[tokio::test]
async fn a_worker_lost_in_a_restart_goes_back_to_the_queue_a_bounded_number_of_times() {
    let r = rig("ok", "approve", NORMAL).await;
    let first = r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    // A runner that never saw this swarm, as after a restart.
    let restarted = SwarmRunner::new(DagOrchestrator::new(
        r.ledger.clone(),
        Arc::clone(&r.router),
        WorktreeManager::new(r.tmp.path().join("worktrees")),
        DlpRedactor::new(DlpConfig::default()),
    ));
    for attempt in 1..=4 {
        let task = r.ledger.get_task(&first.task_id).await.unwrap().unwrap();
        r.ledger
            .save_task_checkpoint(
                &first.task_id,
                TaskStatus::Running,
                0,
                &task
                    .checkpoint_json
                    .unwrap()
                    .replace("awaiting_merge_approval", "coding"),
                None,
            )
            .await
            .unwrap();
        r.ledger
            .update_swarm_node_stage(&r.swarm_id, "first", SwarmNodeStage::Coding)
            .await
            .unwrap();
        let healed = restarted.reconcile_swarm_states(0).await.unwrap();
        let node = r.node("first").await;
        if attempt <= 3 {
            assert_eq!(node.stage, SwarmNodeStage::Queued, "attempt {attempt}");
            assert!(healed.iter().any(|a| a.needs_wake()), "{healed:?}");
        } else {
            assert_eq!(node.stage, SwarmNodeStage::Failed);
        }
    }
}

/// A daemon that dies without cleaning up leaves the CLI working on its own.
#[tokio::test]
async fn a_worker_that_outlived_its_daemon_is_ended_before_another_continues() {
    let r = rig("ok", "approve", NORMAL).await;
    let first = r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    let task = r.ledger.get_task(&first.task_id).await.unwrap().unwrap();
    let folder = task.worktree_path.unwrap();
    let id = format!("0199-test-{}", std::process::id());
    let orphan = start(&format!("--session-id {id} --add-dir {folder}"));
    // The same conversation opened by a person somewhere else.
    let other = start(&format!("--resume {id}"));
    assert!(is_alive(&orphan) && is_alive(&other));
    r.lose_worker(&first.task_id, "claude", &id).await;
    r.runner.reconcile_swarm_states(0).await.unwrap();
    r.runner.wake_swarm(&r.swarm_id, &r.project).await.unwrap();
    for _ in 0..200 {
        if r.runs("coder") == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(r.runs("coder"), 2);
    assert!(!is_alive(&orphan), "two workers in the same folder");
    assert!(is_alive(&other), "ended a program that was not the worker");
    Command::new("kill").arg(&other).status().unwrap();
}

/// The reviewer must be of another family than everyone who wrote the work.
#[tokio::test]
async fn work_started_by_a_family_that_left_is_not_continued_by_another_on_retry() {
    let r = rig("ok", "approve", NORMAL).await;
    let first = r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    r.lose_worker(&first.task_id, "gone", "0199-gone").await;
    r.runner.reconcile_swarm_states(0).await.unwrap();
    r.runner.wake_swarm(&r.swarm_id, &r.project).await.unwrap();
    let node = r.wait("first", SwarmNodeStage::Failed).await;
    assert!(node.summary_md.unwrap().contains("`gone`"));
    r.runner
        .retry_node(&r.swarm_id, "first", &r.project)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    r.wait("first", SwarmNodeStage::Failed).await;
    assert_eq!(r.runs("coder"), 1);
}

/// A daemon that dies before the plan is saved leaves workers nobody agreed to start.
#[tokio::test]
async fn a_swarm_whose_plan_was_never_saved_is_not_started() {
    let r = rig("hang", "approve", Duration::from_millis(600)).await;
    r.wait("first", SwarmNodeStage::Failed).await;
    let runs = r.runs("coder");
    r.ledger
        .update_swarm_plan(&r.swarm_id, "", SwarmStatus::Failed)
        .await
        .unwrap();
    let refused = r.runner.retry_node(&r.swarm_id, "first", &r.project).await;
    assert!(refused.unwrap_err().to_string().contains("plan"));
    let recruit = async || {
        let more = serde_json::from_str(r#"{"name": "extra", "brief": "help"}"#).unwrap();
        let refused = r
            .runner
            .recruit_workers(&r.swarm_id, &r.project, more)
            .await;
        refused.err().unwrap().to_string()
    };
    assert!(recruit().await.contains("plan"));
    let swarm = r.ledger.get_swarm(&r.swarm_id).await.unwrap().unwrap();
    assert_eq!(swarm.status, SwarmStatus::Failed);
    r.runner.pause_swarm(&r.swarm_id).await.unwrap();
    assert!(recruit().await.contains("plan"));
    let refused = r.runner.resume_swarm(&r.swarm_id, &r.project).await;
    assert!(refused.unwrap_err().to_string().contains("plan"));
    assert_eq!(r.runs("coder"), runs);
}

/// Nobody noted the edits of a worker that lost its daemon, and it may still be running.
#[tokio::test]
async fn leaving_a_lost_worker_for_another_provider_ends_it_and_keeps_it_as_an_author() {
    let r = rig("ok", "approve", NORMAL).await;
    let first = r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    let task = r.ledger.get_task(&first.task_id).await.unwrap().unwrap();
    let folder = task.worktree_path.unwrap();
    let id = format!("0199-left-{}", std::process::id());
    let orphan = start(&format!("--session-id {id} --add-dir {folder}"));
    assert!(is_alive(&orphan));
    r.lose_worker(&first.task_id, "gone", &id).await;
    r.runner.reconcile_swarm_states(0).await.unwrap();
    r.runner
        .switch_node_model(
            &r.swarm_id,
            "first",
            &r.project,
            SwitchModelRequest {
                preferred_source: "auto".into(),
                model_override: None,
                wake: false,
            },
        )
        .await
        .unwrap();
    let task = r.ledger.get_task(&first.task_id).await.unwrap().unwrap();
    let cp: serde_json::Value = serde_json::from_str(&task.checkpoint_json.unwrap()).unwrap();
    assert!(!is_alive(&orphan), "it can still edit the work");
    assert!(cp["coder_session"].is_null(), "{cp}");
    assert_eq!(cp["author_family"], "gone", "{cp}");
    assert_eq!(cp["earlier_authors"], serde_json::json!(["claude"]), "{cp}");
}

/// A worker that never says a word cools its account down, but not forever.
#[tokio::test]
async fn a_worker_that_never_answers_stops_after_bounded_tries() {
    let r = rig("silent", "approve", Duration::from_millis(400)).await;
    for tries in 1..=4 {
        for _ in 0..200 {
            let state = r.node("first").await;
            if r.runs("coder") == tries
                && (state.member_state == SwarmMemberState::PausedQuota
                    || state.stage == SwarmNodeStage::Failed)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let node = r.node("first").await;
        assert_eq!(r.runs("coder"), tries);
        if tries == 4 {
            assert_eq!(node.stage, SwarmNodeStage::Failed);
            let why = node.summary_md.unwrap();
            assert!(why.contains("stopped responding"), "{why}");
            break;
        }
        assert_eq!(node.member_state, SwarmMemberState::PausedQuota);
        r.router.reset("claude-sub").await.unwrap();
        let task = r.ledger.get_task(&node.task_id).await.unwrap().unwrap();
        r.ledger
            .save_task_checkpoint(
                &node.task_id,
                TaskStatus::SuspendedQuota,
                task.review_round,
                task.checkpoint_json.as_deref().unwrap(),
                Some(1),
            )
            .await
            .unwrap();
        r.runner.wake_due_node(&node, &r.project).await.unwrap();
    }
}

#[tokio::test]
async fn silent_worker_still_cools_down_the_account() {
    let r = rig("silent", "approve", Duration::from_millis(400)).await;
    r.wait_paused("first").await;
    let slot = r.ledger.slot_health("claude-sub").await.unwrap().unwrap();
    assert_eq!(slot.circuit_state, CircuitState::Cooldown, "{slot:?}");
}

#[tokio::test]
async fn blocked_dependents_return_to_the_queue_when_the_dependency_recovers() {
    let r = rig("dirty-fail", "approve", NORMAL).await;
    let first = r.wait("first", SwarmNodeStage::Failed).await;
    r.wait("second", SwarmNodeStage::Blocked).await;
    r.set("coder-mode", "ok");
    r.router.reset("claude-sub").await.unwrap();
    // The dependency finishes by another route than `retry` (a late worker, a manual merge).
    r.ledger
        .update_task_status(&first.task_id, TaskStatus::Done)
        .await
        .unwrap();
    // With no branch left to run the swarm ends as FAILED; the late finish must reopen it.
    for _ in 0..100 {
        let swarm = r.ledger.get_swarm(&r.swarm_id).await.unwrap().unwrap();
        if swarm.status == SwarmStatus::Failed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    r.runner.reconcile_swarm_states(0).await.unwrap();
    let swarm = r.ledger.get_swarm(&r.swarm_id).await.unwrap().unwrap();
    assert_eq!(swarm.status, SwarmStatus::Running);
    assert_eq!(r.node("first").await.stage, SwarmNodeStage::Done);
    assert_ne!(r.node("second").await.stage, SwarmNodeStage::Blocked);
    r.runner.wake_swarm(&r.swarm_id, &r.project).await.unwrap();
    r.wait("second", SwarmNodeStage::AwaitingMerge).await;
}

#[tokio::test]
async fn retry_after_the_last_rejection_hands_the_review_back_to_the_coder() {
    let r = rig("ok", "reject", NORMAL).await;
    let failed = r.wait("first", SwarmNodeStage::Failed).await;
    let message = failed.summary_md.unwrap_or_default();
    assert!(
        message.contains("footer hides the save button"),
        "{message}"
    );
    assert!(message.contains("use Retry"), "{message}");
    if let Some(dir) = std::env::var_os("NEXUS_TEST_EVIDENCE") {
        std::fs::write(Path::new(&dir).join("failure-message.txt"), &message).unwrap();
    }
    r.set("reviewer-mode", "approve");
    r.runner
        .retry_node(&r.swarm_id, "first", &r.project)
        .await
        .unwrap();
    r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    assert_eq!(r.runs("coder"), 2);
    let prompt = r.read("coder-prompt");
    assert!(prompt.contains("footer hides the save button"), "{prompt}");
}

#[tokio::test]
async fn retry_after_an_empty_result_tells_the_coder_nothing_was_tracked() {
    let r = rig("empty", "approve", NORMAL).await;
    r.wait("first", SwarmNodeStage::Failed).await;
    r.set("coder-mode", "ok");
    r.runner
        .retry_node(&r.swarm_id, "first", &r.project)
        .await
        .unwrap();
    r.wait("first", SwarmNodeStage::AwaitingMerge).await;
    let prompt = r.read("coder-prompt");
    assert!(prompt.contains("No tracked file changes"), "{prompt}");
}

#[tokio::test]
async fn failed_swarm_closes_as_done_when_every_node_finished_late() {
    let r = rig("dirty-fail", "approve", NORMAL).await;
    let first = r.wait("first", SwarmNodeStage::Failed).await;
    let second = r.wait("second", SwarmNodeStage::Blocked).await;
    for _ in 0..100 {
        let swarm = r.ledger.get_swarm(&r.swarm_id).await.unwrap().unwrap();
        if swarm.status == SwarmStatus::Failed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    for id in [&first.task_id, &second.task_id] {
        r.ledger
            .update_task_status(id, TaskStatus::Done)
            .await
            .unwrap();
    }
    r.runner.reconcile_swarm_states(0).await.unwrap();
    let swarm = r.ledger.get_swarm(&r.swarm_id).await.unwrap().unwrap();
    assert_eq!(swarm.status, SwarmStatus::Done);
}
