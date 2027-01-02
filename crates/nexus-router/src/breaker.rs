//! Circuit-breaker decisions over `slot_health` (the single source of truth).
//! The atomic SQL lives in `nexus-ledger`; time is injected as epoch seconds.

use chrono::{DateTime, Datelike, NaiveDate, NaiveTime, TimeZone};
use nexus_ledger::{CooldownPolicy, Ledger};
use nexus_protocol::{CircuitState, SlotSpec};

use crate::provider::ProviderError;

/// Backoff base when the slot has no `cooldown_default_sec`.
/// Seconds an `OPEN` (auth-failed) slot waits before one re-probe.
pub const OPEN_REPROBE_SECS: i64 = 3600;
pub const DEFAULT_COOLDOWN_SECS: u64 = 60;
/// Cap of exponential backoff.
pub const BACKOFF_CAP_SECS: u64 = 3600;
/// Cap of a provider-sent `Retry-After` or parsed quota reset window (7 days).
pub const RETRY_AFTER_CAP_SECS: u64 = 7 * 86_400;
/// How long a claimed half-open probe holds the slot before another caller may re-claim it.
// ponytail: the probe lease is time-based, not owner-based. A probe that
// outlives it (a stream longer than the lease) can overlap one more probe, and
// a stale probe's verdict is applied without an ownership check. Add an owner
// token column when the daemon runs concurrent long calls.
pub const PROBE_LEASE_SECS: i64 = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Acquire {
    /// Call it. `probe` is true when this caller holds the half-open probe.
    Use { probe: bool },
    /// Do not call it now. `until` is when it may become usable again.
    Skip {
        reason: &'static str,
        until: Option<i64>,
    },
}

/// Read-only half of [`acquire`]: `Some(decision)`, or `None` when a probe
/// is due and must be claimed with [`claim_probe`]. Lets the router check
/// adapter and credential before claiming, so a skip never strands a probe
/// and skipped slots cost no keychain read.
pub async fn peek(
    ledger: &Ledger,
    slot_id: &str,
    now: i64,
) -> nexus_ledger::Result<Option<Acquire>> {
    // A missing row means the slot was never synced; treat as CLOSED.
    let Some(h) = ledger.slot_health(slot_id).await? else {
        return Ok(Some(Acquire::Use { probe: false }));
    };
    Ok(match h.circuit_state {
        CircuitState::Closed => Some(Acquire::Use { probe: false }),
        // Auth/login failures used to park the slot OPEN forever, so one
        // misread quota banner removed a subscription until a manual reset.
        // After `OPEN_REPROBE_SECS` the slot gets a single half-open probe.
        CircuitState::Open => {
            let reprobe_at = h.updated_at + OPEN_REPROBE_SECS;
            if reprobe_at <= now {
                None
            } else {
                Some(Acquire::Skip {
                    reason: "circuit_open",
                    until: Some(reprobe_at),
                })
            }
        }
        CircuitState::Cooldown | CircuitState::HalfOpen => match h.cooldown_until {
            Some(until) if until > now => Some(Acquire::Skip {
                reason: if h.circuit_state == CircuitState::Cooldown {
                    "cooldown"
                } else {
                    "probe_in_flight"
                },
                until: Some(until),
            }),
            _ => None,
        },
    })
}

/// Claims the half-open probe with one conditional UPDATE; only one
/// concurrent caller (any process) gets `Use { probe: true }`.
pub async fn claim_probe(
    ledger: &Ledger,
    slot_id: &str,
    now: i64,
) -> nexus_ledger::Result<Acquire> {
    let lease = now + PROBE_LEASE_SECS;
    if ledger
        .try_claim_probe_with_open(slot_id, now, lease, now - OPEN_REPROBE_SECS)
        .await?
    {
        return Ok(Acquire::Use { probe: true });
    }
    // Lost the race: the circuit may have just closed, or another caller
    // holds the lease (its real end, not ours).
    Ok(peek(ledger, slot_id, now).await?.unwrap_or(Acquire::Skip {
        reason: "probe_in_flight",
        until: Some(lease),
    }))
}

/// [`peek`] then, when due, [`claim_probe`].
pub async fn acquire(ledger: &Ledger, slot_id: &str, now: i64) -> nexus_ledger::Result<Acquire> {
    match peek(ledger, slot_id, now).await? {
        Some(a) => Ok(a),
        None => claim_probe(ledger, slot_id, now).await,
    }
}

/// Persists a successful call: `CLOSED`, streak 0. `probe` = this call held
/// the half-open probe; only a probe closes `HALF_OPEN`, and a late success
/// never rewrites `OPEN` or `COOLDOWN` (see [`Ledger::record_success`]).
pub async fn record_success(
    ledger: &Ledger,
    slot_id: &str,
    probe: bool,
    now: i64,
) -> nexus_ledger::Result<()> {
    ledger.record_success(slot_id, probe, now).await.map(drop)
}

/// Manual reset (CLI): `CLOSED`, streak 0, from any state. Returns whether the slot exists.
pub async fn reset(ledger: &Ledger, slot_id: &str, now: i64) -> nexus_ledger::Result<bool> {
    ledger.reset_slot(slot_id, now).await
}

/// Parses provider quota reset hints from rate-limit error text so multi-hour
/// or multi-day limits (e.g. `"Resets in 116h52m46s"`, `"try again at Dec 26th, 2026 10:00 PM"`,
/// `"try again at 11:31 PM"`) park the slot until the real reset window instead
/// of retrying every 15 minutes. The CLIs print clock times in the computer's
/// own time zone, so they are read as local time.
pub fn parse_reset_delay_secs(detail: &str, now: i64) -> Option<u64> {
    parse_reset_delay_secs_in(detail, now, &chrono::Local)
}

fn parse_reset_delay_secs_in<Tz: TimeZone>(detail: &str, now: i64, tz: &Tz) -> Option<u64> {
    let lower = detail.to_ascii_lowercase();

    for marker in ["resets in ", "retry in ", "try again in "] {
        if let Some(idx) = lower.find(marker) {
            let rest = &lower[idx + marker.len()..];
            if let Some(secs) = parse_compact_duration(rest)
                && secs > 0
            {
                return Some(secs.min(RETRY_AFTER_CAP_SECS));
            }
        }
    }

    for marker in ["try again at ", "resets at ", "resets "] {
        if let Some(idx) = lower.find(marker)
            && let Some(target) = parse_reset_moment(&lower[idx + marker.len()..], now, tz)
        {
            let delay = target - now;
            if delay > 0 {
                return Some((delay as u64).min(RETRY_AFTER_CAP_SECS));
            }
        }
    }

    None
}

fn parse_compact_duration(s: &str) -> Option<u64> {
    let mut total: u64 = 0;
    let mut matched = false;
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let num_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == num_start {
            break;
        }
        let n: u64 = s[num_start..i].parse().ok()?;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let unit_start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
            i += 1;
        }
        let unit = &s[unit_start..i];
        let mult = match unit {
            "d" | "day" | "days" => 86_400,
            "h" | "hr" | "hrs" | "hour" | "hours" => 3_600,
            "m" | "min" | "mins" | "minute" | "minutes" => 60,
            "s" | "sec" | "secs" | "second" | "seconds" => 1,
            _ => break,
        };
        total = total.saturating_add(n.saturating_mul(mult));
        matched = true;
    }
    matched.then_some(total)
}

/// Reads `[month day[, year][ at]] h[:mm][am|pm]` as a moment in `tz`.
fn parse_reset_moment<Tz: TimeZone>(s: &str, now: i64, tz: &Tz) -> Option<i64> {
    let mut tokens = s
        .split(|c: char| c.is_ascii_whitespace() || matches!(c, ',' | '.' | '('))
        .filter(|t| !t.is_empty())
        .peekable();
    let today = DateTime::from_timestamp(now, 0)?
        .with_timezone(tz)
        .date_naive();
    let epoch = |date: NaiveDate, time: NaiveTime| {
        tz.from_local_datetime(&date.and_time(time))
            .earliest()
            .map(|t| t.timestamp())
    };

    let Some(month) = tokens.peek().and_then(|t| month_number(t)) else {
        let time = parse_clock(&mut tokens)?;
        let at = epoch(today, time)?;
        // The message can arrive just after the minute it names: the window
        // is opening now, not in 24 hours.
        let yesterday = today.pred_opt().and_then(|d| epoch(d, time));
        let just_passed = |t: i64| (0..JUST_PASSED_SECS).contains(&(now - t));
        return if just_passed(at) || yesterday.is_some_and(just_passed) {
            Some(now + JUST_PASSED_RETRY_SECS)
        } else if at > now {
            Some(at)
        } else {
            epoch(today.succ_opt()?, time)
        };
    };
    tokens.next();
    let day_token = tokens.next()?;
    let digits = day_token.bytes().take_while(u8::is_ascii_digit).count();
    let day: u32 = day_token[..digits].parse().ok()?;
    let year = tokens
        .peek()
        .and_then(|t| t.parse::<i32>().ok())
        .filter(|y| (2024..=2100).contains(y));
    if year.is_some() {
        tokens.next();
    }
    if tokens.peek() == Some(&"at") {
        tokens.next();
    }
    let time = parse_clock(&mut tokens)?;
    if let Some(year) = year {
        return epoch(NaiveDate::from_ymd_opt(year, month, day)?, time);
    }
    // No year: this one, or the next when the date is long gone (December to January).
    let this_year = epoch(NaiveDate::from_ymd_opt(today.year(), month, day)?, time)?;
    if now - this_year > 180 * 86_400 {
        epoch(NaiveDate::from_ymd_opt(today.year() + 1, month, day)?, time)
    } else {
        Some(this_year)
    }
}

/// A clock time this recent has just arrived, not one of tomorrow.
const JUST_PASSED_SECS: i64 = 600;
const JUST_PASSED_RETRY_SECS: i64 = 60;

/// `11:31 pm`, `2:20am`, `8pm` or `23:31`. A bare number is not a time.
fn parse_clock<'a>(tokens: &mut impl Iterator<Item = &'a str>) -> Option<NaiveTime> {
    let first = tokens.next()?;
    let split = first
        .find(|c: char| !c.is_ascii_digit() && c != ':')
        .unwrap_or(first.len());
    let (clock, glued) = first.split_at(split);
    let suffix = if glued.is_empty() {
        tokens.next().unwrap_or("")
    } else {
        glued
    };
    let (hour, minute) = match clock.split_once(':') {
        Some((h, m)) => (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?),
        None => (clock.parse::<u32>().ok()?, 0),
    };
    let hour = if suffix.starts_with("pm") && (1..=12).contains(&hour) {
        hour % 12 + 12
    } else if suffix.starts_with("am") && (1..=12).contains(&hour) {
        hour % 12
    } else if clock.contains(':') {
        hour
    } else {
        return None;
    };
    NaiveTime::from_hms_opt(hour, minute, 0)
}

fn month_number(token: &str) -> Option<u32> {
    Some(match token {
        "jan" | "january" => 1,
        "feb" | "february" => 2,
        "mar" | "march" => 3,
        "apr" | "april" => 4,
        "may" => 5,
        "jun" | "june" => 6,
        "jul" | "july" => 7,
        "aug" | "august" => 8,
        "sep" | "sept" | "september" => 9,
        "oct" | "october" => 10,
        "nov" | "november" => 11,
        "dec" | "december" => 12,
        _ => return None,
    })
}

/// Persists a failed call. Returns the new `cooldown_until` when the slot
/// went to `COOLDOWN`. `probe` = this call held the half-open probe.
/// `error.detail()` must already be sanitized.
pub async fn record_failure(
    ledger: &Ledger,
    slot_id: &str,
    spec: &SlotSpec,
    error: &ProviderError,
    probe: bool,
    now: i64,
) -> nexus_ledger::Result<Option<i64>> {
    let retry_after = match error {
        ProviderError::RateLimited {
            retry_after,
            detail,
        } => (*retry_after).or_else(|| parse_reset_delay_secs(detail, now)),
        ProviderError::Transient { .. } => None,
        ProviderError::Auth { .. } => {
            ledger.record_open(slot_id, now, &error.to_string()).await?;
            return Ok(None);
        }
        // The request is bad for this slot, the slot itself is fine; or its CLI
        // is missing and must work the moment it is installed. A probe proved
        // nothing: release its lease so the next caller may probe now.
        ProviderError::Rejected { .. } | ProviderError::NotInstalled { .. } => {
            if probe {
                ledger.release_probe(slot_id, now).await?;
            }
            return Ok(None);
        }
    };
    let policy = CooldownPolicy {
        retry_after,
        retry_after_cap: RETRY_AFTER_CAP_SECS,
        base: spec.cooldown_default_sec.unwrap_or(DEFAULT_COOLDOWN_SECS),
        backoff_cap: BACKOFF_CAP_SECS,
    };
    ledger
        .record_cooldown(slot_id, now, &policy, &error.to_string())
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_ledger::SlotRow;
    use nexus_protocol::ProviderKind;
    use tempfile::TempDir;

    const T0: i64 = 1_000_000;

    fn spec(cooldown: Option<u64>) -> SlotSpec {
        let mut s: SlotSpec = toml::from_str(
            "kind = \"local\"\nprovider = \"openai-compat\"\nmodel_family = \"local\"\nmodel = \"m\"",
        )
        .unwrap();
        s.cooldown_default_sec = cooldown;
        s
    }

    async fn ledger() -> (TempDir, Ledger) {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(dir.path().join("l.db")).await.unwrap();
        ledger
            .sync_slot(
                &SlotRow {
                    slot_id: "s",
                    provider_kind: ProviderKind::Local,
                    model_family: "local",
                    daily_cap_usd: None,
                },
                T0,
            )
            .await
            .unwrap();
        (dir, ledger)
    }

    fn transient() -> ProviderError {
        ProviderError::Transient {
            status: Some(503),
            detail: "down".into(),
        }
    }

    async fn state(l: &Ledger) -> (CircuitState, Option<i64>, i64) {
        let h = l.slot_health("s").await.unwrap().unwrap();
        (h.circuit_state, h.cooldown_until, h.failure_streak)
    }

    const USE: Acquire = Acquire::Use { probe: false };
    const PROBE: Acquire = Acquire::Use { probe: true };

    #[tokio::test]
    async fn full_cycle_with_growing_backoff() {
        let (_d, l) = ledger().await;
        let sp = spec(Some(10));
        assert_eq!(acquire(&l, "s", T0).await.unwrap(), USE);

        // CLOSED -> COOLDOWN (10 s)
        assert_eq!(
            record_failure(&l, "s", &sp, &transient(), false, T0)
                .await
                .unwrap(),
            Some(T0 + 10)
        );
        assert_eq!(state(&l).await, (CircuitState::Cooldown, Some(T0 + 10), 1));
        assert_eq!(
            acquire(&l, "s", T0 + 9).await.unwrap(),
            Acquire::Skip {
                reason: "cooldown",
                until: Some(T0 + 10)
            }
        );

        // Expired -> HALF_OPEN probe; probe fails -> COOLDOWN, doubled (20 s).
        assert_eq!(acquire(&l, "s", T0 + 10).await.unwrap(), PROBE);
        assert_eq!(
            state(&l).await,
            (CircuitState::HalfOpen, Some(T0 + 10 + PROBE_LEASE_SECS), 1)
        );
        let t1 = T0 + 11;
        assert_eq!(
            record_failure(&l, "s", &sp, &transient(), true, t1)
                .await
                .unwrap(),
            Some(t1 + 20)
        );
        assert_eq!(state(&l).await.2, 2);

        // Next probe succeeds -> CLOSED.
        assert_eq!(acquire(&l, "s", t1 + 20).await.unwrap(), PROBE);
        record_success(&l, "s", true, t1 + 21).await.unwrap();
        assert_eq!(state(&l).await, (CircuitState::Closed, None, 0));
        let h = l.slot_health("s").await.unwrap().unwrap();
        assert_eq!(h.last_error, None);
    }

    #[tokio::test]
    async fn backoff_default_base_and_cap() {
        let (_d, l) = ledger().await;
        let sp = spec(None);
        let mut last = None;
        for _ in 0..8 {
            last = record_failure(&l, "s", &sp, &transient(), false, T0)
                .await
                .unwrap();
        }
        // 60 << 7 = 7680 s, capped at 1 h.
        assert_eq!(last, Some(T0 + BACKOFF_CAP_SECS as i64));
        let first = {
            let (_d, l) = ledger().await;
            record_failure(&l, "s", &sp, &transient(), false, T0)
                .await
                .unwrap()
        };
        assert_eq!(first, Some(T0 + 60));
    }

    #[tokio::test]
    async fn retry_after_honored_and_capped() {
        let (_d, l) = ledger().await;
        let sp = spec(Some(10));
        let rl = |s| ProviderError::RateLimited {
            retry_after: s,
            detail: String::new(),
        };
        assert_eq!(
            record_failure(&l, "s", &sp, &rl(Some(42)), false, T0)
                .await
                .unwrap(),
            Some(T0 + 42)
        );
        assert_eq!(
            record_failure(&l, "s", &sp, &rl(Some(10_000_000)), false, T0)
                .await
                .unwrap(),
            Some(T0 + RETRY_AFTER_CAP_SECS as i64)
        );
        // Without Retry-After: backoff, streak is now 3 -> 10 << 2.
        assert_eq!(
            record_failure(&l, "s", &sp, &rl(None), false, T0)
                .await
                .unwrap(),
            Some(T0 + 40)
        );
    }

    #[tokio::test]
    async fn auth_opens_until_reset_and_rejected_changes_nothing() {
        let (_d, l) = ledger().await;
        let sp = spec(None);
        let rejected = ProviderError::Rejected {
            status: Some(400),
            detail: "bad".into(),
        };
        assert_eq!(
            record_failure(&l, "s", &sp, &rejected, false, T0)
                .await
                .unwrap(),
            None
        );
        assert_eq!(state(&l).await, (CircuitState::Closed, None, 0));

        for status in [401, 403] {
            let auth = ProviderError::Auth {
                status,
                detail: "no".into(),
            };
            record_failure(&l, "s", &sp, &auth, false, T0)
                .await
                .unwrap();
            assert_eq!(state(&l).await.0, CircuitState::Open);
            assert_eq!(
                acquire(&l, "s", T0 + 1).await.unwrap(),
                Acquire::Skip {
                    reason: "circuit_open",
                    until: Some(T0 + OPEN_REPROBE_SECS)
                }
            );
            assert!(reset(&l, "s", T0).await.unwrap());
            assert_eq!(state(&l).await, (CircuitState::Closed, None, 0));
        }
        assert!(!reset(&l, "ghost", T0).await.unwrap());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_acquires_yield_one_probe() {
        let (dir, l) = ledger().await;
        record_failure(&l, "s", &spec(Some(10)), &transient(), false, T0)
            .await
            .unwrap();
        // A second pool on the same file stands in for another process.
        let other = Ledger::open(dir.path().join("l.db")).await.unwrap();
        for round in 0..5 {
            let now = T0 + 10 + round * 2 * PROBE_LEASE_SECS;
            let (a, b) = tokio::join!(acquire(&l, "s", now), acquire(&other, "s", now));
            let probes = [a.unwrap(), b.unwrap()]
                .iter()
                .filter(|r| **r == PROBE)
                .count();
            assert_eq!(probes, 1, "round {round}");
        }
    }

    #[tokio::test]
    async fn expired_probe_lease_is_reclaimable() {
        let (_d, l) = ledger().await;
        record_failure(&l, "s", &spec(Some(10)), &transient(), false, T0)
            .await
            .unwrap();
        assert_eq!(acquire(&l, "s", T0 + 10).await.unwrap(), PROBE);
        // Prober crashed: lease still running -> skip; expired -> re-claim.
        let lease_end = T0 + 10 + PROBE_LEASE_SECS;
        assert_eq!(
            acquire(&l, "s", lease_end - 1).await.unwrap(),
            Acquire::Skip {
                reason: "probe_in_flight",
                until: Some(lease_end)
            }
        );
        assert_eq!(acquire(&l, "s", lease_end).await.unwrap(), PROBE);
    }

    #[tokio::test]
    async fn rejected_probe_releases_lease() {
        let (_d, l) = ledger().await;
        let sp = spec(Some(10));
        record_failure(&l, "s", &sp, &transient(), false, T0)
            .await
            .unwrap();
        assert_eq!(acquire(&l, "s", T0 + 10).await.unwrap(), PROBE);
        let rejected = ProviderError::Rejected {
            status: Some(400),
            detail: String::new(),
        };
        record_failure(&l, "s", &sp, &rejected, true, T0 + 11)
            .await
            .unwrap();
        assert_eq!(state(&l).await, (CircuitState::Cooldown, Some(T0 + 11), 1));
        assert_eq!(acquire(&l, "s", T0 + 11).await.unwrap(), PROBE);
    }

    #[tokio::test]
    async fn sign_in_check_reopens_only_an_open_slot() {
        let (_d, l) = ledger().await;
        let limited = ProviderError::RateLimited {
            retry_after: None,
            detail: "x".into(),
        };
        record_failure(&l, "s", &spec(Some(10)), &limited, false, T0)
            .await
            .unwrap();
        assert!(!l.reopen_slot("s", T0).await.unwrap());
        assert_eq!(state(&l).await.0, CircuitState::Cooldown);
        let auth = ProviderError::Auth {
            status: 401,
            detail: "x".into(),
        };
        record_failure(&l, "s", &spec(Some(10)), &auth, false, T0)
            .await
            .unwrap();
        assert!(l.reopen_slot("s", T0).await.unwrap());
        assert_eq!(state(&l).await, (CircuitState::Closed, None, 0));
    }

    #[tokio::test]
    async fn missing_cli_never_cools_down() {
        let (_d, l) = ledger().await;
        let not_found = std::io::ErrorKind::NotFound.into();
        let missing = ProviderError::from_spawn("claude", None, &not_found);
        assert_eq!(missing.reason(), "not_installed");
        let until = record_failure(&l, "s", &spec(Some(10)), &missing, false, T0)
            .await
            .unwrap();
        assert_eq!(until, None);
        assert_eq!(state(&l).await, (CircuitState::Closed, None, 0));
        let denied = std::io::ErrorKind::PermissionDenied.into();
        assert_eq!(
            ProviderError::from_spawn("claude", None, &denied).reason(),
            "transient"
        );
        let gone = Some(std::path::Path::new("/no/such/worktree"));
        assert_eq!(
            ProviderError::from_spawn("claude", gone, &not_found).reason(),
            "transient"
        );
    }

    #[tokio::test]
    async fn open_slot_gets_one_reprobe_after_window() {
        let (_d, l) = ledger().await;
        let sp = spec(Some(10));
        let auth = ProviderError::Auth {
            status: 401,
            detail: "no".into(),
        };
        record_failure(&l, "s", &sp, &auth, false, T0)
            .await
            .unwrap();
        let later = T0 + OPEN_REPROBE_SECS;
        assert_eq!(acquire(&l, "s", later).await.unwrap(), PROBE);
        // A second caller while the probe is in flight is skipped.
        assert!(matches!(
            acquire(&l, "s", later).await.unwrap(),
            Acquire::Skip {
                reason: "probe_in_flight",
                ..
            }
        ));
        record_success(&l, "s", true, later + 1).await.unwrap();
        assert_eq!(state(&l).await.0, CircuitState::Closed);
    }

    #[tokio::test]
    async fn open_ignores_late_results() {
        let (_d, l) = ledger().await;
        let sp = spec(Some(10));
        let auth = ProviderError::Auth {
            status: 401,
            detail: "no".into(),
        };
        record_failure(&l, "s", &sp, &auth, false, T0)
            .await
            .unwrap();
        let open = state(&l).await;
        assert_eq!(open, (CircuitState::Open, None, 1));
        for probe in [true, false] {
            record_success(&l, "s", probe, T0 + 1).await.unwrap();
            assert_eq!(state(&l).await, open, "probe={probe}");
        }
        let rl = ProviderError::RateLimited {
            retry_after: Some(5),
            detail: String::new(),
        };
        for e in [transient(), rl] {
            assert_eq!(
                record_failure(&l, "s", &sp, &e, true, T0 + 2)
                    .await
                    .unwrap(),
                None
            );
            assert_eq!(state(&l).await, open);
        }
        // Manual reset still closes it.
        assert!(reset(&l, "s", T0 + 3).await.unwrap());
        assert_eq!(state(&l).await, (CircuitState::Closed, None, 0));
    }

    #[tokio::test]
    async fn late_non_probe_success_keeps_cooldown() {
        let (_d, l) = ledger().await;
        record_failure(&l, "s", &spec(Some(10)), &transient(), false, T0)
            .await
            .unwrap();
        record_success(&l, "s", false, T0 + 1).await.unwrap();
        assert_eq!(state(&l).await, (CircuitState::Cooldown, Some(T0 + 10), 1));
    }

    #[tokio::test]
    async fn only_the_probe_closes_half_open() {
        let (_d, l) = ledger().await;
        record_failure(&l, "s", &spec(Some(10)), &transient(), false, T0)
            .await
            .unwrap();
        assert_eq!(acquire(&l, "s", T0 + 10).await.unwrap(), PROBE);
        let half_open = state(&l).await;
        record_success(&l, "s", false, T0 + 11).await.unwrap();
        assert_eq!(state(&l).await, half_open);
        record_success(&l, "s", true, T0 + 12).await.unwrap();
        assert_eq!(state(&l).await, (CircuitState::Closed, None, 0));
        // A probe verdict arriving after the circuit closed changes nothing.
        record_success(&l, "s", true, T0 + 13).await.unwrap();
        assert_eq!(state(&l).await, (CircuitState::Closed, None, 0));
    }

    #[tokio::test]
    async fn lost_probe_claim_rereads_state() {
        let (_d, l) = ledger().await;
        let sp = spec(Some(10));
        // Closed between peek and claim: use it as a normal call.
        record_failure(&l, "s", &sp, &transient(), false, T0)
            .await
            .unwrap();
        assert_eq!(peek(&l, "s", T0 + 10).await.unwrap(), None);
        assert!(reset(&l, "s", T0 + 10).await.unwrap());
        assert_eq!(claim_probe(&l, "s", T0 + 10).await.unwrap(), USE);

        // Another caller holds the lease: skip until ITS lease ends.
        record_failure(&l, "s", &sp, &transient(), false, T0)
            .await
            .unwrap();
        assert_eq!(claim_probe(&l, "s", T0 + 10).await.unwrap(), PROBE);
        assert_eq!(
            claim_probe(&l, "s", T0 + 11).await.unwrap(),
            Acquire::Skip {
                reason: "probe_in_flight",
                until: Some(T0 + 10 + PROBE_LEASE_SECS)
            }
        );
    }

    #[tokio::test]
    async fn state_survives_reopen() {
        let (dir, l) = ledger().await;
        record_failure(&l, "s", &spec(Some(10)), &transient(), false, T0)
            .await
            .unwrap();
        l.pool().close().await;
        drop(l);
        let l = Ledger::open(dir.path().join("l.db")).await.unwrap();
        assert_eq!(state(&l).await, (CircuitState::Cooldown, Some(T0 + 10), 1));
        // Re-syncing config keeps the circuit.
        l.sync_slot(
            &SlotRow {
                slot_id: "s",
                provider_kind: ProviderKind::Local,
                model_family: "local",
                daily_cap_usd: None,
            },
            T0 + 1,
        )
        .await
        .unwrap();
        assert_eq!(state(&l).await.0, CircuitState::Cooldown);
    }

    #[test]
    fn parses_real_provider_reset_windows() {
        let agy = "Third-party quota reached. Resets in 116h52m46s.";
        assert_eq!(
            parse_reset_delay_secs(agy, T0),
            Some(116 * 3600 + 52 * 60 + 46)
        );
        let dec24_noon = chrono::Local
            .with_ymd_and_hms(2026, 12, 24, 12, 0, 0)
            .unwrap()
            .timestamp();
        let codex = "You've hit your usage limit. try again at Dec 26th, 2026 10:00 PM.";
        assert_eq!(parse_reset_delay_secs(codex, dec24_noon), Some(58 * 3600));
        assert_eq!(
            parse_reset_delay_secs("Please retry in 5 minutes", T0),
            Some(300)
        );
        assert_eq!(parse_reset_delay_secs("no hint here", T0), None);
        // Non-ASCII UTF-8 bytes and zero-duration hint falling through to absolute timestamp
        assert_eq!(
            parse_reset_delay_secs("Atenção ⚠️ resets in 2h30m — obrigado", T0),
            Some(2 * 3600 + 30 * 60)
        );
        assert_eq!(
            parse_reset_delay_secs(
                "resets in 0s; try again at Dec. 26th, 2026 10:00 PM",
                dec24_noon
            ),
            Some(58 * 3600)
        );
    }

    /// Codex and Claude print the reset in the computer's own time zone.
    #[test]
    fn parses_clock_time_resets_in_local_time() {
        use chrono::Local;
        let at = |d, h, m| {
            Local
                .with_ymd_and_hms(2026, 12, d, h, m, 0)
                .unwrap()
                .timestamp()
        };
        let now = at(31, 19, 39);
        let codex = "You’ve hit your usage limit. Upgrade to Pro (https://chatgpt.com/explore/pro), visit https://chatgpt.com/settings/usage to purchase more credits or try again at 11:31 PM. | th_header_attached=true";
        assert_eq!(
            parse_reset_delay_secs(codex, now),
            Some((at(31, 23, 31) - now) as u64)
        );
        // Already past today: tomorrow.
        assert_eq!(
            parse_reset_delay_secs("try again at 2:05 AM.", at(30, 19, 0)),
            Some((at(31, 2, 5) - at(30, 19, 0)) as u64)
        );
        let claude =
            "You've hit your 5-hour limit · resets 2:20am (Europe/London) · out of usage credits";
        assert_eq!(
            parse_reset_delay_secs(claude, at(30, 23, 0)),
            Some((at(31, 2, 20) - at(30, 23, 0)) as u64)
        );
    }

    #[test]
    fn clock_time_resets_follow_the_given_zone_and_reject_non_times() {
        let zone = |h: i32| chrono::FixedOffset::east_opt(h * 3600).unwrap();
        // 2026-12-31 19:39:41 UTC, the moment of the real Codex message.
        let now = 1_798_745_981;
        let msg = "try again at 11:31 PM.";
        let utc = 3 * 3600 + 51 * 60 + 19;
        assert_eq!(parse_reset_delay_secs_in(msg, now, &zone(0)), Some(utc));
        // 16:39 three hours west: 11:31 PM there is three hours later.
        assert_eq!(
            parse_reset_delay_secs_in(msg, now, &zone(-3)),
            Some(utc + 3 * 3600)
        );
        // The named minute has just passed: try soon, not tomorrow.
        assert_eq!(
            parse_reset_delay_secs_in("try again at 7:39 PM", now, &zone(0)),
            Some(60)
        );
        // The same just after midnight (00:05 UTC on 2027-01-01).
        assert_eq!(
            parse_reset_delay_secs_in("try again at 11:58 PM", 1_798_761_900, &zone(0)),
            Some(60)
        );
        // Date without a year, across the new year.
        assert_eq!(
            parse_reset_delay_secs_in("resets Jan 1, 7:39pm (Europe/London)", now, &zone(0)),
            Some(86_400 - 41)
        );
        for junk in [
            "resets 5 attempts",
            "try again at 25:00",
            "resets soon",
            "try again at 13 pm",
        ] {
            assert_eq!(
                parse_reset_delay_secs_in(junk, now, &zone(0)),
                None,
                "{junk}"
            );
        }
    }
}
