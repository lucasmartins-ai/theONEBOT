//! Sprint 1 acceptance gate ("Teste de Aceitação Real"):
//! chain `[slot-invalido-429, gemini-flash-api, local-qwen-mlx]`, 429 on the
//! first slot, reply from the second in under 100 ms, `SLOT_SWITCH` in SQLite,
//! no error for the caller.

mod common;

use std::time::Instant;

use common::*;
use nexus_protocol::{CircuitState, EventType};
use nexus_router::{ChatRequest, Message, RouteQuery, StreamEvent};
use serde_json::Value;

#[tokio::test]
async fn sprint1_chain_fails_over_429_to_gemini_under_100ms() {
    let invalid = Mock::start(|_| status(429, &[("retry-after", "30")], "quota exceeded")).await;
    let gemini = Mock::start(|_| gemini_text_reply(&["resposta ", "do gemini"], 12, 5)).await;
    let local = Mock::start(|_| text_reply(&["from local"], 1, 1)).await;
    let accounts = [
        slot("slot-invalido-429", &invalid.base_url, None),
        api_slot(
            "gemini-flash-api",
            "gemini",
            &gemini.origin(),
            "nexus:gemini_api_key",
        ),
        slot("local-qwen-mlx", &local.base_url, None),
    ]
    .concat();
    let f = fixture(
        config(
            &accounts,
            &["slot-invalido-429", "gemini-flash-api", "local-qwen-mlx"],
        ),
        &[("nexus:gemini_api_key", "gemini-test-key")],
    )
    .await;
    let q = RouteQuery::role("triage");
    let ask = ChatRequest {
        messages: vec![Message::user("oi")],
        ..ChatRequest::default()
    };

    // Warm the shared client's connections to both servers, then reset the 429 slot.
    f.router.call("t2", &q, &ask, &mut |_| {}).await.unwrap();
    assert!(f.router.reset("slot-invalido-429").await.unwrap());

    let mut seen = Vec::new();
    let started = Instant::now();
    let result = f
        .router
        .call("t1", &q, &ask, &mut |e| seen.push(e.clone()))
        .await;
    let elapsed = started.elapsed();
    println!("acceptance failover elapsed: {elapsed:?}");

    let out = result.expect("caller gets no error");
    assert_eq!(out.slot_id, "gemini-flash-api");
    assert_eq!(out.response.text(), "resposta do gemini");
    assert!(matches!(seen.last(), Some(StreamEvent::Done { .. })));
    assert_eq!(invalid.requests().len(), 2);
    assert_eq!(gemini.requests().len(), 2);
    assert_eq!(
        local.requests().len(),
        0,
        "local-qwen-mlx must not be called"
    );

    let ledger = f.router.ledger();
    let events = ledger.events_for_task("t1").await.unwrap();
    let switches: Vec<Value> = events
        .iter()
        .filter(|e| e.event_type == EventType::SlotSwitch)
        .map(|e| serde_json::from_str(&e.payload_json).unwrap())
        .collect();
    assert_eq!(switches.len(), 1);
    assert_eq!(switches[0]["from"], "slot-invalido-429");
    assert_eq!(switches[0]["to"], "gemini-flash-api");
    assert_eq!(switches[0]["reason"], "rate_limited");

    let calls: Vec<_> = events
        .iter()
        .filter(|e| e.event_type == EventType::ModelCall)
        .collect();
    assert_eq!(calls.len(), 1);
    assert_eq!((calls[0].tokens_in, calls[0].tokens_out), (12, 5));

    let h = ledger
        .slot_health("slot-invalido-429")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(h.circuit_state, CircuitState::Cooldown);

    assert!(
        elapsed.as_millis() < 100,
        "failover took {elapsed:?} (target < 100 ms)"
    );
}
