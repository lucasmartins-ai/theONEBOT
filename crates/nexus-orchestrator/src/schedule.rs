//! Deterministic schedule parser supporting standard 5-field cron expressions
//! plus Hermes shorthand (`every 30m`, `every 2h`, `every day at 9am`).

use chrono::{DateTime, Datelike, Local, TimeZone, Timelike, Utc};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScheduleError {
    #[error("invalid schedule expression `{expr}`: {reason}")]
    Invalid { expr: String, reason: String },
    #[error("no upcoming fire time found within 1 year for `{0}`")]
    NoUpcoming(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Schedule {
    /// Fixed interval in seconds (`every 8m`, `every 360m`, `every 2h`).
    EverySeconds(i64),
    /// Standard 5-field cron: minute (0..59), hour (0..23), dom (1..31),
    /// month (1..12), dow (0..6, Sunday = 0).
    Cron {
        minute: Vec<u32>,
        hour: Vec<u32>,
        dom: Vec<u32>,
        dom_wild: bool,
        month: Vec<u32>,
        dow: Vec<u32>,
        dow_wild: bool,
    },
}

impl Schedule {
    pub fn parse(expr: &str) -> Result<Self, ScheduleError> {
        let trimmed = expr.trim();
        let lower = trimmed.to_ascii_lowercase();
        let err = |reason: &str| ScheduleError::Invalid {
            expr: trimmed.to_owned(),
            reason: reason.to_owned(),
        };

        if let Some(rest) = lower.strip_prefix("every ") {
            let rest = rest.trim();
            if let Some(at_time) = rest.strip_prefix("day at ") {
                let (h, m) = parse_clock_time(at_time.trim()).ok_or_else(|| {
                    err("expected `every day at <H>am|pm` or `every day at HH:MM`")
                })?;
                return Ok(Self::Cron {
                    minute: vec![m],
                    hour: vec![h],
                    dom: (1..=31).collect(),
                    dom_wild: true,
                    month: (1..=12).collect(),
                    dow: (0..=6).collect(),
                    dow_wild: true,
                });
            }
            if let Some(secs) = parse_interval_seconds(rest) {
                return Ok(Self::EverySeconds(secs));
            }
            return Err(err("unrecognized `every ...` interval"));
        }

        let fields: Vec<&str> = trimmed.split_whitespace().collect();
        if fields.len() != 5 {
            return Err(err("expected 5 cron fields (min hour dom month dow)"));
        }
        let minute = parse_field(fields[0], 0, 59, false).ok_or_else(|| err("bad minute field"))?;
        let hour = parse_field(fields[1], 0, 23, false).ok_or_else(|| err("bad hour field"))?;
        let dom_wild = fields[2] == "*" || fields[2] == "*/1";
        let dom = parse_field(fields[2], 1, 31, false).ok_or_else(|| err("bad dom field"))?;
        let month = parse_field(fields[3], 1, 12, false).ok_or_else(|| err("bad month field"))?;
        let dow_wild = fields[4] == "*" || fields[4] == "*/1";
        let dow = parse_field(fields[4], 0, 7, true).ok_or_else(|| err("bad dow field"))?;

        Ok(Self::Cron {
            minute,
            hour,
            dom,
            dom_wild,
            month,
            dow,
            dow_wild,
        })
    }

    /// Computes the next epoch second strictly greater than `after_epoch`.
    pub fn next_after(&self, after_epoch: i64, timezone: &str) -> Result<i64, ScheduleError> {
        match self {
            Self::EverySeconds(step) => {
                let step = (*step).max(1);
                after_epoch
                    .checked_add(step)
                    .ok_or_else(|| ScheduleError::NoUpcoming("timestamp overflow".into()))
            }
            Self::Cron {
                minute,
                hour,
                dom,
                dom_wild,
                month,
                dow,
                dow_wild,
            } => {
                let use_utc = timezone.eq_ignore_ascii_case("utc");
                // Round up to the next whole minute strictly after `after_epoch`.
                let mut candidate = after_epoch
                    .div_euclid(60)
                    .checked_add(1)
                    .and_then(|m| m.checked_mul(60))
                    .ok_or_else(|| ScheduleError::NoUpcoming("timestamp overflow".into()))?;
                // Stepping to the next whole hour (`:00`) when month/day/hour do
                // not match never skips midnight (`00:00`) across month boundaries
                // or DST transitions.
                for _ in 0..(366 * 24 * 60) {
                    let (mo, d, wd, h, mi) = if use_utc {
                        let dt =
                            DateTime::<Utc>::from_timestamp(candidate, 0).ok_or_else(|| {
                                ScheduleError::NoUpcoming("timestamp overflow".into())
                            })?;
                        (
                            dt.month(),
                            dt.day(),
                            dt.weekday().num_days_from_sunday(),
                            dt.hour(),
                            dt.minute(),
                        )
                    } else {
                        let dt = Local
                            .timestamp_opt(candidate, 0)
                            .earliest()
                            .ok_or_else(|| {
                                ScheduleError::NoUpcoming("timestamp overflow".into())
                            })?;
                        (
                            dt.month(),
                            dt.day(),
                            dt.weekday().num_days_from_sunday(),
                            dt.hour(),
                            dt.minute(),
                        )
                    };

                    let day_matches = match (*dom_wild, *dow_wild) {
                        (true, true) => true,
                        (false, true) => dom.contains(&d),
                        (true, false) => dow.contains(&wd),
                        (false, false) => dom.contains(&d) || dow.contains(&wd),
                    };
                    if !month.contains(&mo) || !day_matches || !hour.contains(&h) {
                        let step_mins = 60 - i64::from(mi);
                        candidate = candidate.checked_add(step_mins * 60).ok_or_else(|| {
                            ScheduleError::NoUpcoming("timestamp overflow".into())
                        })?;
                        continue;
                    }
                    if minute.contains(&mi) {
                        return Ok(candidate);
                    }
                    candidate = candidate
                        .checked_add(60)
                        .ok_or_else(|| ScheduleError::NoUpcoming("timestamp overflow".into()))?;
                }
                Err(ScheduleError::NoUpcoming("cron search exhausted".into()))
            }
        }
    }
}

/// Formats an epoch second as `YYYYMMDDHHMM` in UTC for idempotent run keys.
pub fn utc_minute_key(epoch: i64) -> String {
    DateTime::<Utc>::from_timestamp(epoch, 0)
        .map(|dt| dt.format("%Y%m%d%H%M").to_string())
        .unwrap_or_else(|| epoch.to_string())
}

fn parse_interval_seconds(s: &str) -> Option<i64> {
    let digits_len = s.bytes().take_while(u8::is_ascii_digit).count();
    if digits_len == 0 {
        return None;
    }
    let n: i64 = s[..digits_len].parse().ok()?;
    if n <= 0 {
        return None;
    }
    let unit = s[digits_len..].trim();
    let mult = match unit {
        "s" | "sec" | "secs" | "second" | "seconds" => 1,
        "m" | "min" | "mins" | "minute" | "minutes" => 60,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3600,
        "d" | "day" | "days" => 86_400,
        _ => return None,
    };
    Some(n.saturating_mul(mult))
}

fn parse_clock_time(s: &str) -> Option<(u32, u32)> {
    let (core, ampm) = if let Some(c) = s.strip_suffix("am") {
        (c.trim(), Some(false))
    } else if let Some(c) = s.strip_suffix("pm") {
        (c.trim(), Some(true))
    } else {
        (s, None)
    };
    let (mut h, m): (u32, u32) = match core.split_once(':') {
        Some((hs, ms)) => (hs.trim().parse().ok()?, ms.trim().parse().ok()?),
        None => (core.parse().ok()?, 0),
    };
    if m > 59 {
        return None;
    }
    match ampm {
        Some(false) => {
            if !(1..=12).contains(&h) {
                return None;
            }
            if h == 12 {
                h = 0;
            }
        }
        Some(true) => {
            if !(1..=12).contains(&h) {
                return None;
            }
            if h != 12 {
                h += 12;
            }
        }
        None => {
            if h > 23 {
                return None;
            }
        }
    }
    Some((h, m))
}

fn parse_field(field: &str, min: u32, max: u32, wrap_sunday: bool) -> Option<Vec<u32>> {
    let mut vals = Vec::new();
    for part in field.split(',') {
        let (range_part, step) = match part.split_once('/') {
            Some((r, st)) => {
                let s: u32 = st.parse().ok()?;
                if s == 0 {
                    return None;
                }
                (r, s)
            }
            None => (part, 1),
        };
        let (start, end) = if range_part == "*" {
            (min, max)
        } else if let Some((a, b)) = range_part.split_once('-') {
            (a.parse().ok()?, b.parse().ok()?)
        } else {
            let v: u32 = range_part.parse().ok()?;
            (v, v)
        };
        if start < min || end > max || start > end {
            return None;
        }
        let mut cur = start;
        while cur <= end {
            let norm = if wrap_sunday && cur == 7 { 0 } else { cur };
            if !vals.contains(&norm) {
                vals.push(norm);
            }
            cur = cur.saturating_add(step);
        }
    }
    vals.sort_unstable();
    (!vals.is_empty()).then_some(vals)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hermes_and_standard_cron_expressions() {
        let s1 = Schedule::parse("every 30m").unwrap();
        assert_eq!(s1.next_after(1000, "UTC").unwrap(), 2800);

        let s2 = Schedule::parse("every day at 9am").unwrap();
        let base = Utc
            .with_ymd_and_hms(2026, 11, 26, 8, 30, 0)
            .unwrap()
            .timestamp();
        let expected = Utc
            .with_ymd_and_hms(2026, 11, 26, 9, 0, 0)
            .unwrap()
            .timestamp();
        assert_eq!(s2.next_after(base, "UTC").unwrap(), expected);

        let s3 = Schedule::parse("*/30 8-18 * * *").unwrap();
        let base3 = Utc
            .with_ymd_and_hms(2026, 11, 26, 8, 5, 0)
            .unwrap()
            .timestamp();
        let exp3 = Utc
            .with_ymd_and_hms(2026, 11, 26, 8, 30, 0)
            .unwrap()
            .timestamp();
        assert_eq!(s3.next_after(base3, "UTC").unwrap(), exp3);

        let s4 = Schedule::parse("45 10,14 * * 1").unwrap();
        assert!(s4.next_after(base3, "UTC").unwrap() > base3);

        // Regression: Jan 31 10:00 -> Feb 1 00:00 must not be skipped.
        let jan31 = Utc
            .with_ymd_and_hms(2026, 1, 31, 10, 0, 0)
            .unwrap()
            .timestamp();
        let feb1 = Utc
            .with_ymd_and_hms(2026, 2, 1, 0, 0, 0)
            .unwrap()
            .timestamp();
        assert_eq!(
            Schedule::parse("0 0 1 2 *")
                .unwrap()
                .next_after(jan31, "UTC")
                .unwrap(),
            feb1
        );

        // Regression: `*/1` in dom is wildcard, so `0 9 */1 * 1` only fires on Monday.
        let thu = Utc
            .with_ymd_and_hms(2026, 11, 26, 8, 0, 0)
            .unwrap()
            .timestamp(); // Thursday
        let mon = Utc
            .with_ymd_and_hms(2026, 11, 30, 9, 0, 0)
            .unwrap()
            .timestamp(); // Monday
        assert_eq!(
            Schedule::parse("0 9 */1 * 1")
                .unwrap()
                .next_after(thu, "UTC")
                .unwrap(),
            mon
        );
    }
}
