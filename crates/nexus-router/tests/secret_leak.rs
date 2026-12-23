//! Own test binary: installs a process-global tracing subscriber so logs from
//! every thread (workers, `spawn_blocking`) are captured.

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};

use common::*;
use nexus_protocol::{CircuitState, EventType};
use nexus_router::{ChatRequest, Message, RouteQuery};

const KEY: &str = concat!("sk-", "NEXUS-LEAK-CANARY-9f3b77");

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn key_never_reaches_disk_or_logs() {
    let logs = Capture::default();
    let sink = logs.clone();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || sink.clone())
        .init();

    // 401 echoing the full Authorization header; 429 echoing the bare key.
    let auth = Mock::start(|r| {
        status(
            401,
            &[],
            format!(
                "invalid credentials: {}",
                r.authorization.clone().unwrap_or_default()
            ),
        )
    })
    .await;
    let limited = Mock::start(|r| {
        let raw = r.authorization.clone().unwrap_or_default();
        let bare = raw.trim_start_matches("Bearer ").to_owned();
        status(429, &[], format!("{{\"error\":\"quota for key {bare}\"}}"))
    })
    .await;
    // Anthropic and Gemini mocks echo their key header in 401 and 429 bodies.
    let echo = |code: u16, h: &'static str| {
        move |r: &Captured| {
            let key = r
                .headers
                .get(h)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default();
            status(code, &[], format!("{{\"error\":\"bad key {key}\"}}"))
        }
    };
    let anth_auth = Mock::start(echo(401, "x-api-key")).await;
    let anth_limited = Mock::start(echo(429, "x-api-key")).await;
    let gem_auth = Mock::start(echo(401, "x-goog-api-key")).await;
    let gem_limited = Mock::start(echo(429, "x-goog-api-key")).await;
    let ok = Mock::start(|_| text_reply(&["fine"], 2, 1)).await;
    let accounts = [
        slot("auth", &auth.base_url, Some("nexus:k")),
        slot("limited", &limited.base_url, Some("nexus:k")),
        api_slot("anth-auth", "anthropic", &anth_auth.origin(), "nexus:k"),
        api_slot(
            "anth-limited",
            "anthropic",
            &anth_limited.origin(),
            "nexus:k",
        ),
        api_slot("gem-auth", "gemini", &gem_auth.origin(), "nexus:k"),
        api_slot("gem-limited", "gemini", &gem_limited.origin(), "nexus:k"),
        slot("ok", &ok.base_url, None),
    ]
    .concat();
    let chain = [
        "auth",
        "limited",
        "anth-auth",
        "anth-limited",
        "gem-auth",
        "gem-limited",
        "ok",
    ];
    let f = fixture(config(&accounts, &chain), &[("nexus:k", KEY)]).await;

    let req = ChatRequest {
        messages: vec![Message::user("hi")],
        ..ChatRequest::default()
    };
    let out = f
        .router
        .call("t1", &RouteQuery::role("triage"), &req, &mut |_| {})
        .await
        .unwrap();
    assert_eq!(out.slot_id, "ok");

    // The key really was sent and echoed, so the test is not vacuous.
    assert_eq!(
        auth.requests()[0].authorization.as_deref(),
        Some(format!("Bearer {KEY}").as_str())
    );
    for (m, h) in [
        (&anth_auth, "x-api-key"),
        (&anth_limited, "x-api-key"),
        (&gem_auth, "x-goog-api-key"),
        (&gem_limited, "x-goog-api-key"),
    ] {
        let r = &m.requests()[0];
        assert_eq!(r.headers[h], KEY);
        assert_eq!(r.authorization, None);
        assert!(!r.uri.contains(KEY), "key in request URI {}", r.uri);
    }
    let ledger = f.router.ledger();
    let events = ledger.events_for_task("t1").await.unwrap();
    let switches: Vec<_> = events
        .iter()
        .filter(|e| e.event_type == EventType::SlotSwitch)
        .collect();
    assert_eq!(switches.len(), 6);
    assert!(switches[0].payload_json.contains("invalid credentials"));
    assert!(switches[1].payload_json.contains("quota for key"));
    for s in &switches[2..] {
        assert!(
            s.payload_json.contains("bad key [REDACTED]"),
            "{}",
            s.payload_json
        );
    }
    for id in ["anth-auth", "gem-auth"] {
        let h = ledger.slot_health(id).await.unwrap().unwrap();
        assert_eq!(h.circuit_state, CircuitState::Open);
    }
    let h = ledger.slot_health("auth").await.unwrap().unwrap();
    assert_eq!(h.circuit_state, CircuitState::Open);
    assert!(
        h.last_error
            .as_deref()
            .unwrap()
            .contains("invalid credentials")
    );

    let mut checked = 0;
    for suffix in ["", "-wal", "-shm"] {
        let path = format!("{}{suffix}", f.db_path().display());
        if let Ok(bytes) = std::fs::read(&path) {
            assert!(!bytes.is_empty() || suffix == "-shm");
            assert!(!contains(&bytes, KEY.as_bytes()), "key found in {path}");
            checked += 1;
        }
    }
    assert!(checked >= 2, "db and wal must both exist");

    let logs = logs.0.lock().unwrap().clone();
    assert!(
        contains(&logs, b"slot failed before first event"),
        "no logs captured"
    );
    assert!(contains(&logs, b"invalid credentials"));
    assert!(
        !contains(&logs, KEY.as_bytes()),
        "key found in tracing output"
    );
}
