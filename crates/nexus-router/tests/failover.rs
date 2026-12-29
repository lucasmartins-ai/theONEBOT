mod common;

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use nexus_protocol::{CircuitState, EventType};
use nexus_router::{
    BoxFuture, ChatProvider, ChatRequest, EventStream, Message, ProviderCall, ProviderError,
    RouteQuery, RouterError, StreamEvent, breaker,
};
use serde_json::{Value, json};

fn ask() -> ChatRequest {
    ChatRequest {
        messages: vec![Message::user("hi")],
        ..ChatRequest::default()
    }
}

fn payloads(events: &[nexus_ledger::Event], ty: EventType) -> Vec<Value> {
    events
        .iter()
        .filter(|e| e.event_type == ty)
        .map(|e| serde_json::from_str(&e.payload_json).unwrap())
        .collect()
}

#[tokio::test]
async fn rate_limited_slot_fails_over_under_100ms() {
    let a = Mock::start(|_| status(429, &[("retry-after", "30")], "quota")).await;
    let b = Mock::start(|_| text_reply(&["from ", "b"], 21, 4)).await;
    let c = Mock::start(|_| text_reply(&["from c"], 1, 1)).await;
    let accounts = [
        slot("slot-a", &a.base_url, None),
        slot("slot-b", &b.base_url, None),
        slot("slot-c", &c.base_url, None),
    ]
    .concat();
    let f = fixture(config(&accounts, &["slot-a", "slot-b", "slot-c"]), &[]).await;
    let q = RouteQuery::role("triage");

    // Warm the shared client's connections to both servers, then reset slot-a.
    f.router.call("t2", &q, &ask(), &mut |_| {}).await.unwrap();
    assert!(f.router.reset("slot-a").await.unwrap());

    let mut seen = Vec::new();
    let started = Instant::now();
    let out = f
        .router
        .call("t1", &q, &ask(), &mut |e| seen.push(e.clone()))
        .await
        .unwrap();
    let elapsed = started.elapsed();
    println!("failover call elapsed: {elapsed:?}");

    assert_eq!(out.slot_id, "slot-b");
    assert_eq!(out.model, "model-slot-b");
    assert_eq!(out.response.text(), "from b");
    assert!(matches!(seen.last(), Some(StreamEvent::Done { .. })));
    assert_eq!(a.requests().len(), 2);
    assert_eq!(c.requests().len(), 0);

    let ledger = f.router.ledger();
    let events = ledger.events_for_task("t1").await.unwrap();
    let switches = payloads(&events, EventType::SlotSwitch);
    assert_eq!(switches.len(), 1);
    assert_eq!(switches[0]["role"], "triage");
    assert_eq!(switches[0]["from"], "slot-a");
    assert_eq!(switches[0]["to"], "slot-b");
    assert_eq!(switches[0]["reason"], "rate_limited");
    assert_eq!(switches[0]["status"], 429);
    assert_eq!(switches[0]["detail"], "quota");

    let a_health = ledger.slot_health("slot-a").await.unwrap().unwrap();
    assert_eq!(a_health.circuit_state, CircuitState::Cooldown);
    assert_eq!(a_health.cooldown_until, Some(NOW + 30));
    let b_health = ledger.slot_health("slot-b").await.unwrap().unwrap();
    assert_eq!(b_health.circuit_state, CircuitState::Closed);
    assert_eq!(b_health.failure_streak, 0);

    let calls: Vec<_> = events
        .iter()
        .filter(|e| e.event_type == EventType::ModelCall)
        .collect();
    assert_eq!(calls.len(), 1);
    assert_eq!((calls[0].tokens_in, calls[0].tokens_out), (21, 4));
    let p: Value = serde_json::from_str(&calls[0].payload_json).unwrap();
    assert_eq!(p["slot_id"], "slot-b");
    assert_eq!(p["model"], "model-slot-b");

    assert!(
        elapsed.as_millis() < 100,
        "failover took {elapsed:?} (target < 100 ms)"
    );
}

#[tokio::test]
async fn every_slot_unusable_returns_earliest_retry() {
    let a = Mock::start(|_| status(429, &[("retry-after", "30")], "quota")).await;
    let b = Mock::start(|_| status(503, &[], "down")).await;
    let c = Mock::start(|_| status(401, &[], "nope")).await;
    let accounts = [
        slot("a", &a.base_url, None),
        slot("b", &b.base_url, None),
        slot("c", &c.base_url, None),
        // Key not in the store.
        slot("nokey", &a.base_url, Some("nexus:missing")),
        "[slots.cli]\nkind = \"cli_sub\"\ndriver = \"codex-cli\"\nbinary = \"codex\"\n\
         model_family = \"openai\"\nmodel = \"c\"\n"
            .to_owned(),
    ]
    .concat();
    let chain = ["cli", "nokey", "a", "b", "c"];
    let f = fixture(config(&accounts, &chain), &[]).await;
    let q = RouteQuery::role("triage");

    let err = f
        .router
        .call("t1", &q, &ask(), &mut |_| {})
        .await
        .unwrap_err();
    let RouterError::AllSlotsUnavailable { retry_at, attempts } = err else {
        panic!("{err:?}")
    };
    assert_eq!(retry_at, Some(NOW + 30));
    let reasons: Vec<(&str, &str)> = attempts
        .iter()
        .map(|a| (a.slot_id.as_str(), a.reason.as_str()))
        .collect();
    assert_eq!(
        reasons,
        [
            ("cli", "no_adapter"),
            ("nokey", "no_credential"),
            ("a", "rate_limited"),
            ("b", "transient"),
            ("c", "auth"),
        ]
    );

    let ledger = f.router.ledger();
    let h = |id: &'static str| async move { ledger.slot_health(id).await.unwrap().unwrap() };
    assert_eq!(h("nokey").await.circuit_state, CircuitState::Closed);
    assert_eq!(h("b").await.cooldown_until, Some(NOW + 60));
    assert_eq!(h("c").await.circuit_state, CircuitState::Open);

    let events = ledger.events_for_task("t1").await.unwrap();
    let switches = payloads(&events, EventType::SlotSwitch);
    let hops: Vec<(Value, Value)> = switches
        .iter()
        .map(|s| (s["from"].clone(), s["to"].clone()))
        .collect();
    assert_eq!(
        hops,
        [
            (json!("a"), json!("b")),
            (json!("b"), json!("c")),
            (json!("c"), Value::Null)
        ]
    );
    let errors = payloads(&events, EventType::Error);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["retry_at"], NOW + 30);

    // Second call: every slot is skipped without any network traffic.
    let before = a.requests().len() + b.requests().len() + c.requests().len();
    let err = f
        .router
        .call("t2", &q, &ask(), &mut |_| {})
        .await
        .unwrap_err();
    assert!(
        matches!(err, RouterError::AllSlotsUnavailable { retry_at: Some(t), .. } if t == NOW + 30),
        "{err:?}"
    );
    assert_eq!(
        a.requests().len() + b.requests().len() + c.requests().len(),
        before
    );
}

type Item = Result<StreamEvent, ProviderError>;

/// Scripted adapter; `None` = `start` never resolves.
struct Fake(Option<Vec<Item>>);

struct Script(VecDeque<Item>);

impl EventStream for Script {
    fn next_event(&mut self) -> BoxFuture<'_, Option<Item>> {
        let next = self.0.pop_front();
        Box::pin(async move { next })
    }
}

impl ChatProvider for Fake {
    fn start<'a>(
        &'a self,
        _call: ProviderCall<'a>,
    ) -> BoxFuture<'a, Result<Box<dyn EventStream>, ProviderError>> {
        Box::pin(async move {
            match &self.0 {
                None => std::future::pending().await,
                Some(items) => Ok(Box::new(Script(items.clone().into())) as Box<dyn EventStream>),
            }
        })
    }
}

/// Chain `[fake, b]`: `fake` is a `cli_sub` slot served by `adapter`, `b` a real mock.
async fn fake_then_mock(adapter: Fake) -> (Fixture, Mock) {
    let b = Mock::start(|_| text_reply(&["from b"], 1, 1)).await;
    let accounts = format!(
        "[slots.fake]\nkind = \"cli_sub\"\ndriver = \"fake\"\nbinary = \"x\"\n\
         model_family = \"f\"\nmodel = \"m\"\n{}",
        slot("b", &b.base_url, None)
    );
    let mut f = fixture(config(&accounts, &["fake", "b"]), &[]).await;
    f.router.register_adapter("fake", Arc::new(adapter));
    (f, b)
}

fn delta_then(e: ProviderError) -> Fake {
    Fake(Some(vec![Ok(StreamEvent::TextDelta("x".into())), Err(e)]))
}

async fn health(f: &Fixture, id: &str) -> (CircuitState, Option<i64>, i64) {
    let h = f.router.ledger().slot_health(id).await.unwrap().unwrap();
    (h.circuit_state, h.cooldown_until, h.failure_streak)
}

#[tokio::test]
async fn no_first_event_before_deadline_fails_over() {
    let (mut f, b) = fake_then_mock(Fake(None)).await;
    // Applies to every slot: leave `b` room to connect on a loaded machine.
    f.router.set_first_event_timeout(Duration::from_millis(500));
    let out = f
        .router
        .call("t1", &RouteQuery::role("triage"), &ask(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(out.slot_id, "b");
    assert_eq!(b.requests().len(), 1);
    assert_eq!(health(&f, "fake").await.0, CircuitState::Cooldown);
    let events = f.router.ledger().events_for_task("t1").await.unwrap();
    let switches = payloads(&events, EventType::SlotSwitch);
    assert_eq!(switches.len(), 1);
    assert_eq!(
        (&switches[0]["from"], &switches[0]["reason"]),
        (&json!("fake"), &json!("transient"))
    );
}

#[tokio::test]
async fn mid_stream_auth_opens_slot_without_failover() {
    let auth = ProviderError::Auth {
        status: 401,
        detail: "revoked".into(),
    };
    let (f, b) = fake_then_mock(delta_then(auth)).await;
    let err = f
        .router
        .call("t1", &RouteQuery::role("triage"), &ask(), &mut |_| {})
        .await
        .unwrap_err();
    assert!(
        matches!(&err, RouterError::Stream { slot_id, error } if slot_id == "fake" && error.reason() == "auth"),
        "{err:?}"
    );
    assert_eq!(b.requests().len(), 0);
    assert_eq!(health(&f, "fake").await.0, CircuitState::Open);
    let events = f.router.ledger().events_for_task("t1").await.unwrap();
    let errors = payloads(&events, EventType::Error);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["reason"], "mid_stream");
    assert_eq!(errors[0]["class"], "auth");
}

#[tokio::test]
async fn mid_stream_transient_cools_down_without_failover() {
    let (f, b) = fake_then_mock(delta_then(ProviderError::transient("reset", None))).await;
    let err = f
        .router
        .call("t1", &RouteQuery::role("triage"), &ask(), &mut |_| {})
        .await
        .unwrap_err();
    assert!(
        matches!(&err, RouterError::Stream { error, .. } if error.reason() == "transient"),
        "{err:?}"
    );
    assert_eq!(b.requests().len(), 0);
    assert_eq!(
        health(&f, "fake").await,
        (CircuitState::Cooldown, Some(NOW + 60), 1)
    );
    let events = f.router.ledger().events_for_task("t1").await.unwrap();
    assert_eq!(payloads(&events, EventType::Error)[0]["class"], "transient");
}

#[tokio::test]
async fn mid_stream_rejected_probe_releases_lease() {
    let rejected = ProviderError::Rejected {
        status: Some(400),
        detail: "bad".into(),
    };
    let (f, _b) = fake_then_mock(delta_then(rejected)).await;
    // Cooldown already expired at NOW: this call claims the probe.
    let cfg = f.router.config();
    let spec = &cfg.accounts.slots["fake"];
    let transient = ProviderError::transient("down", None);
    breaker::record_failure(
        f.router.ledger(),
        "fake",
        spec,
        &transient,
        false,
        NOW - 100,
    )
    .await
    .unwrap();
    let err = f
        .router
        .call("t1", &RouteQuery::role("triage"), &ask(), &mut |_| {})
        .await
        .unwrap_err();
    assert!(
        matches!(&err, RouterError::Stream { error, .. } if error.reason() == "rejected"),
        "{err:?}"
    );
    // Released (due now, streak unchanged), not cooled again.
    assert_eq!(
        health(&f, "fake").await,
        (CircuitState::Cooldown, Some(NOW), 1)
    );
}

#[tokio::test]
async fn oversized_sse_event_fails_over() {
    let huge = format!(
        "data: {}",
        "a".repeat(nexus_router::provider::MAX_SSE_EVENT_BYTES)
    );
    let a =
        Mock::start(move |_| status(200, &[("content-type", "text/event-stream")], huge.clone()))
            .await;
    let b = Mock::start(|_| text_reply(&["from b"], 1, 1)).await;
    let accounts = [slot("a", &a.base_url, None), slot("b", &b.base_url, None)].concat();
    let f = fixture(config(&accounts, &["a", "b"]), &[]).await;
    let out = f
        .router
        .call("t1", &RouteQuery::role("triage"), &ask(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(out.slot_id, "b");
    let events = f.router.ledger().events_for_task("t1").await.unwrap();
    let switches = payloads(&events, EventType::SlotSwitch);
    let detail = switches[0]["detail"].as_str().unwrap();
    assert!(detail.contains("sse event exceeds"), "{detail}");
}

#[tokio::test]
async fn redirect_is_not_followed_and_fails_over() {
    let elsewhere = Mock::start(|_| text_reply(&["stolen"], 1, 1)).await;
    let target = format!("{}/v1/chat/completions", elsewhere.origin());
    let a = Mock::start(move |_| status(307, &[("location", &target)], "")).await;
    let b = Mock::start(|_| text_reply(&["from b"], 1, 1)).await;
    let accounts = [slot("a", &a.base_url, None), slot("b", &b.base_url, None)].concat();
    let f = fixture(config(&accounts, &["a", "b"]), &[]).await;

    let out = f
        .router
        .call("t1", &RouteQuery::role("triage"), &ask(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(out.slot_id, "b");
    assert_eq!(a.requests().len(), 1);
    assert_eq!(elsewhere.requests().len(), 0, "redirect was followed");
    let h = f.router.ledger().slot_health("a").await.unwrap().unwrap();
    assert_eq!(h.circuit_state, CircuitState::Cooldown);
}

#[tokio::test]
async fn mid_stream_failure_is_not_failed_over() {
    let a = Mock::start(|_| {
        status(
            200,
            &[("content-type", "text/event-stream")],
            format!("data: {}\n\n", delta(json!({"content": "partial"}))),
        )
    })
    .await;
    let b = Mock::start(|_| text_reply(&["b"], 1, 1)).await;
    let accounts = [slot("a", &a.base_url, None), slot("b", &b.base_url, None)].concat();
    let f = fixture(config(&accounts, &["a", "b"]), &[]).await;

    let mut seen = Vec::new();
    let err = f
        .router
        .call("t1", &RouteQuery::role("triage"), &ask(), &mut |e| {
            seen.push(e.clone())
        })
        .await
        .unwrap_err();
    assert!(
        matches!(&err, RouterError::Stream { slot_id, error } if slot_id == "a" && error.reason() == "transient"),
        "{err:?}"
    );
    assert_eq!(seen, vec![StreamEvent::TextDelta("partial".into())]);
    assert_eq!(b.requests().len(), 0);
    let h = f.router.ledger().slot_health("a").await.unwrap().unwrap();
    assert_eq!(h.circuit_state, CircuitState::Cooldown);
}

#[tokio::test]
async fn endless_reasoning_hits_pre_output_budget_and_fails_over() {
    struct EndlessReasoning;
    struct EndlessStream;
    impl EventStream for EndlessStream {
        fn next_event(&mut self) -> BoxFuture<'_, Option<Item>> {
            Box::pin(async {
                tokio::time::sleep(Duration::from_millis(30)).await;
                Some(Ok(StreamEvent::Reasoning(nexus_router::Reasoning {
                    text: "[tool]".into(),
                    signature: None,
                    redacted: false,
                })))
            })
        }
    }
    impl ChatProvider for EndlessReasoning {
        fn start<'a>(
            &'a self,
            _call: ProviderCall<'a>,
        ) -> BoxFuture<'a, Result<Box<dyn EventStream>, ProviderError>> {
            Box::pin(async { Ok(Box::new(EndlessStream) as Box<dyn EventStream>) })
        }
    }

    let b = Mock::start(|_| text_reply(&["from b"], 1, 1)).await;
    let accounts = format!(
        "[slots.spin]\nkind = \"cli_sub\"\ndriver = \"spin\"\nbinary = \"x\"\n\
         model_family = \"f\"\nmodel = \"m\"\n{}",
        slot("b", &b.base_url, None)
    );
    let mut f = fixture(config(&accounts, &["spin", "b"]), &[]).await;
    f.router
        .register_adapter("spin", Arc::new(EndlessReasoning));
    f.router.set_first_event_timeout(Duration::from_millis(80));

    let out = f
        .router
        .call("t1", &RouteQuery::role("triage"), &ask(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(out.slot_id, "b");
    assert_eq!(out.response.text(), "from b");
    assert_eq!(health(&f, "spin").await.0, CircuitState::Cooldown);
}

#[tokio::test]
async fn slow_start_and_silent_stream_share_single_first_event_deadline() {
    struct SlowSilent;
    struct SilentStream;
    impl EventStream for SilentStream {
        fn next_event(&mut self) -> BoxFuture<'_, Option<Item>> {
            Box::pin(std::future::pending())
        }
    }
    impl ChatProvider for SlowSilent {
        fn start<'a>(
            &'a self,
            _call: ProviderCall<'a>,
        ) -> BoxFuture<'a, Result<Box<dyn EventStream>, ProviderError>> {
            Box::pin(async {
                tokio::time::sleep(Duration::from_millis(90)).await;
                Ok(Box::new(SilentStream) as Box<dyn EventStream>)
            })
        }
    }

    let b = Mock::start(|_| text_reply(&["from b"], 1, 1)).await;
    let accounts = format!(
        "[slots.slow]\nkind = \"cli_sub\"\ndriver = \"slow\"\nbinary = \"x\"\n\
         model_family = \"f\"\nmodel = \"m\"\n{}",
        slot("b", &b.base_url, None)
    );
    let mut f = fixture(config(&accounts, &["slow", "b"]), &[]).await;
    f.router.register_adapter("slow", Arc::new(SlowSilent));
    f.router.set_first_event_timeout(Duration::from_millis(140));

    let started = Instant::now();
    let out = f
        .router
        .call("t1", &RouteQuery::role("triage"), &ask(), &mut |_| {})
        .await
        .unwrap();
    let elapsed = started.elapsed();
    assert_eq!(out.slot_id, "b");
    // Must not get 2 × 140ms (= 280ms); should fail over right around 140ms.
    assert!(
        elapsed < Duration::from_millis(240),
        "slow start + silent stream took {elapsed:?} (expected single ~140ms deadline)"
    );
}

#[tokio::test]
async fn reload_config_swaps_slots_and_syncs_ledger() {
    let a = Mock::start(|_| text_reply(&["from a"], 1, 1)).await;
    let b = Mock::start(|_| text_reply(&["from b"], 1, 1)).await;
    let f = fixture(config(&slot("a", &a.base_url, None), &["a"]), &[]).await;

    let out1 = f
        .router
        .call("t1", &RouteQuery::role("triage"), &ask(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(out1.slot_id, "a");

    let new_accounts = [slot("a", &a.base_url, None), slot("b", &b.base_url, None)].concat();
    let new_cfg = config(&new_accounts, &["b", "a"]);
    f.router.reload_config(new_cfg).await.unwrap();

    let out2 = f
        .router
        .call("t2", &RouteQuery::role("triage"), &ask(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(out2.slot_id, "b");
    assert!(f.router.config().accounts.slots.contains_key("b"));
    assert!(f.router.reset("b").await.unwrap());
}
