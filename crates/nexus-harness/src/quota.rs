//! Deterministic error and subscription-quota classifier for CLI drivers.

use nexus_router::{ProviderError, sanitize};

/// Starts the detail of a failure where the CLI was killed, not where it gave up.
pub const KILLED_BY_SIGNAL: &str = "cli terminated by signal";

/// Classifies a CLI subscription failure (non-zero exit or JSON error payload)
/// into the router's [`ProviderError`] taxonomy so the circuit breaker handles
/// CLI quota windows and expired logins identically to HTTP APIs.
pub fn classify_cli_failure(
    exit_code: Option<i32>,
    stderr: &str,
    stdout_error: Option<&str>,
) -> ProviderError {
    let mut parts = Vec::new();
    if let Some(e) = stdout_error.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(e.to_owned());
    }
    let se = stderr.trim();
    if !se.is_empty() && !parts.iter().any(|p| p == se) {
        parts.push(se.to_owned());
    }
    let raw = if parts.is_empty() {
        match exit_code {
            Some(c) => format!("cli exited with status {c}"),
            None => KILLED_BY_SIGNAL.to_owned(),
        }
    } else if exit_code.is_none() && stdout_error.is_none() {
        // Warnings on stderr must not hide how it ended.
        format!("{KILLED_BY_SIGNAL} | {}", parts.join(" | "))
    } else {
        parts.join(" | ")
    };

    let lower = raw.to_ascii_lowercase();
    let detail = sanitize(&raw, None);

    // A usage-limit banner can also carry 401-ish text (Codex: "You've hit your
    // usage limit... try again at ..."). Treat explicit quota wording as a
    // rate limit first, so the slot cools down instead of parking OPEN.
    if is_explicit_quota_banner(&lower) {
        // A monthly allowance gives no reset time; the default backoff (cap 1 h)
        // would re-probe it every hour for days. Probe once a day instead.
        let retry_after = parse_duration_hint(&lower).or_else(|| {
            lower
                .contains("reached your monthly")
                .then_some(MONTHLY_QUOTA_RETRY_SECS)
        });
        return ProviderError::RateLimited {
            retry_after,
            detail,
        };
    }

    if is_auth_error(&lower) {
        return ProviderError::Auth {
            status: 401,
            detail,
        };
    }

    if is_rate_limit_error(&lower) {
        return ProviderError::RateLimited {
            retry_after: parse_duration_hint(&lower),
            detail,
        };
    }

    ProviderError::Transient {
        status: None,
        detail,
    }
}

/// Cooldown for an exhausted monthly allowance that names no reset time.
const MONTHLY_QUOTA_RETRY_SECS: u64 = 86_400;

fn is_explicit_quota_banner(lower: &str) -> bool {
    const MARKERS: &[&str] = &[
        "usage limit",
        "hit your limit",
        "reached your limit",
        "weekly limit",
        "5-hour limit",
        "quota exceeded",
        "exceeded your current quota",
        "individual quota reached",
        "resource_exhausted",
        "reached your monthly",
    ];
    MARKERS.iter().any(|m| lower.contains(m))
}

fn is_auth_error(lower: &str) -> bool {
    const AUTH_MARKERS: &[&str] = &[
        "not logged in",
        "please log in",
        "login required",
        "authentication required",
        "authentication failed",
        "error authenticating",
        "ineligibletiererror",
        "unsupported_client",
        "unauthorized",
        "invalid api key",
        "api key not valid",
        "expired token",
        "re-authenticate",
        "run `claude login`",
        "run `codex login`",
        "http 401",
        "status 401",
        "401 unauthorized",
        "403 forbidden",
    ];
    AUTH_MARKERS.iter().any(|m| lower.contains(m))
}

/// Returns true when a raw CLI text chunk looks like a subscription quota/limit
/// error banner (e.g. Claude CLI printing `"You've hit your weekly limit..."`
/// as an assistant message before exiting non-zero).
pub fn is_rate_limit_message(text: &str) -> bool {
    is_rate_limit_error(&text.to_ascii_lowercase())
}

fn is_rate_limit_error(lower: &str) -> bool {
    const QUOTA_MARKERS: &[&str] = &[
        "rate limit",
        "rate_limit",
        "ratelimit",
        "too many requests",
        "usage limit",
        "quota exceeded",
        "exceeded your current quota",
        "hit your limit",
        "reached your limit",
        "limit reached",
        "5-hour limit",
        "weekly limit",
        "resource_exhausted",
        "resource exhausted",
        "overloaded",
        "high demand",
        "capacity",
        "http 429",
        "status 429",
        "error 429",
        "429 ",
        " 429",
        "529",
    ];
    QUOTA_MARKERS.iter().any(|m| lower.contains(m))
}

/// Extracts a retry duration in seconds from common CLI error phrases:
/// `"try again in 15 minutes"`, `"resets in 2h 30m"`, `"retry after 90s"`,
/// `"retry-after: 120"`. Returns `None` when no clear hint is present.
pub fn parse_duration_hint(lower: &str) -> Option<u64> {
    // 1. Explicit `retry-after: <N>` or `retry after <N>[s|m|h]`.
    for marker in ["retry-after:", "retry-after ", "retry after "] {
        if let Some(idx) = lower.find(marker) {
            let rest = lower[idx + marker.len()..].trim_start();
            if let Some(secs) = parse_leading_duration(rest, true) {
                return Some(secs);
            }
        }
    }

    // 2. Relative phrasing: `"in <duration>"`, `"reset after <duration>"`.
    for marker in [
        "try again in ",
        "resets in ",
        "reset in ",
        "resets after ",
        "reset after ",
        "wait ",
        "available in ",
        " after ",
        " in ",
    ] {
        let mut search = lower;
        while let Some(idx) = search.find(marker) {
            let rest = search[idx + marker.len()..].trim_start();
            if let Some(secs) = parse_leading_duration(rest, false) {
                return Some(secs);
            }
            search = &search[idx + marker.len()..];
        }
    }

    None
}

/// Parses one or two adjacent `<number><unit>` components (`2h 30m`, `15 minutes`,
/// `90s`). When `bare_is_seconds` is true, a bare integer counts as seconds.
fn parse_leading_duration(s: &str, bare_is_seconds: bool) -> Option<u64> {
    let mut total: u64 = 0;
    let mut matched = false;
    let mut rest = s;

    for _ in 0..3 {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        let digits_len = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits_len == 0 {
            break;
        }
        let n: u64 = rest[..digits_len].parse().ok()?;
        let after_num = &rest[digits_len..];
        let trimmed = after_num.trim_start();
        let unit_len = trimmed.bytes().take_while(u8::is_ascii_alphabetic).count();
        let unit = &trimmed[..unit_len];

        let mult = match unit {
            "s" | "sec" | "secs" | "second" | "seconds" => 1,
            "m" | "min" | "mins" | "minute" | "minutes" => 60,
            "h" | "hr" | "hrs" | "hour" | "hours" => 3600,
            "d" | "day" | "days" => 86_400,
            "" if bare_is_seconds && !matched => 1,
            _ => break,
        };
        total = total.saturating_add(n.saturating_mul(mult));
        matched = true;
        rest = &trimmed[unit_len..];
    }

    matched.then_some(total).filter(|&v| v > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_quota_with_duration_hints() {
        let e = classify_cli_failure(
            Some(1),
            "Error: You have hit your usage limit. Try again in 15 minutes.",
            None,
        );
        assert_eq!(
            e,
            ProviderError::RateLimited {
                retry_after: Some(900),
                detail: "Error: You have hit your usage limit. Try again in 15 minutes.".into(),
            }
        );

        let e = classify_cli_failure(
            Some(1),
            "",
            Some("RESOURCE_EXHAUSTED: quota exceeded, resets in 2h 30m"),
        );
        assert_eq!(
            e,
            ProviderError::RateLimited {
                retry_after: Some(9000),
                detail: "RESOURCE_EXHAUSTED: quota exceeded, resets in 2h 30m".into(),
            }
        );

        let e = classify_cli_failure(Some(1), "HTTP 429 retry-after: 45", None);
        assert_eq!(
            e,
            ProviderError::RateLimited {
                retry_after: Some(45),
                detail: "HTTP 429 retry-after: 45".into(),
            }
        );
    }

    #[test]
    fn classifies_auth_and_transient() {
        let auth = classify_cli_failure(Some(1), "Not logged in. Please log in first.", None);
        assert_eq!(auth.reason(), "auth");
        assert_eq!(auth.status(), Some(401));

        let codex_quota = classify_cli_failure(
            Some(1),
            "unexpected status 401 Unauthorized: You've hit your usage limit. Try again at Dec 10th 9:42 AM.",
            None,
        );
        assert_eq!(codex_quota.reason(), "rate_limited");

        let transient = classify_cli_failure(Some(2), "unexpected EOF from upstream", None);
        assert_eq!(transient.reason(), "transient");
        assert_eq!(transient.status(), None);
    }

    #[test]
    fn classifies_monthly_allowance_banner_as_rate_limited() {
        // What Gemini CLI prints on a paid Google subscription:
        // no "quota"/"limit" wording, so it used to fall through to transient and
        // the slot stayed CLOSED, burning a call per attempt until month reset.
        let msg = "You've reached your monthly Google AI plan allowance in third-party apps. \
                   Use a Gemini API key (https://aistudio.google.com/apikey) or wait for it to reset.";
        let e = classify_cli_failure(Some(1), msg, None);
        assert_eq!(e.reason(), "rate_limited");
        assert!(matches!(
            e,
            ProviderError::RateLimited {
                retry_after: Some(MONTHLY_QUOTA_RETRY_SECS),
                ..
            }
        ));
        // A normal assistant reply mentioning allowances must not abort the stream.
        assert!(!is_rate_limit_message(
            "Your allowance in third-party apps is unchanged."
        ));
        assert!(!is_rate_limit_message(
            "You haven't reached your monthly allowance yet."
        ));
    }

    #[test]
    fn ignores_non_duration_in_phrases() {
        assert_eq!(parse_duration_hint("failed in 3 attempts"), None);
        assert_eq!(parse_duration_hint("retry after 30s"), Some(30));
        assert_eq!(parse_duration_hint("wait 1 hour"), Some(3600));
        assert_eq!(
            parse_duration_hint("your quota will reset after 2h30m"),
            Some(9000)
        );
    }
}
