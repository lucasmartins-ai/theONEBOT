//! A reviewer may use its tools, but a verdict on files it changed is refused.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use nexus_harness::{WorktreeManager, register_cli_drivers};
use nexus_ledger::{Ledger, NewTask};
use nexus_orchestrator::{CodeTaskOutcome, DagOrchestrator};
use nexus_protocol::{Config, DlpConfig, ProjectSpec, Sensitivity, TaskStatus};
use nexus_router::Router;
use nexus_security::{DlpRedactor, MemoryStore};

fn script(dir: &Path, name: &str, body: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\ncat >/dev/null\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.display().to_string()
}

async fn ledger_task(orch: &DagOrchestrator) {
    orch.ledger()
        .insert_task(&NewTask {
            task_id: "tsk_review",
            root_task_id: "tsk_review",
            parent_task_id: None,
            role: "coder",
            objective: "Write work.txt",
            status: TaskStatus::Queued,
            sensitivity: Sensitivity::Standard,
        })
        .await
        .unwrap();
}

/// The reviewer script runs with `$WORK` set to the checkout under review.
async fn review_with(reviewer_action: &str) -> CodeTaskOutcome {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    std::fs::write(repo.join("base.txt"), "base\n").unwrap();
    std::fs::write(repo.join(".env.sample"), "FAKE=1\n").unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.email", "test@nexus.local"],
        &["config", "user.name", "Nexus Test"],
        &["add", "-A"],
        &["commit", "-q", "-m", "initial"],
    ] {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let coder = script(
        tmp.path(),
        "fake-claude",
        r#"echo done > work.txt
printf '{"type":"result","subtype":"success","is_error":false,"usage":{"input_tokens":5,"output_tokens":3}}\n'"#,
    );
    let reviewer = script(
        tmp.path(),
        "fake-codex",
        &format!(
            r#"WORK=$(ls -d '{}'/worktrees/*/ | head -1)
{reviewer_action}
printf '{{"type":"item.completed","item":{{"type":"agent_message","text":"APPROVED"}}}}\n'
printf '{{"type":"turn.completed","usage":{{"input_tokens":7,"output_tokens":3}}}}\n'"#,
            tmp.path().display()
        ),
    );
    let cfg = tmp.path().join("config");
    std::fs::create_dir(&cfg).unwrap();
    std::fs::write(
        cfg.join("accounts.toml"),
        format!(
            "[slots.claude-sub]\nkind=\"cli_sub\"\ndriver=\"claude-code\"\nmodel_family=\"claude\"\nmodel=\"default\"\nbinary=\"{coder}\"\n\
             [slots.codex-sub]\nkind=\"cli_sub\"\ndriver=\"codex-cli\"\nmodel_family=\"openai\"\nmodel=\"default\"\nbinary=\"{reviewer}\"\n"
        ),
    )
    .unwrap();
    std::fs::write(
        cfg.join("routing.toml"),
        "[global]\nmax_delegation_depth=2\nmax_review_rounds=1\ndefault_task_budget_usd=0.0\n\
         [roles.coder]\nstrategy=\"subscription_first\"\nchain=[\"claude-sub\"]\n\
         [roles.reviewer]\nstrategy=\"different_family_than_author\"\nchain=[\"codex-sub\"]\n",
    )
    .unwrap();
    let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
    let mut router = Router::new(
        Config::load(&cfg).unwrap(),
        ledger.clone(),
        Arc::new(MemoryStore::default()),
    )
    .await
    .unwrap();
    register_cli_drivers(&mut router);
    let orch = DagOrchestrator::new(
        ledger,
        Arc::new(router),
        WorktreeManager::new(tmp.path().join("worktrees")),
        DlpRedactor::new(DlpConfig::default()),
    );
    let project = ProjectSpec {
        repo_path: repo.display().to_string(),
        test_cmd: None,
        lint_cmd: None,
        role_overrides: BTreeMap::new(),
    };
    ledger_task(&orch).await;
    orch.run_code_task("tsk_review", &project, true)
        .await
        .unwrap()
}

#[tokio::test]
async fn verdict_is_refused_when_the_reviewer_changed_the_files() {
    for action in [
        "echo edited > \"$WORK/work.txt\"",
        "echo extra > \"$WORK/extra.txt\"",
        "cd \"$WORK\" && git add -A && git -c user.name=r -c user.email=r@r commit -qm sneaky",
    ] {
        match review_with(action).await {
            CodeTaskOutcome::Failed { reason, .. } => {
                assert!(reason.contains("reviewer changed"), "{action}: {reason}");
            }
            _ => panic!("verdict accepted after `{action}`"),
        }
    }
}

/// Exits without a verdict unless the copy holds the work, has no remote and no
/// `.env`, and can be written to.
#[tokio::test]
async fn verdict_counts_when_the_reviewer_works_in_its_copy() {
    let outcome = review_with(
        r#"[ "$(pwd -P)" != "$(cd "$WORK" && pwd -P)" ] || exit 1
[ "$(cat work.txt)" = done ] || exit 1
[ -z "$(git remote)" ] || exit 1
[ -z "$(find . -name '.env*')" ] || exit 1
git status --short | grep -q 'work.txt' || exit 1
echo edited > work.txt && echo built > build.out"#,
    )
    .await;
    assert!(
        matches!(outcome, CodeTaskOutcome::WaitingApproval { .. }),
        "{}",
        match outcome {
            CodeTaskOutcome::Failed { reason, .. } => reason,
            _ => "unexpected outcome".into(),
        }
    );
}
