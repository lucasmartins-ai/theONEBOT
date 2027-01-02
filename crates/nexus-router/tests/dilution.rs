mod common;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use common::*;
use nexus_protocol::Config;
use nexus_router::{ChatRequest, Message, RouteQuery, RouterError};
use tokio::sync::Notify;

fn ask() -> ChatRequest {
    ChatRequest {
        messages: vec![Message::user("ping")],
        ..ChatRequest::default()
    }
}

fn config_with_strategy(accounts: &str, strategy: &str, chain: &[&str]) -> Config {
    let routing = format!(
        "[global]\nmax_delegation_depth = 2\nmax_review_rounds = 3\ndefault_task_budget_usd = 2.0\n\
         [roles.triage]\nstrategy = \"{strategy}\"\nchain = {chain:?}\n"
    );
    let accounts = toml::from_str(accounts).unwrap();
    let routing = toml::from_str(&routing).unwrap();
    nexus_protocol::validate(&accounts, &routing).unwrap();
    Config {
        accounts,
        routing,
        accounts_path: PathBuf::new(),
        routing_path: PathBuf::new(),
    }
}

#[tokio::test]
async fn dilute_quota_spreads_calls_across_independent_pools_and_respects_weights() {
    let a1 = Mock::start(|_| text_reply(&["a1"], 100, 20)).await;
    let a2 = Mock::start(|_| text_reply(&["a2"], 100, 20)).await;
    let b1 = Mock::start(|_| text_reply(&["b1"], 100, 20)).await;

    let accounts = format!(
        r#"
[slots.a1]
kind = "local"
provider = "openai-compat"
model_family = "fam-a"
model = "m-a1"
base_url = "{}"
quota_pool = "pool-a"
weight = 1
window_5h_call_cap = 10

[slots.a2]
kind = "local"
provider = "openai-compat"
model_family = "fam-a"
model = "m-a2"
base_url = "{}"
quota_pool = "pool-a"
weight = 1
window_5h_call_cap = 10

[slots.b1]
kind = "local"
provider = "openai-compat"
model_family = "fam-b"
model = "m-b1"
base_url = "{}"
quota_pool = "pool-b"
weight = 2
window_5h_call_cap = 10
"#,
        a1.base_url, a2.base_url, b1.base_url
    );

    let f = fixture(
        config_with_strategy(&accounts, "dilute_quota", &["a1", "a2", "b1"]),
        &[],
    )
    .await;
    let q = RouteQuery::role("triage");

    let mut counts: HashMap<String, usize> = HashMap::new();
    for _ in 0..6 {
        let out = f.router.call("t1", &q, &ask(), &mut |_| {}).await.unwrap();
        *counts.entry(out.slot_id).or_default() += 1;
    }

    let pool_a_calls =
        counts.get("a1").copied().unwrap_or(0) + counts.get("a2").copied().unwrap_or(0);
    let pool_b_calls = counts.get("b1").copied().unwrap_or(0);
    assert!(
        pool_a_calls >= 2 && pool_b_calls >= 2,
        "expected calls diluted across both pools, got {counts:?}"
    );
    assert!(
        pool_b_calls >= pool_a_calls,
        "higher-weight pool-b should take at least as many calls as pool-a: {counts:?}"
    );

    let pools = f.router.ledger().pool_usage_windows(NOW).await.unwrap();
    assert_eq!(pools.len(), 2);
    let total_recorded: u64 = pools.iter().map(|p| p.calls_5h).sum();
    assert_eq!(total_recorded, 6);
}

#[tokio::test]
async fn max_concurrency_fails_over_live_and_daily_cap_usd_skips_exhausted_slot() {
    // Part 1: max_concurrency = 1 causes an overlapping call to fail over to slot-b.
    let gate = Arc::new(Notify::new());
    let entered = Arc::new(Notify::new());
    let gate_c = Arc::clone(&gate);
    let entered_c = Arc::clone(&entered);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let slow_addr = listener.local_addr().unwrap();
    let app = axum::Router::new().fallback(move || {
        let gate = Arc::clone(&gate_c);
        let entered = Arc::clone(&entered_c);
        async move {
            entered.notify_one();
            gate.notified().await;
            text_reply(&["from-a"], 10, 5)
        }
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let slow_url = format!("http://{slow_addr}/v1");
    let fast_b = Mock::start(|_| text_reply(&["from-b"], 10, 5)).await;

    let accounts = format!(
        r#"
[slots.slot-a]
kind = "local"
provider = "openai-compat"
model_family = "fam-a"
model = "m-a"
base_url = "{slow_url}"
max_concurrency = 1

[slots.slot-b]
kind = "local"
provider = "openai-compat"
model_family = "fam-b"
model = "m-b"
base_url = "{}"
max_concurrency = 2
"#,
        fast_b.base_url
    );
    let f = fixture(
        config_with_strategy(&accounts, "cheapest_healthy", &["slot-a", "slot-b"]),
        &[],
    )
    .await;
    let router = Arc::new(f.router);
    let r1 = Arc::clone(&router);
    let first = tokio::spawn(async move {
        r1.call("t1", &RouteQuery::role("triage"), &ask(), &mut |_| {})
            .await
    });
    entered.notified().await;
    assert_eq!(router.in_flight_counts().get("slot-a").copied(), Some(1));

    // Overlapping second call sees slot-a at max_concurrency=1 and immediately uses slot-b.
    let second = router
        .call("t2", &RouteQuery::role("triage"), &ask(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(second.slot_id, "slot-b");

    gate.notify_waiters();
    let first_res = first.await.unwrap().unwrap();
    assert_eq!(first_res.slot_id, "slot-a");
    assert_eq!(router.in_flight_counts().get("slot-a").copied(), None);

    // Part 2: daily_cap_usd skips an exhausted paid slot on the next call.
    let paid = Mock::start(|_| text_reply(&["paid"], 1_000, 1_000)).await;
    let backup = Mock::start(|_| text_reply(&["backup"], 10, 10)).await;
    let cap_accounts = format!(
        r#"
[slots.paid-capped]
kind = "local"
provider = "openai-compat"
model_family = "fam-p"
model = "m-paid"
base_url = "{}"
daily_cap_usd = 0.05
cost_per_1m_in = 100.0
cost_per_1m_out = 100.0

[slots.free-backup]
kind = "local"
provider = "openai-compat"
model_family = "fam-f"
model = "m-free"
base_url = "{}"
"#,
        paid.base_url, backup.base_url
    );
    let f2 = fixture(
        config_with_strategy(
            &cap_accounts,
            "cheapest_healthy",
            &["paid-capped", "free-backup"],
        ),
        &[],
    )
    .await;
    // Call 1 uses paid-capped and incurs 2000 tokens * $100 / 1M = $0.20 (> $0.05 cap).
    let r_first = f2
        .router
        .call("t1", &RouteQuery::role("triage"), &ask(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(r_first.slot_id, "paid-capped");

    // Call 2 skips paid-capped due to daily_cap_exceeded and routes to free-backup.
    let r_second = f2
        .router
        .call("t2", &RouteQuery::role("triage"), &ask(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(r_second.slot_id, "free-backup");

    // If only paid-capped is requested, it fails cleanly with daily_cap_exceeded.
    let only_paid = vec!["paid-capped".to_owned()];
    let err = f2
        .router
        .call(
            "t2",
            &RouteQuery {
                live_override: Some(&only_paid),
                ..RouteQuery::role("triage")
            },
            &ask(),
            &mut |_| {},
        )
        .await
        .unwrap_err();
    match err {
        RouterError::AllSlotsUnavailable { attempts, .. } => {
            assert_eq!(attempts.len(), 1);
            assert_eq!(attempts[0].reason, "daily_cap_exceeded");
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[tokio::test]
async fn dilute_quota_keeps_free_slots_before_paid_and_uses_max_pool_weight() {
    let free_a = Mock::start(|_| text_reply(&["free-a"], 100, 20)).await;
    let free_b1 = Mock::start(|_| text_reply(&["free-b1"], 100, 20)).await;
    let free_b2 = Mock::start(|_| text_reply(&["free-b2"], 100, 20)).await;
    let free_b3 = Mock::start(|_| text_reply(&["free-b3"], 100, 20)).await;
    let paid_api = Mock::start(|_| text_reply(&["paid"], 100, 20)).await;

    let accounts = format!(
        r#"
[slots.free-a]
kind = "local"
provider = "openai-compat"
model_family = "fam-a"
model = "m-a"
base_url = "{}"
quota_pool = "pool-a"
weight = 2
window_5h_call_cap = 20

[slots.free-b1]
kind = "local"
provider = "openai-compat"
model_family = "fam-b"
model = "m-b"
base_url = "{}"
quota_pool = "pool-b"
weight = 2
window_5h_call_cap = 20

[slots.free-b2]
kind = "local"
provider = "openai-compat"
model_family = "fam-b"
model = "m-b"
base_url = "{}"
quota_pool = "pool-b"
weight = 2
window_5h_call_cap = 20

[slots.free-b3]
kind = "local"
provider = "openai-compat"
model_family = "fam-b"
model = "m-b"
base_url = "{}"
quota_pool = "pool-b"
weight = 2
window_5h_call_cap = 20

[slots.paid-api]
kind = "local"
provider = "openai-compat"
model_family = "fam-p"
model = "m-paid"
base_url = "{}"
quota_pool = "pool-paid"
weight = 10
daily_cap_usd = 16.0
cost_per_1m_in = 15.0
cost_per_1m_out = 75.0
"#,
        free_a.base_url, free_b1.base_url, free_b2.base_url, free_b3.base_url, paid_api.base_url
    );

    let f = fixture(
        config_with_strategy(
            &accounts,
            "dilute_quota",
            &["paid-api", "free-a", "free-b1", "free-b2", "free-b3"],
        ),
        &[],
    )
    .await;
    let q = RouteQuery::role("triage");

    let mut counts: HashMap<String, usize> = HashMap::new();
    for _ in 0..8 {
        let out = f.router.call("t1", &q, &ask(), &mut |_| {}).await.unwrap();
        *counts.entry(out.slot_id).or_default() += 1;
    }

    assert_eq!(
        counts.get("paid-api").copied().unwrap_or(0),
        0,
        "paid slot was promoted over healthy $0 slots: {counts:?}"
    );
    let pool_a_calls = counts.get("free-a").copied().unwrap_or(0);
    let pool_b_calls = counts.get("free-b1").copied().unwrap_or(0)
        + counts.get("free-b2").copied().unwrap_or(0)
        + counts.get("free-b3").copied().unwrap_or(0);
    assert_eq!(
        pool_a_calls, 4,
        "pool-a should get half the calls (no 3x inflation on pool-b): {counts:?}"
    );
    assert_eq!(
        pool_b_calls, 4,
        "pool-b should get half the calls (max weight, not sum): {counts:?}"
    );
}

#[tokio::test]
async fn cache_affinity_does_not_promote_output_only_paid_slot() {
    let paid = Mock::start(|_| text_reply(&["paid"], 10, 2)).await;
    let free = Mock::start(|_| text_reply(&["free"], 10, 2)).await;
    let accounts = format!(r#"
[slots.free]
kind = "local"
provider = "openai-compat"
model_family = "fam-a"
model = "m-a"
base_url = "{}"
[slots.paid]
kind = "local"
provider = "openai-compat"
model_family = "fam-b"
model = "m-b"
base_url = "{}"
cost_per_1m_out = 60.0
"#, free.base_url, paid.base_url);
    let f = fixture(config_with_strategy(&accounts, "dilute_quota", &["free", "paid"]), &[]).await;
    let mut q = RouteQuery::role("triage");
    q.cache_affinity_slot = Some("paid");
    let out = f.router.call("t1", &q, &ask(), &mut |_| {}).await.unwrap();
    assert_eq!(out.slot_id, "free");
}
