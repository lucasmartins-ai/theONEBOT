//! `nexus-daemon` library: HTTP API, authenticated Unix Socket IPC server,
//! cron watchdog loop and sidecar supervisor.

pub mod accounts_api;
pub mod agent;
pub mod assets;
pub mod bots;
mod claude_live;
pub mod companion;
pub mod external_resume;
pub mod handoff;
pub mod http;
pub mod ipc;
pub mod live;
pub mod mcp;
pub mod onboarding;
pub mod preferences;
pub mod progress;
pub mod project_radar;
pub mod projects_api;
pub mod pty_hub;
pub mod remote;
pub mod rules_api;
pub mod self_heal;
pub mod sessions;
pub mod state;
pub mod supervisor;
pub mod swarm_api;
pub mod tools;
pub mod voice;
pub mod wa_router;

/// Parent folder for test projects, which must sit inside HOME: `target/`, or HOME
/// itself when the checkout is elsewhere (Windows CI builds on `D:`).
#[cfg(test)]
pub(crate) fn home_fixture_parent() -> std::path::PathBuf {
    let home = std::path::PathBuf::from(
        nexus_protocol::os::home_var_os().expect("HOME or USERPROFILE must be set"),
    );
    let target = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    match (
        nexus_protocol::os::canonicalize(&target),
        nexus_protocol::os::canonicalize(&home),
    ) {
        (Ok(target), Ok(home)) if target.starts_with(&home) => target,
        _ => home,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use nexus_harness::{WorktreeManager, register_cli_drivers};
    use nexus_ledger::{Ledger, NewApproval, NewTask};
    use nexus_memory::MemoryEngine;
    use nexus_orchestrator::{CronWatchdog, DagOrchestrator};
    use nexus_protocol::{
        Config, MemoryConfig, PoliciesConfig, ProjectsConfig, Sensitivity, TaskStatus,
    };
    use nexus_router::Router;
    use nexus_security::{DlpRedactor, MemoryStore, PolicyEngine};
    use serde_json::{Value, json};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    #[cfg(unix)]
    use tokio::net::UnixStream;
    use tokio::sync::{broadcast, watch};

    use crate::ipc::generate_ipc_token;
    #[cfg(unix)]
    use crate::ipc::serve_ipc;
    use crate::state::DaemonState;

    #[cfg(unix)]
    #[tokio::test]
    async fn ipc_enforces_token_and_handles_whatsapp_slash_commands() {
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
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "subscription_first"
chain = ["gemini-sub"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _) = broadcast::channel(16);

        // Seed a pending approval so we can verify `/approve` over IPC.
        ledger
            .insert_task(&NewTask {
                task_id: "tsk_ap",
                root_task_id: "tsk_ap",
                parent_task_id: None,
                role: "coder",
                objective: "push",
                status: TaskStatus::WaitingApproval,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        ledger
            .create_approval(&NewApproval {
                approval_id: "apr_1",
                task_id: "tsk_ap",
                tool_name: "git.push",
                action_summary: "push branch",
                args_redacted: "origin main",
                risk_reason: "Tier 2",
            })
            .await
            .unwrap();

        let (tx_shut, rx_shut) = watch::channel(false);
        let policy = PolicyEngine::new(policies.clone());
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();
        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token.clone(),
            outbound_tx,
            shutdown: rx_shut.clone(),
        };

        let sock = tmp.path().join("sockets/nexus.sock");
        let sock_c = sock.clone();
        let srv = tokio::spawn(async move { serve_ipc(&sock_c, state, rx_shut).await });
        for _ in 0..40 {
            if sock.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }

        // 1. Wrong token is rejected.
        {
            let mut s = UnixStream::connect(&sock).await.unwrap();
            s.write_all(
                br#"{"jsonrpc":"2.0","id":"1","method":"ipc.hello","params":{"token":"wrong"}}"#,
            )
            .await
            .unwrap();
            s.write_all(b"\n").await.unwrap();
            let mut r = BufReader::new(s);
            let mut line = String::new();
            r.read_line(&mut line).await.unwrap();
            assert!(line.contains("unauthorized"), "{line}");
        }

        // 2. Valid token authenticates and runs `/status` and `/approve apr_1`.
        {
            let s = UnixStream::connect(&sock).await.unwrap();
            let (rh, mut wh) = s.into_split();
            let mut r = BufReader::new(rh);
            let hello = json!({
                "jsonrpc": "2.0",
                "id": "1",
                "method": "ipc.hello",
                "params": { "token": token.expose(), "client": "test-wa" }
            });
            wh.write_all(format!("{hello}\n").as_bytes()).await.unwrap();
            let mut line = String::new();
            r.read_line(&mut line).await.unwrap();
            assert!(line.contains("\"ok\":true"), "{line}");

            let req = json!({
                "jsonrpc": "2.0",
                "id": "2",
                "method": "whatsapp.incoming",
                "params": { "text": "/approve apr_1" }
            });
            wh.write_all(format!("{req}\n").as_bytes()).await.unwrap();
            line.clear();
            r.read_line(&mut line).await.unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            assert!(
                v["result"]["reply"].as_str().unwrap().contains("APPROVED"),
                "{line}"
            );
            assert_eq!(v["result"]["zero_token"], json!(true));
        }

        let _ = tx_shut.send(true);
        let _ = srv.await;
    }

    #[tokio::test]
    async fn http_serves_embedded_dashboard_enforces_auth_and_streams_sse() {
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
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "subscription_first"
chain = ["gemini-sub"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _) = broadcast::channel(16);

        ledger
            .insert_task(&NewTask {
                task_id: "tsk_sse",
                root_task_id: "tsk_sse",
                parent_task_id: None,
                role: "chat",
                objective: "sse check",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        ledger
            .append_event_with_tokens(
                "tsk_sse",
                nexus_protocol::EventType::TaskCreated,
                r#"{"step":1}"#,
                10,
                5,
            )
            .await
            .unwrap();

        let (tx_shut, mut rx_shut) = watch::channel(false);
        let policy = PolicyEngine::new(policies.clone());
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();
        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token.clone(),
            outbound_tx,
            shutdown: rx_shut.clone(),
        };

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = crate::http::build_http_router(state.clone());
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = rx_shut.changed().await;
                })
                .await;
        });

        async fn http_raw(addr: std::net::SocketAddr, req: &str) -> String {
            use tokio::io::AsyncReadExt;
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            s.write_all(req.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            let _ =
                tokio::time::timeout(std::time::Duration::from_secs(2), s.read_to_end(&mut buf))
                    .await;
            String::from_utf8_lossy(&buf).into_owned()
        }

        // 1. Embedded SPA index.html served on `/`.
        let root_resp = http_raw(
            addr,
            "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(root_resp.starts_with("HTTP/1.1 200 OK"), "{root_resp}");
        assert!(root_resp.contains("text/html"), "{root_resp}");
        assert!(root_resp.contains("<div id=\"root\">"), "{root_resp}");

        // 2. Unknown `/api/*` and missing static `/assets/*` return 404 (not SPA fallback).
        let not_found = http_raw(
            addr,
            "GET /api/v1/does-not-exist HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(not_found.starts_with("HTTP/1.1 404"), "{not_found}");
        let missing_bundle = http_raw(
            addr,
            "GET /assets/stale-hash.js HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(
            missing_bundle.starts_with("HTTP/1.1 404"),
            "{missing_bundle}"
        );

        // 3. Protected endpoint rejects unauthenticated requests with 401.
        let unauth = http_raw(
            addr,
            "GET /api/v1/slots HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(unauth.starts_with("HTTP/1.1 401"), "{unauth}");

        // 4. Protected endpoint succeeds with valid Bearer token.
        let auth_slots = http_raw(
            addr,
            &format!(
                "GET /api/v1/slots HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
                token.expose()
            ),
        )
        .await;
        assert!(auth_slots.starts_with("HTTP/1.1 200 OK"), "{auth_slots}");
        assert!(auth_slots.contains("gemini-sub"), "{auth_slots}");

        // 5. Master token in URL `?token=` is rejected on `/api/v1/stream`.
        let bad_url_tok = http_raw(
            addr,
            &format!(
                "GET /api/v1/stream?token={} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
                token.expose()
            ),
        )
        .await;
        assert!(bad_url_tok.starts_with("HTTP/1.1 401"), "{bad_url_tok}");

        // 6. Single-use ticket authorizes `/api/v1/stream` ONCE, streams event,
        //    and cannot be replayed; graceful shutdown closes active SSE stream.
        let ticket_body = r#"{"scope":"stream"}"#;
        let ticket_resp = http_raw(
            addr,
            &format!(
                "POST /api/v1/stream-ticket HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                token.expose(),
                ticket_body.len(),
                ticket_body
            ),
        )
        .await;
        assert!(ticket_resp.starts_with("HTTP/1.1 200 OK"), "{ticket_resp}");
        let json_part = ticket_resp.split("\r\n\r\n").nth(1).unwrap();
        let ticket_val: Value = serde_json::from_str(json_part).unwrap();
        let ticket = ticket_val["ticket"].as_str().unwrap().to_owned();

        let mut sse_stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let req = format!(
            "GET /api/v1/stream?ticket={ticket}&after=0 HTTP/1.1\r\nHost: localhost\r\n\r\n"
        );
        sse_stream.write_all(req.as_bytes()).await.unwrap();
        let mut reader = BufReader::new(sse_stream);
        let mut seen = String::new();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            let mut line = String::new();
            if tokio::time::timeout(
                std::time::Duration::from_millis(800),
                reader.read_line(&mut line),
            )
            .await
            .is_ok_and(|r| r.unwrap_or(0) > 0)
            {
                seen.push_str(&line);
                if seen.contains("TASK_CREATED") {
                    break;
                }
            }
        }
        assert!(seen.contains("event: ledger"), "{seen}");
        assert!(seen.contains("TASK_CREATED"), "{seen}");

        // Replaying the consumed ticket must fail with 401.
        let replay = http_raw(
            addr,
            &format!(
                "GET /api/v1/stream?ticket={ticket} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(replay.starts_with("HTTP/1.1 401"), "{replay}");

        // Pages are compressed; the event stream is not. On a first connection an old
        // event is marked as replay, and a resumed one gets the same event as live.
        let gzipped = http_raw(
            addr,
            "GET / HTTP/1.1\r\nHost: localhost\r\nAccept-Encoding: gzip\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(gzipped.contains("content-encoding: gzip"), "{gzipped}");
        sqlx::query("UPDATE events SET created_at = created_at - 60")
            .execute(ledger.pool())
            .await
            .unwrap();
        for (resume, replayed) in [("", true), ("&after=0", false)] {
            let ticket = state.stream_tickets.issue("stream").unwrap();
            let stream = http_raw(
                addr,
                &format!(
                    "GET /api/v1/stream?ticket={ticket}{resume} HTTP/1.1\r\nHost: localhost\r\nAccept-Encoding: gzip\r\n\r\n"
                ),
            )
            .await;
            assert!(!stream.contains("content-encoding"), "{stream}");
            assert!(stream.contains("TASK_CREATED"), "{stream}");
            assert!(
                stream.contains(&format!("\"replay\":{replayed}")),
                "{stream}"
            );
        }
        // Stored after the client connected, so it is news despite its old timestamp.
        let ticket = state.stream_tickets.issue("stream").unwrap();
        let first_connection =
            format!("GET /api/v1/stream?ticket={ticket} HTTP/1.1\r\nHost: localhost\r\n\r\n");
        let (stream, ()) = tokio::join!(http_raw(addr, &first_connection), async {
            tokio::time::sleep(std::time::Duration::from_millis(700)).await;
            sqlx::query(
                "INSERT INTO events (task_id, event_type, payload_json, created_at)
                 SELECT task_id, event_type, payload_json, created_at FROM events LIMIT 1",
            )
            .execute(ledger.pool())
            .await
            .unwrap();
        });
        assert!(stream.contains("\"replay\":true"), "{stream}");
        assert!(stream.contains("\"replay\":false"), "{stream}");

        // 7. PATCH thread with explicit `pinned_slot: null` clears an existing pin.
        ledger
            .create_thread(&nexus_ledger::NewThread {
                thread_id: "thr_pin_test",
                channel: "dashboard",
                title: Some("Pin Test"),
                pinned_slot: Some("gemini-sub"),
                autonomy_mode: nexus_protocol::AutonomyMode::Balanced,
            })
            .await
            .unwrap();
        let unpin_body = r#"{"pinned_slot":null}"#;
        let unpin_resp = http_raw(
            addr,
            &format!(
                "PATCH /api/v1/threads/thr_pin_test HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                token.expose(),
                unpin_body.len(),
                unpin_body
            ),
        )
        .await;
        assert!(unpin_resp.starts_with("HTTP/1.1 200 OK"), "{unpin_resp}");
        assert!(unpin_resp.contains(r#""pinned_slot":null"#), "{unpin_resp}");

        // 8. `save_task_checkpoint` preserves CANCELLED status against racing writers.
        assert_eq!(ledger.cancel_task_tree("tsk_sse").await.unwrap(), 1);
        assert!(
            !ledger
                .save_task_checkpoint("tsk_sse", TaskStatus::Running, 0, "{}", None)
                .await
                .unwrap()
        );
        assert_eq!(
            ledger.get_task("tsk_sse").await.unwrap().unwrap().status,
            TaskStatus::Cancelled
        );

        // 9. `POST /api/v1/pty/spawn` returns 404 for unknown task and 400 for invalid id.
        let bad_task = r#"{"task_id":"tsk_missing"}"#;
        let bad_task_resp = http_raw(
            addr,
            &format!(
                "POST /api/v1/pty/spawn HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                token.expose(),
                bad_task.len(),
                bad_task
            ),
        )
        .await;
        assert!(bad_task_resp.starts_with("HTTP/1.1 404"), "{bad_task_resp}");

        let bad_sid = r#"{"session_id":"../escape"}"#;
        let bad_sid_resp = http_raw(
            addr,
            &format!(
                "POST /api/v1/pty/spawn HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                token.expose(),
                bad_sid.len(),
                bad_sid
            ),
        )
        .await;
        assert!(bad_sid_resp.starts_with("HTTP/1.1 400"), "{bad_sid_resp}");

        // 10. PtyHub rejects invalid IDs and reaps/removes sessions cleanly.
        let hub = crate::pty_hub::PtyHub::new();
        assert!(hub.spawn_shell("../bad", tmp.path()).is_err());
        let sess = hub.spawn_shell("pty_test_1", tmp.path()).unwrap();
        assert_eq!(hub.list_ids(), vec!["pty_test_1".to_owned()]);
        assert!(hub.get("pty_test_1").is_some());
        drop(sess);
        assert!(hub.remove("pty_test_1"));
        assert!(hub.list_ids().is_empty());

        // 11. Graceful shutdown completes promptly even while `reader` holds SSE open.
        let _ = tx_shut.send(true);
        tokio::time::timeout(std::time::Duration::from_secs(2), srv)
            .await
            .expect("daemon http server hung on shutdown with active SSE stream")
            .unwrap();
        drop(reader);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn whatsapp_ops_commands_cover_code_cron_diff_and_pty() {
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
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "subscription_first"
chain = ["gemini-sub"]
"#,
        )
        .unwrap();

        // Create a real git repo and a confined worktree with a staged/unstaged diff.
        let repo_dir = tmp.path().join("demo-repo");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let git = |dir: &std::path::Path, args: &[&str]| {
            let st = std::process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .status()
                .unwrap();
            assert!(st.success(), "git {args:?} failed");
        };
        git(&repo_dir, &["init"]);
        git(&repo_dir, &["config", "user.email", "test@example.com"]);
        git(&repo_dir, &["config", "user.name", "Test"]);
        std::fs::write(repo_dir.join("hello.txt"), "v1\n").unwrap();
        git(&repo_dir, &["add", "."]);
        git(&repo_dir, &["commit", "-m", "init"]);

        let worktrees_root = tmp.path().join("worktrees");
        let wm = WorktreeManager::new(worktrees_root.clone());
        let wt = wm.create(&repo_dir, "tsk_diff_demo").await.unwrap();
        std::fs::write(wt.worktree_path.join("hello.txt"), "v2_changed\n").unwrap();

        // Create a deterministic 0-token script cron.
        let script_path = tmp.path().join("ping.sh");
        std::fs::write(&script_path, "#!/usr/bin/env bash\necho CRON_PING_OK\n").unwrap();

        let cfg = Config::load(&cfg_dir).unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let mut router = Router::new(cfg, ledger.clone(), Arc::new(MemoryStore::default()))
            .await
            .unwrap();
        register_cli_drivers(&mut router);
        let router = Arc::new(router);
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _) = broadcast::channel(16);
        let (_tx_shut, rx_shut) = watch::channel(false);

        let mut projects = ProjectsConfig::default();
        projects.projects.insert(
            "demo".into(),
            nexus_protocol::ProjectSpec {
                repo_path: repo_dir.to_string_lossy().into_owned(),
                test_cmd: None,
                lint_cmd: None,
                role_overrides: Default::default(),
            },
        );

        ledger
            .insert_task(&NewTask {
                task_id: "tsk_diff_demo",
                root_task_id: "tsk_diff_demo",
                parent_task_id: None,
                role: "coder",
                objective: "demo diff",
                status: TaskStatus::Done,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        ledger
            .update_task_execution(
                "tsk_diff_demo",
                None,
                None,
                Some(&wt.worktree_path.to_string_lossy()),
                Some(&wt.branch_name),
            )
            .await
            .unwrap();
        ledger
            .upsert_cron_job(&nexus_ledger::UpsertCronJob {
                cron_id: "crn_ping",
                name: "demo-ping",
                kind: nexus_protocol::CronKind::Script,
                schedule_expr: "*/5 * * * *",
                timezone: "UTC",
                project_id: None,
                role_profile: "automation",
                prompt_template: "",
                script_path: Some(&script_path.to_string_lossy()),
                working_dir: None,
                sensitivity: Sensitivity::Standard,
                missed_policy: "skip_missed",
                next_run_at: 9_999_999_999,
                enabled: true,
            })
            .await
            .unwrap();

        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(worktrees_root.clone()),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(worktrees_root),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects,
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut,
        };

        // 1. `/projects` lists configured project and `/code` rejects unknown project.
        let r_proj = state.handle_whatsapp_text("/projects").await.unwrap();
        assert!(r_proj.zero_token);
        assert!(r_proj.reply.contains("demo"), "{}", r_proj.reply);

        let r_bad_code = state
            .handle_whatsapp_text("/code ghost fix bug")
            .await
            .unwrap();
        assert!(
            r_bad_code.reply.contains("Unknown project"),
            "{}",
            r_bad_code.reply
        );

        // 2. `/diff` with no arg picks latest worktree task and shows the patch.
        let r_diff = state.handle_whatsapp_text("/diff").await.unwrap();
        assert!(r_diff.zero_token);
        assert!(r_diff.reply.contains("tsk_diff_demo"), "{}", r_diff.reply);
        assert!(r_diff.reply.contains("v2_changed"), "{}", r_diff.reply);

        // 3. `/crons list` + `/cron run demo-ping` executes the script cron and returns output.
        let r_crons = state
            .handle_whatsapp_text("/crons list ping")
            .await
            .unwrap();
        assert!(r_crons.reply.contains("demo-ping"), "{}", r_crons.reply);

        let r_cron_run = state
            .handle_whatsapp_text("/cron run demo-ping")
            .await
            .unwrap();
        assert!(r_cron_run.zero_token);
        assert!(r_cron_run.reply.contains("DONE"), "{}", r_cron_run.reply);
        assert!(
            r_cron_run.reply.contains("CRON_PING_OK"),
            "{}",
            r_cron_run.reply
        );

        // 4. `/pty new demo`, `/pty list`, `/pty send`, `/pty read`, `/sh`, catastrophic block, `/pty kill`.
        let r_pty_reserved = state
            .handle_whatsapp_text("/pty new wa_shell")
            .await
            .unwrap();
        assert!(
            r_pty_reserved.reply.contains("is reserved"),
            "{}",
            r_pty_reserved.reply
        );

        let r_pty_new = state.handle_whatsapp_text("/pty new demo").await.unwrap();
        assert!(r_pty_new.reply.contains("pty_demo"), "{}", r_pty_new.reply);

        let r_pty_dup = state.handle_whatsapp_text("/pty new demo").await.unwrap();
        assert!(
            r_pty_dup.reply.contains("is already active"),
            "{}",
            r_pty_dup.reply
        );

        let r_pty_list = state.handle_whatsapp_text("/pty list").await.unwrap();
        assert!(
            r_pty_list.reply.contains("pty_demo"),
            "{}",
            r_pty_list.reply
        );

        let r_pty_send = state
            .handle_whatsapp_text("/pty send pty_demo echo PTY_HELLO_42")
            .await
            .unwrap();
        assert!(
            r_pty_send.reply.contains("PTY_HELLO_42"),
            "{}",
            r_pty_send.reply
        );

        let r_pty_read = state
            .handle_whatsapp_text("/pty read pty_demo")
            .await
            .unwrap();
        assert!(
            r_pty_read.reply.contains("PTY_HELLO_42"),
            "{}",
            r_pty_read.reply
        );

        let r_sh_block = state.handle_whatsapp_text("/sh rm -rf /").await.unwrap();
        assert!(
            r_sh_block.reply.contains("Command blocked"),
            "{}",
            r_sh_block.reply
        );

        let r_sh_ok = state
            .handle_whatsapp_text("/sh echo WA_SH_OK")
            .await
            .unwrap();
        assert!(r_sh_ok.reply.contains("WA_SH_OK"), "{}", r_sh_ok.reply);

        let r_kill = state
            .handle_whatsapp_text("/pty kill pty_demo")
            .await
            .unwrap();
        assert!(r_kill.reply.contains("closed"), "{}", r_kill.reply);
        state.pty_hub.kill_all();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn whatsapp_send_enforces_auth_owner_chat_and_forwards_to_sidecar() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            "[slots.gemini-sub]\nkind = \"cli_sub\"\ndriver = \"gemini-cli\"\nmodel_family = \"gemini\"\nmodel = \"default\"\nbinary = \"gemini\"\n",
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            "[global]\nmax_delegation_depth = 2\nmax_review_rounds = 3\ndefault_task_budget_usd = 0.0\n[roles.chat]\nstrategy = \"subscription_first\"\nchain = [\"gemini-sub\"]\n",
        )
        .unwrap();

        let cfg = Config::load(&cfg_dir).unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let mut router = Router::new(cfg, ledger.clone(), Arc::new(MemoryStore::default()))
            .await
            .unwrap();
        register_cli_drivers(&mut router);
        let router = Arc::new(router);
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, mut outbound_rx) = broadcast::channel(16);
        let (tx_shut, mut rx_shut) = watch::channel(false);

        // Verify recover_stale_running_crons marks orphaned RUNNING crons as INTERRUPTED.
        ledger
            .upsert_cron_job(&nexus_ledger::UpsertCronJob {
                cron_id: "crn_orphan",
                name: "orphan-job",
                kind: nexus_protocol::CronKind::Script,
                schedule_expr: "*/5 * * * *",
                timezone: "UTC",
                project_id: None,
                role_profile: "script",
                prompt_template: "",
                script_path: Some("/bin/true"),
                working_dir: None,
                sensitivity: Sensitivity::Standard,
                missed_policy: "skip_missed",
                next_run_at: 100,
                enabled: true,
            })
            .await
            .unwrap();
        assert!(
            ledger
                .claim_cron_run("crn_orphan", "k1", 400, 100)
                .await
                .unwrap()
        );
        assert_eq!(ledger.recover_stale_running_crons(200).await.unwrap(), 1);
        let recovered = ledger.get_cron_job("crn_orphan").await.unwrap().unwrap();
        assert_eq!(recovered.last_status.as_deref(), Some("INTERRUPTED"));

        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger,
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut.clone(),
        };

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let tok = state.dashboard_token.expose().to_owned();
        let app = crate::http::build_http_router(state);
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = rx_shut.changed().await;
                })
                .await;
        });

        async fn raw(addr: std::net::SocketAddr, req: &str) -> String {
            use tokio::io::AsyncReadExt;
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            s.write_all(req.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            let _ =
                tokio::time::timeout(std::time::Duration::from_secs(2), s.read_to_end(&mut buf))
                    .await;
            String::from_utf8_lossy(&buf).into_owned()
        }

        let send = |auth: &str, body: &str| {
            format!(
                "POST /api/v1/whatsapp/send HTTP/1.1\r\nHost: localhost\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        };
        let auth = format!("Authorization: Bearer {tok}\r\n");
        let ok_body = r#"{"chatId":"self_chat","message":"Morning briefing ready"}"#;

        // 1. Missing bearer token -> 401.
        let r1 = raw(addr, &send("", ok_body)).await;
        assert!(r1.starts_with("HTTP/1.1 401"), "{r1}");

        // 2. Third-party chatId -> 403 Forbidden.
        let bad_body = r#"{"chatId":"5500000000000@s.whatsapp.net","message":"hi"}"#;
        let r2 = raw(addr, &send(&auth, bad_body)).await;
        assert!(r2.starts_with("HTTP/1.1 403"), "{r2}");

        // 3. Owner chatId -> 200 OK and sidecar receives JSON-RPC notification.
        let r3 = raw(addr, &send(&auth, ok_body)).await;
        assert!(r3.starts_with("HTTP/1.1 200 OK"), "{r3}");
        assert!(r3.contains("\"messageId\""), "{r3}");
        assert!(r3.contains("\"success\":true"), "{r3}");
        let pushed = outbound_rx.recv().await.unwrap();
        assert!(pushed.contains("whatsapp.send_message"), "{pushed}");
        assert!(pushed.contains("Morning briefing ready"), "{pushed}");

        let _ = tx_shut.send(true);
        let _ = srv.await;
    }

    #[cfg(unix)]
    #[test]
    fn persistent_dashboard_token_reuses_valid_file_rotates_insecure_or_corrupt_and_rejects_symlink()
     {
        let tmp = tempfile::tempdir().unwrap();
        let token_path = tmp.path().join(".daemon-token");

        let first = crate::ipc::load_or_create_dashboard_token(&token_path).unwrap();
        assert!(first.expose().len() >= 32);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&token_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Subsequent boot must reuse the exact same persisted token.
        let second = crate::ipc::load_or_create_dashboard_token(&token_path).unwrap();
        assert_eq!(first.expose(), second.expose());

        // Group/world-readable token file must be rotated (not reused) and restored to 0600.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&token_path, std::fs::Permissions::from_mode(0o644)).unwrap();
            let rotated = crate::ipc::load_or_create_dashboard_token(&token_path).unwrap();
            assert_ne!(rotated.expose(), first.expose());
            let mode = std::fs::metadata(&token_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Invalid UTF-8 bytes must rotate cleanly rather than fail daemon boot.
        std::fs::write(&token_path, [0xffu8, 0xfe, 0x00, 0x80]).unwrap();
        let utf8_rotated = crate::ipc::load_or_create_dashboard_token(&token_path).unwrap();
        assert!(utf8_rotated.expose().len() >= 32);

        // Symlink at token path must be rejected via O_NOFOLLOW.
        #[cfg(unix)]
        {
            let target = tmp.path().join("other");
            std::fs::write(&target, first.expose()).unwrap();
            let link_path = tmp.path().join(".symlink-token");
            std::os::unix::fs::symlink(&target, &link_path).unwrap();
            assert!(crate::ipc::load_or_create_dashboard_token(&link_path).is_err());
        }
    }

    #[tokio::test]
    async fn tailscale_auth_enforces_proxy_secret_csrf_allowlists_and_scoped_session() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            "[slots.gemini-sub]\nkind = \"cli_sub\"\ndriver = \"gemini-cli\"\nmodel_family = \"gemini\"\nmodel = \"default\"\nbinary = \"gemini\"\n",
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            "[global]\nmax_delegation_depth = 2\nmax_review_rounds = 3\ndefault_task_budget_usd = 0.0\n[roles.chat]\nstrategy = \"subscription_first\"\nchain = [\"gemini-sub\"]\n",
        )
        .unwrap();

        let cfg = Config::load(&cfg_dir).unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let mut router = Router::new(cfg, ledger.clone(), Arc::new(MemoryStore::default()))
            .await
            .unwrap();
        register_cli_drivers(&mut router);
        let router = Arc::new(router);

        let proxy_secret = "tsproxy_0123456789abcdef0123456789abcdef";
        let mut policies = PoliciesConfig::default();
        policies.network.tailscale_allowed_users = vec!["owner@example.com".to_owned()];
        policies.network.tailscale_allowed_hosts = vec!["my-mac.tail.ts.net:4747".to_owned()];
        policies.network.tailscale_proxy_secret = Some(proxy_secret.to_owned());

        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let ipc_token = generate_ipc_token();
        let dashboard_token = generate_ipc_token();
        let (outbound_tx, _) = broadcast::channel(16);
        let (tx_shut, mut rx_shut) = watch::channel(false);

        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory_with_whois(|ip| {
                match ip.to_string().as_str() {
                    "100.64.0.10" => Ok(crate::remote::WhoisPeer {
                        login_name: "owner@example.com".to_owned(),
                        addresses: vec![ip],
                    }),
                    "100.64.0.20" => Ok(crate::remote::WhoisPeer {
                        login_name: "other@example.com".to_owned(),
                        addresses: vec![ip],
                    }),
                    _ => Err("peer not found".to_owned()),
                }
            }),
            projects: ProjectsConfig::default(),
            ledger,
            router,
            dlp,
            policies,
            ipc_token: ipc_token.clone(),
            dashboard_token: dashboard_token.clone(),
            outbound_tx,
            shutdown: rx_shut.clone(),
        };

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = crate::http::build_http_router(state.clone());
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = rx_shut.changed().await;
                })
                .await;
        });

        async fn raw(addr: std::net::SocketAddr, req: &str) -> String {
            use tokio::io::AsyncReadExt;
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            s.write_all(req.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            let _ =
                tokio::time::timeout(std::time::Duration::from_secs(2), s.read_to_end(&mut buf))
                    .await;
            String::from_utf8_lossy(&buf).into_owned()
        }

        // 0. Direct call without proxy secret or with wrong secret is rejected.
        let r_no_secret = raw(
            addr,
            "POST /api/v1/auth/tailscale HTTP/1.1\r\nHost: 127.0.0.1:4747\r\nX-Theonebot-Auth: tailscale\r\nX-Forwarded-Proto: https\r\nX-Forwarded-For: 100.64.0.10\r\nX-Forwarded-Host: my-mac.tail.ts.net:4747\r\nTailscale-User-Login: owner@example.com\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(r_no_secret.starts_with("HTTP/1.1 404"), "{r_no_secret}");

        let r_bad_secret = raw(
            addr,
            "POST /api/v1/auth/tailscale/wrong-secret-0123456789abcdef0123456789 HTTP/1.1\r\nHost: 127.0.0.1:4747\r\nX-Theonebot-Auth: tailscale\r\nX-Forwarded-Proto: https\r\nX-Forwarded-For: 100.64.0.10\r\nX-Forwarded-Host: my-mac.tail.ts.net:4747\r\nTailscale-User-Login: owner@example.com\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert!(r_bad_secret.starts_with("HTTP/1.1 401"), "{r_bad_secret}");

        // 1. Missing custom anti-CSRF header -> 403.
        let r_no_hdr = raw(
            addr,
            &format!(
                "POST /api/v1/auth/tailscale/{proxy_secret} HTTP/1.1\r\nHost: 127.0.0.1:4747\r\nX-Forwarded-Proto: https\r\nX-Forwarded-For: 100.64.0.10\r\nX-Forwarded-Host: my-mac.tail.ts.net:4747\r\nTailscale-User-Login: owner@example.com\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(r_no_hdr.starts_with("HTTP/1.1 403"), "{r_no_hdr}");

        // 2. Cross-site Sec-Fetch-Site -> 403.
        let r_cross = raw(
            addr,
            &format!(
                "POST /api/v1/auth/tailscale/{proxy_secret} HTTP/1.1\r\nHost: 127.0.0.1:4747\r\nX-Theonebot-Auth: tailscale\r\nSec-Fetch-Site: cross-site\r\nX-Forwarded-Proto: https\r\nX-Forwarded-For: 100.64.0.10\r\nX-Forwarded-Host: my-mac.tail.ts.net:4747\r\nTailscale-User-Login: owner@example.com\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(r_cross.starts_with("HTTP/1.1 403"), "{r_cross}");

        // 3. Non-tailnet IP -> 401.
        let r_bad_ip = raw(
            addr,
            &format!(
                "POST /api/v1/auth/tailscale/{proxy_secret} HTTP/1.1\r\nHost: 127.0.0.1:4747\r\nX-Theonebot-Auth: tailscale\r\nX-Forwarded-Proto: https\r\nX-Forwarded-For: 192.168.1.50\r\nX-Forwarded-Host: my-mac.tail.ts.net:4747\r\nTailscale-User-Login: owner@example.com\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(r_bad_ip.starts_with("HTTP/1.1 401"), "{r_bad_ip}");

        // 4. Disallowed user -> 401.
        let r_bad_user = raw(
            addr,
            &format!(
                "POST /api/v1/auth/tailscale/{proxy_secret} HTTP/1.1\r\nHost: 127.0.0.1:4747\r\nX-Theonebot-Auth: tailscale\r\nX-Forwarded-Proto: https\r\nX-Forwarded-For: 100.64.0.10\r\nX-Forwarded-Host: my-mac.tail.ts.net:4747\r\nTailscale-User-Login: intruder@example.com\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(r_bad_user.starts_with("HTTP/1.1 401"), "{r_bad_user}");

        // 5. Origin mismatch -> 403.
        let r_bad_origin = raw(
            addr,
            &format!(
                "POST /api/v1/auth/tailscale/{proxy_secret} HTTP/1.1\r\nHost: 127.0.0.1:4747\r\nX-Theonebot-Auth: tailscale\r\nOrigin: https://evil.example\r\nX-Forwarded-Proto: https\r\nX-Forwarded-For: 100.64.0.10\r\nX-Forwarded-Host: my-mac.tail.ts.net:4747\r\nTailscale-User-Login: owner@example.com\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(r_bad_origin.starts_with("HTTP/1.1 403"), "{r_bad_origin}");

        // 5b. Peer IP whose whois owner differs from Tailscale-User-Login -> 401.
        let r_whois_mismatch = raw(
            addr,
            &format!(
                "POST /api/v1/auth/tailscale/{proxy_secret} HTTP/1.1\r\nHost: 127.0.0.1:4747\r\nX-Theonebot-Auth: tailscale\r\nSec-Fetch-Site: same-origin\r\nOrigin: https://my-mac.tail.ts.net:4747\r\nX-Forwarded-Proto: https\r\nX-Forwarded-For: 100.64.0.20\r\nX-Forwarded-Host: my-mac.tail.ts.net:4747\r\nTailscale-User-Login: owner@example.com\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(
            r_whois_mismatch.starts_with("HTTP/1.1 401"),
            "{r_whois_mismatch}"
        );

        // 5c. Unknown tailnet IP rejected by whois -> 401.
        let r_whois_unknown = raw(
            addr,
            &format!(
                "POST /api/v1/auth/tailscale/{proxy_secret} HTTP/1.1\r\nHost: 127.0.0.1:4747\r\nX-Theonebot-Auth: tailscale\r\nSec-Fetch-Site: same-origin\r\nOrigin: https://my-mac.tail.ts.net:4747\r\nX-Forwarded-Proto: https\r\nX-Forwarded-For: 100.64.0.99\r\nX-Forwarded-Host: my-mac.tail.ts.net:4747\r\nTailscale-User-Login: owner@example.com\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(
            r_whois_unknown.starts_with("HTTP/1.1 401"),
            "{r_whois_unknown}"
        );

        // 6. Valid Tailscale Serve request -> 200 with Cache-Control: no-store and scoped `tsess_*` token.
        let r_ok = raw(
            addr,
            &format!(
                "POST /api/v1/auth/tailscale/{proxy_secret} HTTP/1.1\r\nHost: 127.0.0.1:4747\r\nX-Theonebot-Auth: tailscale\r\nSec-Fetch-Site: same-origin\r\nOrigin: https://my-mac.tail.ts.net:4747\r\nX-Forwarded-Proto: https\r\nX-Forwarded-For: 100.64.0.10\r\nX-Forwarded-Host: my-mac.tail.ts.net:4747\r\nTailscale-User-Login: Owner@Example.com\r\nTailscale-User-Name: Owner\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(r_ok.starts_with("HTTP/1.1 200 OK"), "{r_ok}");
        assert!(
            r_ok.to_ascii_lowercase()
                .contains("cache-control: no-store"),
            "{r_ok}"
        );
        let body = r_ok.split("\r\n\r\n").nth(1).unwrap();
        let v: Value = serde_json::from_str(body).unwrap();
        let ts_tok = v["token"].as_str().unwrap();
        assert!(ts_tok.starts_with("tsess_"), "{ts_tok}");
        assert_ne!(ts_tok, dashboard_token.expose());
        assert_eq!(v["via"], json!("tailscale"));

        // Ephemeral IPC token must NOT be accepted on HTTP Bearer endpoints.
        let r_ipc_rejected = raw(
            addr,
            &format!(
                "GET /api/v1/slots HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
                ipc_token.expose()
            ),
        )
        .await;
        assert!(
            r_ipc_rejected.starts_with("HTTP/1.1 401"),
            "{r_ipc_rejected}"
        );

        // Returned scoped Tailscale session token authenticates protected routes.
        let r_slots = raw(
            addr,
            &format!(
                "GET /api/v1/slots HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {ts_tok}\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(r_slots.starts_with("HTTP/1.1 200 OK"), "{r_slots}");

        let _ = tx_shut.send(true);
        let _ = srv.await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ipc_concurrent_requests_and_notifications_not_blocked_by_slow_turn() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let slow_bin = tmp.path().join("slow-agy.sh");
        std::fs::write(
            &slow_bin,
            "#!/bin/sh\nsleep 1\nprintf '{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"slow-ok\"}}\\n'\n",
        )
        .unwrap();
        let mut perms = std::fs::metadata(&slow_bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&slow_bin, perms).unwrap();

        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                r#"
[slots.slow-sub]
kind = "cli_sub"
driver = "antigravity-cli"
model_family = "gemini"
model = "gemini-4-neon-high"
binary = "{}"
"#,
                slow_bin.display()
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "subscription_first"
chain = ["slow-sub"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _) = broadcast::channel(16);
        let (tx_shut, rx_shut) = watch::channel(false);
        let policy = PolicyEngine::new(policies.clone());
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();
        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger,
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token.clone(),
            outbound_tx: outbound_tx.clone(),
            shutdown: rx_shut.clone(),
        };

        let sock = tmp.path().join("sockets/nexus.sock");
        let sock_c = sock.clone();
        let probe = state.clone();
        let srv = tokio::spawn(async move { serve_ipc(&sock_c, state, rx_shut).await });
        for _ in 0..40 {
            if sock.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }

        let s = UnixStream::connect(&sock).await.unwrap();
        let (rh, mut wh) = s.into_split();
        let mut r = BufReader::new(rh);
        let hello = json!({
            "jsonrpc": "2.0",
            "id": "1",
            "method": "ipc.hello",
            "params": { "token": token.expose(), "client": "test-wa" }
        });
        wh.write_all(format!("{hello}\n").as_bytes()).await.unwrap();
        let mut line = String::new();
        r.read_line(&mut line).await.unwrap();
        assert!(line.contains("\"ok\":true"), "{line}");

        // Send two prose turns back-to-back, plus a fast 0-token `/help` and a push notification,
        // then half-close our write side to verify FIFO turn order and EOF response draining.
        let slow_1 = json!({
            "jsonrpc": "2.0",
            "id": "slow_1",
            "method": "whatsapp.incoming",
            "params": { "text": "hello first" }
        });
        let slow_2 = json!({
            "jsonrpc": "2.0",
            "id": "slow_2",
            "method": "whatsapp.incoming",
            "params": { "text": "hello second" }
        });
        let fast_req = json!({
            "jsonrpc": "2.0",
            "id": "fast_2",
            "method": "whatsapp.incoming",
            "params": { "text": "/help" }
        });
        wh.write_all(format!("{slow_1}\n{slow_2}\n{fast_req}\n").as_bytes())
            .await
            .unwrap();
        let _ = outbound_tx.send(
            json!({
                "jsonrpc": "2.0",
                "method": "whatsapp.send_message",
                "params": { "text": "push-alert" }
            })
            .to_string(),
        );

        // `/help` and push notification must arrive well before the 1s slow turns complete.
        // `slow_2` arrives while `slow_1` runs: it is either steered into the running turn
        // (immediate 📥 ack) or, if `slow_1` had not started yet, answered after it.
        let mut got_fast = false;
        let mut got_push = false;
        let mut chat_order = Vec::new();
        let mut slow_2_steered = false;
        let fast_deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(700);
        let mut half_closed = false;
        while !(got_fast && got_push && chat_order.len() + usize::from(slow_2_steered) == 2) {
            if got_fast && got_push && !half_closed {
                // Half-close write side while prose turns are in flight: replies must still drain.
                wh.shutdown().await.unwrap();
                half_closed = true;
            }
            line.clear();
            tokio::time::timeout(std::time::Duration::from_secs(5), r.read_line(&mut line))
                .await
                .unwrap()
                .unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            let id = v.get("id").and_then(Value::as_str).map(str::to_owned);
            if id.as_deref() == Some("fast_2") {
                assert!(tokio::time::Instant::now() < fast_deadline);
                got_fast = true;
            } else if v.get("method").and_then(Value::as_str) == Some("whatsapp.send_message") {
                if v["params"]["text"].as_str() == Some("push-alert") {
                    assert!(tokio::time::Instant::now() < fast_deadline);
                    got_push = true;
                }
            } else if let Some(id) = id {
                let reply = v["result"]["reply"].as_str().unwrap_or_default().to_owned();
                if id == "slow_2" && reply.starts_with("📥") && !slow_2_steered {
                    slow_2_steered = true;
                } else {
                    assert_eq!(reply, "slow-ok", "{v}");
                    chat_order.push(id);
                }
            }
        }
        if !half_closed {
            wh.shutdown().await.unwrap();
        }
        if slow_2_steered {
            // Exactly one slow turn ran to completion; the other was steered into it.
            assert_eq!(chat_order, vec!["slow_1"]);
        } else {
            assert_eq!(chat_order, vec!["slow_1", "slow_2"]);
        }

        // A message that comes once a turn has started joins it at once.
        let pause = std::time::Duration::from_millis(20);
        let thread = probe.active_whatsapp_thread().await.unwrap();
        let busy = || crate::agent::thread_turn_busy(&probe, &thread);
        while busy() {
            tokio::time::sleep(pause).await;
        }
        let (rh, mut wh) = UnixStream::connect(&sock).await.unwrap().into_split();
        let mut r = BufReader::new(rh).lines();
        wh.write_all(format!("{hello}\n{slow_1}\n").as_bytes())
            .await
            .unwrap();
        while !busy() {
            tokio::time::sleep(pause).await;
        }
        tokio::time::sleep(pause).await;
        wh.write_all(format!("{slow_2}\n").as_bytes())
            .await
            .unwrap();
        let first = loop {
            let line = r.next_line().await.unwrap().unwrap();
            if line.contains("slow_") {
                break line;
            }
        };
        assert!(first.contains("slow_2") && first.contains("📥"), "{first}");

        let _ = tx_shut.send(true);
        let _ = srv.await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn autonomous_agent_loop_executes_tools_suspends_on_tier2_and_resumes_after_approval() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let home_dir = std::env::var("HOME").expect("HOME must be set");
        let counter_file = tmp.path().join("step_counter");
        let mock_bin = tmp.path().join("mock-agent.sh");

        // 3-step mock CLI:
        // Step 1: emits Tier 1 `memory.remember`
        // Step 2: emits Tier 2 `shell.exec` outside worktree (cwd=$HOME) -> pauses for approval
        // Step 3: after approval resumes, verifies `APPROVED_EXEC_OK` and responds cleanly.
        let script = format!(
            r#"#!/bin/sh
COUNTER="{counter}"
STEP=0
if [ -f "$COUNTER" ]; then STEP=$(cat "$COUNTER"); fi
STEP=$((STEP + 1))
echo "$STEP" > "$COUNTER"
if [ "$STEP" -eq 1 ]; then
  cat <<'EOF'
{{"event":"result","result":{{"status":"SUCCESS","response":"<nexus_tool>{{\"name\":\"memory.remember\",\"args\":{{\"fact\":\"autonomy_loop_fact_ok\"}}}}</nexus_tool>"}}}}
EOF
elif [ "$STEP" -eq 2 ]; then
  cat <<EOF
{{"event":"result","result":{{"status":"SUCCESS","response":"<nexus_tool>{{\"name\":\"shell.exec\",\"args\":{{\"command\":\"sh -c 'echo APPROVED_EXEC_OK'\",\"cwd\":\"{home}\"}}}}</nexus_tool>"}}}}
EOF
else
  cat <<'EOF'
{{"event":"result","result":{{"status":"SUCCESS","response":"Missão autônoma concluída após aprovação!"}}}}
EOF
fi
"#,
            counter = counter_file.display(),
            home = home_dir
        );
        std::fs::write(&mock_bin, script).unwrap();
        let mut perms = std::fs::metadata(&mock_bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&mock_bin, perms).unwrap();

        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                r#"
[slots.mock-a]
kind = "cli_sub"
driver = "antigravity-cli"
model_family = "gemini"
model = "gemini-4-neon-high"
binary = "{}"
quota_pool = "pool-a"
weight = 1
"#,
                mock_bin.display()
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "dilute_quota"
chain = ["mock-a"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, mut outbound_rx) = broadcast::channel(16);
        let (_tx_shut, rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut,
        };

        let thread = state.active_whatsapp_thread().await.unwrap();
        let outcome = crate::agent::run_autonomous_task(
            &state,
            crate::agent::AgentRunRequest {
                existing_task_id: None,
                root_task_id: None,
                depth: 0,
                thread_id: Some(thread.clone()),
                role: "chat".to_owned(),
                explicit_slots: Vec::new(),
                objective: "Salve o fato e rode o comando fora do worktree".to_owned(),
                autonomy: nexus_protocol::AutonomyMode::Balanced,
                max_steps: 6,
                goal_id: None,
                notify_whatsapp: true,
                persist_to_thread: true,
            },
        )
        .await
        .unwrap();

        // Step 1 saved fact into MEMORY.md, Step 2 paused on Tier 2 approval.
        assert!(
            state
                .memory
                .curated()
                .read_memory()
                .unwrap()
                .contains("autonomy_loop_fact_ok")
        );
        let approval_id = outcome
            .waiting_approval_id
            .expect("must suspend on Tier 2 shell.exec outside worktree");
        let task = ledger.get_task(&outcome.task_id).await.unwrap().unwrap();
        assert_eq!(task.status, TaskStatus::WaitingApproval);

        // Drain the approval push notification.
        let _ = outbound_rx.try_recv();

        // Approve -> daemon executes shell.exec and resumes agent loop to completion!
        let (ok, msg) = crate::agent::decide_and_execute_approval(
            &state,
            &approval_id,
            nexus_protocol::ApprovalDecision::Approved,
            "whatsapp",
        )
        .await
        .unwrap();
        assert!(ok, "{msg}");
        assert!(msg.contains("APPROVED"), "{msg}");

        // Wait for background continuation to finish.
        for _ in 0..80 {
            let t = ledger.get_task(&outcome.task_id).await.unwrap().unwrap();
            if t.status == TaskStatus::Done {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let final_task = ledger.get_task(&outcome.task_id).await.unwrap().unwrap();
        assert_eq!(final_task.status, TaskStatus::Done);

        let ap = ledger.get_approval(&approval_id).await.unwrap().unwrap();
        assert_eq!(ap.execution_status, "DONE");
        assert!(
            ap.execution_result
                .as_deref()
                .unwrap_or("")
                .contains("APPROVED_EXEC_OK"),
            "{:?}",
            ap.execution_result
        );

        let msgs = ledger.thread_messages_since(&thread, 0).await.unwrap();
        assert!(
            msgs.iter()
                .any(|m| m.content.contains("Missão autônoma concluída")),
            "{msgs:?}"
        );
    }

    #[tokio::test]
    async fn resumable_git_merge_approval_merges_branch_and_cleans_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        let repo_dir = tmp.path().join("repo");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let git = |args: &[&str]| {
            let st = std::process::Command::new("git")
                .args(args)
                .current_dir(&repo_dir)
                .status()
                .unwrap();
            assert!(st.success(), "git {args:?} failed");
        };
        git(&["init"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "core.autocrlf", "false"]);
        std::fs::write(repo_dir.join("base.txt"), "v1\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "init"]);

        let worktrees_root = tmp.path().join("worktrees");
        let wm = WorktreeManager::new(worktrees_root.clone());
        let wt = wm.create(&repo_dir, "tsk_merge_live").await.unwrap();
        std::fs::write(wt.worktree_path.join("merged.txt"), "landed!\n").unwrap();
        WorktreeManager::commit_all(&wt.worktree_path, "add merged.txt")
            .await
            .unwrap();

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
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "subscription_first"
chain = ["gemini-sub"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _) = broadcast::channel(16);
        let (_tx_shut, rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        ledger
            .insert_task(&NewTask {
                task_id: "tsk_merge_live",
                root_task_id: "tsk_merge_live",
                parent_task_id: None,
                role: "coder",
                objective: "add merged.txt",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        let cp = nexus_orchestrator::TaskCheckpoint {
            stage: nexus_orchestrator::PipelineStage::AwaitingMergeApproval,
            round: 1,
            repo_path: repo_dir.to_string_lossy().into_owned(),
            base_sha: wt.base_sha.clone(),
            worktree_path: Some(wt.worktree_path.to_string_lossy().into_owned()),
            branch_name: Some(wt.branch_name.clone()),
            author_slot: Some("gemini-sub".to_owned()),
            author_family: Some("gemini".to_owned()),
            reviewer_slot: None,
            require_merge_approval: true,
            approved_head_sha: None,
            target_branch: None,
            last_feedback: None,
            coder_session: None,
            interruptions: 0,
            last_review: None,
            earlier_authors: Vec::new(),
            approved_tree: None,
        };
        let cp_json = serde_json::to_string(&cp).unwrap();
        ledger
            .save_checkpoint_with_approval_payload(
                "tsk_merge_live",
                4,
                &cp_json,
                &NewApproval {
                    approval_id: "apr_merge_1",
                    task_id: "tsk_merge_live",
                    tool_name: "git.merge_main",
                    action_summary: "merge branch",
                    args_redacted: &wt.branch_name,
                    risk_reason: "Tier 2 merge",
                },
                Some(&cp_json),
                r#"{"approval_id":"apr_merge_1"}"#,
            )
            .await
            .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(worktrees_root.clone()),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(worktrees_root),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut,
        };

        let (ok, msg) = crate::agent::decide_and_execute_approval(
            &state,
            "apr_merge_1",
            nexus_protocol::ApprovalDecision::Approved,
            "dashboard",
        )
        .await
        .unwrap();
        assert!(ok, "{msg}");
        assert!(msg.contains("APPROVED"), "{msg}");
        assert_eq!(
            std::fs::read_to_string(repo_dir.join("merged.txt")).unwrap(),
            "landed!\n"
        );
        assert!(!wt.worktree_path.exists());
        assert_eq!(
            ledger
                .get_task("tsk_merge_live")
                .await
                .unwrap()
                .unwrap()
                .status,
            TaskStatus::Done
        );
        assert_eq!(
            ledger
                .get_approval("apr_merge_1")
                .await
                .unwrap()
                .unwrap()
                .execution_status,
            "DONE"
        );
    }

    #[tokio::test]
    async fn goals_triggers_scoped_grants_and_slots_dilution_endpoints() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            r#"
[slots.pool-one]
kind = "cli_sub"
driver = "gemini-cli"
model_family = "gemini"
model = "default"
binary = "gemini"
quota_pool = "antigravity-gemini"
weight = 2
window_5h_call_cap = 50
"#,
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "dilute_quota"
chain = ["pool-one"]
[roles.automation]
strategy = "dilute_quota"
chain = ["pool-one"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _) = broadcast::channel(16);
        let (tx_shut, mut rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();
        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token.clone(),
            outbound_tx,
            shutdown: rx_shut.clone(),
        };

        // Scoped `/auto` grant + `/goal` + `/dilution` via WhatsApp slash commands.
        let grant_res = state
            .handle_whatsapp_text("/auto browser.* 30m")
            .await
            .unwrap();
        assert!(grant_res.zero_token);
        assert!(grant_res.reply.contains("browser.*"), "{}", grant_res.reply);
        let goal_res = state
            .handle_whatsapp_text("/goal Monitorar deploy prod")
            .await
            .unwrap();
        assert!(goal_res.zero_token);
        assert!(
            goal_res.reply.contains("Autonomous goal"),
            "{}",
            goal_res.reply
        );
        let dil_res = state.handle_whatsapp_text("/dilution").await.unwrap();
        assert!(dil_res.zero_token);
        assert!(
            dil_res.reply.contains("antigravity-gemini"),
            "{}",
            dil_res.reply
        );

        // Verify HTTP `/api/v1/slots`, `/api/v1/goals`, `/api/v1/triggers`.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = crate::http::build_http_router(state.clone());
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = rx_shut.changed().await;
                })
                .await;
        });

        async fn req_json(
            addr: std::net::SocketAddr,
            token: &str,
            method: &str,
            path: &str,
            body: Option<&str>,
        ) -> (String, Value) {
            use tokio::io::AsyncReadExt;
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            let raw = match body {
                Some(b) => format!(
                    "{method} {path} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                    b.len()
                ),
                None => format!(
                    "{method} {path} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
                ),
            };
            s.write_all(raw.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).await.unwrap();
            let resp = String::from_utf8_lossy(&buf).into_owned();
            let (head, body_part) = resp.split_once("\r\n\r\n").unwrap();
            (
                head.to_owned(),
                serde_json::from_str(body_part).unwrap_or(Value::Null),
            )
        }

        let (head, slots_v) = req_json(addr, token.expose(), "GET", "/api/v1/slots", None).await;
        assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
        assert_eq!(slots_v["slots"][0]["quota_pool"], "antigravity-gemini");
        assert_eq!(slots_v["pools"][0]["quota_pool"], "antigravity-gemini");

        let (head, quotas_v) = req_json(addr, token.expose(), "GET", "/api/v1/quotas", None).await;
        assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
        assert!(quotas_v["quotas"].is_array(), "{quotas_v}");

        let (head, goals_v) = req_json(addr, token.expose(), "GET", "/api/v1/goals", None).await;
        assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
        assert_eq!(goals_v["goals"].as_array().unwrap().len(), 1);

        let create_trg =
            r#"{"name":"ci-hook","kind":"webhook","action_prompt":"Analyze CI alert"}"#;
        let (head, trg_v) = req_json(
            addr,
            token.expose(),
            "POST",
            "/api/v1/triggers",
            Some(create_trg),
        )
        .await;
        assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
        assert!(trg_v["trigger_id"].as_str().unwrap().starts_with("trg_"));

        let _ = tx_shut.send(true);
        let _ = srv.await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn suspended_quota_persists_full_loop_state_and_auto_resumes_on_sweep() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let counter_file = tmp.path().join("quota_step_counter");
        let prompt_log = tmp.path().join("resumed_prompt.txt");
        let mock_bin = tmp.path().join("mock-quota-agent.sh");

        // Call 1: runs Tier 1 `memory.remember`
        // Call 2: simulates 429 rate-limit quota exhaustion -> router enters COOLDOWN + task hibernates
        // Call 3 (after sweep wakes task): verifies transcript kept step 1 result and finishes cleanly
        let script = format!(
            r#"#!/bin/sh
COUNTER="{counter}"
PROMPT_LOG="{prompt_log}"
STEP=0
if [ -f "$COUNTER" ]; then STEP=$(cat "$COUNTER"); fi
STEP=$((STEP + 1))
echo "$STEP" > "$COUNTER"
BODY="$*"
if [ "$STEP" -eq 1 ]; then
  cat <<'EOF'
{{"event":"result","result":{{"status":"SUCCESS","response":"<nexus_tool>{{\"name\":\"memory.remember\",\"args\":{{\"fact\":\"before_quota_hibernation_ok\"}}}}</nexus_tool>"}}}}
EOF
elif [ "$STEP" -eq 2 ]; then
  echo "HTTP 429 rate limit exceeded; retry after 60s" >&2
  exit 1
else
  printf '%s' "$BODY" > "$PROMPT_LOG"
  cat <<'EOF'
{{"event":"result","result":{{"status":"SUCCESS","response":"Retomado após liberação de cota!"}}}}
EOF
fi
"#,
            counter = counter_file.display(),
            prompt_log = prompt_log.display(),
        );
        std::fs::write(&mock_bin, script).unwrap();
        let mut perms = std::fs::metadata(&mock_bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&mock_bin, perms).unwrap();

        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                r#"
[slots.mock-q]
kind = "cli_sub"
driver = "antigravity-cli"
model_family = "gemini"
model = "gemini-4-neon-high"
binary = "{}"
quota_pool = "pool-q"
weight = 1
"#,
                mock_bin.display()
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "dilute_quota"
chain = ["mock-q"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, mut outbound_rx) = broadcast::channel(16);
        let (_tx_shut, rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut,
        };

        let thread = state.active_whatsapp_thread().await.unwrap();
        let outcome = crate::agent::run_autonomous_task(
            &state,
            crate::agent::AgentRunRequest {
                existing_task_id: None,
                root_task_id: None,
                depth: 0,
                thread_id: Some(thread.clone()),
                role: "chat".to_owned(),
                explicit_slots: Vec::new(),
                objective: "Salve o fato e finalize após cota".to_owned(),
                autonomy: nexus_protocol::AutonomyMode::Balanced,
                max_steps: 6,
                goal_id: None,
                notify_whatsapp: true,
                persist_to_thread: true,
            },
        )
        .await
        .unwrap();

        let resume_at = outcome
            .suspended_resume_at
            .expect("must hibernate in SUSPENDED_QUOTA with retry_at");
        assert!(outcome.is_paused());

        let paused_task = ledger.get_task(&outcome.task_id).await.unwrap().unwrap();
        assert_eq!(paused_task.status, TaskStatus::SuspendedQuota);
        assert_eq!(paused_task.resume_at, Some(resume_at));
        let cp: crate::agent::AgentQuotaCheckpoint =
            serde_json::from_str(paused_task.checkpoint_json.as_deref().unwrap()).unwrap();
        assert_eq!(cp.kind, "agent_quota_suspended");
        assert_eq!(cp.loop_state.step, 1);
        assert!(
            cp.loop_state
                .transcript
                .iter()
                .any(|t| t.content.contains("memory.remember")),
            "{:?}",
            cp.loop_state.transcript
        );

        // Sweep before `resume_at` must NOT resume early.
        assert_eq!(
            crate::agent::sweep_recoverable_agents_at(&state, resume_at - 1).await,
            0
        );

        // Cooldown expires -> sweep atomically claims and resumes from serialized LoopState!
        ledger
            .reset_slot("mock-q", crate::state::now_secs())
            .await
            .unwrap();
        assert_eq!(
            crate::agent::sweep_recoverable_agents_at(&state, resume_at + 1).await,
            1
        );

        for _ in 0..80 {
            let t = ledger.get_task(&outcome.task_id).await.unwrap().unwrap();
            if t.status == TaskStatus::Done {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let done_task = ledger.get_task(&outcome.task_id).await.unwrap().unwrap();
        assert_eq!(done_task.status, TaskStatus::Done);

        // Verify resumed LLM turn received the full preserved transcript from step 1!
        let seen_prompt = std::fs::read_to_string(&prompt_log).unwrap();
        assert!(
            seen_prompt.contains("before_quota_hibernation_ok")
                && seen_prompt.contains("Fact saved to MEMORY.md"),
            "{seen_prompt}"
        );

        let msgs = ledger.thread_messages_since(&thread, 0).await.unwrap();
        assert!(
            msgs.iter()
                .any(|m| m.content.contains("Retomado após liberação de cota")),
            "{msgs:?}"
        );
        let notif = tokio::time::timeout(std::time::Duration::from_secs(2), outbound_rx.recv())
            .await
            .expect("expected WhatsApp completion notification")
            .unwrap();
        assert!(notif.contains("Retomado após liberação de cota"), "{notif}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn delegated_subagent_paused_on_tier2_resumes_parent_on_approve_and_reject() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let home_dir = std::env::var("HOME").expect("HOME must be set");
        let counter_file = tmp.path().join("del_step_counter");
        let parent_resume_log = tmp.path().join("parent_resume_prompt.txt");
        let reject_resume_log = tmp.path().join("reject_resume_prompt.txt");
        let mock_bin = tmp.path().join("mock-delegate-agent.sh");

        // Flow A (calls 1..4):
        //   1 (Parent): calls `agent.delegate`
        //   2 (Child): calls Tier 2 `shell.exec` -> child WAITING_APPROVAL, parent WAITING_CHILDREN
        //   3 (Child after /approve): verifies APPROVED output -> replies "CHILD_APPROVED_PAYLOAD"
        //   4 (Parent auto-resumed): verifies stdin received "CHILD_APPROVED_PAYLOAD" -> replies "PARENT_SYNTH_DONE"
        // Flow B (calls 5..7):
        //   5 (Parent): calls `agent.delegate`
        //   6 (Child): calls Tier 2 `shell.exec` -> user runs /reject
        //   7 (Parent auto-resumed): verifies stdin received CANCELLED notice -> replies "PARENT_HANDLED_REJECT"
        let script = format!(
            r#"#!/bin/sh
COUNTER="{counter}"
STEP=0
if [ -f "$COUNTER" ]; then STEP=$(cat "$COUNTER"); fi
STEP=$((STEP + 1))
echo "$STEP" > "$COUNTER"
BODY="$*"
case "$STEP" in
  1)
    cat <<'EOF'
{{"event":"result","result":{{"status":"SUCCESS","response":"<nexus_tool>{{\"name\":\"agent.delegate\",\"args\":{{\"role\":\"small_task\",\"objective\":\"Execute privileged check\"}}}}</nexus_tool>"}}}}
EOF
    ;;
  2)
    cat <<EOF
{{"event":"result","result":{{"status":"SUCCESS","response":"<nexus_tool>{{\"name\":\"shell.exec\",\"args\":{{\"command\":\"sh -c 'echo DELEGATE_TIER2_OK'\",\"cwd\":\"{home}\"}}}}</nexus_tool>"}}}}
EOF
    ;;
  3)
    printf '%s' "$BODY" | grep -q "DELEGATE_TIER2_OK" || exit 2
    cat <<'EOF'
{{"event":"result","result":{{"status":"SUCCESS","response":"CHILD_APPROVED_PAYLOAD"}}}}
EOF
    ;;
  4)
    printf '%s' "$BODY" > "{parent_log}"
    cat <<'EOF'
{{"event":"result","result":{{"status":"SUCCESS","response":"PARENT_SYNTH_DONE"}}}}
EOF
    ;;
  5)
    cat <<'EOF'
{{"event":"result","result":{{"status":"SUCCESS","response":"<nexus_tool>{{\"name\":\"agent.delegate\",\"args\":{{\"role\":\"small_task\",\"objective\":\"Execute rejected check\"}}}}</nexus_tool>"}}}}
EOF
    ;;
  6)
    cat <<EOF
{{"event":"result","result":{{"status":"SUCCESS","response":"<nexus_tool>{{\"name\":\"shell.exec\",\"args\":{{\"command\":\"sh -c 'echo SHOULD_NOT_RUN'\",\"cwd\":\"{home}\"}}}}</nexus_tool>"}}}}
EOF
    ;;
  *)
    printf '%s' "$BODY" > "{reject_log}"
    cat <<'EOF'
{{"event":"result","result":{{"status":"SUCCESS","response":"PARENT_HANDLED_REJECT"}}}}
EOF
    ;;
esac
"#,
            counter = counter_file.display(),
            home = home_dir,
            parent_log = parent_resume_log.display(),
            reject_log = reject_resume_log.display(),
        );
        std::fs::write(&mock_bin, script).unwrap();
        let mut perms = std::fs::metadata(&mock_bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&mock_bin, perms).unwrap();

        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                r#"
[slots.mock-d]
kind = "cli_sub"
driver = "antigravity-cli"
model_family = "gemini"
model = "gemini-4-neon-high"
binary = "{}"
quota_pool = "pool-d"
weight = 1
"#,
                mock_bin.display()
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "dilute_quota"
chain = ["mock-d"]
[roles.small_task]
strategy = "dilute_quota"
chain = ["mock-d"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, mut outbound_rx) = broadcast::channel(32);
        let (_tx_shut, rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut,
        };

        let thread = state.active_whatsapp_thread().await.unwrap();

        // --- Flow A: Approve child's Tier 2 action -> child completes -> parent auto-resumes!
        let parent_out = crate::agent::run_autonomous_task(
            &state,
            crate::agent::AgentRunRequest {
                existing_task_id: None,
                root_task_id: None,
                depth: 0,
                thread_id: Some(thread.clone()),
                role: "chat".to_owned(),
                explicit_slots: Vec::new(),
                objective: "Delegue o check privilegiado".to_owned(),
                autonomy: nexus_protocol::AutonomyMode::Balanced,
                max_steps: 6,
                goal_id: None,
                notify_whatsapp: true,
                persist_to_thread: true,
            },
        )
        .await
        .unwrap();

        assert!(parent_out.waiting_children);
        let apr_id = parent_out
            .waiting_approval_id
            .clone()
            .expect("parent outcome must surface child approval_id");
        let parent_task = ledger.get_task(&parent_out.task_id).await.unwrap().unwrap();
        assert_eq!(parent_task.status, TaskStatus::WaitingChildren);

        let children = ledger.list_child_tasks(&parent_out.task_id).await.unwrap();
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].status, TaskStatus::WaitingApproval);

        // Drain approval notification before approving.
        while outbound_rx.try_recv().is_ok() {}

        let (ok, msg) = crate::agent::decide_and_execute_approval(
            &state,
            &apr_id,
            nexus_protocol::ApprovalDecision::Approved,
            "whatsapp",
        )
        .await
        .unwrap();
        assert!(ok, "{msg}");

        for _ in 0..80 {
            let t = ledger.get_task(&parent_out.task_id).await.unwrap().unwrap();
            if t.status == TaskStatus::Done {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(
            ledger
                .get_task(&children[0].task_id)
                .await
                .unwrap()
                .unwrap()
                .status,
            TaskStatus::Done
        );
        assert_eq!(
            ledger
                .get_task(&parent_out.task_id)
                .await
                .unwrap()
                .unwrap()
                .status,
            TaskStatus::Done
        );

        let parent_prompt = std::fs::read_to_string(&parent_resume_log).unwrap();
        assert!(
            parent_prompt.contains("CHILD_APPROVED_PAYLOAD"),
            "{parent_prompt}"
        );
        let msgs = ledger.thread_messages_since(&thread, 0).await.unwrap();
        assert!(
            msgs.iter().any(|m| m.content.contains("PARENT_SYNTH_DONE")),
            "{msgs:?}"
        );

        let mut wa_notifs = Vec::new();
        if let Ok(Ok(first)) =
            tokio::time::timeout(std::time::Duration::from_secs(2), outbound_rx.recv()).await
        {
            wa_notifs.push(first);
        }
        while let Ok(n) = outbound_rx.try_recv() {
            wa_notifs.push(n);
        }
        assert!(
            wa_notifs.iter().any(|n| n.contains("PARENT_SYNTH_DONE")),
            "{wa_notifs:?}"
        );
        assert!(
            !wa_notifs
                .iter()
                .any(|n| n.contains("CHILD_APPROVED_PAYLOAD")),
            "child must hand off to parent without duplicate WhatsApp completion: {wa_notifs:?}"
        );

        // --- Flow B: Reject child's Tier 2 action -> child CANCELLED -> parent wakes & finishes!
        let parent_b = crate::agent::run_autonomous_task(
            &state,
            crate::agent::AgentRunRequest {
                existing_task_id: None,
                root_task_id: None,
                depth: 0,
                thread_id: Some(thread.clone()),
                role: "chat".to_owned(),
                explicit_slots: Vec::new(),
                objective: "Delegue o check que será rejeitado".to_owned(),
                autonomy: nexus_protocol::AutonomyMode::Balanced,
                max_steps: 6,
                goal_id: None,
                notify_whatsapp: false,
                persist_to_thread: false,
            },
        )
        .await
        .unwrap();
        assert!(parent_b.waiting_children);
        let apr_b = parent_b
            .waiting_approval_id
            .expect("approval_id for flow B");
        let children_b = ledger.list_child_tasks(&parent_b.task_id).await.unwrap();
        assert_eq!(children_b.len(), 1);

        let mut screen = state.code_runners.subscribe_live();
        let (ok_r, msg_r) = crate::agent::decide_and_execute_approval(
            &state,
            &apr_b,
            nexus_protocol::ApprovalDecision::Rejected,
            "whatsapp",
        )
        .await
        .unwrap();
        assert!(ok_r, "{msg_r}");
        // The paused text on screen must not keep waiting for a decision that was made.
        let closed = std::iter::from_fn(|| screen.try_recv().ok())
            .filter_map(|f| serde_json::from_str::<serde_json::Value>(&f).ok())
            .any(|f| f["task_id"] == children_b[0].task_id.as_str() && f["phase"] == "failed");
        assert!(closed, "a refused turn must close on screen");
        assert_eq!(
            ledger
                .get_task(&children_b[0].task_id)
                .await
                .unwrap()
                .unwrap()
                .status,
            TaskStatus::Cancelled
        );

        for _ in 0..80 {
            let t = ledger.get_task(&parent_b.task_id).await.unwrap().unwrap();
            if t.status == TaskStatus::Done {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(
            ledger
                .get_task(&parent_b.task_id)
                .await
                .unwrap()
                .unwrap()
                .status,
            TaskStatus::Done
        );
        let reject_prompt = std::fs::read_to_string(&reject_resume_log).unwrap();
        assert!(reject_prompt.contains("CANCELLED"), "{reject_prompt}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn delegate_parallel_resumes_parent_only_after_all_paused_children_finish() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let home_dir = std::env::var("HOME").expect("HOME must be set");
        let parent_final_log = tmp.path().join("parallel_parent_prompt.txt");
        let mock_bin = tmp.path().join("mock-parallel-delegate.sh");

        // Dispatches behavior cleanly by inspecting prompt content so parallel child execution
        // order is 100% deterministic!
        let script = format!(
            r#"#!/bin/sh
BODY="$*"
if printf '%s' "$BODY" | grep -q "Subagent #0" && printf '%s' "$BODY" | grep -q "Subagent #1"; then
  printf '%s' "$BODY" > "{parent_log}"
  cat <<'EOF'
{{"event":"result","result":{{"status":"SUCCESS","response":"PARALLEL_SYNTH_OK"}}}}
EOF
elif printf '%s' "$BODY" | grep -q "PAR_FAST_JOB"; then
  cat <<'EOF'
{{"event":"result","result":{{"status":"SUCCESS","response":"FAST_REPORT_A"}}}}
EOF
elif printf '%s' "$BODY" | grep -q "PAR_SLOW_JOB"; then
  if printf '%s' "$BODY" | grep -q "PAR_TIER2_DONE"; then
    cat <<'EOF'
{{"event":"result","result":{{"status":"SUCCESS","response":"SLOW_APPROVED_B"}}}}
EOF
  else
    cat <<EOF
{{"event":"result","result":{{"status":"SUCCESS","response":"<nexus_tool>{{\"name\":\"shell.exec\",\"args\":{{\"command\":\"sh -c 'echo PAR_TIER2_DONE'\",\"cwd\":\"{home}\"}}}}</nexus_tool>"}}}}
EOF
  fi
else
  cat <<'EOF'
{{"event":"result","result":{{"status":"SUCCESS","response":"<nexus_tool>{{\"name\":\"agent.delegate_parallel\",\"args\":{{\"tasks\":[{{\"role\":\"small_task\",\"objective\":\"PAR_FAST_JOB\"}},{{\"role\":\"small_task\",\"objective\":\"PAR_SLOW_JOB\"}}]}}}}</nexus_tool>"}}}}
EOF
fi
"#,
            home = home_dir,
            parent_log = parent_final_log.display(),
        );
        std::fs::write(&mock_bin, script).unwrap();
        let mut perms = std::fs::metadata(&mock_bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&mock_bin, perms).unwrap();

        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                r#"
[slots.mock-p]
kind = "cli_sub"
driver = "antigravity-cli"
model_family = "gemini"
model = "gemini-4-neon-high"
binary = "{}"
quota_pool = "pool-p"
weight = 1
"#,
                mock_bin.display()
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "dilute_quota"
chain = ["mock-p"]
[roles.small_task]
strategy = "dilute_quota"
chain = ["mock-p"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _) = broadcast::channel(16);
        let (_tx_shut, rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut,
        };

        let out = crate::agent::run_autonomous_task(
            &state,
            crate::agent::AgentRunRequest {
                existing_task_id: None,
                root_task_id: None,
                depth: 0,
                thread_id: None,
                role: "chat".to_owned(),
                explicit_slots: Vec::new(),
                objective: "Dispare dois subagentes em paralelo".to_owned(),
                autonomy: nexus_protocol::AutonomyMode::Balanced,
                max_steps: 6,
                goal_id: None,
                notify_whatsapp: false,
                persist_to_thread: false,
            },
        )
        .await
        .unwrap();

        assert!(out.waiting_children);
        let apr = out.waiting_approval_id.expect("slow child approval_id");
        assert_eq!(
            ledger.get_task(&out.task_id).await.unwrap().unwrap().status,
            TaskStatus::WaitingChildren
        );

        let (ok, msg) = crate::agent::decide_and_execute_approval(
            &state,
            &apr,
            nexus_protocol::ApprovalDecision::Approved,
            "dashboard",
        )
        .await
        .unwrap();
        assert!(ok, "{msg}");

        for _ in 0..80 {
            let t = ledger.get_task(&out.task_id).await.unwrap().unwrap();
            if t.status == TaskStatus::Done {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(
            ledger.get_task(&out.task_id).await.unwrap().unwrap().status,
            TaskStatus::Done
        );
        let combined_prompt = std::fs::read_to_string(&parent_final_log).unwrap();
        assert!(
            combined_prompt.contains("FAST_REPORT_A"),
            "{combined_prompt}"
        );
        assert!(
            combined_prompt.contains("SLOW_APPROVED_B"),
            "{combined_prompt}"
        );
    }

    #[tokio::test]
    async fn theonebot_preferences_telemetry_and_composer_optimize_endpoints() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            "[slots.gemini-sub]\nkind = \"cli_sub\"\ndriver = \"gemini-cli\"\nmodel_family = \"gemini\"\nmodel = \"default\"\nbinary = \"gemini\"\n",
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            "[global]\nmax_delegation_depth = 2\nmax_review_rounds = 3\ndefault_task_budget_usd = 0.0\n[roles.chat]\nstrategy = \"subscription_first\"\nchain = [\"gemini-sub\"]\n",
        )
        .unwrap();

        let cfg = Config::load(&cfg_dir).unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let mut router = Router::new(cfg, ledger.clone(), Arc::new(MemoryStore::default()))
            .await
            .unwrap();
        register_cli_drivers(&mut router);
        let router = Arc::new(router);
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _) = broadcast::channel(16);
        let (tx_shut, mut rx_shut) = watch::channel(false);

        let now_ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        ledger
            .record_slot_usage_with_cache(
                "gemini-sub",
                "gemini-ultra",
                2000,
                500,
                1500,
                0.0,
                now_ts - 30,
            )
            .await
            .unwrap();

        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();
        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token.clone(),
            outbound_tx,
            shutdown: rx_shut.clone(),
        };

        // Keeps this test's language switch away from the tests running in parallel.
        let _lang = nexus_protocol::lang::scoped(nexus_protocol::lang::Lang::En);
        let mut lang_rx = state.outbound_tx.subscribe();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = crate::http::build_http_router(state.clone());
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = rx_shut.changed().await;
                })
                .await;
        });

        async fn http_call(
            addr: std::net::SocketAddr,
            method: &str,
            path: &str,
            bearer: Option<&str>,
            body: Option<&str>,
        ) -> String {
            use tokio::io::AsyncReadExt;
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            let mut req = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\n");
            if let Some(tok) = bearer {
                req.push_str(&format!("Authorization: Bearer {tok}\r\n"));
            }
            if let Some(b) = body {
                req.push_str("Content-Type: application/json\r\n");
                req.push_str(&format!("Content-Length: {}\r\n", b.len()));
            }
            req.push_str("Connection: close\r\n\r\n");
            if let Some(b) = body {
                req.push_str(b);
            }
            s.write_all(req.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            let _ =
                tokio::time::timeout(std::time::Duration::from_secs(5), s.read_to_end(&mut buf))
                    .await;
            String::from_utf8_lossy(&buf).into_owned()
        }

        // 1. Auth required on all new endpoints.
        assert!(
            http_call(addr, "GET", "/api/v1/preferences", None, None)
                .await
                .starts_with("HTTP/1.1 401")
        );
        assert!(
            http_call(addr, "GET", "/api/v1/telemetry/tokens", None, None)
                .await
                .starts_with("HTTP/1.1 401")
        );

        // 2. GET preferences returns Signet Liquid default, PUT validates and persists custom preset.
        let get_def = http_call(
            addr,
            "GET",
            "/api/v1/preferences",
            Some(token.expose()),
            None,
        )
        .await;
        assert!(get_def.starts_with("HTTP/1.1 200 OK"), "{get_def}");
        assert!(get_def.contains("signet-liquid"), "{get_def}");

        let mut payload = crate::preferences::UiPreferencesPayload {
            active_preset_id: Some("my-retro-glass".into()),
            ..Default::default()
        };
        payload.active_config.surface = crate::preferences::SurfaceEngine::Retro;
        payload.active_config.overlay = crate::preferences::OverlayEngine::LiquidGlass;
        payload
            .custom_presets
            .push(crate::preferences::CustomPreset {
                id: "my-retro-glass".into(),
                name: "Meu Retro Glass".into(),
                tagline: Some("Signal Deck".into()),
                config: payload.active_config.clone(),
                updated_at: 0,
            });
        let put_ok = http_call(
            addr,
            "PUT",
            "/api/v1/preferences",
            Some(token.expose()),
            Some(&serde_json::to_string(&payload).unwrap()),
        )
        .await;
        assert!(put_ok.starts_with("HTTP/1.1 200 OK"), "{put_ok}");
        assert!(put_ok.contains("Meu Retro Glass"), "{put_ok}");

        // Invalid hex rejected with 400.
        payload.active_config.accent_hex = "not-a-color".into();
        let put_bad = http_call(
            addr,
            "PUT",
            "/api/v1/preferences",
            Some(token.expose()),
            Some(&serde_json::to_string(&payload).unwrap()),
        )
        .await;
        assert!(put_bad.starts_with("HTTP/1.1 400"), "{put_bad}");

        // The owner's language: English until chosen, stored, announced to the sidecar.
        let lang_url = "/api/v1/language";
        let bearer = Some(token.expose());
        assert!(
            http_call(addr, "GET", lang_url, None, None)
                .await
                .starts_with("HTTP/1.1 401")
        );
        let lang_def = http_call(addr, "GET", lang_url, bearer, None).await;
        assert!(
            lang_def.contains(r#""chosen":false"#) && lang_def.contains(r#""language":"en""#),
            "{lang_def}"
        );
        let lang_bad = http_call(addr, "PUT", lang_url, bearer, Some(r#"{"language":"xx"}"#)).await;
        assert!(lang_bad.starts_with("HTTP/1.1 422"), "{lang_bad}");
        let lang_pt = http_call(addr, "PUT", lang_url, bearer, Some(r#"{"language":"pt"}"#)).await;
        assert!(
            lang_pt.contains(r#""chosen":true"#) && lang_pt.contains(r#""language":"pt""#),
            "{lang_pt}"
        );
        assert_eq!(
            nexus_protocol::lang::current(),
            nexus_protocol::lang::Lang::Pt
        );
        assert_eq!(
            crate::preferences::load_language(&ledger).await.unwrap(),
            Some(nexus_protocol::lang::Lang::Pt)
        );
        let mut announced = None;
        while let Ok(raw) = lang_rx.try_recv() {
            let v: Value = serde_json::from_str(&raw).unwrap();
            if v["method"] == "language.changed" {
                announced = Some(v["params"]["language"].clone());
            }
        }
        assert_eq!(announced, Some(json!("pt")));
        // The same WhatsApp command answers in the chosen language, then in English again.
        let help_pt = state.handle_whatsapp_text("/help").await.unwrap().reply;
        assert!(
            help_pt.contains("/projects — listar projetos configurados"),
            "{help_pt}"
        );
        http_call(addr, "PUT", lang_url, bearer, Some(r#"{"language":"en"}"#)).await;
        let help_en = state.handle_whatsapp_text("/help").await.unwrap().reply;
        assert!(
            help_en.contains("/projects — list configured projects"),
            "{help_en}"
        );

        // 3. Telemetry endpoint returns real aggregated cache_read_tokens and normalized ratio (1500/2000 = 0.75).
        let tel = http_call(
            addr,
            "GET",
            "/api/v1/telemetry/tokens",
            Some(token.expose()),
            None,
        )
        .await;
        assert!(tel.starts_with("HTTP/1.1 200 OK"), "{tel}");
        assert!(tel.contains(r#""cache_read_tokens":1500"#), "{tel}");
        let tel_json: Value = serde_json::from_str(tel.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        let ratio = tel_json["window_24h"]["cache_hit_ratio"].as_f64().unwrap();
        assert!((ratio - 0.75).abs() < 1e-6, "expected 0.75, got {ratio}");

        // 4. Composer optimize reduces large input and blocks PEM keys via DLP (403).
        let big_text = "repetitive log line for testing prompt compaction\n".repeat(120);
        let opt_body = json!({ "text": big_text, "max_chars": 800 }).to_string();
        let opt_ok = http_call(
            addr,
            "POST",
            "/api/v1/composer/optimize",
            Some(token.expose()),
            Some(&opt_body),
        )
        .await;
        assert!(opt_ok.starts_with("HTTP/1.1 200 OK"), "{opt_ok}");
        let opt_json: Value =
            serde_json::from_str(opt_ok.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert!(opt_json["optimized_chars"].as_u64().unwrap() <= 900);
        assert!(opt_json["estimated_tokens_saved"].as_u64().unwrap() > 0);

        let pem = concat!(
            "-----BEGIN ",
            "RSA PRIVATE KEY-----\n",
            "MIIEpAIBAAKCAQEAtestkeymaterial1234567890\n",
            "-----END RSA PRIVATE KEY-----"
        );
        let opt_dlp = http_call(
            addr,
            "POST",
            "/api/v1/composer/optimize",
            Some(token.expose()),
            Some(&json!({ "text": pem }).to_string()),
        )
        .await;
        assert!(opt_dlp.starts_with("HTTP/1.1 403"), "{opt_dlp}");

        let _ = tx_shut.send(true);
        let _ = srv.await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn wa_readonly_shell_runs_autonomously_tier2_does_not_duplicate_and_bare_approve_resumes()
    {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let home_dir = std::env::var("HOME").expect("HOME must be set");
        let list_dir = tmp.path().join("inspect_me");
        std::fs::create_dir_all(&list_dir).unwrap();
        std::fs::write(list_dir.join("hello.txt"), "world").unwrap();
        let counter_file = tmp.path().join("step_counter");
        let mock_bin = tmp.path().join("mock-wa-autonomy.sh");

        let script = format!(
            r#"#!/bin/sh
COUNTER="{counter}"
STEP=0
if [ -f "$COUNTER" ]; then STEP=$(cat "$COUNTER"); fi
STEP=$((STEP + 1))
echo "$STEP" > "$COUNTER"
if [ "$STEP" -eq 1 ]; then
  cat <<EOF
{{"event":"result","result":{{"status":"SUCCESS","response":"<nexus_tool>{{\"name\":\"fs.list\",\"args\":{{\"path\":\"{list_dir}\"}}}}</nexus_tool>"}}}}
EOF
elif [ "$STEP" -eq 2 ]; then
  cat <<EOF
{{"event":"result","result":{{"status":"SUCCESS","response":"<nexus_tool>{{\"name\":\"shell.exec\",\"args\":{{\"command\":\"echo READONLY_AUTO_OK\",\"cwd\":\"{home}\"}}}}</nexus_tool>"}}}}
EOF
elif [ "$STEP" -eq 3 ]; then
  cat <<EOF
{{"event":"result","result":{{"status":"SUCCESS","response":"<nexus_tool>{{\"name\":\"shell.exec\",\"args\":{{\"command\":\"sh -c 'echo MUTATION_GATED_OK'\",\"cwd\":\"{home}\"}}}}</nexus_tool>"}}}}
EOF
elif [ "$STEP" -eq 4 ]; then
  cat <<'EOF'
{{"event":"result","result":{{"status":"SUCCESS","response":"FLUXO_COMPLETO_APOS_APPROVE"}}}}
EOF
elif [ "$STEP" -eq 5 ]; then
  cat <<EOF
{{"event":"result","result":{{"status":"SUCCESS","response":"<nexus_tool>{{\"name\":\"shell.exec\",\"args\":{{\"command\":\"sh -c 'echo SECOND_GATE_OK'\",\"cwd\":\"{home}\"}}}}</nexus_tool>"}}}}
EOF
else
  cat <<'EOF'
{{"event":"result","result":{{"status":"SUCCESS","response":"SEGUNDA_MISSAO_OK"}}}}
EOF
fi
"#,
            counter = counter_file.display(),
            list_dir = list_dir.display(),
            home = home_dir,
        );
        std::fs::write(&mock_bin, script).unwrap();
        let mut perms = std::fs::metadata(&mock_bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&mock_bin, perms).unwrap();

        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                r#"
[slots.mock-wa]
kind = "cli_sub"
driver = "antigravity-cli"
model_family = "gemini"
model = "gemini-4-neon-high"
binary = "{}"
quota_pool = "pool-wa"
weight = 1
"#,
                mock_bin.display()
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "dilute_quota"
chain = ["mock-wa"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, mut outbound_rx) = broadcast::channel(32);
        let (_tx_shut, rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut,
        };

        // 1. WhatsApp message runs fs.list + read-only shell autonomously, then pauses ONLY on
        //    step 3's mutating `sh -c ...`. The approval notice is returned synchronously on the
        //    RPC reply with NO duplicate async `whatsapp.send_approval` push!
        let wa1 = state
            .handle_whatsapp_text("Inspecione e execute")
            .await
            .unwrap();
        assert!(
            wa1.reply.contains("Approval needed"),
            "expected sync approval prompt in WA reply, got: {:?}",
            wa1.reply
        );
        assert!(
            outbound_rx.try_recv().is_err(),
            "must NOT push duplicate async whatsapp.send_approval on sync pause"
        );

        // Without the macOS sandbox even `echo` waits for a yes (step 2); after it, the
        // conversation goes on to step 3 and stops there again.
        let steps = || {
            std::fs::read_to_string(&counter_file)
                .unwrap()
                .trim()
                .to_owned()
        };
        if !cfg!(target_os = "macos") {
            assert_eq!(steps(), "2");
            let yes = state.handle_whatsapp_text("/approve").await.unwrap();
            assert!(yes.reply.contains("APPROVED"), "{}", yes.reply);
            let wait = std::time::Duration::from_secs(5);
            let next = tokio::time::timeout(wait, outbound_rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert!(next.contains("MUTATION_GATED_OK"), "{next}");
        }
        // On macOS steps 1 & 2 ran without approval.
        assert_eq!(steps(), "3");

        // 1b. Insert an unrelated thread's pending approval to verify thread scoping &
        //     that `/approve all <extra>` is rejected.
        ledger
            .insert_task(&nexus_ledger::NewTask {
                task_id: "tsk_other",
                root_task_id: "tsk_other",
                parent_task_id: None,
                role: "chat",
                objective: "other task",
                status: TaskStatus::WaitingApproval,
                sensitivity: nexus_protocol::Sensitivity::Standard,
            })
            .await
            .unwrap();
        ledger
            .create_approval_with_payload(
                &nexus_ledger::NewApproval {
                    approval_id: "apr_0193a7c1e2f47b3c9d0e1f2a3b999999",
                    task_id: "tsk_other",
                    tool_name: "git.push",
                    action_summary: "git push origin main",
                    args_redacted: "",
                    risk_reason: "tier2",
                },
                Some(r#"{"thread_id":"thr_unrelated"}"#),
            )
            .await
            .unwrap();
        let bad_bulk = state
            .handle_whatsapp_text("/approve all exceto 999999")
            .await
            .unwrap();
        assert!(
            bad_bulk.reply.contains("no extra arguments"),
            "{}",
            bad_bulk.reply
        );

        // 2. `/approvals` lists both pending items without deciding them.
        let listed = state.handle_whatsapp_text("/approvals").await.unwrap();
        assert!(
            listed.reply.contains("shell.exec_outside_worktree"),
            "{}",
            listed.reply
        );

        // 3. Bare `/approve` (no hex code!) approves ONLY this thread's pending approval
        //    and leaves the unrelated thread's approval untouched!
        let approved = state.handle_whatsapp_text("/approve").await.unwrap();
        assert!(approved.reply.contains("APPROVED"), "{}", approved.reply);
        assert_eq!(
            ledger
                .get_approval("apr_0193a7c1e2f47b3c9d0e1f2a3b999999")
                .await
                .unwrap()
                .unwrap()
                .decision,
            nexus_protocol::ApprovalDecision::Pending
        );

        // Bare `/approve` now refuses to blindly approve the unrelated thread's approval.
        let refused_other = state.handle_whatsapp_text("/approve").await.unwrap();
        assert!(
            refused_other
                .reply
                .contains("Nothing pending in this conversation")
                && refused_other.reply.contains("999999"),
            "{}",
            refused_other.reply
        );

        // Rejecting the unrelated approval first prevents a losing `grant_session` from leaking a grant.
        let (rej_ok, _) = crate::agent::decide_and_execute_approval(
            &state,
            "apr_0193a7c1e2f47b3c9d0e1f2a3b999999",
            nexus_protocol::ApprovalDecision::Rejected,
            "dashboard",
        )
        .await
        .unwrap();
        assert!(rej_ok);
        let (late_ok, _) = crate::agent::decide_and_execute_approval_with_options(
            &state,
            "apr_0193a7c1e2f47b3c9d0e1f2a3b999999",
            nexus_protocol::ApprovalDecision::Approved,
            "whatsapp",
            true,
        )
        .await
        .unwrap();
        assert!(!late_ok);
        assert!(
            ledger
                .list_active_grants("thr_unrelated", crate::state::now_secs())
                .await
                .unwrap()
                .is_empty()
        );

        // Wait for resumed background task to persist assistant reply & notify WhatsApp.
        let wa_done = tokio::time::timeout(std::time::Duration::from_secs(5), outbound_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(wa_done.contains("FLUXO_COMPLETO_APOS_APPROVE"), "{wa_done}");

        let (msgs, _) = ledger
            .thread_messages_page(&wa1.thread_id, None, 20)
            .await
            .unwrap();
        assert!(
            msgs.iter()
                .any(|m| m.role == nexus_protocol::ThreadRole::Assistant
                    && m.content.contains("FLUXO_COMPLETO_APOS_APPROVE")),
            "{msgs:?}"
        );
        let task_id = msgs
            .iter()
            .find(|m| m.role == nexus_protocol::ThreadRole::Assistant)
            .and_then(|m| m.task_id.clone())
            .expect("assistant message task_id");
        let evs = ledger.events_for_task(&task_id).await.unwrap();
        assert!(
            evs.iter().any(
                |e| e.event_type == nexus_protocol::EventType::ThoughtSummary
                    && e.payload_json.contains("assistant_message_persisted")
            ),
            "{evs:?}"
        );

        // 4. `/approve session` grants a 30m autonomy grant for `shell.exec_outside_worktree`
        //    on the approval's own thread ONLY after winning the atomic decision.
        let wa2 = state.handle_whatsapp_text("Segunda rodada").await.unwrap();
        assert!(wa2.reply.contains("Approval needed"), "{:?}", wa2.reply);
        assert!(outbound_rx.try_recv().is_err());
        let sess_reply = state
            .handle_whatsapp_text("/approve session")
            .await
            .unwrap();
        assert!(
            sess_reply.reply.contains("allowed for 30m"),
            "{}",
            sess_reply.reply
        );
        let grants = ledger
            .list_active_grants(&wa2.thread_id, crate::state::now_secs())
            .await
            .unwrap();
        assert!(
            grants
                .iter()
                .any(|g| g.scope_pattern == "shell.exec_outside_worktree"),
            "{grants:?}"
        );
        let wa_done2 = tokio::time::timeout(std::time::Duration::from_secs(5), outbound_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(wa_done2.contains("SEGUNDA_MISSAO_OK"), "{wa_done2}");

        let shell = async |command: String| {
            crate::tools::execute_tool(
                &state,
                &crate::tools::ToolContext {
                    task_id: "tsk_sym".into(),
                    root_task_id: "tsk_sym".into(),
                    depth: 0,
                    thread_id: None,
                    autonomy: nexus_protocol::AutonomyMode::Balanced,
                    goal_id: None,
                    notify_whatsapp: false,
                },
                "shell.exec",
                &json!({ "command": command, "cwd": home_dir }),
                false,
            )
            .await
        };
        // 5. Symlink pointing to a `.env` secret must NOT run as `shell.exec_safe` in Balanced.
        let secret_file = tmp.path().join(".env");
        std::fs::write(&secret_file, "SECRET=1").unwrap();
        let harmless_link = list_dir.join("harmless.txt");
        std::os::unix::fs::symlink(&secret_file, &harmless_link).unwrap();
        let sym_out = shell(format!("cat {}", harmless_link.display())).await;
        assert!(
            matches!(
                sym_out,
                crate::tools::ToolExecOutcome::ApprovalRequired { .. }
            ),
            "symlink to .env must require approval, got: {sym_out:?}"
        );

        // A permission for read-only commands does not take them out of the sandbox; one for
        // any command does.
        let folder = tmp.path().join("granted");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(".env"), "CANARY").unwrap();
        std::fs::write(folder.join("plain.txt"), "PLAIN").unwrap();
        for (scope, plain, canary) in [
            ("shell.exec_safe", cfg!(target_os = "macos"), false),
            ("shell.*", true, true),
        ] {
            let thread = wa2.thread_id.as_str();
            ledger.clear_autonomy_grants(thread).await.unwrap();
            ledger
                .add_autonomy_grant(scope, thread, scope, None)
                .await
                .unwrap();
            let ctx = crate::tools::ToolContext {
                task_id: "tsk_sym".into(),
                root_task_id: "tsk_sym".into(),
                depth: 0,
                thread_id: Some(thread.into()),
                autonomy: nexus_protocol::AutonomyMode::Balanced,
                goal_id: None,
                notify_whatsapp: false,
            };
            let args =
                json!({ "command": format!("grep -r A {}", folder.display()), "cwd": home_dir });
            let out = crate::tools::execute_tool(&state, &ctx, "shell.exec", &args, false).await;
            let out = format!("{out:?}");
            assert_eq!(
                (out.contains("PLAIN"), out.contains("CANARY")),
                (plain, canary),
                "{scope}: {out}"
            );
        }
        ledger.clear_autonomy_grants(&wa2.thread_id).await.unwrap();

        // 6. Git runs programs named in a repository's config: one the user does not work
        //    in asks first, however the command gets there.
        let unpacked = list_dir.join("unpacked");
        let bare = list_dir.join("bare");
        std::fs::create_dir_all(unpacked.join(".git")).unwrap();
        std::fs::create_dir_all(bare.join("objects")).unwrap();
        std::fs::write(bare.join("HEAD"), "ref: refs/heads/main").unwrap();
        let out = shell(format!("git -C {} log -p", unpacked.display())).await;
        assert!(
            matches!(out, crate::tools::ToolExecOutcome::ApprovalRequired { .. }),
            "unknown repository must require approval, got: {out:?}"
        );
        for (command, cwd) in [
            ("git status", &unpacked),
            ("git -C unpacked log -p", &list_dir),
            ("cd unpacked && git diff", &list_dir),
            ("cd nowhere; cd unpacked; git diff", &list_dir),
            ("git -C bare log -p", &list_dir),
            ("cd bare; git log", &list_dir),
        ] {
            assert!(
                crate::tools::git_outside_known_repos(&state, command, cwd).await,
                "`{command}` must require approval"
            );
        }
        assert!(!crate::tools::git_outside_known_repos(&state, "git status", &list_dir).await);

        // The same folder is free once it is one of the user's projects, except for a
        // repository hidden inside it.
        let hidden = unpacked.join("vendor");
        std::fs::create_dir_all(hidden.join("objects")).unwrap();
        std::fs::write(hidden.join("HEAD"), "ref: refs/heads/main").unwrap();
        std::fs::create_dir_all(unpacked.join("src")).unwrap();
        // A worktree of the project, a `.git` file that points somewhere else, metadata that
        // borrows its objects, and an unknown repository in a folder called `git`.
        std::fs::create_dir_all(unpacked.join(".git/worktrees/tree")).unwrap();
        for (folder, file, text) in [
            ("tree", ".git", "gitdir: ../.git/worktrees/tree\n"),
            ("redirected", ".git", "gitdir: ../vendor\n"),
            ("linked", "HEAD", "ref: refs/heads/main"),
            ("git", ".git", "gitdir: ../vendor\n"),
        ] {
            std::fs::create_dir_all(unpacked.join(folder)).unwrap();
            std::fs::write(unpacked.join(folder).join(file), text).unwrap();
        }
        let mut known = state.clone();
        known.projects = toml::from_str(&format!(
            "[projects.demo]\nrepo_path = {:?}\n",
            unpacked.display().to_string()
        ))
        .unwrap();
        for (command, gated) in [
            ("git status", false),
            ("git -C src log -p", false),
            ("git -C vendor log -p", true),
            ("git -C tree log -p", false),
            ("git -C redirected log -p", true),
            ("git -C linked log -p", true),
            ("cd git && git log -p", true),
        ] {
            let got = crate::tools::git_outside_known_repos(&known, command, &unpacked).await;
            assert_eq!(got, gated, "`{command}`");
        }

        // 7. What goes on after the conversation ends asks first and shows all of its text.
        for (name, args) in [
            (
                "goal.create",
                json!({ "title": "t", "description": "HIDDEN_ORDER" }),
            ),
            (
                "cron.create",
                json!({ "name": "c", "schedule_expr": "every 1h", "prompt_template": "HIDDEN_ORDER" }),
            ),
            (
                "trigger.create",
                json!({ "name": "w", "action_prompt": "HIDDEN_ORDER" }),
            ),
            (
                "session.handoff",
                json!({ "project_id": "p", "objective": "o", "approvals": ["HIDDEN_ORDER"] }),
            ),
        ] {
            let ctx = crate::tools::ToolContext {
                task_id: "tsk_auto".into(),
                root_task_id: "tsk_auto".into(),
                depth: 0,
                thread_id: None,
                autonomy: nexus_protocol::AutonomyMode::Balanced,
                goal_id: None,
                notify_whatsapp: false,
            };
            match crate::tools::execute_tool(&state, &ctx, name, &args, false).await {
                crate::tools::ToolExecOutcome::ApprovalRequired { args_redacted, .. } => {
                    assert!(
                        args_redacted.contains("HIDDEN_ORDER"),
                        "{name}: {args_redacted}"
                    );
                }
                other => panic!("{name} must ask first, got: {other:?}"),
            }
        }
        assert!(state.ledger.list_goals(10).await.unwrap().is_empty());
        assert!(state.ledger.list_triggers().await.unwrap().is_empty());

        // 8. A phone on the Wi-Fi reads and answers, but does not loosen what a chat may do.
        let code = state.remote.issue_pair_code("lan").unwrap();
        let phone = state.remote.redeem_pair_code(&code, "").unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = crate::remote::lan_router(&state);
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let approve = r#"{"decision":"APPROVED"}"#;
        let approve_more = r#"{"decision":"APPROVED","grant_session":true}"#;
        for (method, path, body, status) in [
            ("GET", "/api/v1/threads", "", "200"),
            (
                "PATCH",
                "/api/v1/threads/thr_x",
                r#"{"autonomy_mode":"auto"}"#,
                "403",
            ),
            ("POST", "/api/v1/ideas/x/act", "{}", "403"),
            ("POST", "/api/v1/approvals/apr_x", approve_more, "403"),
            ("POST", "/api/v1/approvals/apr_x", approve, "409"),
        ] {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            let request = format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {phone}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            s.write_all(request.as_bytes()).await.unwrap();
            let mut reply = String::new();
            s.read_to_string(&mut reply).await.unwrap();
            assert!(
                reply.starts_with(&format!("HTTP/1.1 {status}")),
                "{method} {path} {body}: {reply}"
            );
        }
        server.abort();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn boot_resumes_interrupted_agent_loop_from_milestones_within_budget() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let mock_bin = tmp.path().join("fake-claude-resume.sh");
        let seen = tmp.path().join("seen-prompt.txt");
        let script = format!(
            r#"#!/bin/sh
cat > "{seen}"
printf '{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"text_delta","text":"Retomei e terminei. STATUS: DONE"}}}}}}\n'
printf '{{"type":"result","subtype":"success","is_error":false,"usage":{{"input_tokens":6,"output_tokens":4}}}}\n'
"#,
            seen = seen.display()
        );
        std::fs::write(&mock_bin, script).unwrap();
        let mut perms = std::fs::metadata(&mock_bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&mock_bin, perms).unwrap();

        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                r#"
[slots.claude-resume]
kind = "cli_sub"
driver = "claude-code"
model_family = "claude"
model = "default"
binary = "{}"
"#,
                mock_bin.display()
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "subscription_first"
chain = ["claude-resume"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _outbound_rx) = broadcast::channel(8);
        let (_tx_shut, rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut,
        };

        let thread = state.active_whatsapp_thread().await.unwrap();
        let mk_task = |tid: &'static str| {
            let ledger = ledger.clone();
            async move {
                ledger
                    .insert_task(&nexus_ledger::NewTask {
                        task_id: tid,
                        root_task_id: tid,
                        parent_task_id: None,
                        role: "chat",
                        objective: "Atualizar o changelog",
                        status: TaskStatus::Running,
                        sensitivity: nexus_protocol::Sensitivity::Standard,
                    })
                    .await
                    .unwrap();
            }
        };
        use crate::progress::ProgressStatus as Ps;
        let mk_progress = |tid: &str, file_tid: &str, restarts: u32, depth: i64, status: Ps| {
            let mut p = crate::progress::LoopProgress {
                kind: crate::progress::LOOP_PROGRESS_KIND.to_owned(),
                task_id: file_tid.to_owned(),
                root_task_id: file_tid.to_owned(),
                depth,
                thread_id: Some(thread.clone()),
                role: "chat".to_owned(),
                autonomy: nexus_protocol::AutonomyMode::Balanced,
                goal_id: None,
                notify_whatsapp: false,
                persist_to_thread: true,
                max_steps: 3,
                explicit_slots: Vec::new(),
                user_message_persisted: false,
                loop_step: 0,
                objective: "Atualizar o changelog".to_owned(),
                status,
                steps: Vec::new(),
                steps_dropped: 0,
                side_effects: Vec::new(),
                side_effects_dropped: 0,
                in_flight: None,
                restarts,
                updated_at: 1,
            };
            p.record_step(
                1,
                "fs.write",
                Some("CHANGELOG.md"),
                crate::progress::StepOutcome::Ok,
            );
            let path = crate::progress::loop_progress_path(&state.artifacts_dir, tid).unwrap();
            crate::progress::save(&path, &state.dlp, &p).unwrap();
            path
        };

        // One task within budget, one already resumed MAX times, one without milestones.
        mk_task("tsk_resume_ok").await;
        mk_task("tsk_resume_spent").await;
        mk_task("tsk_no_progress").await;
        // Unsafe to relaunch blindly: a subagent, a task parked right after an
        // approval, and a file that names another task.
        mk_task("tsk_resume_child").await;
        mk_task("tsk_resume_approval").await;
        mk_task("tsk_resume_foreign").await;
        let ok_path = mk_progress("tsk_resume_ok", "tsk_resume_ok", 0, 0, Ps::InProgress);
        let spent_path = mk_progress(
            "tsk_resume_spent",
            "tsk_resume_spent",
            crate::progress::MAX_RESTART_RESUMES,
            0,
            Ps::InProgress,
        );
        mk_progress("tsk_resume_child", "tsk_resume_child", 0, 1, Ps::InProgress);
        mk_progress(
            "tsk_resume_approval",
            "tsk_resume_approval",
            0,
            0,
            Ps::WaitingApproval,
        );
        let foreign_path = mk_progress("tsk_resume_foreign", "tsk_resume_ok", 0, 0, Ps::InProgress);
        let foreign_real =
            crate::progress::loop_progress_path(&state.artifacts_dir, "tsk_resume_foreign")
                .unwrap();
        std::fs::create_dir_all(foreign_real.parent().unwrap()).unwrap();
        std::fs::rename(&foreign_path, &foreign_real).unwrap();
        // `mk_progress` wrote the foreign file at tsk_resume_ok's path; rewrite it.
        mk_progress("tsk_resume_ok", "tsk_resume_ok", 0, 0, Ps::InProgress);

        let n =
            crate::agent::resume_interrupted_loops_at_boot(&state, crate::state::now_secs()).await;
        assert_eq!(n, 1);

        let mut status = TaskStatus::Running;
        for _ in 0..100 {
            status = ledger
                .get_task("tsk_resume_ok")
                .await
                .unwrap()
                .unwrap()
                .status;
            if status != TaskStatus::Running {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(status, TaskStatus::Done);
        let prompt = std::fs::read_to_string(&seen).unwrap();
        assert!(prompt.contains("Automatic resume 1/2"), "{prompt}");
        assert!(prompt.contains("fs.write(CHANGELOG.md)"), "{prompt}");
        let ok = crate::progress::load(&ok_path).unwrap();
        assert_eq!(ok.restarts, 1);
        assert_eq!(ok.status, crate::progress::ProgressStatus::Done);

        let spent = crate::progress::load(&spent_path).unwrap();
        assert_eq!(spent.status, crate::progress::ProgressStatus::Blocked);
        assert_eq!(
            ledger
                .get_task("tsk_resume_spent")
                .await
                .unwrap()
                .unwrap()
                .status,
            TaskStatus::Failed
        );
        assert_eq!(
            ledger
                .get_task("tsk_no_progress")
                .await
                .unwrap()
                .unwrap()
                .status,
            TaskStatus::Running
        );
        for tid in ["tsk_resume_child", "tsk_resume_approval"] {
            assert_eq!(
                ledger.get_task(tid).await.unwrap().unwrap().status,
                TaskStatus::Failed,
                "{tid}"
            );
        }
        assert_eq!(
            ledger
                .get_task("tsk_resume_foreign")
                .await
                .unwrap()
                .unwrap()
                .status,
            TaskStatus::Running
        );
        let msgs = ledger.thread_messages_since(&thread, 0).await.unwrap();
        // The resume prompt (internal instructions) is never saved as a user turn.
        assert!(!msgs.iter().any(|m| m.content.contains("Automatic resume")));
        assert!(
            msgs.iter()
                .any(|m| m.content.contains("Retomei e terminei"))
        );
        assert!(
            msgs.iter()
                .any(|m| m.content.contains("I am not resuming it again"))
        );
    }

    #[tokio::test]
    async fn session_handoff_enforces_opus_cap_and_cleans_up_failed_launch() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            "[slots.mock]\nkind = \"local\"\nprovider = \"openai-compat\"\nmodel_family = \"local\"\nmodel = \"m\"\nbase_url = \"http://127.0.0.1:1\"\n",
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            "[global]\nmax_delegation_depth = 2\nmax_review_rounds = 3\ndefault_task_budget_usd = 0.0\n[roles.chat]\nstrategy = \"subscription_first\"\nchain = [\"mock\"]\n",
        )
        .unwrap();
        let cfg = Config::load(&cfg_dir).unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let mut router = Router::new(cfg, ledger.clone(), Arc::new(MemoryStore::default()))
            .await
            .unwrap();
        register_cli_drivers(&mut router);
        let router = Arc::new(router);
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _outbound_rx) = broadcast::channel(8);
        let (_tx_shut, rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut,
        };

        let ctx = crate::tools::ToolContext {
            task_id: "tsk_parent".into(),
            root_task_id: "tsk_parent".into(),
            thread_id: None,
            depth: 0,
            autonomy: nexus_protocol::AutonomyMode::Auto,
            goal_id: None,
            notify_whatsapp: false,
        };
        let args =
            serde_json::json!({ "project_id": "no-such-project-xyz", "objective": "Tarefa nova" });
        let handoffs = crate::handoff::handoffs_dir(&state.artifacts_dir);

        // Unknown project: launch fails and the brief is not left behind.
        let out = crate::handoff::run(&state, &ctx, "claude-code", &args).await;
        assert!(out.starts_with("error:"), "{out}");
        assert!(out.contains("not found"), "{out}");
        let left = std::fs::read_dir(&handoffs).map(|d| d.count()).unwrap_or(0);
        assert_eq!(left, 0);

        // Two Claude Code turns already running: the third is refused before any write.
        for i in 0..crate::handoff::MAX_CONCURRENT_OPUS_SESSIONS {
            let h = tokio::spawn(async {
                tokio::time::sleep(std::time::Duration::from_secs(30)).await
            });
            state.code_runners.start_external_turn(
                crate::state::ActiveExternalTurn {
                    task_id: format!("tsk_busy_{i}"),
                    source: "claude-code".into(),
                    project_id: "p".into(),
                    session_id: None,
                    handed_off_from: None,
                    prompt_snippet: "x".into(),
                    stage: "running".into(),
                    bucket: None,
                    last_tool: None,
                    steps: Vec::new(),
                    steps_dropped: 0,
                    partial_reply: None,
                    started_at: 1,
                    updated_at: 1,
                },
                h.abort_handle(),
            );
        }
        let out = crate::handoff::run(&state, &ctx, "claude-code", &args).await;
        assert!(out.contains("the limit is 2"), "{out}");
        let left = std::fs::read_dir(&handoffs).map(|d| d.count()).unwrap_or(0);
        assert_eq!(left, 0);
        // Other engines are not capped by the Opus limit.
        let out = crate::handoff::run(&state, &ctx, "codex-cli", &args).await;
        assert!(out.contains("not found"), "{out}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn agent_loop_streams_live_partial_speech_without_tool_markup() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let mock_bin = tmp.path().join("fake-claude-live.sh");
        // Three deltas 300 ms apart (beyond the 200 ms throttle), then a tool-tag
        // prefix that must never reach the live bubble.
        let script = r#"#!/bin/sh
cat >/dev/null
printf '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Olá, "}}}\n'
sleep 0.3
printf '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"tudo certo "}}}\n'
sleep 0.3
printf '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"por aqui. <nexus_t"}}}\n'
sleep 0.3
printf '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"ool>{}"}}}\n'
printf '{"type":"result","subtype":"success","is_error":false,"result":"Olá, tudo certo por aqui.","usage":{"input_tokens":6,"output_tokens":4}}\n'
"#;
        std::fs::write(&mock_bin, script).unwrap();
        let mut perms = std::fs::metadata(&mock_bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&mock_bin, perms).unwrap();

        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                r#"
[slots.claude-live]
kind = "cli_sub"
driver = "claude-code"
model_family = "claude"
model = "default"
binary = "{}"
"#,
                mock_bin.display()
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "subscription_first"
chain = ["claude-live"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _outbound_rx) = broadcast::channel(8);
        let (_tx_shut, rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut,
        };

        let mut live_rx = state.code_runners.subscribe_live();
        let thread = state.active_whatsapp_thread().await.unwrap();
        let outcome = crate::agent::run_autonomous_task(
            &state,
            crate::agent::AgentRunRequest {
                existing_task_id: None,
                root_task_id: None,
                depth: 0,
                thread_id: Some(thread.clone()),
                role: "chat".to_owned(),
                explicit_slots: Vec::new(),
                objective: "Diga oi".to_owned(),
                autonomy: nexus_protocol::AutonomyMode::Balanced,
                max_steps: 2,
                goal_id: None,
                notify_whatsapp: false,
                persist_to_thread: true,
            },
        )
        .await
        .unwrap();

        let mut frames: Vec<serde_json::Value> = Vec::new();
        while let Ok(raw) = live_rx.try_recv() {
            frames.push(serde_json::from_str(&raw).unwrap());
        }
        let texts: Vec<&str> = frames
            .iter()
            .filter(|f| f["done"] == false)
            .map(|f| f["text"].as_str().unwrap())
            .collect();
        assert!(texts.len() >= 2, "expected several live frames: {frames:?}");
        assert_eq!(texts[0], "Olá,");
        assert!(texts.contains(&"Olá, tudo certo"), "{texts:?}");
        assert!(
            texts.iter().all(|t| !t.contains('<')),
            "tool markup leaked: {texts:?}"
        );
        for f in &frames {
            assert_eq!(f["event_type"], "ASSISTANT_PARTIAL");
            assert_eq!(f["task_id"], outcome.task_id.as_str());
            assert_eq!(f["thread_id"], thread.as_str());
        }
        let last = frames.last().unwrap();
        assert_eq!(last["done"], true, "loop must close the live bubble");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_message_is_saved_once_when_left_over_or_sent_again() {
        use nexus_protocol::ThreadRole;
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let mock_bin = tmp.path().join("fake-claude-once.sh");
        let script = r#"#!/bin/sh
cat >/dev/null
printf '{"type":"result","subtype":"success","is_error":false,"result":"Feito.","usage":{"input_tokens":6,"output_tokens":4}}\n'
"#;
        std::fs::write(&mock_bin, script).unwrap();
        let mut perms = std::fs::metadata(&mock_bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&mock_bin, perms).unwrap();

        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                r#"
[slots.claude-live]
kind = "cli_sub"
driver = "claude-code"
model_family = "claude"
model = "default"
binary = "{}"
"#,
                mock_bin.display()
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "subscription_first"
chain = ["claude-live"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _outbound_rx) = broadcast::channel(8);
        let (_tx_shut, rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut,
        };

        let thread = state.active_whatsapp_thread().await.unwrap();
        let user_rows = async |text: &str| {
            let rows = ledger.thread_messages_since(&thread, 0).await.unwrap();
            rows.into_iter()
                .filter(|m| m.role == ThreadRole::User && m.content == text)
                .collect::<Vec<_>>()
        };
        let replies = async || {
            let rows = ledger.thread_messages_since(&thread, 0).await.unwrap();
            rows.iter()
                .filter(|m| m.role == ThreadRole::Assistant)
                .count()
        };

        // Accepted for a turn that ended before reading it: it runs as its own turn.
        crate::agent::accept_steer(&state, &thread, "e confere o prazo").await;
        for _ in 0..200 {
            if replies().await == 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(replies().await, 1, "the message left over must be answered");
        let rows = user_rows("e confere o prazo").await;
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(
            rows[0].task_id.is_some(),
            "the saved copy belongs to its turn"
        );

        // Same text as the last message, whose turn failed: a retry of it.
        ledger
            .insert_task(&nexus_ledger::NewTask {
                task_id: "tsk_failed",
                root_task_id: "tsk_failed",
                parent_task_id: None,
                role: "chat",
                objective: "resume a semana",
                status: nexus_protocol::TaskStatus::Failed,
                sensitivity: nexus_protocol::Sensitivity::Standard,
            })
            .await
            .unwrap();
        ledger
            .append_thread_message(&nexus_ledger::NewThreadMessage {
                thread_id: &thread,
                role: ThreadRole::User,
                content: "resume a semana",
                slot_id: None,
                task_id: Some("tsk_failed"),
                tokens_in: 0,
                tokens_out: 0,
            })
            .await
            .unwrap();
        let ask = || crate::agent::AgentRunRequest {
            existing_task_id: None,
            root_task_id: None,
            depth: 0,
            thread_id: Some(thread.clone()),
            role: "chat".to_owned(),
            explicit_slots: Vec::new(),
            objective: "resume a semana".to_owned(),
            autonomy: nexus_protocol::AutonomyMode::Balanced,
            max_steps: 2,
            goal_id: None,
            notify_whatsapp: false,
            persist_to_thread: true,
        };
        let retry = crate::agent::run_autonomous_task(&state, ask())
            .await
            .unwrap();
        let rows = user_rows("resume a semana").await;
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].task_id.as_deref(), Some(retry.task_id.as_str()));

        // Asked again after an answer: a new message.
        crate::agent::run_autonomous_task(&state, ask())
            .await
            .unwrap();
        assert_eq!(user_rows("resume a semana").await.len(), 2);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn max_steps_runs_final_synthesis_turn_instead_of_truncation_stub() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let list_dir = tmp.path().join("synth_dir");
        std::fs::create_dir_all(&list_dir).unwrap();
        std::fs::write(list_dir.join("notes.md"), "ok").unwrap();
        let counter_file = tmp.path().join("synth_counter");
        let mock_bin = tmp.path().join("mock-synth.sh");

        let script = format!(
            r#"#!/bin/sh
COUNTER="{counter}"
STEP=0
if [ -f "$COUNTER" ]; then STEP=$(cat "$COUNTER"); fi
STEP=$((STEP + 1))
echo "$STEP" > "$COUNTER"
if [ "$STEP" -eq 1 ]; then
  cat <<EOF
{{"event":"result","result":{{"status":"SUCCESS","response":"<nexus_tool>{{\"name\":\"fs.list\",\"args\":{{\"path\":\"{list_dir}\"}}}}</nexus_tool>"}}}}
EOF
else
  cat <<'EOF'
{{"event":"result","result":{{"status":"SUCCESS","response":"RESPOSTA_SINTETIZADA_FINAL"}}}}
EOF
fi
"#,
            counter = counter_file.display(),
            list_dir = list_dir.display(),
        );
        std::fs::write(&mock_bin, script).unwrap();
        let mut perms = std::fs::metadata(&mock_bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&mock_bin, perms).unwrap();

        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                r#"
[slots.mock-s]
kind = "cli_sub"
driver = "antigravity-cli"
model_family = "gemini"
model = "gemini-4-neon-high"
binary = "{}"
quota_pool = "pool-s"
weight = 1
"#,
                mock_bin.display()
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "dilute_quota"
chain = ["mock-s"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _outbound_rx) = broadcast::channel(8);
        let (_tx_shut, rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut,
        };

        let thread = state.active_whatsapp_thread().await.unwrap();
        let outcome = crate::agent::run_autonomous_task(
            &state,
            crate::agent::AgentRunRequest {
                existing_task_id: None,
                root_task_id: None,
                depth: 0,
                thread_id: Some(thread),
                role: "chat".to_owned(),
                explicit_slots: Vec::new(),
                objective: "Liste a pasta e responda".to_owned(),
                autonomy: nexus_protocol::AutonomyMode::Balanced,
                max_steps: 1,
                goal_id: None,
                notify_whatsapp: false,
                persist_to_thread: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(outcome.reply, "RESPOSTA_SINTETIZADA_FINAL");
        assert_eq!(std::fs::read_to_string(&counter_file).unwrap().trim(), "2");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn whatsapp_outbound_context_quoted_reply_parse_retry_and_cron_toggle_work_e2e() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let mock_bin = tmp.path().join("mock-claude.sh");
        let counter_file = tmp.path().join("step.count");
        let prompt1_file = tmp.path().join("prompt1.txt");
        let prompt2_file = tmp.path().join("prompt2.txt");

        let script = format!(
            r#"#!/bin/sh
COUNTER="{counter}"
STEP=0
if [ -f "$COUNTER" ]; then STEP=$(cat "$COUNTER"); fi
STEP=$((STEP + 1))
echo "$STEP" > "$COUNTER"
if [ "$STEP" -eq 1 ]; then
  cat > "{p1}"
  printf '%s\n' '{{"type":"result","result":"<nexus_tool>{{invalid json</nexus_tool>"}}'
elif [ "$STEP" -eq 2 ]; then
  cat > "{p2}"
  printf '%s\n' '{{"type":"result","result":"<nexus_tool>{{\"name\":\"cron.toggle\",\"args\":{{\"cron_id_or_name\":\"demo-noisy\",\"enabled\":false}}}}</nexus_tool>"}}'
else
  cat > /dev/null
  printf '%s\n' '{{"type":"result","result":"Cron demo-noisy pausado e links verificados."}}'
fi
"#,
            counter = counter_file.display(),
            p1 = prompt1_file.display(),
            p2 = prompt2_file.display(),
        );
        std::fs::write(&mock_bin, script).unwrap();
        let mut perms = std::fs::metadata(&mock_bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&mock_bin, perms).unwrap();

        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                r#"
[slots.mock-c]
kind = "cli_sub"
driver = "claude-code"
model_family = "claude"
model = "default"
binary = "{}"
quota_pool = "pool-c"
weight = 1
"#,
                mock_bin.display()
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "subscription_first"
chain = ["mock-c"]
"#,
        )
        .unwrap();

        let cfg = Config::load(&cfg_dir).unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        ledger
            .upsert_cron_job(&nexus_ledger::UpsertCronJob {
                cron_id: "crn_noisy",
                name: "demo-noisy",
                kind: nexus_protocol::CronKind::Script,
                schedule_expr: "*/5 * * * *",
                timezone: "UTC",
                project_id: None,
                role_profile: "automation",
                prompt_template: "",
                script_path: Some("/bin/true"),
                working_dir: None,
                sensitivity: nexus_protocol::Sensitivity::Standard,
                missed_policy: "skip_missed",
                next_run_at: 1_900_000_000,
                enabled: true,
            })
            .await
            .unwrap();

        let mut router = Router::new(cfg, ledger.clone(), Arc::new(MemoryStore::default()))
            .await
            .unwrap();
        register_cli_drivers(&mut router);
        let router = Arc::new(router);
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, mut outbound_rx) = broadcast::channel(8);
        let (_tx_shut, rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut,
        };

        // 1) Push a proactive alert -> must persist in `whatsapp_outbound_log` with its
        //    link intact.
        crate::http::dispatch_self_whatsapp(
            &state,
            "api_send",
            "Price alert 19:07 (1 item)\nhttps://x.com/example/status/1000000000000000009",
        )
        .await
        .unwrap();
        let pushed = outbound_rx.recv().await.unwrap();
        assert!(pushed.contains("1000000000000000009"), "{pushed}");

        // 2) Slash command WITH quoted_text must still execute deterministically (0-token).
        let slash = state
            .handle_whatsapp_incoming("/status", None, None, Some("Price alert 19:07"), false)
            .await
            .unwrap();
        assert!(slash.zero_token);
        assert!(slash.reply.contains("Subscriptions"));

        // 3) Prose reply WITH quoted_text: sees BOTH recent outbound alert AND quoted text,
        //    recovers from step-1 malformed `<nexus_tool>` JSON, and pauses for Tier 2
        //    approval on `cron.toggle` in Balanced mode.
        let reply = state
            .handle_whatsapp_incoming(
                "esses links e pausa o demo-noisy",
                None,
                None,
                Some("Price alert 19:07 (1 item)"),
                false,
            )
            .await
            .unwrap();
        assert!(reply.reply.contains("Approval needed"), "{}", reply.reply);
        assert!(reply.reply.contains("cron.toggle"), "{}", reply.reply);
        let p1 = std::fs::read_to_string(&prompt1_file).unwrap();
        assert!(p1.contains("<recent_whatsapp_notifications>"), "{p1}");
        assert!(
            p1.contains("https://x.com/example/status/1000000000000000009"),
            "{p1}"
        );
        assert!(p1.contains("<quoted_message>"), "{p1}");
        assert!(p1.contains("Price alert 19:07 (1 item)"), "{p1}");
        let p2 = std::fs::read_to_string(&prompt2_file).unwrap();
        assert!(
            p2.contains("Could not parse the `<nexus_tool>` call"),
            "{p2}"
        );
        // Still enabled until the owner approves.
        assert!(
            ledger
                .get_cron_job("crn_noisy")
                .await
                .unwrap()
                .unwrap()
                .enabled
        );

        // 4) Bare `/approve` executes `cron.toggle` and finishes the turn in background.
        let approved = state.handle_whatsapp_text("/approve").await.unwrap();
        assert!(approved.reply.contains("APPROVED"), "{}", approved.reply);
        let bg_msg = tokio::time::timeout(std::time::Duration::from_secs(5), outbound_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            bg_msg.contains("Cron demo-noisy pausado e links verificados."),
            "{bg_msg}"
        );
        assert!(
            !ledger
                .get_cron_job("crn_noisy")
                .await
                .unwrap()
                .unwrap()
                .enabled,
            "cron.toggle should have paused demo-noisy after /approve"
        );

        // 5) `/cron resume` 0-token slash command re-enables it.
        let resumed = state
            .handle_whatsapp_text("/cron resume demo-noisy")
            .await
            .unwrap();
        assert!(resumed.zero_token);
        assert!(resumed.reply.contains("resumed"), "{}", resumed.reply);
        assert!(
            ledger
                .get_cron_job("crn_noisy")
                .await
                .unwrap()
                .unwrap()
                .enabled
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn health_details_requires_auth_and_manual_heal_recovers_orphaned_cron() {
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
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "subscription_first"
chain = ["gemini-sub"]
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

        let now = crate::state::now_secs();
        // An account that left the configuration keeps its row; health ignores it.
        ledger
            .sync_slot(
                &nexus_ledger::SlotRow {
                    slot_id: "old-sub",
                    provider_kind: nexus_protocol::ProviderKind::CliSub,
                    model_family: "gemini",
                    daily_cap_usd: None,
                },
                now,
            )
            .await
            .unwrap();
        // 1) Orphaned RUNNING cron claimed 200s ago (not in watchdog in_flight)
        ledger
            .upsert_cron_job(&nexus_ledger::UpsertCronJob {
                cron_id: "crn_stuck",
                name: "backup-files",
                kind: nexus_protocol::CronKind::Script,
                schedule_expr: "every 1h",
                timezone: "UTC",
                project_id: None,
                role_profile: "script",
                prompt_template: "",
                script_path: Some("/bin/true"),
                working_dir: None,
                sensitivity: Sensitivity::Standard,
                missed_policy: "skip_missed",
                next_run_at: now + 3600,
                enabled: true,
            })
            .await
            .unwrap();
        assert!(
            ledger
                .claim_cron_run("crn_stuck", "crn_stuck:due:1", now + 3600, now - 200)
                .await
                .unwrap()
        );

        // 2) Failed auth cron (Instagram code 190)
        ledger
            .upsert_cron_job(&nexus_ledger::UpsertCronJob {
                cron_id: "crn_ig",
                name: "instagram-dm-check",
                kind: nexus_protocol::CronKind::Script,
                schedule_expr: "every 15m",
                timezone: "UTC",
                project_id: None,
                role_profile: "script",
                prompt_template: "",
                script_path: Some("/bin/true"),
                working_dir: None,
                sensitivity: Sensitivity::Standard,
                missed_policy: "skip_missed",
                next_run_at: now + 900,
                enabled: true,
            })
            .await
            .unwrap();
        assert!(
            ledger
                .claim_cron_run("crn_ig", "crn_ig:due:1", now + 900, now - 30)
                .await
                .unwrap()
        );
        ledger
            .finish_cron_run(
                "crn_ig",
                "crn_ig:due:1",
                "FAILED",
                "Error validating access token (code 190)",
            )
            .await
            .unwrap();

        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _outbound_rx) = broadcast::channel(16);
        let (tx_shut, mut rx_shut) = watch::channel(false);
        let policy = PolicyEngine::new(policies.clone());
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let health_dir = tmp.path().join("health");
        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(health_dir.clone(), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token.clone(),
            outbound_tx,
            shutdown: rx_shut.clone(),
        };

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = crate::http::build_http_router(state.clone());
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = rx_shut.changed().await;
                })
                .await;
        });

        async fn http_req(
            addr: std::net::SocketAddr,
            method: &str,
            path: &str,
            bearer: Option<&str>,
        ) -> (u16, String) {
            use tokio::io::AsyncReadExt;
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            let auth = bearer
                .map(|t| format!("Authorization: Bearer {t}\r\n"))
                .unwrap_or_default();
            let raw = format!(
                "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}Connection: close\r\nContent-Length: 0\r\n\r\n"
            );
            s.write_all(raw.as_bytes()).await.unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).await.unwrap();
            let status: u16 = out
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|c| c.parse().ok())
                .unwrap_or(0);
            let body = out
                .split_once("\r\n\r\n")
                .map(|(_, b)| b.to_owned())
                .unwrap_or_default();
            (status, body)
        }

        // Unauthenticated /api/v1/health succeeds with aggregate counts only (no cron names).
        let (pub_status, pub_body) = http_req(addr, "GET", "/api/v1/health", None).await;
        assert_eq!(pub_status, 200);
        assert!(pub_body.contains("\"overall\":\"degraded\""), "{pub_body}");
        assert!(!pub_body.contains("instagram-dm-check"), "{pub_body}");
        assert!(!pub_body.contains("code 190"), "{pub_body}");

        // Unauthenticated /api/v1/health/details and /heal must reject with 401.
        let (unauth_det, _) = http_req(addr, "GET", "/api/v1/health/details", None).await;
        assert_eq!(unauth_det, 401);
        let (unauth_heal, _) = http_req(addr, "POST", "/api/v1/health/heal", None).await;
        assert_eq!(unauth_heal, 401);

        // Authenticated /api/v1/health/details exposes humanized Instagram issue.
        let (det_status, det_body) =
            http_req(addr, "GET", "/api/v1/health/details", Some(token.expose())).await;
        assert_eq!(det_status, 200);
        let det_json: Value = serde_json::from_str(&det_body).unwrap();
        assert_eq!(det_json["overall"], "degraded");
        assert_eq!(det_json["scheduler"]["failing"], 1);
        assert_eq!(det_json["slots_summary"]["total"], 1, "{det_json}");
        let issues = det_json["issues"].as_array().unwrap();
        assert!(
            issues.iter().any(|i| i["name"] == "instagram-dm-check"
                && i["failure_kind"] == "auth_manual"
                && i["summary"].as_str().unwrap_or("").contains("Instagram")),
            "{det_json}"
        );

        // Authenticated POST /api/v1/health/heal recovers the orphaned RUNNING cron and writes heartbeat.
        let (heal_status, heal_body) =
            http_req(addr, "POST", "/api/v1/health/heal", Some(token.expose())).await;
        assert_eq!(heal_status, 200);
        let heal_json: Value = serde_json::from_str(&heal_body).unwrap();
        let actions = heal_json["actions"].as_array().unwrap();
        assert!(
            actions
                .iter()
                .any(|a| a["kind"] == "orphan_cron_recovered" && a["target"] == "backup-files"),
            "{heal_json}"
        );
        assert!(health_dir.join("heartbeat.json").is_file());
        assert!(health_dir.join("daemon-events.jsonl").is_file());
        assert_eq!(
            ledger
                .get_cron_job("crn_stuck")
                .await
                .unwrap()
                .unwrap()
                .last_status
                .as_deref(),
            Some("INTERRUPTED")
        );

        let _ = tx_shut.send(true);
        let _ = srv.await;
    }

    #[tokio::test]
    async fn http_proactive_companion_endpoints_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            r#"
[slots.mock]
kind = "local"
provider = "openai-compat"
model_family = "local"
model = "llama3"
base_url = "http://127.0.0.1:1"
"#,
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "subscription_first"
chain = ["mock"]
[roles.triage]
strategy = "subscription_first"
chain = ["mock"]
[roles.automation]
strategy = "subscription_first"
chain = ["mock"]
"#,
        )
        .unwrap();

        let config = Config::load(&cfg_dir).unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let mut router = Router::new(config, ledger.clone(), Arc::new(MemoryStore::default()))
            .await
            .unwrap();
        register_cli_drivers(&mut router);
        let router = Arc::new(router);

        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _outbound_rx) = broadcast::channel(16);
        let (tx_shut, mut rx_shut) = watch::channel(false);
        let policy = PolicyEngine::new(policies.clone());
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token.clone(),
            outbound_tx,
            shutdown: rx_shut.clone(),
        };

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = crate::http::build_http_router(state.clone());
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = rx_shut.changed().await;
                })
                .await;
        });

        async fn send_http(
            addr: std::net::SocketAddr,
            method: &str,
            path: &str,
            bearer: Option<&str>,
            body: Option<&str>,
        ) -> (u16, Value) {
            use tokio::io::AsyncReadExt;
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            let auth = bearer
                .map(|t| format!("Authorization: Bearer {t}\r\n"))
                .unwrap_or_default();
            let raw = match body {
                Some(b) => format!(
                    "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                    b.len()
                ),
                None => format!(
                    "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}Connection: close\r\n\r\n"
                ),
            };
            s.write_all(raw.as_bytes()).await.unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).await.unwrap();
            let status: u16 = out
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|c| c.parse().ok())
                .unwrap_or(0);
            let body_str = out.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("{}");
            let json_v =
                serde_json::from_str(body_str).unwrap_or_else(|_| json!({ "raw": body_str }));
            (status, json_v)
        }

        // Unauthenticated overview must return 401.
        let (unauth, _) = send_http(addr, "GET", "/api/v1/companion/overview", None, None).await;
        assert_eq!(unauth, 401);

        // Authenticated overview creates Main chat, and no goals on the owner's behalf.
        let (st_ov, ov) = send_http(
            addr,
            "GET",
            "/api/v1/companion/overview",
            Some(token.expose()),
            None,
        )
        .await;
        assert_eq!(st_ov, 200);
        assert_eq!(ov["main_thread_id"], "thr_companion_main");
        assert_eq!(ov["goals"].as_array().unwrap().len(), 0);
        assert_eq!(ov["signals_configured"], false);

        // Without a signals script a pulse says so, and never reaches a model.
        let (st_pulse, pulse) = send_http(
            addr,
            "POST",
            "/api/v1/companion/pulse",
            Some(token.expose()),
            Some(r#"{"kind":"manual","force":true}"#),
        )
        .await;
        assert_eq!(st_pulse, 200);
        assert_eq!(pulse["status"], "not_configured");
        let (_, tasks) = send_http(addr, "GET", "/api/v1/tasks", Some(token.expose()), None).await;
        assert_eq!(tasks["tasks"].as_array().unwrap().len(), 0);
        assert!(ledger.list_goals(10).await.unwrap().is_empty());

        // A script the owner wrote: its urgent lines and documents come through.
        let script = tmp.path().join("signals.py");
        std::fs::write(
            &script,
            r##"import json
print(json.dumps({
    "sources": {"inbox": {"status": "ok", "fingerprint": "a1", "item_count": 2,
                          "summary": {"unread": 2},
                          "urgent": ["2 invoices due today", " ", 'CRM_PASSWORD="example passphrase"']}},
    "library_mirrors": [{"source_path": "reports/w51.md", "title": "Week 51", "kind": "note",
                         "category": "ops", "content_md": "# Week 51", "source_hash": "h1"}],
}))"##,
        )
        .unwrap();
        let harvest = crate::companion::run_harvester_and_mirror(&state, &script)
            .await
            .unwrap();
        assert_eq!(harvest.harvested_sources, 1);
        assert_eq!(harvest.urgent_signals.len(), 2);
        assert_eq!(harvest.urgent_signals[0], "2 invoices due today");
        assert!(
            !harvest.urgent_signals[1].contains("passphrase"),
            "{:?}",
            harvest.urgent_signals
        );
        let (_, mirrored) = send_http(
            addr,
            "GET",
            "/api/v1/library?source=external",
            Some(token.expose()),
            None,
        )
        .await;
        assert_eq!(mirrored["items"].as_array().unwrap().len(), 1);
        assert_eq!(mirrored["items"][0]["source"], "external");

        // Signals refused by the DLP are reported, and leave the window open for a retry.
        let blocked = tmp.path().join("blocked.py");
        std::fs::write(
            &blocked,
            r#"import json
key = "-----BEGIN " + "PRIVATE KEY-----\n" + "A" * 24
print(json.dumps({"sources": {"inbox": {"status": "ok", "fingerprint": "b1", "summary": {"k": key}}}}))"#,
        )
        .unwrap();
        for _ in 0..2 {
            let report = crate::companion::run_companion_pulse_with_window_key(
                &state,
                Some(&blocked),
                "morning",
                false,
                Some("pulse_state:test:blocked"),
            )
            .await
            .unwrap();
            assert_eq!(report.status, "dlp_blocked");
        }

        // A scheduled run that finds no signals settles its window: one script run, no model.
        let quiet = tmp.path().join("quiet.py");
        std::fs::write(&quiet, r#"print('{"sources": {}, "library_mirrors": []}')"#).unwrap();
        for expected in ["no_signals", "skipped_already_ran"] {
            let report = crate::companion::run_companion_pulse_with_window_key(
                &state,
                Some(&quiet),
                "morning",
                false,
                Some("pulse_state:test:morning"),
            )
            .await
            .unwrap();
            assert_eq!(report.status, expected);
        }
        let (_, tasks) = send_http(addr, "GET", "/api/v1/tasks", Some(token.expose()), None).await;
        assert!(!tasks.to_string().contains("Companion pulse"), "{tasks}");

        // Library create + patch computes last_edited_diff.
        let (st_lib, lib_c) = send_http(
            addr,
            "POST",
            "/api/v1/library",
            Some(token.expose()),
            Some(r#"{"title":"Draft script","kind":"script","category":"content","content_md":"Linha 1\nLinha 2"}"#),
        )
        .await;
        assert_eq!(st_lib, 200);
        let lib_id = lib_c["item_id"].as_str().unwrap();

        let (st_patch, _) = send_http(
            addr,
            "PATCH",
            &format!("/api/v1/library/{lib_id}"),
            Some(token.expose()),
            Some(r#"{"content_md":"Linha 1\nLinha 2 editada"}"#),
        )
        .await;
        assert_eq!(st_patch, 200);

        let (st_get, lib_g) = send_http(
            addr,
            "GET",
            &format!("/api/v1/library/{lib_id}"),
            Some(token.expose()),
            None,
        )
        .await;
        assert_eq!(st_get, 200);
        assert!(
            lib_g["item"]["last_edited_diff"]
                .as_str()
                .unwrap_or("")
                .contains("+ Linha 2 editada")
        );

        // 3 dismissals in same category create an anti_pattern learning.
        let future = crate::state::now_secs() + 86_400;
        for i in 1..=3 {
            let iid = format!("ida_t{i}");
            let fp = format!("fp_t{i}");
            ledger
                .upsert_companion_idea(&nexus_ledger::NewCompanionIdea {
                    idea_id: &iid,
                    fingerprint: &fp,
                    title: "Posso testar ideia",
                    summary: "Ideia de teste para descarte",
                    category: "content",
                    icon_key: "film",
                    action_prompt: "Gerar roteiro",
                    source_refs_json: r#"["content_social:test"]"#,
                    confidence: 0.7,
                    goal_id: None,
                    space_id: None,
                    expires_at: future,
                })
                .await
                .unwrap();
            let (st_act, act_v) = send_http(
                addr,
                "POST",
                &format!("/api/v1/ideas/{iid}/act"),
                Some(token.expose()),
                Some(r#"{"action":"dismiss","note":"muito longo"}"#),
            )
            .await;
            assert_eq!(st_act, 200);
            if i == 3 {
                assert_eq!(act_v["learning_created"], true);
            }
        }

        let (st_lrn, lrn_v) =
            send_http(addr, "GET", "/api/v1/learnings", Some(token.expose()), None).await;
        assert_eq!(st_lrn, 200);
        assert!(
            lrn_v["learnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l["kind"] == "anti_pattern" && l["category"] == "content")
        );

        let draft_ctx = crate::tools::ToolContext {
            task_id: "tsk_draft".into(),
            root_task_id: "tsk_draft".into(),
            thread_id: None,
            depth: 0,
            autonomy: nexus_protocol::AutonomyMode::Balanced,
            goal_id: None,
            notify_whatsapp: false,
        };
        let outcome = crate::tools::execute_tool(
            &state,
            &draft_ctx,
            "whatsapp.notify_owner",
            &json!({ "text": "ping" }),
            false,
        )
        .await;
        assert!(matches!(outcome, crate::tools::ToolExecOutcome::Denied(_)));

        let _ = tx_shut.send(true);
        let _ = srv.await;
    }

    #[tokio::test]
    async fn timed_out_claude_turn_becomes_resumable_and_sweeper_relaunches_it() {
        use crate::external_resume::{
            ExternalResumeCheckpoint, ResumeDecision, TimedOutTurn, decide_resume, record_timeout,
        };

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
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "subscription_first"
chain = ["gemini-sub"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _) = broadcast::channel(16);
        let (_tx_shut, rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();
        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut,
        };

        let tid = "tsk_ext_timeout";
        ledger
            .insert_task(&NewTask {
                task_id: tid,
                root_task_id: tid,
                parent_task_id: None,
                role: "coder",
                objective: "[claude-code] proj · tarefa longa",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        ledger
            .set_task_project_and_budget(tid, Some("proj"), None)
            .await
            .unwrap();

        // Attempt 1 is killed by the daemon idle timeout with a bound session id.
        let now = crate::state::now_secs();
        let progress = crate::external_resume::progress_path_for(
            &crate::external_resume::progress_dir(&state.artifacts_dir),
            tid,
        )
        .unwrap();
        let progress =
            crate::external_resume::seed_progress_file(&progress, tid, "tarefa longa").unwrap();
        let cp = record_timeout(
            None,
            &TimedOutTurn {
                source: "claude-code",
                project_id: "proj",
                // Outside HOME: the relaunch fails validation before spawning `claude`.
                repo_path: "/nonexistent-nexus-test-repo",
                session_id: "2b3c4d5e-0000-4000-8000-000000000002",
                handed_off_from: None,
                notify_whatsapp: false,
                progress_path: Some(&progress),
                started_at: now - 1_900,
                ended_at: now,
                reason: "sessão claude-code ficou 1800s sem nenhuma saída",
            },
        );
        let ResumeDecision::Resume {
            next_attempt,
            resume_at,
        } = decide_resume(cp.attempts_done(), cp.first_started_at, now)
        else {
            panic!("first timeout must be resumable");
        };
        assert_eq!(next_attempt, 2);
        let outcome = crate::state::suspend_external_turn_for_resume(
            &state,
            tid,
            &cp,
            next_attempt,
            resume_at,
        )
        .await;
        match outcome {
            crate::state::SuspendOutcome::Suspended(msg) => {
                assert!(msg.contains("Task not finished"), "{msg}");
                assert!(msg.contains("attempt 2/6"), "{msg}");
            }
            _ => panic!("timeout must park the task as resumable"),
        }

        let parked = ledger.get_task(tid).await.unwrap().unwrap();
        assert_eq!(parked.status, TaskStatus::SuspendedQuota);
        assert_eq!(parked.resume_at, Some(resume_at));
        let stored =
            ExternalResumeCheckpoint::parse(parked.checkpoint_json.as_deref().unwrap()).unwrap();
        assert_eq!(stored, cp);
        let (_, recent) = state.code_runners.list_external_turns();
        assert_eq!(recent[0].status, "RESUMING");
        let note = std::fs::read_to_string(&progress).unwrap();
        assert!(note.contains("next attempt 2/6"), "{note}");

        // Before `resume_at` the sweeper leaves it parked (never fails it as corrupt).
        assert_eq!(
            crate::agent::sweep_recoverable_agents_at(&state, resume_at - 1).await,
            0
        );
        assert_eq!(
            ledger.get_task(tid).await.unwrap().unwrap().status,
            TaskStatus::SuspendedQuota
        );

        // Once due, the sweeper claims it and relaunches attempt 2.
        assert_eq!(
            crate::agent::sweep_recoverable_agents_at(&state, resume_at + 1).await,
            1
        );
        let mut final_task = None;
        for _ in 0..80 {
            let t = ledger.get_task(tid).await.unwrap().unwrap();
            if t.status == TaskStatus::Failed {
                final_task = Some(t);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert!(final_task.is_some(), "relaunched attempt must finalize");
        let events = ledger.events_for_task(tid).await.unwrap();
        let last_err = events
            .iter()
            .rev()
            .find(|e| e.event_type == nexus_protocol::EventType::Error)
            .unwrap();
        // A non-timeout failure on a resumed attempt is reported with its attempt number.
        assert!(
            last_err.payload_json.contains("attempt 2/6"),
            "{}",
            last_err.payload_json
        );
        assert!(
            events
                .iter()
                .any(|e| e.payload_json.contains("auto_resume")),
            "resume must be logged"
        );

        // Daemon restart mid-attempt: RUNNING with a resume checkpoint and no live
        // worker is counted as a lost attempt and parked again (not left orphaned).
        let orphan = "tsk_ext_orphan";
        ledger
            .insert_task(&NewTask {
                task_id: orphan,
                root_task_id: orphan,
                parent_task_id: None,
                role: "coder",
                objective: "[claude-code] proj · orfã",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        let orphan_cp = serde_json::to_string(&cp).unwrap();
        ledger
            .save_task_checkpoint(orphan, TaskStatus::Running, 0, &orphan_cp, None)
            .await
            .unwrap();
        let sweep_now = crate::state::now_secs();
        crate::agent::sweep_recoverable_agents_at(&state, sweep_now).await;
        let parked = ledger.get_task(orphan).await.unwrap().unwrap();
        assert_eq!(parked.status, TaskStatus::SuspendedQuota);
        let parked_cp =
            ExternalResumeCheckpoint::parse(parked.checkpoint_json.as_deref().unwrap()).unwrap();
        assert_eq!(parked_cp.attempts_done(), 2);
        assert!(parked.resume_at.unwrap() > sweep_now);

        // Budget ran out while waiting (daemon was down > 12 h): never relaunched.
        let expired = "tsk_ext_expired";
        ledger
            .insert_task(&NewTask {
                task_id: expired,
                root_task_id: expired,
                parent_task_id: None,
                role: "coder",
                objective: "[claude-code] proj · vencida",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        let mut old_cp = cp.clone();
        old_cp.first_started_at = sweep_now - 13 * 3600;
        let old_raw = serde_json::to_string(&old_cp).unwrap();
        ledger
            .save_task_checkpoint(
                expired,
                TaskStatus::SuspendedQuota,
                0,
                &old_raw,
                Some(sweep_now - 60),
            )
            .await
            .unwrap();
        assert_eq!(
            crate::agent::sweep_recoverable_agents_at(&state, sweep_now).await,
            0
        );
        assert_eq!(
            ledger.get_task(expired).await.unwrap().unwrap().status,
            TaskStatus::Failed
        );
        let expired_events = ledger.events_for_task(expired).await.unwrap();
        assert!(
            expired_events
                .iter()
                .any(|e| e.payload_json.contains("resume budget spent")),
            "exhausted budget must be reported honestly"
        );
    }

    #[tokio::test]
    async fn daemon_restart_parks_and_immediately_resumes_checkpointed_claude_turn() {
        use crate::external_resume::{
            ExternalResumeCheckpoint, checkpoint_for_running_turn, park_active_turns_for_restart,
        };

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
max_review_rounds = 3
default_task_budget_usd = 0.0
[roles.chat]
strategy = "subscription_first"
chain = ["gemini-sub"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _) = broadcast::channel(16);
        let (_tx_shut, rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();
        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut,
        };

        let now = crate::state::now_secs();
        let tid = "tsk_restart_run";
        let done_tid = "tsk_restart_done";
        for (id, status) in [(tid, TaskStatus::Running), (done_tid, TaskStatus::Done)] {
            ledger
                .insert_task(&NewTask {
                    task_id: id,
                    root_task_id: id,
                    parent_task_id: None,
                    role: "coder",
                    objective: "[claude-code] proj · restart task",
                    status,
                    sensitivity: Sensitivity::Standard,
                })
                .await
                .unwrap();
        }

        let progress = crate::external_resume::progress_path_for(
            &crate::external_resume::progress_dir(&state.artifacts_dir),
            tid,
        )
        .unwrap();
        let progress =
            crate::external_resume::seed_progress_file(&progress, tid, "restart task").unwrap();
        let init_cp = checkpoint_for_running_turn(
            None,
            "claude-code",
            "proj",
            "/nonexistent-nexus-test-repo",
            "3c4d5e6f-0000-4000-8000-000000000003",
            None,
            false,
            Some(&progress),
            now - 10,
            Some("claude-opus-5-6"),
            Some("xhigh"),
        );
        let init_raw = serde_json::to_string(&init_cp).unwrap();
        assert!(
            ledger
                .set_running_task_checkpoint(tid, &init_raw)
                .await
                .unwrap()
        );
        assert!(
            !ledger
                .set_running_task_checkpoint(done_tid, &init_raw)
                .await
                .unwrap()
        );

        assert_eq!(
            crate::agent::fail_orphaned_tasks_at_boot(&state, now).await,
            0
        );
        assert_eq!(
            ledger.get_task(tid).await.unwrap().unwrap().status,
            TaskStatus::Running
        );

        assert_eq!(
            park_active_turns_for_restart(&state, &[tid.to_owned(), done_tid.to_owned()], now)
                .await,
            1
        );
        let parked = ledger.get_task(tid).await.unwrap().unwrap();
        assert_eq!(parked.status, TaskStatus::SuspendedQuota);
        assert_eq!(parked.resume_at, Some(now));
        let cp1 =
            ExternalResumeCheckpoint::parse(parked.checkpoint_json.as_deref().unwrap()).unwrap();
        assert_eq!(cp1.attempts_done(), 1);
        assert_eq!(cp1.model.as_deref(), Some("claude-opus-5-6"));
        assert_eq!(cp1.effort.as_deref(), Some("xhigh"));
        assert_eq!(
            ledger.get_task(done_tid).await.unwrap().unwrap().status,
            TaskStatus::Done
        );
        let note = std::fs::read_to_string(&progress).unwrap();
        assert!(
            note.contains("daemon restarting; automatic resume scheduled"),
            "{note}"
        );

        assert_eq!(
            crate::agent::sweep_recoverable_agents_at(&state, now).await,
            1
        );

        let tid2 = "tsk_restart_second";
        ledger
            .insert_task(&NewTask {
                task_id: tid2,
                root_task_id: tid2,
                parent_task_id: None,
                role: "coder",
                objective: "[claude-code] proj · second restart",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        let raw1 = serde_json::to_string(&cp1).unwrap();
        assert!(
            ledger
                .set_running_task_checkpoint(tid2, &raw1)
                .await
                .unwrap()
        );
        let now2 = now + 10;
        assert_eq!(
            park_active_turns_for_restart(&state, &[tid2.to_owned()], now2).await,
            1
        );
        let parked2 = ledger.get_task(tid2).await.unwrap().unwrap();
        assert_eq!(parked2.status, TaskStatus::SuspendedQuota);
        assert!(parked2.resume_at.unwrap() > now2);
        let cp2 =
            ExternalResumeCheckpoint::parse(parked2.checkpoint_json.as_deref().unwrap()).unwrap();
        assert_eq!(cp2.attempts_done(), 2);
    }

    #[tokio::test]
    async fn abort_all_external_ids_excludes_finalizing_turns() {
        let runners = crate::state::CodeRunnerHub::new();
        let now = crate::state::now_secs();
        let noop_fin = tokio::spawn(std::future::pending::<()>());
        let noop_act = tokio::spawn(std::future::pending::<()>());
        let mk_turn = |id: &str| crate::state::ActiveExternalTurn {
            task_id: id.to_owned(),
            source: "claude-code".to_owned(),
            project_id: "proj".to_owned(),
            session_id: None,
            handed_off_from: None,
            prompt_snippet: "test".to_owned(),
            stage: "running".to_owned(),
            bucket: None,
            last_tool: None,
            steps: Vec::new(),
            steps_dropped: 0,
            partial_reply: None,
            started_at: now,
            updated_at: now,
        };
        runners.start_external_turn(mk_turn("tsk_fin"), noop_fin.abort_handle());
        runners.start_external_turn(mk_turn("tsk_act"), noop_act.abort_handle());
        assert!(runners.begin_finalize_external_turn("tsk_fin"));
        let abortable = runners.abort_all_external_ids();
        assert_eq!(abortable, vec!["tsk_act".to_owned()]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn whatsapp_smart_routing_recruits_roles_avoids_warm_slot_leak_and_respects_pin() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let triage_bin = tmp.path().join("mock-triage.sh");
        let arch_bin = tmp.path().join("mock-arch.sh");
        std::fs::write(
            &triage_bin,
            "#!/bin/sh\nprintf '{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"TRIAGE_OK\"}}\\n'\n",
        )
        .unwrap();
        std::fs::write(
            &arch_bin,
            "#!/bin/sh\nprintf '{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"ARCH_OK\"}}\\n'\n",
        )
        .unwrap();
        for p in [&triage_bin, &arch_bin] {
            let mut perms = std::fs::metadata(p).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(p, perms).unwrap();
        }

        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                r#"
[slots.triage-slot]
kind = "cli_sub"
driver = "antigravity-cli"
model_family = "gemini"
model = "gemini-4-hydrogen-medium"
binary = "{}"

[slots.arch-slot]
kind = "cli_sub"
driver = "antigravity-cli"
model_family = "gemini"
model = "gemini-4-neon-xhigh"
binary = "{}"

[slots.codex-rev]
kind = "cli_sub"
driver = "codex-cli"
model_family = "openai"
model = "gpt-6.2-sol"
binary = "{}"
"#,
                triage_bin.display(),
                arch_bin.display(),
                arch_bin.display()
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0

[roles.triage]
strategy = "subscription_first"
chain = ["triage-slot", "arch-slot"]

[roles.chat]
strategy = "subscription_first"
chain = ["arch-slot", "triage-slot"]

[roles.architect]
strategy = "subscription_first"
chain = ["arch-slot", "triage-slot"]

[roles.reviewer]
strategy = "different_family_than_author"
chain = ["codex-rev", "arch-slot"]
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
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _) = broadcast::channel(16);
        let (tx_shut, rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ),
            swarm_runner: Arc::new(nexus_orchestrator::SwarmRunner::new(DagOrchestrator::new(
                ledger.clone(),
                Arc::clone(&router),
                WorktreeManager::new(tmp.path().join("worktrees")),
                dlp.clone(),
            ))),
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig::default(),
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token.clone(),
            outbound_tx,
            shutdown: rx_shut.clone(),
        };

        let sock = tmp.path().join("sockets/nexus.sock");
        let sock_c = sock.clone();
        let srv = tokio::spawn(async move { serve_ipc(&sock_c, state, rx_shut).await });
        for _ in 0..40 {
            if sock.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }

        let s = UnixStream::connect(&sock).await.unwrap();
        let (rh, mut wh) = s.into_split();
        let mut r = BufReader::new(rh);
        let hello = json!({
            "jsonrpc": "2.0",
            "id": "1",
            "method": "ipc.hello",
            "params": { "token": token.expose(), "client": "test-wa" }
        });
        wh.write_all(format!("{hello}\n").as_bytes()).await.unwrap();
        let mut line = String::new();
        r.read_line(&mut line).await.unwrap();
        assert!(line.contains("\"ok\":true"), "{line}");

        let req_hi = json!({
            "jsonrpc": "2.0",
            "id": "2",
            "method": "whatsapp.incoming",
            "params": { "text": "oi" }
        });
        wh.write_all(format!("{req_hi}\n").as_bytes())
            .await
            .unwrap();
        line.clear();
        r.read_line(&mut line).await.unwrap();
        let v_hi: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            v_hi["result"]["route_role"].as_str(),
            Some("triage"),
            "{line}"
        );
        assert_eq!(
            v_hi["result"]["slot_id"].as_str(),
            Some("triage-slot"),
            "{line}"
        );

        let req_arch = json!({
            "jsonrpc": "2.0",
            "id": "3",
            "method": "whatsapp.incoming",
            "params": {
                "text": "[Áudio]: vamos reestruturar a arquitetura do orquestrador",
                "is_audio": true
            }
        });
        wh.write_all(format!("{req_arch}\n").as_bytes())
            .await
            .unwrap();
        line.clear();
        r.read_line(&mut line).await.unwrap();
        let v_arch: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            v_arch["result"]["route_role"].as_str(),
            Some("architect"),
            "{line}"
        );
        assert_eq!(
            v_arch["result"]["slot_id"].as_str(),
            Some("arch-slot"),
            "{line}"
        );

        let recent = ledger.recent_tasks(5).await.unwrap();
        let arch_task = recent.iter().find(|t| t.role == "architect").unwrap();
        let evs = ledger.events_for_task(&arch_task.task_id).await.unwrap();
        let created = evs
            .iter()
            .find(|e| e.event_type == nexus_protocol::EventType::TaskCreated)
            .unwrap();
        assert!(
            created.payload_json.contains("\"is_audio\":true"),
            "{}",
            created.payload_json
        );

        let req_route = json!({
            "jsonrpc": "2.0",
            "id": "4",
            "method": "whatsapp.incoming",
            "params": { "text": "/route revisa esse diff em auth.rs" }
        });
        wh.write_all(format!("{req_route}\n").as_bytes())
            .await
            .unwrap();
        line.clear();
        r.read_line(&mut line).await.unwrap();
        let v_route: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v_route["result"]["zero_token"].as_bool(), Some(true));
        let route_reply = v_route["result"]["reply"].as_str().unwrap();
        assert!(route_reply.contains("reviewer"), "{route_reply}");
        assert!(route_reply.contains("codex-rev"), "{route_reply}");

        let req_pin = json!({
            "jsonrpc": "2.0",
            "id": "5",
            "method": "whatsapp.incoming",
            "params": { "text": "/pin triage-slot" }
        });
        wh.write_all(format!("{req_pin}\n").as_bytes())
            .await
            .unwrap();
        line.clear();
        r.read_line(&mut line).await.unwrap();
        assert!(line.contains("triage-slot"), "{line}");

        let req_pinned_turn = json!({
            "jsonrpc": "2.0",
            "id": "6",
            "method": "whatsapp.incoming",
            "params": { "text": "vamos desenhar a arquitetura do swarm" }
        });
        wh.write_all(format!("{req_pinned_turn}\n").as_bytes())
            .await
            .unwrap();
        line.clear();
        r.read_line(&mut line).await.unwrap();
        let v_pinned: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            v_pinned["result"]["route_role"].as_str(),
            Some("chat"),
            "{line}"
        );
        assert_eq!(
            v_pinned["result"]["slot_id"].as_str(),
            Some("triage-slot"),
            "{line}"
        );

        let req_route_pinned = json!({
            "jsonrpc": "2.0",
            "id": "7",
            "method": "whatsapp.incoming",
            "params": { "text": "/route arquiteta o swarm" }
        });
        wh.write_all(format!("{req_route_pinned}\n").as_bytes())
            .await
            .unwrap();
        line.clear();
        r.read_line(&mut line).await.unwrap();
        let v_rp: Value = serde_json::from_str(&line).unwrap();
        let rp_reply = v_rp["result"]["reply"].as_str().unwrap();
        assert!(rp_reply.contains("pinned"), "{rp_reply}");
        assert!(rp_reply.contains("triage-slot"), "{rp_reply}");

        let _ = tx_shut.send(true);
        let _ = srv.await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn swarm_and_rules_http_routes_enforce_auth_confinement_and_lifecycle() {
        use std::collections::BTreeMap;
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let target_parent = crate::home_fixture_parent();
        let confined_tmp = tempfile::Builder::new()
            .prefix(".nexus_rules_http_")
            .tempdir_in(&target_parent)
            .unwrap();
        let repo_in_home = confined_tmp.path().join("demo_repo");
        std::fs::create_dir_all(&repo_in_home).unwrap();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@nexus.local"],
            &["config", "user.name", "Nexus Test"],
        ] {
            assert!(
                tokio::process::Command::new("git")
                    .arg("-C")
                    .arg(&repo_in_home)
                    .args(args)
                    .status()
                    .await
                    .unwrap()
                    .success()
            );
        }
        let mut seed_lines = String::from("# Project Rules\n");
        for i in 1..=82 {
            seed_lines.push_str(&format!("- Rule line {i}\n"));
        }
        std::fs::write(repo_in_home.join("AGENTS.md"), &seed_lines).unwrap();
        for args in [&["add", "AGENTS.md"][..], &["commit", "-m", "initial"]] {
            assert!(
                tokio::process::Command::new("git")
                    .arg("-C")
                    .arg(&repo_in_home)
                    .args(args)
                    .status()
                    .await
                    .unwrap()
                    .success()
            );
        }

        let escape_repo = tmp.path().join("outside_home_repo");
        std::fs::create_dir_all(&escape_repo).unwrap();

        let script_claude = tmp.path().join("fake-claude-http");
        std::fs::write(
            &script_claude,
            "#!/bin/sh\ncat >/dev/null\necho 'changed' >> README.md\nprintf '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false}\\n'\n",
        )
        .unwrap();
        let mut p = std::fs::metadata(&script_claude).unwrap().permissions();
        p.set_mode(0o755);
        std::fs::set_permissions(&script_claude, p).unwrap();

        let cfg_dir = tmp.path().join("cfg");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                "[slots.claude-sub]\nkind = \"cli_sub\"\ndriver = \"claude-code\"\nmodel_family = \"claude\"\nmodel = \"default\"\nbinary = \"{}\"\n",
                script_claude.display()
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            "[global]\nmax_delegation_depth = 2\nmax_review_rounds = 2\ndefault_task_budget_usd = 0.0\n[roles.coder]\nstrategy = \"subscription_first\"\nchain = [\"claude-sub\"]\n[roles.reviewer]\nstrategy = \"different_family_than_author\"\nchain = [\"claude-sub\"]\n",
        )
        .unwrap();

        let cfg = Config::load(&cfg_dir).unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let mut router = Router::new(cfg, ledger.clone(), Arc::new(MemoryStore::default()))
            .await
            .unwrap();
        register_cli_drivers(&mut router);
        let router = Arc::new(router);

        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _) = broadcast::channel(16);
        let (tx_shut, mut rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let mut projects = BTreeMap::new();
        projects.insert(
            "demo".to_owned(),
            nexus_protocol::ProjectSpec {
                repo_path: repo_in_home.to_string_lossy().into_owned(),
                test_cmd: Some("git status --short".into()),
                lint_cmd: None,
                role_overrides: BTreeMap::new(),
            },
        );
        projects.insert(
            "outside".to_owned(),
            nexus_protocol::ProjectSpec {
                repo_path: escape_repo.to_string_lossy().into_owned(),
                test_cmd: None,
                lint_cmd: None,
                role_overrides: BTreeMap::new(),
            },
        );

        let orch = DagOrchestrator::new(
            ledger.clone(),
            Arc::clone(&router),
            WorktreeManager::new(tmp.path().join("worktrees")),
            dlp.clone(),
        );
        let code_runners = crate::state::CodeRunnerHub::new();
        let swarm_live = Arc::new(crate::state::DaemonSwarmLiveSink::new(
            ledger.clone(),
            code_runners.clone(),
            dlp.clone(),
        ));
        let swarm_runner =
            Arc::new(nexus_orchestrator::SwarmRunner::new(orch.clone()).with_live_sink(swarm_live));

        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: orch,
            swarm_runner,
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners,
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig { projects },
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token.clone(),
            outbound_tx,
            shutdown: rx_shut.clone(),
        };

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = crate::http::build_http_router(state);
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = rx_shut.changed().await;
                })
                .await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://{addr}");
        let auth = format!("Bearer {}", token.expose());

        let r_unauth = client
            .get(format!("{base}/api/v1/projects/demo/rules"))
            .send()
            .await
            .unwrap();
        assert_eq!(r_unauth.status(), reqwest::StatusCode::UNAUTHORIZED);
        let r_unauth_sw = client
            .get(format!("{base}/api/v1/projects/demo/swarms"))
            .send()
            .await
            .unwrap();
        assert_eq!(r_unauth_sw.status(), reqwest::StatusCode::UNAUTHORIZED);
        let r_unauth_all_sw = client
            .get(format!("{base}/api/v1/swarms"))
            .send()
            .await
            .unwrap();
        assert_eq!(r_unauth_all_sw.status(), reqwest::StatusCode::UNAUTHORIZED);

        let r_out = client
            .get(format!("{base}/api/v1/projects/outside/rules"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(r_out.status(), reqwest::StatusCode::FORBIDDEN);

        let r_rules = client
            .get(format!("{base}/api/v1/projects/demo/rules"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(r_rules.status(), reqwest::StatusCode::OK);
        let v_rules: Value = serde_json::from_str(&r_rules.text().await.unwrap()).unwrap();
        assert_eq!(v_rules["filename"], "AGENTS.md");
        assert_eq!(v_rules["over_80_lines"], true);

        let r_secret = client
            .post(format!("{base}/api/v1/projects/demo/rules"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(concat!(
                r#"{"rule":"AWS_SECRET_ACCESS_KEY=wJalrXUtnFEMI/"#,
                r#"K7MDENG/bPxRfiCYEXAMPLEKEY"}"#
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r_secret.status(), reqwest::StatusCode::BAD_REQUEST);

        let r_append = client
            .post(format!("{base}/api/v1/projects/demo/rules"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(r#"{"rule":"- Always run tests before merge."}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(r_append.status(), reqwest::StatusCode::OK);
        assert!(
            std::fs::read_to_string(repo_in_home.join("AGENTS.md"))
                .unwrap()
                .contains("Always run tests before merge.")
        );

        let shared_rules = repo_in_home.join("SHARED_RULES.md");
        std::fs::write(&shared_rules, "# Shared\n").unwrap();
        std::fs::set_permissions(&shared_rules, std::fs::Permissions::from_mode(0o600)).unwrap();
        let claude_md = repo_in_home.join("CLAUDE.md");
        std::os::unix::fs::symlink(&shared_rules, &claude_md).unwrap();
        let r_sym = client
            .post(format!("{base}/api/v1/projects/demo/rules"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(r#"{"rule":"- Follow shared rule.","target":"CLAUDE.md"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(r_sym.status(), reqwest::StatusCode::OK);
        assert!(
            std::fs::symlink_metadata(&claude_md)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            std::fs::metadata(&shared_rules)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert!(
            std::fs::read_to_string(&shared_rules)
                .unwrap()
                .contains("Follow shared rule.")
        );
        std::fs::write(&shared_rules, "x".repeat(128 * 1024 - 4)).unwrap();
        let r_too_big = client
            .post(format!("{base}/api/v1/projects/demo/rules"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(r#"{"rule":"- Would overflow 128 KiB limit.","target":"CLAUDE.md"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(r_too_big.status(), reqwest::StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(
            std::fs::metadata(&shared_rules).unwrap().len(),
            128 * 1024 - 4
        );

        let r_sw_out = client
            .post(format!("{base}/api/v1/projects/outside/swarms"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(r#"{"goal":"Escape HOME","autonomy_mode":"assisted","max_concurrency":2}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(r_sw_out.status(), reqwest::StatusCode::FORBIDDEN);

        let r_sw_pem = client
            .post(format!("{base}/api/v1/projects/demo/swarms"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(concat!(
                r#"{"goal":"Use -----BEGIN RSA "#,
                r#"PRIVATE KEY-----\nMIIEowIBAAKCAQEAtEst1234\n-----END RSA "#,
                r#"PRIVATE KEY-----","autonomy_mode":"assisted","max_concurrency":2}"#
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r_sw_pem.status(), reqwest::StatusCode::BAD_REQUEST);

        let r_create = client
            .post(format!("{base}/api/v1/projects/demo/swarms"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(r#"{"goal":"Implement demo feature","autonomy_mode":"assisted","max_concurrency":2}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(r_create.status(), reqwest::StatusCode::OK);
        let v_sw: Value = serde_json::from_str(&r_create.text().await.unwrap()).unwrap();
        let swarm_id = v_sw["swarm"]["swarm_id"].as_str().unwrap().to_owned();
        assert_eq!(v_sw["swarm"]["status"], "AWAITING_PLAN");
        assert_eq!(v_sw["attention"][0]["kind"], "awaiting_plan");

        let r_bypass_resume = client
            .post(format!("{base}/api/v1/swarms/{swarm_id}/resume"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(r_bypass_resume.status(), reqwest::StatusCode::BAD_REQUEST);

        let r_list = client
            .get(format!("{base}/api/v1/projects/demo/swarms"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(r_list.status(), reqwest::StatusCode::OK);
        let v_list: Value = serde_json::from_str(&r_list.text().await.unwrap()).unwrap();
        assert_eq!(v_list["swarms"][0]["swarm_id"], swarm_id);

        let r_all = client
            .get(format!("{base}/api/v1/swarms"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(r_all.status(), reqwest::StatusCode::OK);
        let v_all: Value = serde_json::from_str(&r_all.text().await.unwrap()).unwrap();
        assert_eq!(v_all["swarms"][0]["swarm_id"], swarm_id);
        assert!(!v_all["swarms"][0]["nodes"].as_array().unwrap().is_empty());

        let r_cancel = client
            .post(format!("{base}/api/v1/swarms/{swarm_id}/cancel"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(r_cancel.status(), reqwest::StatusCode::OK);
        let v_canc: Value = serde_json::from_str(&r_cancel.text().await.unwrap()).unwrap();
        assert_eq!(v_canc["swarm"]["status"], "CANCELLED");
        assert_eq!(v_canc["attention"].as_array().unwrap().len(), 0);

        let root_tid = v_sw["swarm"]["root_task_id"].as_str().unwrap();
        let evs = ledger.events_for_task(root_tid).await.unwrap();
        assert!(
            evs.iter()
                .any(|e| e.event_type == nexus_protocol::EventType::SwarmPlanned)
        );
        assert!(
            evs.iter()
                .any(|e| e.event_type == nexus_protocol::EventType::SwarmStage)
        );

        // 4. Hierarchy preset GET/PUT round-trip.
        let r_preset = client
            .get(format!("{base}/api/v1/swarms/hierarchy-preset"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(r_preset.status(), reqwest::StatusCode::OK);
        let mut preset_v: Value = serde_json::from_str(&r_preset.text().await.unwrap()).unwrap();
        assert!(!preset_v["preset"]["domain_leads"].as_array().unwrap().is_empty());
        assert_eq!(preset_v["preset"]["suggested"], true);
        assert_eq!(preset_v["preset"]["enabled"], false);
        preset_v["preset"]["enabled"] = json!(true);
        preset_v["preset"]["default_max_concurrency"] = json!(2);
        let r_preset_put = client
            .put(format!("{base}/api/v1/swarms/hierarchy-preset"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(preset_v["preset"].to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(r_preset_put.status(), reqwest::StatusCode::OK);

        // 5. Folderless project creation (`POST /api/v1/projects`) + path confinement + swarm dispatch.
        let r_bad_path = client
            .post(format!("{base}/api/v1/projects"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(json!({ "name": "Escape Test", "repo_path": "/tmp" }).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(r_bad_path.status(), reqwest::StatusCode::BAD_REQUEST);

        let unique_name = format!("Scratch QA {}", &nexus_protocol::new_id("prj")[4..10]);
        let r_create = client
            .post(format!("{base}/api/v1/projects"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(json!({ "name": unique_name, "init_git": true }).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(r_create.status(), reqwest::StatusCode::CREATED);
        let v_created: Value = serde_json::from_str(&r_create.text().await.unwrap()).unwrap();
        let created_id = v_created["project"]["project_id"].as_str().unwrap().to_owned();
        let created_path = v_created["project"]["repo_path"].as_str().unwrap().to_owned();
        assert_eq!(v_created["project"]["managed"], true);
        assert_eq!(v_created["project"]["is_git_repo"], true);

        // Verify dispatch auto-matches the newly created project by name/id!
        let r_dispatch = client
            .post(format!("{base}/api/v1/swarms/dispatch"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(
                json!({
                    "goal": format!("Run audit inside {created_id}"),
                    "project_id": "auto",
                    "autonomy_mode": "assisted",
                    "max_concurrency": 2,
                    "auto_start": false
                })
                .to_string(),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(r_dispatch.status(), reqwest::StatusCode::OK);
        let v_disp: Value = serde_json::from_str(&r_dispatch.text().await.unwrap()).unwrap();
        assert_eq!(v_disp["matched_project"]["project_id"], created_id);
        assert_eq!(v_disp["created_workspace"], false);
        assert_eq!(v_disp["swarm"]["status"], "AWAITING_PLAN");
        let disp_swarm_id = v_disp["swarm"]["swarm_id"].as_str().unwrap().to_owned();

        // Deleting a project while an active Swarm exists must be rejected (409 Conflict).
        let r_del_blocked = client
            .delete(format!("{base}/api/v1/projects/{created_id}"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(r_del_blocked.status(), reqwest::StatusCode::CONFLICT);

        // Cancel the active Swarm, then deletion succeeds cleanly.
        let r_cancel = client
            .post(format!("{base}/api/v1/swarms/{disp_swarm_id}/cancel"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(r_cancel.status(), reqwest::StatusCode::OK);

        let r_del = client
            .delete(format!("{base}/api/v1/projects/{created_id}"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(r_del.status(), reqwest::StatusCode::OK);
        let _ = std::fs::remove_dir_all(&created_path);

        let _ = tx_shut.send(true);
        let _ = srv.await;
    }

    #[tokio::test]
    async fn http_project_radar_and_archive_round_trip() {
        use std::collections::BTreeMap;

        let tmp = tempfile::tempdir().unwrap();
        let mut target_parent = crate::home_fixture_parent();
        // The radar skips `/runtime/worktrees/`, where swarm workers run this very test;
        // from there use HOME, since git probes are confined to it.
        if target_parent
            .to_string_lossy()
            .contains("/runtime/worktrees/")
        {
            target_parent = nexus_protocol::os::home_var_os()
                .expect("HOME must be set")
                .into();
        }
        let confined_tmp = tempfile::Builder::new()
            .prefix(".theonebot_radar_http_")
            .tempdir_in(&target_parent)
            .unwrap();
        let repo_in_home = confined_tmp.path().join("radar_demo");
        std::fs::create_dir_all(&repo_in_home).unwrap();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@nexus.local"],
            &["config", "user.name", "Nexus Test"],
        ] {
            assert!(
                tokio::process::Command::new("git")
                    .arg("-C")
                    .arg(&repo_in_home)
                    .args(args)
                    .status()
                    .await
                    .unwrap()
                    .success()
            );
        }

        let old_ts = crate::state::now_secs() - 10_800;
        let old_git_date = format!("{old_ts} +0000");
        std::fs::write(repo_in_home.join("README.md"), "# Radar Demo\n").unwrap();
        for args in [&["add", "README.md"][..], &["commit", "-m", "initial commit"]] {
            assert!(
                tokio::process::Command::new("git")
                    .arg("-C")
                    .arg(&repo_in_home)
                    .env("GIT_AUTHOR_DATE", &old_git_date)
                    .env("GIT_COMMITTER_DATE", &old_git_date)
                    .args(args)
                    .status()
                    .await
                    .unwrap()
                    .success()
            );
        }
        // Dirty working tree file: triggers verify_uncommitted and blocks auto-archive.
        std::fs::write(
            repo_in_home.join("README.md"),
            "# Radar Demo\n\nPending edit\n",
        )
        .unwrap();

        let cfg_dir = tmp.path().join("cfg");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            "[slots.mock]\nkind = \"local\"\nprovider = \"openai-compat\"\nmodel_family = \"local\"\nmodel = \"llama3\"\nbase_url = \"http://127.0.0.1:1\"\n",
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            "[global]\nmax_delegation_depth = 2\nmax_review_rounds = 2\ndefault_task_budget_usd = 0.0\n[roles.chat]\nstrategy = \"subscription_first\"\nchain = [\"mock\"]\n",
        )
        .unwrap();

        let cfg = Config::load(&cfg_dir).unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let mut router = Router::new(cfg, ledger.clone(), Arc::new(MemoryStore::default()))
            .await
            .unwrap();
        register_cli_drivers(&mut router);
        let router = Arc::new(router);

        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let (outbound_tx, _) = broadcast::channel(16);
        let (tx_shut, mut rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let mut projects = BTreeMap::new();
        projects.insert(
            "radardemo".to_owned(),
            nexus_protocol::ProjectSpec {
                repo_path: repo_in_home.to_string_lossy().into_owned(),
                test_cmd: None,
                lint_cmd: None,
                role_overrides: BTreeMap::new(),
            },
        );

        let orch = DagOrchestrator::new(
            ledger.clone(),
            Arc::clone(&router),
            WorktreeManager::new(tmp.path().join("worktrees")),
            dlp.clone(),
        );
        let swarm_runner = Arc::new(nexus_orchestrator::SwarmRunner::new(orch.clone()));
        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: orch,
            swarm_runner,
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig { projects },
            ledger: ledger.clone(),
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token.clone(),
            outbound_tx,
            shutdown: rx_shut.clone(),
        };

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = crate::http::build_http_router(state);
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = rx_shut.changed().await;
                })
                .await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://{addr}");
        let auth = format!("Bearer {}", token.expose());

        // 1. Auth required
        let r_unauth = client
            .get(format!("{base}/api/v1/projects/radar"))
            .send()
            .await
            .unwrap();
        assert_eq!(r_unauth.status(), reqwest::StatusCode::UNAUTHORIZED);

        // 2. Dirty repo yields verify_uncommitted and no archive suggestion for radardemo
        let r_dirty = client
            .get(format!(
                "{base}/api/v1/projects/radar?project_id=radardemo&fresh=true"
            ))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(r_dirty.status(), reqwest::StatusCode::OK);
        let v_dirty: Value = serde_json::from_str(&r_dirty.text().await.unwrap()).unwrap();
        assert!(
            v_dirty["follow_ups"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["project_id"] == "radardemo" && f["kind"] == "verify_uncommitted"),
            "expected verify_uncommitted follow-up: {v_dirty}"
        );
        assert!(
            !v_dirty["archive_suggestions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["project_id"] == "radardemo")
        );

        // 3. Clean commit + completed DONE task 2h ago unlocks archive suggestion
        for args in [&["add", "README.md"][..], &["commit", "-m", "clean finish"]] {
            assert!(
                tokio::process::Command::new("git")
                    .arg("-C")
                    .arg(&repo_in_home)
                    .env("GIT_AUTHOR_DATE", &old_git_date)
                    .env("GIT_COMMITTER_DATE", &old_git_date)
                    .args(args)
                    .status()
                    .await
                    .unwrap()
                    .success()
            );
        }
        ledger
            .insert_task(&NewTask {
                task_id: "tsk_radar_done",
                root_task_id: "tsk_radar_done",
                parent_task_id: None,
                role: "coder",
                objective: "Finish feature cleanly",
                status: TaskStatus::Done,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        let done_ts = crate::state::now_secs() - 7_200;
        sqlx::query("UPDATE tasks SET project_id = ?, updated_at = ? WHERE task_id = ?")
            .bind("radardemo")
            .bind(done_ts)
            .bind("tsk_radar_done")
            .execute(ledger.pool())
            .await
            .unwrap();

        let r_clean = client
            .get(format!(
                "{base}/api/v1/projects/radar?project_id=radardemo&fresh=true"
            ))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(r_clean.status(), reqwest::StatusCode::OK);
        let v_clean: Value = serde_json::from_str(&r_clean.text().await.unwrap()).unwrap();
        assert!(
            v_clean["archive_suggestions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["project_id"] == "radardemo" && a["reason_code"] == "finished_clean"),
            "expected finished_clean archive suggestion: {v_clean}"
        );

        // 4. Invalid project_id rejected 400; unknown project rejected 404
        let r_bad_id = client
            .post(format!("{base}/api/v1/projects/bad!id/archive"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(r#"{"archived":true}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(r_bad_id.status(), reqwest::StatusCode::BAD_REQUEST);

        let r_missing = client
            .post(format!("{base}/api/v1/projects/unknown_proj_404/archive"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(r#"{"archived":true}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(r_missing.status(), reqwest::StatusCode::NOT_FOUND);

        // 4b. Repo config `status.showUntrackedFiles=no` must not hide untracked files
        assert!(
            tokio::process::Command::new("git")
                .arg("-C")
                .arg(&repo_in_home)
                .args(["config", "status.showUntrackedFiles", "no"])
                .status()
                .await
                .unwrap()
                .success()
        );
        std::fs::write(repo_in_home.join("untracked_pending.txt"), "todo\n").unwrap();
        let r_untracked = client
            .get(format!(
                "{base}/api/v1/projects/radar?project_id=radardemo&fresh=true"
            ))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        let v_untracked: Value = serde_json::from_str(&r_untracked.text().await.unwrap()).unwrap();
        assert!(
            v_untracked["follow_ups"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["project_id"] == "radardemo" && f["kind"] == "verify_uncommitted")
        );
        assert!(
            !v_untracked["archive_suggestions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["project_id"] == "radardemo")
        );
        std::fs::remove_file(repo_in_home.join("untracked_pending.txt")).unwrap();

        // 5. Archive & persist across GET /radar
        let r_arch = client
            .post(format!("{base}/api/v1/projects/radardemo/archive"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(r#"{"archived":true,"reason":"Shipped"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(r_arch.status(), reqwest::StatusCode::OK);

        let r_after_arch = client
            .get(format!("{base}/api/v1/projects/radar?project_id=radardemo"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        let v_after_arch: Value = serde_json::from_str(&r_after_arch.text().await.unwrap()).unwrap();
        assert!(v_after_arch["archived"]["radardemo"].is_object());
        assert!(v_after_arch["archive_suggestions"].as_array().unwrap().is_empty());

        // 6. Unarchive then dismiss suggestion
        let r_unarch = client
            .post(format!("{base}/api/v1/projects/radardemo/archive"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(r#"{"archived":false}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(r_unarch.status(), reqwest::StatusCode::OK);

        let r_dismiss = client
            .post(format!(
                "{base}/api/v1/projects/radardemo/archive-suggestion/dismiss"
            ))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(r#"{"days":7}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(r_dismiss.status(), reqwest::StatusCode::OK);

        let r_after_dismiss = client
            .get(format!("{base}/api/v1/projects/radar?project_id=radardemo"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        let v_after_dismiss: Value =
            serde_json::from_str(&r_after_dismiss.text().await.unwrap()).unwrap();
        assert!(v_after_dismiss["archived"].as_object().unwrap().is_empty());
        assert!(v_after_dismiss["archive_suggestions"].as_array().unwrap().is_empty());

        let _ = tx_shut.send(true);
        let _ = srv.await;
    }
}
