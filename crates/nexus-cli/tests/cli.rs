//! In-process tests of `nexus_cli::run`: temp home, `MemoryStore`, mock servers.

#[path = "../../nexus-router/tests/common/mod.rs"]
mod common;

use std::sync::Arc;

use clap::Parser;
use common::{Mock, slot, status, text_reply};
use nexus_cli::{Cli, Io, run};
use nexus_ledger::Ledger;
use nexus_protocol::{CircuitState, EventType, NexusHome, Sensitivity, TaskStatus};
use nexus_security::{KeyRef, MemoryStore, SecretStore};
use tempfile::TempDir;

/// A home with `config/accounts.toml` and a `triage` role over `chain`.
fn home(accounts: &str, chain: &[&str]) -> (TempDir, NexusHome) {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    std::fs::create_dir(&config).unwrap();
    std::fs::write(config.join("accounts.toml"), accounts).unwrap();
    std::fs::write(
        config.join("routing.toml"),
        format!(
            "[global]\nmax_delegation_depth = 2\nmax_review_rounds = 3\ndefault_task_budget_usd = 2.0\n\
             [roles.triage]\nstrategy = \"cheapest_healthy\"\nchain = {chain:?}\n"
        ),
    )
    .unwrap();
    let home = NexusHome::resolve(Some(dir.path().to_path_buf()), dir.path()).unwrap();
    (dir, home)
}

struct Output {
    code: u8,
    out: String,
    err: String,
}

async fn exec(home: &NexusHome, store: &Arc<MemoryStore>, input: &str, args: &[&str]) -> Output {
    let cli = Cli::try_parse_from(std::iter::once("nexus").chain(args.iter().copied())).unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut read_secret = |_: &str| Ok(input.to_owned());
    let mut stdin_cursor = std::io::Cursor::new(input.as_bytes());
    let code = run(
        cli,
        home,
        store.clone() as Arc<dyn SecretStore>,
        Io {
            read_secret: &mut read_secret,
            input: &mut stdin_cursor,
            out: &mut out,
            err: &mut err,
        },
    )
    .await;
    Output {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

async fn ledger(home: &NexusHome) -> Ledger {
    Ledger::open(home.runtime_dir().join("ledger.db"))
        .await
        .unwrap()
}

fn task_id(stderr: &str) -> String {
    stderr
        .split_whitespace()
        .find(|w| w.starts_with("tsk_"))
        .unwrap_or_else(|| panic!("no task id in {stderr:?}"))
        .to_owned()
}

fn store() -> Arc<MemoryStore> {
    Arc::new(MemoryStore::default())
}

fn rate_limited() -> impl Fn(&common::Captured) -> axum::response::Response {
    |_| status(429, &[("retry-after", "30")], "quota exceeded")
}

#[tokio::test]
async fn keys_set_stores_piped_secret_without_echoing_it() {
    let (_d, home) = home(&slot("a", "http://127.0.0.1:1/v1", None), &["a"]);
    let s = store();
    let dummy = "sk-test-very-secret-42"; // fixture, not a real key

    let o = exec(
        &home,
        &s,
        &format!("{dummy}\r\n"),
        &["keys", "set", "my_key-1"],
    )
    .await;
    assert_eq!(o.code, 0, "{}", o.err);
    let key: KeyRef = "nexus:my_key-1".parse().unwrap();
    assert_eq!(s.get(&key).unwrap().expose(), dummy);
    assert!(o.out.contains("nexus:my_key-1"));
    for text in [&o.out, &o.err] {
        assert!(!text.contains(dummy), "{text}");
        assert!(!text.contains(&dummy.len().to_string()), "{text}");
    }

    for empty in ["", "\n"] {
        let o = exec(&home, &s, empty, &["keys", "set", "other"]).await;
        assert_eq!(o.code, 1);
        assert!(o.err.contains("empty"), "{}", o.err);
        assert!(s.get(&"nexus:other".parse().unwrap()).is_err());
    }

    for bad in ["Upper", "a:b", "a b", ""] {
        let e = Cli::try_parse_from(["nexus", "keys", "set", bad]).unwrap_err();
        assert_eq!(e.exit_code(), 2, "{bad}");
    }
}

#[tokio::test]
async fn slots_status_lists_slots_and_shows_cooldown() {
    let rl = Mock::start(rate_limited()).await;
    let accounts = [
        slot("rl", &rl.base_url, None),
        slot("idle", "http://127.0.0.1:1/v1", None),
    ]
    .concat();
    let (_d, home) = home(&accounts, &["rl"]);
    let s = store();

    let o = exec(&home, &s, "", &["slots", "status"]).await;
    assert_eq!(o.code, 0, "{}", o.err);
    let lines: Vec<&str> = o.out.lines().collect();
    assert_eq!(lines.len(), 3, "{}", o.out);
    assert!(lines[0].starts_with("SLOT"));
    for id in ["idle", "rl"] {
        let l = lines.iter().find(|l| l.starts_with(id)).unwrap();
        assert!(l.contains("local") && l.contains(&format!("model-{id}")));
        assert!(l.contains("CLOSED"), "{l}");
    }

    let failed = exec(&home, &s, "", &["ask", "--role", "triage", "hi"]).await;
    assert_eq!(failed.code, 1);

    let o = exec(&home, &s, "", &["slots", "status"]).await;
    let l = o.out.lines().find(|l| l.starts_with("rl")).unwrap();
    let cols: Vec<&str> = l.split_whitespace().collect();
    assert_eq!(cols[4], "COOLDOWN", "{l}");
    let secs: i64 = cols[5].trim_end_matches('s').parse().unwrap();
    assert!((25..=30).contains(&secs), "{l}");
    assert_eq!(cols[6], "1", "{l}");
    assert!(l.contains("quota exceeded"), "{l}");
}

#[tokio::test]
async fn slots_reset_closes_cooled_slot_and_rejects_unknown() {
    let rl = Mock::start(rate_limited()).await;
    let (_d, home) = home(&slot("rl", &rl.base_url, None), &["rl"]);
    let s = store();
    assert_eq!(
        exec(&home, &s, "", &["ask", "--role", "triage", "hi"])
            .await
            .code,
        1
    );

    let o = exec(&home, &s, "", &["slots", "reset", "rl"]).await;
    assert_eq!(o.code, 0, "{}", o.err);
    let h = ledger(&home)
        .await
        .slot_health("rl")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(h.circuit_state, nexus_protocol::CircuitState::Closed);

    let o = exec(&home, &s, "", &["slots", "reset", "ghost"]).await;
    assert_eq!(o.code, 1);
    assert!(o.err.contains("unknown slot `ghost`"), "{}", o.err);
}

#[tokio::test]
async fn slots_check_and_record_track_external_calls() {
    let accounts = format!(
        "{}window_5h_call_cap = 2\ncooldown_default_sec = 600\n{}",
        slot("gate", "http://127.0.0.1:1/v1", None),
        slot("other", "http://127.0.0.1:1/v1", None)
    );
    let (_d, home) = home(&accounts, &["gate"]);
    let s = store();
    let run = |args: &'static [&'static str]| {
        let (home, s) = (&home, &s);
        async move { exec(home, s, "", args).await }
    };

    let o = run(&["slots", "check", "gate"]).await;
    assert_eq!((o.code, o.out.trim()), (0, "use"), "{}", o.err);
    let o = run(&["slots", "record", "gate", "--outcome", "ok"]).await;
    assert_eq!(o.code, 0, "{}", o.err);
    let o = run(&["slots", "record", "gate", "--outcome", "fail"]).await;
    assert_eq!(o.code, 0, "{}", o.err);
    let l = ledger(&home).await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let w = l.slot_usage_windows(now + 1).await.unwrap();
    assert_eq!(
        (w.len(), w[0].slot_id.as_str(), w[0].calls_5h),
        (1, "gate", 2)
    );
    let o = run(&["slots", "check", "gate"]).await;
    assert_eq!(o.out.trim(), "skip cap_5h 2/2", "{}", o.err);
    // `other` has no cap and is untouched by `gate`'s calls.
    assert_eq!(run(&["slots", "check", "other"]).await.out.trim(), "use");

    let o = run(&[
        "slots",
        "record",
        "other",
        "--outcome",
        "quota",
        "--error",
        "hit your limit",
    ])
    .await;
    assert_eq!(o.code, 0, "{}", o.err);
    assert!(o.out.contains("COOLDOWN"), "{}", o.out);
    assert_eq!(circuit(&home, "other").await, CircuitState::Cooldown);
    let h = l.slot_health("other").await.unwrap().unwrap();
    assert!(h.last_error.unwrap().contains("hit your limit"));
    let o = run(&["slots", "check", "other"]).await;
    assert!(o.out.starts_with("skip cooldown "), "{}", o.out);

    // Expired cooldown: check claims the probe, a probe success closes the circuit.
    let expired = nexus_ledger::CooldownPolicy {
        retry_after: Some(0),
        retry_after_cap: 0,
        base: 0,
        backoff_cap: 0,
    };
    l.record_cooldown("other", now - 1, &expired, "x")
        .await
        .unwrap();
    assert_eq!(
        run(&["slots", "check", "other"]).await.out.trim(),
        "use probe"
    );
    let o = run(&["slots", "record", "other", "--outcome", "ok", "--probe"]).await;
    assert_eq!(o.code, 0, "{}", o.err);
    assert_eq!(circuit(&home, "other").await, CircuitState::Closed);

    let o = run(&["slots", "check", "ghost"]).await;
    assert_eq!(o.code, 1);
    assert!(o.err.contains("unknown slot `ghost`"), "{}", o.err);
}

#[tokio::test]
async fn slots_record_tokens_updates_spend_and_enforces_daily_usd_cap() {
    let accounts = format!(
        "{}daily_cap_usd = 1.0\ncost_per_1m_in = 8.0\ncost_per_1m_out = 40.0\n",
        slot("opus", "http://127.0.0.1:1/v1", None),
    );
    let (_d, home) = home(&accounts, &["opus"]);
    let s = store();
    let o = exec(&home, &s, "", &["slots", "check", "opus"]).await;
    assert_eq!((o.code, o.out.trim()), (0, "use"), "{}", o.err);

    // 100k in ($0.80) + 10k out ($0.40) = $1.20 >= $1.00 daily cap
    let o = exec(
        &home,
        &s,
        "",
        &[
            "slots",
            "record",
            "opus",
            "--outcome",
            "ok",
            "--tokens-in",
            "100000",
            "--tokens-out",
            "10000",
        ],
    )
    .await;
    assert_eq!(o.code, 0, "{}", o.err);
    let l = ledger(&home).await;
    let h = l.slot_health("opus").await.unwrap().unwrap();
    assert!(h.spent_today_usd > 1.19 && h.spent_today_usd < 1.21, "{}", h.spent_today_usd);

    let o = exec(&home, &s, "", &["slots", "check", "opus"]).await;
    assert_eq!((o.code, o.out.trim()), (0, "skip cap_usd"), "{}", o.err);
}

#[cfg(unix)]
#[tokio::test]
async fn cron_add_enable_disable_script_job() {
    let (d, home) = home(&slot("a", "http://127.0.0.1:1/v1", None), &["a"]);
    let s = store();
    let script = d.path().join("job.sh");
    std::fs::write(&script, "#!/bin/bash\necho JOB_OK\n").unwrap();
    let (script, wd) = (
        script.to_string_lossy().into_owned(),
        d.path().to_string_lossy().into_owned(),
    );
    let args = |extra: &[&str]| -> Vec<String> {
        let mut v: Vec<String> = ["cron", "add", "--name", "job", "--schedule", "30 8 * * *"]
            .map(String::from)
            .to_vec();
        v.extend([
            "--script".into(),
            script.clone(),
            "--workdir".into(),
            wd.clone(),
        ]);
        v.extend(extra.iter().map(|x| x.to_string()));
        v
    };
    let a = args(&["--disabled"]);
    let o = exec(
        &home,
        &s,
        "",
        &a.iter().map(String::as_str).collect::<Vec<_>>(),
    )
    .await;
    assert_eq!(o.code, 0, "{}", o.err);
    let id = o.out.split_whitespace().nth(1).unwrap().to_owned();
    let job = ledger(&home)
        .await
        .get_cron_job(&id)
        .await
        .unwrap()
        .unwrap();
    assert!(!job.enabled);
    assert_eq!(job.timezone, "local");
    assert_eq!(job.script_path.as_deref(), Some(script.as_str()));

    // Same name twice is refused; so is a relative script path.
    let o = exec(
        &home,
        &s,
        "",
        &a.iter().map(String::as_str).collect::<Vec<_>>(),
    )
    .await;
    assert_eq!(o.code, 1);
    assert!(o.err.contains("already exists"), "{}", o.err);
    let o = exec(
        &home,
        &s,
        "",
        &[
            "cron",
            "add",
            "--name",
            "x",
            "--schedule",
            "every 5m",
            "--script",
            "job.sh",
        ],
    )
    .await;
    assert_eq!(o.code, 1);

    let o = exec(&home, &s, "", &["cron", "enable", &id]).await;
    assert_eq!(o.code, 0, "{}", o.err);
    let job = ledger(&home)
        .await
        .get_cron_job(&id)
        .await
        .unwrap()
        .unwrap();
    assert!(job.enabled);
    assert!(job.next_run_at > 0);
    let o = exec(&home, &s, "", &["cron", "run", &id]).await;
    assert!(
        o.out.contains("JOB_OK") && o.out.contains("succeeded=true"),
        "{}{}",
        o.out,
        o.err
    );
    let o = exec(&home, &s, "", &["cron", "disable", &id]).await;
    assert_eq!(o.code, 0, "{}", o.err);
    assert!(
        !ledger(&home)
            .await
            .get_cron_job(&id)
            .await
            .unwrap()
            .unwrap()
            .enabled
    );
}

#[tokio::test]
async fn slots_reset_closes_open_slot() {
    let denied = Mock::start(|_| status(401, &[], "bad key")).await;
    let (_d, home) = home(&slot("denied", &denied.base_url, None), &["denied"]);
    let s = store();
    assert_eq!(
        exec(&home, &s, "", &["ask", "--role", "triage", "hi"])
            .await
            .code,
        1
    );
    assert_eq!(circuit(&home, "denied").await, CircuitState::Open);
    let o = exec(&home, &s, "", &["slots", "reset", "denied"]).await;
    assert_eq!(o.code, 0, "{}", o.err);
    assert_eq!(circuit(&home, "denied").await, CircuitState::Closed);
}

async fn circuit(home: &NexusHome, slot_id: &str) -> CircuitState {
    let h = ledger(home).await.slot_health(slot_id).await.unwrap();
    h.unwrap().circuit_state
}

#[tokio::test]
async fn ask_fails_over_and_streams_reply() {
    let rl = Mock::start(rate_limited()).await;
    let ok = Mock::start(|_| text_reply(&["hello ", "world"], 7, 3)).await;
    let accounts = [
        slot("rl", &rl.base_url, None),
        slot("ok", &ok.base_url, None),
    ]
    .concat();
    let (_d, home) = home(&accounts, &["rl", "ok"]);

    let o = exec(&home, &store(), "", &["ask", "--role", "triage", "say hi"]).await;
    assert_eq!(o.code, 0, "{}", o.err);
    assert_eq!(o.out, "hello world\n");
    assert!(
        o.err.contains("slot ok model model-ok tokens in 7 out 3"),
        "{}",
        o.err
    );

    let id = task_id(&o.err);
    let l = ledger(&home).await;
    let task = l.get_task(&id).await.unwrap().unwrap();
    assert_eq!(task.status, TaskStatus::Done);
    assert_eq!(
        (task.role.as_str(), task.objective.as_str()),
        ("triage", "say hi")
    );
    let types: Vec<EventType> = l
        .events_for_task(&id)
        .await
        .unwrap()
        .iter()
        .map(|e| e.event_type)
        .collect();
    assert_eq!(
        types,
        [
            EventType::TaskCreated,
            EventType::SlotSwitch,
            EventType::ModelCall
        ]
    );
}

#[tokio::test]
async fn ask_all_unavailable_fails_task_and_lists_attempts() {
    let a = Mock::start(rate_limited()).await;
    let b = Mock::start(|_| status(503, &[], "overloaded")).await;
    let accounts = [slot("a", &a.base_url, None), slot("b", &b.base_url, None)].concat();
    let (_d, home) = home(&accounts, &["a", "b"]);

    let o = exec(&home, &store(), "", &["ask", "--role", "triage", "hi"]).await;
    assert_eq!(o.code, 1);
    assert_eq!(o.out, "");
    assert!(o.err.contains("all slots unavailable"), "{}", o.err);
    assert!(
        o.err.contains("a: rate_limited (HTTP 429), retry in"),
        "{}",
        o.err
    );
    assert!(o.err.contains("\n  b: "), "{}", o.err);
    assert!(o.err.contains("earliest retry in"), "{}", o.err);

    let id = task_id(&o.err);
    let task = ledger(&home).await.get_task(&id).await.unwrap().unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
}

#[tokio::test]
async fn ask_local_only_without_local_slot_fails_closed() {
    let remote = Mock::start(|_| text_reply(&["leak"], 1, 1)).await;
    let (_d, home) = home(
        &slot("remote", &remote.base_url, Some("nexus:k")),
        &["remote"],
    );
    let s = store();
    s.set(
        &"nexus:k".parse().unwrap(),
        &nexus_security::Secret::new("v"),
    )
    .unwrap();

    let o = exec(
        &home,
        &s,
        "",
        &["ask", "--role", "triage", "--local-only", "hi"],
    )
    .await;
    assert_eq!(o.code, 1);
    assert!(o.err.contains("local_only"), "{}", o.err);
    assert!(remote.requests().is_empty());
    let task = ledger(&home)
        .await
        .get_task(&task_id(&o.err))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
}

#[tokio::test]
async fn ask_local_only_persists_task_sensitivity() {
    let local = Mock::start(|_| text_reply(&["local"], 1, 1)).await;
    let (_d, home) = home(&slot("local", &local.base_url, None), &["local"]);
    let s = store();

    let o = exec(
        &home,
        &s,
        "",
        &["ask", "--role", "triage", "--local-only", "hi"],
    )
    .await;
    assert_eq!(o.code, 0, "{}", o.err);
    let l = ledger(&home).await;
    let task = l.get_task(&task_id(&o.err)).await.unwrap().unwrap();
    assert_eq!(task.sensitivity, Sensitivity::LocalOnly);

    let o = exec(&home, &s, "", &["ask", "--role", "triage", "hi"]).await;
    assert_eq!(o.code, 0, "{}", o.err);
    let task = l.get_task(&task_id(&o.err)).await.unwrap().unwrap();
    assert_eq!(task.sensitivity, Sensitivity::Standard);
}

#[tokio::test]
async fn ask_slot_override_goes_first() {
    let a = Mock::start(|_| text_reply(&["from a"], 1, 1)).await;
    let b = Mock::start(|_| text_reply(&["from b"], 1, 1)).await;
    let accounts = [slot("a", &a.base_url, None), slot("b", &b.base_url, None)].concat();
    let (_d, home) = home(&accounts, &["a", "b"]);

    let o = exec(
        &home,
        &store(),
        "",
        &["ask", "--role", "triage", "--slot", "b", "hi"],
    )
    .await;
    assert_eq!(o.code, 0, "{}", o.err);
    assert_eq!(o.out, "from b\n");
    assert!(o.err.contains("slot b "), "{}", o.err);
    assert!(a.requests().is_empty());
}

#[test]
fn argument_errors_exit_2_before_anything_runs() {
    for args in [
        &["nexus", "ask", "hi"][..],
        &["nexus", "nope"],
        &["nexus", "slots"],
        &["nexus", "slots", "reset"],
    ] {
        let e = Cli::try_parse_from(args).unwrap_err();
        assert_eq!(e.exit_code(), 2, "{args:?}");
    }
}

#[tokio::test]
async fn chat_and_memory_commands_work_end_to_end() {
    let a = Mock::start(|_| text_reply(&["reply-from-a"], 4, 2)).await;
    let b = Mock::start(|_| text_reply(&["reply-from-b"], 6, 3)).await;
    let accounts = [slot("a", &a.base_url, None), slot("b", &b.base_url, None)].concat();
    let (dir, home) = home(&accounts, &["a", "b"]);
    let vault = dir.path().join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    std::fs::write(vault.join("rules.md"), "# Rules\nAlways use Rust.\n").unwrap();

    let s = store();
    let sync = exec(
        &home,
        &s,
        "",
        &["memory", "sync", "--vault", vault.to_str().unwrap()],
    )
    .await;
    assert_eq!(sync.code, 0, "{}", sync.err);
    assert!(sync.out.contains("indexed=1"), "{}", sync.out);

    let search = exec(&home, &s, "", &["memory", "search", "Rust"]).await;
    assert_eq!(search.code, 0, "{}", search.err);
    assert!(search.out.contains("Rules"), "{}", search.out);

    let rem = exec(
        &home,
        &s,
        "",
        &["memory", "remember", "Prefer zero paid API"],
    )
    .await;
    assert_eq!(rem.code, 0, "{}", rem.err);

    // Interactive REPL: first turn on `a`, then `/pin b`, then second turn on `b`, then `/quit`.
    let repl_input = "hello\n/pin b\nsecond\n/auto\n/quit\n";
    let chat = exec(&home, &s, repl_input, &["chat", "--role", "triage"]).await;
    assert_eq!(chat.code, 0, "{}", chat.err);
    assert!(chat.out.contains("reply-from-a"), "{}", chat.out);
    assert!(chat.out.contains("pinned "), "{}", chat.out);
    assert!(chat.out.contains("reply-from-b"), "{}", chat.out);
    assert!(chat.out.contains("autonomy=auto"), "{}", chat.out);

    let threads = exec(&home, &s, "", &["threads", "list"]).await;
    assert_eq!(threads.code, 0, "{}", threads.err);
    assert!(threads.out.contains("thr_"), "{}", threads.out);
}
