//! Slot pool, circuit breaker, HTTP adapters and tool-call normalizer.

pub mod anthropic;
pub mod breaker;
pub mod contract;
pub mod gemini;
pub mod openai;
pub mod provider;
pub mod route;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nexus_ledger::{Ledger, SlotRow};
use nexus_protocol::{Config, EventType, ProviderKind, SlotSpec, Strategy};
use nexus_security::{Secret, SecretStore};
use serde_json::json;

pub use contract::{
    ChatRequest, ChatResponse, CliSession, CliSessionPlan, CliSessionResume, Message, Part,
    Reasoning, Role, SYSTEM_DYNAMIC_BOUNDARY, Signature, StopReason, StreamEvent, ToolCall,
    ToolResult, ToolSpec, Usage, cli_session_uuid, split_system_boundary, strip_system_boundary,
};
pub use provider::{BoxFuture, ChatProvider, EventStream, ProviderCall, ProviderError, sanitize};
pub use route::{Candidate, RouteError, RouteQuery, resolve_route};

use breaker::Acquire;

/// TCP connect timeout of the shared HTTP client.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Max silence between two reads of a response (headers or stream chunks).
/// Bounds the wait for the first stream event without cutting long streams.
pub const READ_TIMEOUT: Duration = Duration::from_secs(120);
/// Deadline from `start()` to the first stream event. Keep-alives or a
/// dripping body reset [`READ_TIMEOUT`] on every read; this bounds the whole
/// wait so the router can fail over. Must stay >= [`READ_TIMEOUT`] and
/// < [`breaker::PROBE_LEASE_SECS`] (a probe must not outlive its lease
/// before its first event).
pub const FIRST_EVENT_TIMEOUT: Duration = Duration::from_secs(180);
const _: () = assert!(
    FIRST_EVENT_TIMEOUT.as_secs() >= READ_TIMEOUT.as_secs()
        && (FIRST_EVENT_TIMEOUT.as_secs() as i64) < breaker::PROBE_LEASE_SECS
);

/// Epoch seconds; injectable so tests never sleep.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

fn system_clock() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// When to try again if the only obstacle is a CLI that is not installed.
const MISSING_CLI_RETRY_SECS: i64 = 900;

/// Why a slot was not used, or how it failed, in one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    pub slot_id: String,
    /// `no_adapter`, `no_credential`, `cooldown`, `probe_in_flight`,
    /// `circuit_open`, or a [`ProviderError::reason`].
    pub reason: String,
    pub status: Option<u16>,
    /// When the slot may be usable again, if known.
    pub retry_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RoutedResponse {
    pub slot_id: String,
    pub model: String,
    pub response: ChatResponse,
}

#[derive(Debug, thiserror::Error)]
pub enum RouterError {
    #[error(transparent)]
    Route(#[from] RouteError),
    /// No candidate could serve the call. `retry_at` is the earliest
    /// `cooldown_until` among them (for a `SUSPENDED_QUOTA` wake-up).
    #[error("all slots unavailable (earliest retry at {retry_at:?})")]
    AllSlotsUnavailable {
        retry_at: Option<i64>,
        attempts: Vec<Attempt>,
    },
    /// The stream broke after output reached the caller; no failover.
    #[error("slot `{slot_id}` failed mid-stream: {error}")]
    Stream {
        slot_id: String,
        error: ProviderError,
    },
    #[error("ledger: {0}")]
    Ledger(#[from] nexus_ledger::Error),
    #[error("http client: {0}")]
    HttpClient(String),
}

/// Adapter registry key of a slot: the `driver` for `cli_sub`, else the provider literal.
pub fn adapter_key(spec: &SlotSpec) -> Option<&str> {
    match spec.kind {
        ProviderKind::CliSub => spec.driver.as_deref(),
        ProviderKind::HttpApi | ProviderKind::Local => spec.provider.map(|p| p.as_str()),
    }
}

pub struct Router {
    config: std::sync::RwLock<Arc<Config>>,
    ledger: Ledger,
    secrets: Arc<dyn SecretStore>,
    http: reqwest::Client,
    adapters: HashMap<String, Arc<dyn ChatProvider>>,
    in_flight: Arc<Mutex<HashMap<String, u32>>>,
    clock: Clock,
    first_event_timeout: Duration,
}

/// RAII lease tracking live concurrent calls per slot so `max_concurrency` is
/// strictly enforced even across panics, cancellations, or stream errors.
pub struct InFlightLease {
    map: Arc<Mutex<HashMap<String, u32>>>,
    slot_id: String,
}

impl Drop for InFlightLease {
    fn drop(&mut self) {
        let mut guard = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cnt) = guard.get_mut(&self.slot_id) {
            *cnt = cnt.saturating_sub(1);
            if *cnt == 0 {
                guard.remove(&self.slot_id);
            }
        }
    }
}

fn next_utc_midnight(now: i64) -> i64 {
    let day_start = now - now.rem_euclid(86_400);
    day_start + 86_400
}

struct Switch {
    from: String,
    reason: &'static str,
    status: Option<u16>,
    detail: String,
}

impl Router {
    /// Builds the shared HTTP client, registers the built-in adapters and
    /// upserts a `slot_health` row per configured slot (circuit state kept).
    pub async fn new(
        config: Config,
        ledger: Ledger,
        secrets: Arc<dyn SecretStore>,
    ) -> Result<Self, RouterError> {
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            // A redirect would re-send the key headers and body to another host.
            .redirect(reqwest::redirect::Policy::none())
            // ponytail: proxies are disabled for every slot (an env proxy would
            // carry a loopback local_only call off the machine); add a second,
            // proxied client for remote slots if a proxy is ever needed.
            .no_proxy()
            .build()
            .map_err(|e| RouterError::HttpClient(provider::describe_reqwest(e)))?;
        let mut router = Self {
            config: std::sync::RwLock::new(Arc::new(config)),
            ledger,
            secrets,
            http: http.clone(),
            adapters: HashMap::new(),
            in_flight: Arc::new(Mutex::new(HashMap::new())),
            clock: Arc::new(system_clock),
            first_event_timeout: FIRST_EVENT_TIMEOUT,
        };
        use nexus_protocol::Provider;
        router.register_adapter(
            Provider::OpenAiCompat.as_str(),
            Arc::new(openai::OpenAiCompat::new(http.clone())),
        );
        router.register_adapter(
            Provider::Anthropic.as_str(),
            Arc::new(anthropic::Anthropic::new(http.clone())),
        );
        router.register_adapter(
            Provider::Gemini.as_str(),
            Arc::new(gemini::Gemini::new(http)),
        );
        let cfg = router.config();
        Self::sync_slots(&router.ledger, &cfg, (router.clock)()).await?;
        Ok(router)
    }

    async fn sync_slots(ledger: &Ledger, config: &Config, now: i64) -> Result<(), RouterError> {
        for (slot_id, s) in &config.accounts.slots {
            ledger
                .sync_slot(
                    &SlotRow {
                        slot_id,
                        provider_kind: s.kind,
                        model_family: &s.model_family,
                        daily_cap_usd: s.daily_cap_usd,
                    },
                    now,
                )
                .await?;
        }
        Ok(())
    }

    /// The one HTTP client every adapter must share.
    pub fn http_client(&self) -> &reqwest::Client {
        &self.http
    }

    /// Registers (or replaces) the adapter for an [`adapter_key`].
    pub fn register_adapter(&mut self, key: impl Into<String>, adapter: Arc<dyn ChatProvider>) {
        self.adapters.insert(key.into(), adapter);
    }

    pub fn set_clock(&mut self, clock: impl Fn() -> i64 + Send + Sync + 'static) {
        self.clock = Arc::new(clock);
    }

    /// Overrides [`FIRST_EVENT_TIMEOUT`] (tests).
    pub fn set_first_event_timeout(&mut self, timeout: Duration) {
        self.first_event_timeout = timeout;
    }

    pub fn config(&self) -> Arc<Config> {
        Arc::clone(&self.config.read().unwrap_or_else(|p| p.into_inner()))
    }

    pub fn secrets(&self) -> &Arc<dyn SecretStore> {
        &self.secrets
    }

    /// Hot-reloads the router configuration after syncing any added or changed slots
    /// to the ledger. In-flight calls keep using their captured `Arc<Config>` snapshot.
    pub async fn reload_config(&self, new_config: Config) -> Result<(), RouterError> {
        Self::sync_slots(&self.ledger, &new_config, (self.clock)()).await?;
        *self.config.write().unwrap_or_else(|p| p.into_inner()) = Arc::new(new_config);
        Ok(())
    }

    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    /// Manual breaker reset. Returns whether the slot exists.
    pub async fn reset(&self, slot_id: &str) -> Result<bool, RouterError> {
        Ok(breaker::reset(&self.ledger, slot_id, (self.clock)()).await?)
    }

    /// Snapshot of currently active concurrent calls per slot.
    pub fn in_flight_counts(&self) -> HashMap<String, u32> {
        self.in_flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Acquires a concurrency lease for `slot_id` if under `max_conc`.
    /// Public so out-of-band worktree workers (e.g. `DagOrchestrator::run_coder_stage`)
    /// share the exact same live concurrency cap as `Router::call`.
    pub fn try_acquire_concurrency(
        &self,
        slot_id: &str,
        max_conc: Option<u32>,
    ) -> Option<InFlightLease> {
        let mut guard = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
        let active = guard.get(slot_id).copied().unwrap_or(0);
        if let Some(cap) = max_conc
            && active >= cap
        {
            return None;
        }
        let next = active.checked_add(1)?;
        guard.insert(slot_id.to_owned(), next);
        Some(InFlightLease {
            map: Arc::clone(&self.in_flight),
            slot_id: slot_id.to_owned(),
        })
    }

    /// Returns `Ok(true)` if `slot_id` is within its configured UTC-day USD cap.
    pub async fn within_daily_cap(
        &self,
        slot_id: &str,
        spec: &SlotSpec,
    ) -> Result<bool, RouterError> {
        if let Some(cap_usd) = spec.daily_cap_usd
            && cap_usd > 0.0
        {
            let spent = self
                .ledger
                .slot_spent_today_usd(slot_id, (self.clock)())
                .await?;
            return Ok(spent < cap_usd);
        }
        Ok(true)
    }

    /// Routes one call with failover, concurrency enforcement, daily USD caps,
    /// and weighted quota dilution (`dilute_quota`). Events go to `on_event` as
    /// they arrive; a slot failing before its first event is recorded
    /// (`SLOT_SWITCH`) and the next candidate is tried. `task_id` must exist in `tasks`.
    pub async fn call(
        &self,
        task_id: &str,
        query: &RouteQuery<'_>,
        request: &ChatRequest,
        on_event: &mut (dyn FnMut(&StreamEvent) + Send),
    ) -> Result<RoutedResponse, RouterError> {
        let cfg = self.config();
        let mut candidates = resolve_route(&cfg, query)?;
        let now = (self.clock)();
        let has_override = query.live_override.is_some_and(|s| !s.is_empty())
            || query.project_override.is_some_and(|s| !s.is_empty());
        let strategy = cfg.routing.roles.get(query.role).map(|r| r.strategy);
        let is_rotation = matches!(
            strategy,
            Some(Strategy::RoundRobin | Strategy::LeastRecentlyUsed)
        );
        let is_dilute = matches!(strategy, Some(Strategy::DiluteQuota));

        let mut cached_slot_windows: Option<HashMap<String, nexus_ledger::SlotUsageWindow>> = None;
        if !has_override && (is_rotation || is_dilute) && candidates.len() > 1 {
            let health_rows = self.ledger.all_slot_health().await?;
            let last_used: HashMap<String, Option<i64>> = health_rows
                .iter()
                .map(|h| (h.slot_id.clone(), h.last_used_at))
                .collect();
            let health_tier_map: HashMap<String, u8> = health_rows
                .iter()
                .map(|h| {
                    let tier = match (h.circuit_state, h.failure_streak) {
                        (nexus_protocol::CircuitState::Closed, 0) => 0,
                        (nexus_protocol::CircuitState::Closed, _) => 1,
                        _ => 2,
                    };
                    (h.slot_id.clone(), tier)
                })
                .collect();

            if is_dilute {
                let slot_windows: HashMap<String, nexus_ledger::SlotUsageWindow> = self
                    .ledger
                    .slot_usage_windows(now)
                    .await?
                    .into_iter()
                    .map(|w| (w.slot_id.clone(), w))
                    .collect();
                let pool_windows: HashMap<String, nexus_ledger::PoolUsageWindow> = self
                    .ledger
                    .pool_usage_windows(now)
                    .await?
                    .into_iter()
                    .map(|w| (w.quota_pool.clone(), w))
                    .collect();
                let live_in_flight = self.in_flight_counts();

                // Use the MAX configured slot weight per logical quota pool (not sum) so
                // multiple profiles pointing at one shared pool do not artificially
                // inflate its capacity multiplier.
                let mut pool_weights: HashMap<&str, u64> = HashMap::new();
                let mut pool_active: HashMap<&str, u64> = HashMap::new();
                for (sid, spec) in &cfg.accounts.slots {
                    let pool = spec.effective_quota_pool(sid);
                    let w = u64::from(spec.effective_weight());
                    pool_weights
                        .entry(pool)
                        .and_modify(|cur| *cur = (*cur).max(w))
                        .or_insert(w);
                    let active = u64::from(live_in_flight.get(sid).copied().unwrap_or(0));
                    *pool_active.entry(pool).or_insert(0) += active;
                }

                candidates.sort_by_key(|c| {
                    let pool = c.spec.effective_quota_pool(c.slot_id);
                    let sw = slot_windows.get(c.slot_id);
                    let pw = pool_windows.get(pool);

                    let slot_calls_5h = sw.map_or(0, |w| w.calls_5h);
                    let slot_calls_24h = sw.map_or(0, |w| w.calls_24h);
                    let slot_tokens_24h = sw.map_or(0, |w| w.tokens_24h);
                    let pool_calls_5h = pw.map_or(0, |w| w.calls_5h);

                    // Tier 0: $0 subscriptions. Tier 1: paid API slots (daily_cap_usd / token cost).
                    // Never promote a paid API fallback ahead of healthy $0 subscriptions.
                    let is_paid_api = u8::from(
                        c.spec.daily_cap_usd.is_some_and(|cap| cap > 0.0)
                            || c.spec.cost_per_1m_in.is_some_and(|cost| cost > 0.0),
                    );
                    let is_fallback_driver = u8::from(c.spec.driver.as_deref() == Some("hermes"));
                    let health_tier = health_tier_map.get(c.slot_id).copied().unwrap_or(0);

                    let over_soft_cap = u8::from(
                        c.spec
                            .window_5h_call_cap
                            .is_some_and(|cap| cap > 0 && slot_calls_5h >= cap)
                            || c.spec
                                .daily_call_cap
                                .is_some_and(|cap| cap > 0 && slot_calls_24h >= cap)
                            || c.spec
                                .daily_token_cap
                                .is_some_and(|cap| cap > 0 && slot_tokens_24h >= cap),
                    );
                    let pool_w = pool_weights.get(pool).copied().unwrap_or(100).max(1);
                    let pool_act = pool_active.get(pool).copied().unwrap_or(0);
                    let pool_pressure = pool_calls_5h
                        .saturating_mul(1_000_000)
                        .saturating_add(pool_act.saturating_mul(500_000))
                        / pool_w;
                    let slot_w = u64::from(c.spec.effective_weight()).max(1);
                    let slot_act = u64::from(live_in_flight.get(c.slot_id).copied().unwrap_or(0));
                    let slot_pressure = slot_calls_5h
                        .saturating_mul(1_000_000)
                        .saturating_add(slot_act.saturating_mul(500_000))
                        / slot_w;
                    let lu = last_used
                        .get(c.slot_id)
                        .copied()
                        .flatten()
                        .unwrap_or(i64::MIN);
                    (
                        is_paid_api,
                        is_fallback_driver,
                        health_tier,
                        over_soft_cap,
                        pool_pressure,
                        slot_pressure,
                        lu,
                    )
                });
                cached_slot_windows = Some(slot_windows);
            } else {
                // Stable sort preserves the configured chain order on ties; never-used
                // slots (None) sort before any previously used slot.
                candidates.sort_by_key(|c| {
                    last_used
                        .get(c.slot_id)
                        .copied()
                        .flatten()
                        .unwrap_or(i64::MIN)
                });
            }
        }
        // Prompt/KV-cache affinity: on active continuous threads within the cache
        // TTL window, keep the warm slot at position 0 for non-rotation strategies
        // (and for `dilute_quota` only while the warm slot is under all daily soft
        // caps and below 80% of its soft 5h cap).
        if !has_override
            && !is_rotation
            && let Some(warm_slot) = query.cache_affinity_slot
            && let Some(pos) = candidates.iter().position(|c| c.slot_id == warm_slot)
            && pos > 0
        {
            let allow_warm = {
                let spec = candidates[pos].spec;
                let warm_is_paid = spec.daily_cap_usd.is_some_and(|cap| cap > 0.0)
                    || spec.cost_per_1m_in.is_some_and(|cost| cost > 0.0);
                let first_is_free = candidates[0]
                    .spec
                    .daily_cap_usd
                    .is_none_or(|cap| cap <= 0.0)
                    && candidates[0]
                        .spec
                        .cost_per_1m_in
                        .is_none_or(|cost| cost <= 0.0);
                if warm_is_paid && first_is_free {
                    false
                } else if is_dilute {
                    let sw_opt = match &cached_slot_windows {
                        Some(map) => map.get(warm_slot).cloned(),
                        None => self
                            .ledger
                            .slot_usage_windows(now)
                            .await?
                            .into_iter()
                            .find(|w| w.slot_id == warm_slot),
                    };
                    let calls_5h = sw_opt.as_ref().map_or(0, |w| w.calls_5h);
                    let calls_24h = sw_opt.as_ref().map_or(0, |w| w.calls_24h);
                    let tokens_24h = sw_opt.as_ref().map_or(0, |w| w.tokens_24h);
                    let under_daily = !spec
                        .daily_call_cap
                        .is_some_and(|cap| cap > 0 && calls_24h >= cap)
                        && !spec
                            .daily_token_cap
                            .is_some_and(|cap| cap > 0 && tokens_24h >= cap);
                    under_daily
                        && spec.window_5h_call_cap.is_none_or(|cap| {
                            cap == 0 || calls_5h.saturating_mul(10) < cap.saturating_mul(8)
                        })
                } else {
                    true
                }
            };
            if allow_warm {
                let warm = candidates.remove(pos);
                candidates.insert(0, warm);
            }
        }
        let mut attempts = Vec::new();
        let mut pending: Option<Switch> = None;

        for c in candidates {
            let skip = |reason: &str, retry_at| Attempt {
                slot_id: c.slot_id.to_owned(),
                reason: reason.to_owned(),
                status: None,
                retry_at,
            };
            // Order: adapter, daily cap, breaker peek (read only), concurrency, credential, probe claim.
            // A skip never strands a claimed probe or concurrency lease, and skipped slots cost no keychain read.
            let Some(adapter) = adapter_key(c.spec).and_then(|k| self.adapters.get(k)) else {
                attempts.push(skip("no_adapter", None));
                continue;
            };
            let call_now = (self.clock)();
            if let Some(cap_usd) = c.spec.daily_cap_usd
                && cap_usd > 0.0
            {
                let spent = self
                    .ledger
                    .slot_spent_today_usd(c.slot_id, call_now)
                    .await?;
                if spent >= cap_usd {
                    attempts.push(skip(
                        "daily_cap_exceeded",
                        Some(next_utc_midnight(call_now)),
                    ));
                    continue;
                }
            }
            let peeked = breaker::peek(&self.ledger, c.slot_id, call_now).await?;
            if let Some(Acquire::Skip { reason, until }) = peeked {
                attempts.push(skip(reason, until));
                continue;
            }
            let Some(_conc_lease) = self.try_acquire_concurrency(c.slot_id, c.spec.max_concurrency)
            else {
                attempts.push(skip("concurrency_limit", Some(call_now + 5)));
                continue;
            };
            let secret = match &c.spec.key_ref {
                None => None,
                Some(key) => match self.lookup_secret(key.clone()).await {
                    Some(s) => Some(s),
                    None => {
                        attempts.push(skip("no_credential", None));
                        continue;
                    }
                },
            };
            let mut probe_claimed_at: Option<tokio::time::Instant> = None;
            let probe = match peeked {
                Some(_) => false,
                None => {
                    let claimed_at = tokio::time::Instant::now();
                    match breaker::claim_probe(&self.ledger, c.slot_id, (self.clock)()).await? {
                        Acquire::Use { probe } => {
                            if probe {
                                probe_claimed_at = Some(claimed_at);
                            }
                            probe
                        }
                        Acquire::Skip { reason, until } => {
                            attempts.push(skip(reason, until));
                            continue;
                        }
                    }
                }
            };
            if let Some(sw) = pending.take() {
                self.log_switch(task_id, query.role, sw, Some(c.slot_id))
                    .await?;
            }

            let call = ProviderCall {
                slot_id: c.slot_id,
                slot: c.spec,
                secret: secret.as_ref(),
                request,
            };
            // Pre-output phase: keep failover active until the first visible output
            // (`TextDelta` / `ToolCall` / `Usage` / `Done`) arrives. Non-visible
            // `Reasoning` heartbeats (e.g. CLI tool-execution steps or thinking
            // chunks) reset the per-event idle timer up to a bounded total budget
            // so actively working slots are not prematurely killed, while a silent
            // hang or pre-output rejection (`denied_actions`) still fails over.
            let pre_output_budget = self
                .first_event_timeout
                .saturating_mul(4)
                .max(self.first_event_timeout);
            let started_at = tokio::time::Instant::now();
            let mut pre_output_deadline = started_at + pre_output_budget;
            if let Some(claimed_at) = probe_claimed_at {
                // Anchor half-open probe deadline to when the lease was actually
                // claimed so slow SQLite writes / SlotSwitch logging cannot push
                // pre-output waiting past `PROBE_LEASE_SECS`.
                let lease_cap =
                    Duration::from_secs(breaker::PROBE_LEASE_SECS.saturating_sub(5).max(1) as u64);
                pre_output_deadline = pre_output_deadline.min(claimed_at + lease_cap);
            }
            let initial_deadline = (started_at + self.first_event_timeout).min(pre_output_deadline);
            let first = async {
                let start_wait =
                    initial_deadline.saturating_duration_since(tokio::time::Instant::now());
                let mut stream = tokio::time::timeout(start_wait, adapter.start(call))
                    .await
                    .map_err(|_| {
                        ProviderError::transient(
                            format!("no event within {}s", self.first_event_timeout.as_secs()),
                            None,
                        )
                    })??;
                let mut buffered_reasoning: Vec<StreamEvent> = Vec::new();
                // Share `initial_deadline` across `start()` and the first event so a
                // slow `start()` followed by silence never gets a double timeout.
                let mut event_deadline = initial_deadline;
                loop {
                    let now_inst = tokio::time::Instant::now();
                    let remaining_total = pre_output_deadline.saturating_duration_since(now_inst);
                    if remaining_total.is_zero() {
                        return Err(ProviderError::transient(
                            format!("no visible output within {}s", pre_output_budget.as_secs()),
                            None,
                        ));
                    }
                    let wait_cap = event_deadline
                        .saturating_duration_since(now_inst)
                        .min(remaining_total);
                    let ev = tokio::time::timeout(wait_cap, stream.next_event())
                        .await
                        .map_err(|_| {
                            ProviderError::transient(
                                format!("no event within {}s", self.first_event_timeout.as_secs()),
                                None,
                            )
                        })?;
                    match ev {
                        Some(Ok(r @ StreamEvent::Reasoning(_))) => {
                            let signed = matches!(
                                &r,
                                StreamEvent::Reasoning(reason) if reason.signature.is_some()
                            );
                            if buffered_reasoning.len() < 256 || signed {
                                buffered_reasoning.push(r);
                            }
                            event_deadline = (tokio::time::Instant::now()
                                + self.first_event_timeout)
                                .min(pre_output_deadline);
                        }
                        Some(Ok(commit_ev)) => return Ok((stream, buffered_reasoning, commit_ev)),
                        Some(Err(e)) => return Err(e),
                        None => return Err(ProviderError::transient("empty stream", None)),
                    }
                }
            }
            .await;
            let (mut stream, buffered_reasoning, first) = match first {
                Ok(ok) => ok,
                Err(e) => {
                    let e = resanitize(e, secret.as_ref());
                    let until = breaker::record_failure(
                        &self.ledger,
                        c.slot_id,
                        c.spec,
                        &e,
                        probe,
                        (self.clock)(),
                    )
                    .await?;
                    tracing::warn!(slot = c.slot_id, reason = e.reason(), status = ?e.status(), detail = e.detail(), "slot failed before first event");
                    attempts.push(Attempt {
                        slot_id: c.slot_id.to_owned(),
                        reason: e.reason().to_owned(),
                        status: e.status(),
                        retry_at: until,
                    });
                    pending = Some(Switch {
                        from: c.slot_id.to_owned(),
                        reason: e.reason(),
                        status: e.status(),
                        detail: e.detail().to_owned(),
                    });
                    continue;
                }
            };

            // Output has reached the caller from here on: no failover.
            let mut response = ChatResponse::default();
            for r in buffered_reasoning {
                on_event(&r);
                response.push(&r);
            }
            let mut next = Some(Ok(first));
            loop {
                match next {
                    Some(Ok(ev)) => {
                        on_event(&ev);
                        response.push(&ev);
                        if matches!(ev, StreamEvent::Done { .. }) {
                            break;
                        }
                    }
                    other => {
                        let error = match other {
                            Some(Err(e)) => resanitize(e, secret.as_ref()),
                            _ => ProviderError::transient("stream ended without Done", None),
                        };
                        return Err(self
                            .mid_stream(task_id, query.role, &c, error, probe)
                            .await?);
                    }
                }
                next = stream.next_event().await;
            }

            let done_now = (self.clock)();
            breaker::record_success(&self.ledger, c.slot_id, probe, done_now).await?;
            let usage = response.usage.unwrap_or_default();
            let cost_usd = c
                .spec
                .estimate_cost_usd(usage.input_tokens, usage.output_tokens);
            let pool_name = c.spec.effective_quota_pool(c.slot_id);
            if let Err(e) = self
                .ledger
                .record_slot_usage_with_cache_tokens(
                    c.slot_id,
                    pool_name,
                    usage.input_tokens,
                    usage.output_tokens,
                    usage.cache_read_tokens,
                    usage.cache_write_tokens,
                    cost_usd,
                    done_now,
                )
                .await
            {
                tracing::warn!(slot = c.slot_id, error = %e, "failed to record slot usage");
            }
            let payload = json!({
                "role": query.role,
                "slot_id": c.slot_id,
                "quota_pool": pool_name,
                "model": c.spec.model,
                "usage": usage,
                "cost_usd": cost_usd,
                "stop_reason": response.stop.as_ref().map(|s| &s.1),
            });
            self.ledger
                .append_event_with_tokens(
                    task_id,
                    EventType::ModelCall,
                    &payload.to_string(),
                    usage.input_tokens,
                    usage.output_tokens,
                )
                .await?;
            return Ok(RoutedResponse {
                slot_id: c.slot_id.to_owned(),
                model: c.spec.model.clone(),
                response,
            });
        }

        if let Some(sw) = pending.take() {
            self.log_switch(task_id, query.role, sw, None).await?;
        }
        // A missing CLI costs its slot no cooldown, but background work still
        // needs a time to try again: the CLI may be in the middle of an update.
        let missing = attempts.iter().any(|a| a.reason == "not_installed");
        let retry_at = attempts
            .iter()
            .filter_map(|a| a.retry_at)
            .min()
            .or_else(|| missing.then(|| (self.clock)() + MISSING_CLI_RETRY_SECS));
        let payload = json!({
            "role": query.role,
            "reason": "all_slots_unavailable",
            "retry_at": retry_at,
            "attempts": attempts.iter().map(|a| json!({
                "slot_id": a.slot_id,
                "reason": a.reason,
                "status": a.status,
                "retry_at": a.retry_at,
            })).collect::<Vec<_>>(),
        });
        self.ledger
            .append_event(task_id, EventType::Error, &payload.to_string())
            .await?;
        tracing::warn!(role = query.role, ?retry_at, "all slots unavailable");
        Err(RouterError::AllSlotsUnavailable { retry_at, attempts })
    }

    /// Secret lookups are blocking (OS keychain): run them off the executor.
    /// Any failure counts as a missing credential; the error is not logged
    /// beyond its key ref.
    async fn lookup_secret(&self, key: nexus_protocol::KeyRef) -> Option<Secret> {
        let store = Arc::clone(&self.secrets);
        let key_str = key.to_string();
        match tokio::task::spawn_blocking(move || store.get(&key)).await {
            Ok(Ok(s)) => Some(s),
            Ok(Err(_)) | Err(_) => {
                tracing::warn!(key_ref = %key_str, "credential unavailable");
                None
            }
        }
    }

    async fn log_switch(
        &self,
        task_id: &str,
        role: &str,
        sw: Switch,
        to: Option<&str>,
    ) -> Result<(), RouterError> {
        let payload = json!({
            "role": role,
            "from": sw.from,
            "to": to,
            "reason": sw.reason,
            "status": sw.status,
            "detail": sw.detail,
        });
        tracing::info!(role, from = %sw.from, to, reason = sw.reason, "slot switch");
        self.ledger
            .append_event(task_id, EventType::SlotSwitch, &payload.to_string())
            .await?;
        Ok(())
    }

    async fn mid_stream(
        &self,
        task_id: &str,
        role: &str,
        c: &Candidate<'_>,
        error: ProviderError,
        probe: bool,
    ) -> Result<RouterError, RouterError> {
        // Same breaker verdict as before the first event; only failover is off.
        breaker::record_failure(
            &self.ledger,
            c.slot_id,
            c.spec,
            &error,
            probe,
            (self.clock)(),
        )
        .await?;
        let payload = json!({
            "role": role,
            "slot_id": c.slot_id,
            "reason": "mid_stream",
            "class": error.reason(),
            "detail": error.detail(),
        });
        self.ledger
            .append_event(task_id, EventType::Error, &payload.to_string())
            .await?;
        tracing::warn!(
            slot = c.slot_id,
            class = error.reason(),
            detail = error.detail(),
            "slot failed mid-stream"
        );
        Ok(RouterError::Stream {
            slot_id: c.slot_id.to_owned(),
            error,
        })
    }
}

// The daemon spawns calls onto the runtime: keep them `Send`.
const _: () = {
    fn assert_send_sync<T: Send + Sync>() {}
    fn assert_send<T: Send>(_: &T) {}
    #[allow(dead_code)]
    fn check(r: &Router, q: &RouteQuery<'_>, req: &ChatRequest) {
        assert_send_sync::<Router>();
        assert_send(&r.call("", q, req, &mut |_| {}));
    }
};

/// Re-applies [`sanitize`] with the slot's secret, whatever the adapter did.
fn resanitize(e: ProviderError, secret: Option<&Secret>) -> ProviderError {
    let s = |d: String| sanitize(&d, secret);
    match e {
        ProviderError::RateLimited {
            retry_after,
            detail,
        } => ProviderError::RateLimited {
            retry_after,
            detail: s(detail),
        },
        ProviderError::Auth { status, detail } => ProviderError::Auth {
            status,
            detail: s(detail),
        },
        ProviderError::Transient { status, detail } => ProviderError::Transient {
            status,
            detail: s(detail),
        },
        ProviderError::Rejected { status, detail } => ProviderError::Rejected {
            status,
            detail: s(detail),
        },
        ProviderError::NotInstalled { detail } => ProviderError::NotInstalled { detail: s(detail) },
    }
}
