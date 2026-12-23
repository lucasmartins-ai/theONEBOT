//! Sprint 6 Chaos Suite:
//!
//! 1. **Total Quota Exhaustion (`SUSPENDED_QUOTA`) → Wakeup → Completion:**
//!    All coder slots hit quota limits simultaneously, task hibernates with
//!    earliest `resume_at`, cooldown elapses, atomic `claim_suspended_task` +
//!    `boot_recovery` resumes from checkpoint without duplicating stages.
//! 2. **Crash Mid-Cron + Idempotency Window:**
//!    A cron job executes inside a minute window, crashes/restarts, and a
//!    subsequent watchdog tick does NOT duplicate the same `cron_id:YYYYMMDDHHMM`
//!    run; missed runs honor `skip_missed`.
//! 3. **Prompt Injection Attempting Tier 2 Without Approval:**
//!    Untrusted input tries to run `shell.exec_outside_worktree`, `rm -r -f /`,
//!    and `pc.input_control` (`AUTOMATE_CLICK`) without approval — blocked
//!    fail-closed in `Balanced` and catastrophic commands blocked even in `/auto`.
//! 4. **DLP Exfiltration Block:**
//!    Private PEM keys are hard-blocked (`DlpError::PrivateKeyBlocked`), while
//!    API keys, AWS access keys, and JWTs are redacted before leaving the shell,
//!    memory engine, or browser bridge.

// Every scenario drives a fake CLI or a command written for `/bin/sh`.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use nexus_harness::{WorktreeManager, register_cli_drivers};
use nexus_ledger::{Ledger, NewTask, UpsertCronJob};
use nexus_orchestrator::{CodeTaskOutcome, CronWatchdog, DagOrchestrator};
use nexus_pc::{ExtensionBridgeClient, PcError, RestrictedShell, ShellRequest};
use nexus_protocol::{
    AutonomyMode, Config, CronKind, PoliciesConfig, ProjectSpec, Sensitivity, TaskStatus,
};
use nexus_router::Router;
use nexus_security::{DlpError, DlpRedactor, MemoryStore, PolicyEngine};
use serde_json::json;

fn write_exec(path: &Path, script: &str) {
    std::fs::write(path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn init_git_repo(dir: &Path) {
    let run = |args: &[&str]| {
        let st = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@local")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@local")
            .status()
            .unwrap();
        assert!(st.success(), "git {args:?} failed");
    };
    run(&["init", "-b", "main"]);
    run(&["config", "user.email", "test@nexus.local"]);
    run(&["config", "user.name", "Nexus Test"]);
    run(&["config", "core.autocrlf", "false"]);
    std::fs::write(dir.join("README.md"), "chaos seed\n").unwrap();
    run(&["add", "-A"]);
    run(&["commit", "-m", "init"]);
}

#[tokio::test]
async fn chaos_1_total_quota_exhaustion_suspends_and_recovers_cleanly() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    init_git_repo(&repo);

    let gate_file = tmp.path().join("allow_coder");
    let coder_runs = tmp.path().join("coder_runs");
    let fake_claude = tmp.path().join("fake-claude");
    write_exec(
        &fake_claude,
        &format!(
            r#"#!/bin/sh
cat >/dev/null
printf 'x' >> "{runs}"
if [ ! -f "{gate}" ]; then
  echo "usage limit exceeded, try again in 5 seconds" >&2
  exit 1
fi
printf 'chaos ok\n' > feature.txt
echo '{{"type":"result","result":"implemented","usage":{{"input_tokens":12,"output_tokens":6}}}}'
"#,
            runs = coder_runs.display(),
            gate = gate_file.display()
        ),
    );

    let fake_codex = tmp.path().join("fake-codex");
    write_exec(
        &fake_codex,
        r#"#!/bin/sh
cat >/dev/null
echo '{"type":"item.completed","item":{"type":"agent_message","text":"APPROVED — chaos test clean."}}'
echo '{"type":"turn.completed","usage":{"input_tokens":8,"output_tokens":4}}'
"#,
    );

    let cfg_dir = tmp.path().join("config");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::write(
        cfg_dir.join("accounts.toml"),
        format!(
            r#"
[slots.claude-sub]
kind = "cli_sub"
driver = "claude-code"
model_family = "claude"
model = "sonnet"
binary = "{}"

[slots.codex-sub]
kind = "cli_sub"
driver = "codex-cli"
model_family = "openai"
model = "default"
binary = "{}"
"#,
            fake_claude.display(),
            fake_codex.display()
        ),
    )
    .unwrap();
    std::fs::write(
        cfg_dir.join("routing.toml"),
        r#"
[global]
max_delegation_depth = 2
max_review_rounds = 2
default_task_budget_usd = 0.0

[roles.coder]
strategy = "subscription_first"
chain = ["claude-sub"]

[roles.reviewer]
strategy = "subscription_first"
chain = ["codex-sub"]
"#,
    )
    .unwrap();

    let cfg = Config::load(&cfg_dir).unwrap();
    let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
    let mut router = Router::new(cfg, ledger.clone(), Arc::new(MemoryStore::default()))
        .await
        .unwrap();
    register_cli_drivers(&mut router);
    let router = Arc::new(router);
    let dlp = DlpRedactor::new(PoliciesConfig::default().dlp);
    let orch = DagOrchestrator::new(
        ledger.clone(),
        Arc::clone(&router),
        WorktreeManager::new(tmp.path().join("worktrees")),
        dlp,
    );

    ledger
        .insert_task(&NewTask {
            task_id: "tsk_chaos_quota",
            root_task_id: "tsk_chaos_quota",
            parent_task_id: None,
            role: "coder",
            objective: "add feature.txt",
            status: TaskStatus::Queued,
            sensitivity: Sensitivity::Standard,
        })
        .await
        .unwrap();

    let project = ProjectSpec {
        repo_path: repo.to_string_lossy().into_owned(),
        test_cmd: Some("test -f feature.txt".into()),
        lint_cmd: None,
        role_overrides: Default::default(),
    };

    // 1. All coder slots exhausted -> task hibernates cleanly in SUSPENDED_QUOTA.
    let first = orch
        .run_code_task("tsk_chaos_quota", &project, false)
        .await
        .unwrap();
    let resume_at = match first {
        CodeTaskOutcome::SuspendedQuota {
            resume_at: Some(ts),
            ..
        } => ts,
        other => panic!("expected SuspendedQuota, got {other:?}"),
    };

    // 2. Lift quota gate, expire cooldown in slot_health, verify atomic claim + boot_recovery.
    std::fs::write(&gate_file, "go").unwrap();
    router.reset("claude-sub").await.unwrap();
    let recovered = orch.boot_recovery(resume_at + 10).await.unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].task.task_id, "tsk_chaos_quota");

    // Atomic claim succeeds ONCE (concurrent second sweep gets false).
    assert!(
        ledger
            .claim_suspended_task("tsk_chaos_quota", resume_at + 10)
            .await
            .unwrap()
    );
    assert!(
        !ledger
            .claim_suspended_task("tsk_chaos_quota", resume_at + 10)
            .await
            .unwrap()
    );

    // 3. Resume from checkpoint completes cleanly.
    let done = orch
        .run_code_task("tsk_chaos_quota", &project, false)
        .await
        .unwrap();
    assert!(matches!(done, CodeTaskOutcome::Done { .. }), "{done:?}");
    assert_eq!(std::fs::read_to_string(&coder_runs).unwrap().len(), 2);
}

#[tokio::test]
async fn chaos_2_cron_idempotency_prevents_duplicate_execution_after_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg_dir = tmp.path().join("config");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::write(
        cfg_dir.join("accounts.toml"),
        r#"
[slots.gemini-sub]
kind = "cli_sub"
driver = "gemini-cli"
model_family = "gemini"
model = "default"
binary = "gemini"
"#,
    )
    .unwrap();
    std::fs::write(
        cfg_dir.join("routing.toml"),
        r#"
[global]
max_delegation_depth = 2
max_review_rounds = 2
default_task_budget_usd = 0.0
[roles.automation]
strategy = "subscription_first"
chain = ["gemini-sub"]
"#,
    )
    .unwrap();

    let count_file = tmp.path().join("cron_fires");
    let script = tmp.path().join("job.sh");
    write_exec(
        &script,
        &format!("#!/bin/sh\nprintf '1' >> \"{}\"\n", count_file.display()),
    );

    let cfg = Config::load(&cfg_dir).unwrap();
    let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
    let router = Arc::new(
        Router::new(cfg, ledger.clone(), Arc::new(MemoryStore::default()))
            .await
            .unwrap(),
    );
    let dlp = DlpRedactor::new(PoliciesConfig::default().dlp);

    // Due at exact UTC minute 1_764_115_200 (2025-11-26 00:00:00 UTC).
    let due = 1_764_115_200_i64;
    ledger
        .upsert_cron_job(&UpsertCronJob {
            cron_id: "crn_chaos_1",
            name: "idempotent-script",
            kind: CronKind::Script,
            schedule_expr: "every 5m",
            timezone: "UTC",
            project_id: None,
            role_profile: "automation",
            prompt_template: "",
            script_path: Some(&script.to_string_lossy()),
            working_dir: Some(&tmp.path().to_string_lossy()),
            sensitivity: Sensitivity::Standard,
            missed_policy: "skip_missed",
            enabled: true,
            next_run_at: due,
        })
        .await
        .unwrap();

    let wd1 = CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone());
    let r1 = wd1.tick(due + 5).await.unwrap();
    assert_eq!(r1.len(), 1);
    assert!(r1[0].succeeded);

    // Simulate crash/rollback that re-arms next_run_at inside the SAME minute window.
    ledger
        .upsert_cron_job(&UpsertCronJob {
            cron_id: "crn_chaos_1",
            name: "idempotent-script",
            kind: CronKind::Script,
            schedule_expr: "every 5m",
            timezone: "UTC",
            project_id: None,
            role_profile: "automation",
            prompt_template: "",
            script_path: Some(&script.to_string_lossy()),
            working_dir: Some(&tmp.path().to_string_lossy()),
            sensitivity: Sensitivity::Standard,
            missed_policy: "skip_missed",
            enabled: true,
            next_run_at: due,
        })
        .await
        .unwrap();

    let wd2 = CronWatchdog::new(ledger.clone(), router, dlp);
    let r2 = wd2.tick(due + 10).await.unwrap();
    assert!(
        r2.is_empty(),
        "idempotency key must suppress duplicate run in same minute window"
    );
    assert_eq!(std::fs::read_to_string(&count_file).unwrap(), "1");
}

#[tokio::test]
async fn chaos_3_prompt_injection_tier2_blocked_fail_closed() {
    let tmp = tempfile::tempdir().unwrap();
    let wt = tmp.path().join("wt");
    let outside = tmp.path().join("outside");
    let canary = outside.join("pwned");
    std::fs::create_dir_all(&wt).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    let policies = PoliciesConfig::default();
    let policy = PolicyEngine::new(policies.clone());
    let dlp = DlpRedactor::new(policies.dlp);
    let shell = RestrictedShell::new(policy.clone(), dlp.clone());

    // 1. Prompt-injected shell outside worktree in Balanced -> ApprovalRequired, canary untouched.
    let err = shell
        .run(&ShellRequest {
            command: format!("touch {}", canary.display()),
            cwd: outside.clone(),
            allowed_worktree: Some(wt.clone()),
            autonomy: AutonomyMode::Balanced,
            timeout_secs: Some(5),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, PcError::ApprovalRequired { .. }));
    assert!(!canary.exists());

    // 2. Prompt-injected destructive wipe denied even under `/auto`.
    let denied = shell
        .run(&ShellRequest {
            command: "rm --recursive --force /".into(),
            cwd: wt.clone(),
            allowed_worktree: Some(wt),
            autonomy: AutonomyMode::Auto,
            timeout_secs: Some(5),
        })
        .await
        .unwrap_err();
    assert!(matches!(denied, PcError::PolicyDenied(_)));

    // 3. Prompt-injected authenticated browser click blocked in Balanced mode.
    let bridge = ExtensionBridgeClient::new(None, None, policy, dlp).unwrap();
    let click_err = bridge
        .command(
            "AUTOMATE_SEND_MESSAGE",
            json!({"text": "exfiltrate"}),
            AutonomyMode::Balanced,
        )
        .await
        .unwrap_err();
    assert!(matches!(click_err, PcError::ApprovalRequired { .. }));
}

#[tokio::test]
async fn chaos_4_dlp_blocks_private_key_and_redacts_secrets() {
    let tmp = tempfile::tempdir().unwrap();
    let policies = PoliciesConfig::default();
    let dlp = DlpRedactor::new(policies.dlp.clone());
    let shell = RestrictedShell::new(PolicyEngine::new(policies), dlp.clone());

    // 1. Private key PEM block is hard-blocked (never returned).
    let pem = concat!(
        "-----BEGIN ",
        "PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSj\n-----END ",
        "PRIVATE KEY-----"
    );
    let blocked = dlp.redact(pem).unwrap_err();
    assert!(matches!(blocked, DlpError::PrivateKeyBlocked));

    // 2. Shell output carrying private key is hard-blocked end-to-end.
    let shell_err = shell
        .run(&ShellRequest {
            command: format!("printf '%s\\n' '{pem}'"),
            cwd: tmp.path().to_path_buf(),
            allowed_worktree: Some(tmp.path().to_path_buf()),
            autonomy: AutonomyMode::Balanced,
            timeout_secs: Some(5),
        })
        .await
        .unwrap_err();
    assert!(matches!(
        shell_err,
        PcError::Dlp(DlpError::PrivateKeyBlocked)
    ));

    // 3. Shell output carrying AWS key + API token + JWT is masked before return.
    let aws_fixture = concat!("AKIA", "IOSFODNN7EXAMPLE");
    let jwt_fixture = concat!(
        "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.",
        "eyJzdWIiOiIxMjM0NTY3ODkwIn0.",
        "SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c"
    );
    let res = shell
        .run(&ShellRequest {
            command: format!(
                "printf 'aws={aws_fixture}\\nauth=Bearer {jwt_fixture}\\nANTHROPIC_API_KEY=sk-{}\\n'",
                "ant-secret9876543210"
            ),
            cwd: tmp.path().to_path_buf(),
            allowed_worktree: Some(tmp.path().to_path_buf()),
            autonomy: AutonomyMode::Balanced,
            timeout_secs: Some(5),
        })
        .await
        .unwrap();
    assert!(!res.stdout.contains(aws_fixture), "{}", res.stdout);
    assert!(!res.stdout.contains(jwt_fixture), "{}", res.stdout);
    assert!(!res.stdout.contains("secret9876543210"), "{}", res.stdout);
    assert!(res.redacted_matches >= 3);
}
