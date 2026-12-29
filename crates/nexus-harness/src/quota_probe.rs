//! Real subscription-quota readings per harness. Never guesses: a window is
//! only reported when the harness itself emitted the percentage.
//!
//! - Codex: `rate_limits` inside `token_count` events of the rollout files the
//!   CLI writes under `~/.codex/sessions/YYYY/MM/DD/*.jsonl` (read-only).
//! - Claude Code: `rate_limit_event` lines of the `stream-json` output, captured
//!   by the CLI driver and kept in a process-wide store.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One measured usage window of a subscription.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotaWindow {
    /// Short label: `5h`, `semana`, `semana Opus`, `300min`, ...
    pub window: String,
    pub used_percent: f64,
    /// Unix seconds when the window resets, when the harness reported it.
    pub resets_at: Option<i64>,
    /// Where the number was read from (`codex-rollout`, `claude-stream`).
    pub source: String,
    /// Unix seconds when the harness emitted the reading.
    pub observed_at: i64,
}

fn window_label_from_minutes(minutes: u64) -> String {
    match minutes {
        300 => "5h".to_owned(),
        10080 => "semana".to_owned(),
        m if m % 1440 == 0 => format!("{}d", m / 1440),
        m if m % 60 == 0 => format!("{}h", m / 60),
        m => format!("{m}min"),
    }
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

/// Parses one Codex rollout line. Returns the windows of a `token_count` event
/// that carries `rate_limits` (top-level of the payload or inside `payload.info`).
pub fn parse_codex_line(line: &str, fallback_observed_at: i64) -> Option<Vec<QuotaWindow>> {
    if !line.contains("rate_limits") {
        return None;
    }
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    let payload = v.get("payload")?;
    if payload.get("type").and_then(Value::as_str) != Some("token_count") {
        return None;
    }
    let rl = payload
        .get("rate_limits")
        .filter(|r| r.is_object())
        .or_else(|| {
            payload
                .get("info")
                .and_then(|i| i.get("rate_limits"))
                .filter(|r| r.is_object())
        })?;
    // Extra per-model limits carry another `limit_id`; only the general Codex
    // subscription (`codex`, or no id) is reported.
    if let Some(id) = rl.get("limit_id").and_then(Value::as_str)
        && id != "codex"
    {
        return None;
    }
    let observed_at = v
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(parse_rfc3339_utc)
        .unwrap_or(fallback_observed_at);
    let mut out = Vec::new();
    for key in ["primary", "secondary"] {
        let Some(w) = rl.get(key).filter(|w| w.is_object()) else {
            continue;
        };
        let Some(used) = w.get("used_percent").and_then(num) else {
            continue;
        };
        let label = w
            .get("window_minutes")
            .and_then(Value::as_u64)
            .map_or_else(|| key.to_owned(), window_label_from_minutes);
        out.push(QuotaWindow {
            window: label,
            used_percent: used,
            resets_at: w.get("resets_at").and_then(Value::as_i64),
            source: "codex-rollout".to_owned(),
            observed_at,
        });
    }
    (!out.is_empty()).then_some(out)
}

/// `2026-12-11T13:11:02.123Z` -> unix seconds (UTC only; anything else -> None).
fn parse_rfc3339_utc(s: &str) -> Option<i64> {
    let s = s.strip_suffix('Z')?;
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-');
    let (y, m, day): (i64, i64, i64) = (
        d.next()?.parse().ok()?,
        d.next()?.parse().ok()?,
        d.next()?.parse().ok()?,
    );
    let time = time.split('.').next()?;
    let mut t = time.split(':');
    let (hh, mm, ss): (i64, i64, i64) = (
        t.next()?.parse().ok()?,
        t.next()?.parse().ok()?,
        t.next()?.parse().ok()?,
    );
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return None;
    }
    // days from civil (Howard Hinnant)
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss)
}

const TAIL_BYTES: u64 = 1 << 20;
const MAX_FILES: usize = 6;

fn sorted_children(dir: &Path, want_dirs: bool) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    // DirEntry::file_type does not follow symlinks: a link (even one named
    // `rollout-*.jsonl`) is never opened, so nothing outside sessions is read.
    let mut v: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .filter(|e| {
            let Ok(ft) = e.file_type() else { return false };
            if want_dirs {
                ft.is_dir()
            } else {
                let name = e.file_name();
                let name = name.to_string_lossy();
                ft.is_file() && name.starts_with("rollout-") && name.ends_with(".jsonl")
            }
        })
        .map(|e| e.path())
        .collect();
    v.sort();
    v.reverse();
    v
}

fn latest_in_file(path: &Path) -> Option<Vec<QuotaWindow>> {
    let mut f = fs::File::open(path).ok()?;
    let meta = f.metadata().ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    let len = meta.len();
    let start = len.saturating_sub(TAIL_BYTES);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.take(TAIL_BYTES).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    text.lines().rev().find_map(|l| parse_codex_line(l, mtime))
}

/// Latest Codex reading under `root` (`~/.codex/sessions`): newest rollout
/// files first, last matching `token_count` line wins.
pub fn latest_codex_quota(root: &Path) -> Option<Vec<QuotaWindow>> {
    // Newest MAX_FILES rollouts by path, then the reading with the newest event
    // time wins (an older session can receive a later token_count).
    let mut best: Option<Vec<QuotaWindow>> = None;
    let mut seen = 0;
    'scan: for y in sorted_children(root, true) {
        for m in sorted_children(&y, true) {
            for d in sorted_children(&m, true) {
                for f in sorted_children(&d, false) {
                    if let Some(w) = latest_in_file(&f) {
                        let at = w.first().map_or(i64::MIN, |x| x.observed_at);
                        let cur = best
                            .as_ref()
                            .and_then(|b| b.first())
                            .map_or(i64::MIN, |x| x.observed_at);
                        if at > cur {
                            best = Some(w);
                        }
                    }
                    seen += 1;
                    if seen >= MAX_FILES {
                        break 'scan;
                    }
                }
            }
        }
    }
    best
}

/// Default Codex sessions dir (`$HOME/.codex/sessions`).
pub fn default_codex_sessions_dir() -> Option<PathBuf> {
    if let Some(h) = std::env::var_os("CODEX_HOME").filter(|h| !h.is_empty()) {
        return Some(PathBuf::from(h).join("sessions"));
    }
    nexus_protocol::os::home_var_os().map(|h| PathBuf::from(h).join(".codex").join("sessions"))
}

// ---------------------------------------------------------------- Claude Code

fn claude_label(kind: &str) -> String {
    match kind {
        "five_hour" => "5h".to_owned(),
        "seven_day" => "semana".to_owned(),
        "seven_day_opus" => "semana Opus".to_owned(),
        "seven_day_sonnet" => "semana Sonnet".to_owned(),
        "overage" => "excedente".to_owned(),
        other => other.replace('_', " "),
    }
}

fn claude_window(
    kind: &str,
    util: Option<f64>,
    resets_at: Option<i64>,
    now: i64,
) -> Option<QuotaWindow> {
    // `utilization` is a 0..=1 fraction; without it there is nothing honest to report.
    let util = util.filter(|u| (0.0..=10.0).contains(u))?;
    Some(QuotaWindow {
        window: claude_label(kind),
        used_percent: util * 100.0,
        resets_at,
        source: "claude-stream".to_owned(),
        observed_at: now,
    })
}

/// Parses a Claude Code `rate_limit_event` stream-json line into every window
/// it reports. Recent CLIs send all windows under `unifiedWindows`
/// (`five_hour`, `seven_day`, ...); the top-level `rateLimitType` +
/// `utilization` pair (older CLIs, or the binding window) is the fallback.
pub fn parse_claude_rate_limit_windows(v: &Value, now: i64) -> Vec<QuotaWindow> {
    if v.get("type").and_then(Value::as_str) != Some("rate_limit_event") {
        return Vec::new();
    }
    let Some(info) = v.get("rate_limit_info") else {
        return Vec::new();
    };
    let field =
        |o: &Value, camel: &str, snake: &str| o.get(camel).or_else(|| o.get(snake)).cloned();
    let mut out: BTreeMap<String, QuotaWindow> = BTreeMap::new();
    if let Some(Value::Object(map)) = field(info, "unifiedWindows", "unified_windows") {
        for (kind, w) in &map {
            let util = w.get("utilization").and_then(num);
            let resets = field(w, "resetsAt", "resets_at").and_then(|r| r.as_i64());
            if let Some(q) = claude_window(kind, util, resets, now) {
                out.insert(q.window.clone(), q);
            }
        }
    }
    if let Some(kind) =
        field(info, "rateLimitType", "rate_limit_type").and_then(|k| k.as_str().map(str::to_owned))
    {
        let util = info.get("utilization").and_then(num);
        let resets = field(info, "resetsAt", "resets_at").and_then(|r| r.as_i64());
        if let Some(q) = claude_window(&kind, util, resets, now) {
            out.entry(q.window.clone()).or_insert(q);
        }
    }
    out.into_values().collect()
}

/// The profile's `.claude.json` (`<dir>/.claude.json`, or `~/.claude.json` for the default
/// one). It holds settings, not tokens.
fn claude_json(profile_dir: Option<&Path>) -> Option<Value> {
    let path = match profile_dir {
        Some(d) => d.join(".claude.json"),
        None => PathBuf::from(nexus_protocol::os::home_var_os()?).join(".claude.json"),
    };
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

/// Whether the user accepted `folder`, or one above it, in Claude Code's own trust
/// question. Without a terminal the CLI skips that question and loads the project's
/// settings, and settings can name commands to run. A yes for the home folder, or for one
/// above it, is not a yes for everything the user ever downloads into it.
pub fn claude_trusts_folder(profile_dir: Option<&Path>, folder: &Path) -> bool {
    let home = nexus_protocol::os::home_var_os().map(PathBuf::from);
    let home = home.and_then(|h| nexus_protocol::os::canonicalize(&h).ok());
    trusted_below(home.as_deref(), profile_dir, folder)
}

fn trusted_below(home: Option<&Path>, profile_dir: Option<&Path>, folder: &Path) -> bool {
    let Some(cfg) = claude_json(profile_dir) else {
        return false;
    };
    folder
        .ancestors()
        .take_while(|d| home.is_some_and(|h| !h.starts_with(d)))
        .any(|d| {
            cfg["projects"][d.to_string_lossy().as_ref()]["hasTrustDialogAccepted"]
                == Value::Bool(true)
        })
}

/// Which Claude account a profile belongs to: the e-mail in its `.claude.json`
/// (`<dir>/.claude.json`, or `~/.claude.json` for the default profile), falling
/// back to the profile directory name. Never reads tokens.
pub fn claude_account_key(profile_dir: Option<&Path>) -> String {
    let home = nexus_protocol::os::home_var_os().map(PathBuf::from);
    let email = claude_json(profile_dir)
        .and_then(|v| {
            v.get("oauthAccount")?
                .get("emailAddress")?
                .as_str()
                .map(str::to_owned)
        })
        .filter(|e| !e.trim().is_empty() && e.len() <= 200);
    if let Some(e) = email {
        return e;
    }
    // No e-mail: the full path keeps two same-named profiles apart.
    match profile_dir {
        Some(d) => d.to_string_lossy().into_owned(),
        None => home
            .map(|h| h.join(".claude").to_string_lossy().into_owned())
            .unwrap_or_else(|| "claude".to_owned()),
    }
}

#[derive(Default)]
struct ClaudeStore {
    path: Option<PathBuf>,
    /// account -> window label -> newest reading
    data: BTreeMap<String, BTreeMap<String, QuotaWindow>>,
}

static CLAUDE_STORE: OnceLock<Mutex<ClaudeStore>> = OnceLock::new();

fn claude_store() -> &'static Mutex<ClaudeStore> {
    CLAUDE_STORE.get_or_init(|| Mutex::new(ClaudeStore::default()))
}

/// Loads persisted readings from `path` and keeps saving there, so the panel
/// still has numbers right after a daemon restart.
pub fn init_claude_store(path: PathBuf) {
    let loaded: BTreeMap<String, BTreeMap<String, QuotaWindow>> = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    if let Ok(mut g) = claude_store().lock() {
        for (acct, wins) in loaded {
            let slot = g.data.entry(acct).or_default();
            for (k, w) in wins {
                match slot.get(&k) {
                    Some(cur) if cur.observed_at >= w.observed_at => {}
                    _ => {
                        slot.insert(k, w);
                    }
                }
            }
        }
        g.path = Some(path);
    }
}

/// Writes the store privately (0600, no symlinks followed), atomically via rename.
fn persist(path: &Path, data: &BTreeMap<String, BTreeMap<String, QuotaWindow>>) {
    use std::io::Write;
    let Ok(body) = serde_json::to_vec_pretty(data) else {
        return;
    };
    let Some(dir) = path.parent() else { return };
    if fs::create_dir_all(dir).is_err() {
        return;
    }
    let not_symlink = |p: &Path| {
        fs::symlink_metadata(p)
            .map(|m| !m.file_type().is_symlink())
            .unwrap_or(true)
    };
    if !not_symlink(dir) || !not_symlink(path) {
        return;
    }
    let tmp = dir.join(format!(".claude-quota-{}.tmp", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc_o_nofollow());
    }
    let Ok(mut f) = opts.open(&tmp) else { return };
    if f.write_all(&body).and_then(|_| f.sync_all()).is_ok() {
        let _ = fs::rename(&tmp, path);
    } else {
        let _ = fs::remove_file(&tmp);
    }
}

#[cfg(unix)]
const fn libc_o_nofollow() -> i32 {
    // O_NOFOLLOW: 0x100 on macOS/BSD, 0x20000 on Linux.
    if cfg!(target_os = "linux") {
        0x20000
    } else {
        0x100
    }
}

/// Remembers the newest reading per window label for `account`.
pub fn record_claude_windows(account: &str, windows: Vec<QuotaWindow>) {
    if windows.is_empty() {
        return;
    }
    let mut snapshot = None;
    if let Ok(mut g) = claude_store().lock() {
        let slot = g.data.entry(account.to_owned()).or_default();
        for w in windows {
            match slot.get(&w.window) {
                Some(cur) if cur.observed_at > w.observed_at => {}
                _ => {
                    slot.insert(w.window.clone(), w);
                }
            }
        }
        snapshot = g.path.clone().map(|p| (p, g.data.clone()));
    }
    // Disk IO happens outside the lock so readers and streams never wait on it.
    if let Some((path, data)) = snapshot {
        persist(&path, &data);
    }
}

/// Last readings per Claude account (empty until a Claude turn or probe ran).
pub fn claude_accounts() -> Vec<(String, Vec<QuotaWindow>)> {
    claude_store()
        .lock()
        .map(|g| {
            g.data
                .iter()
                .map(|(a, w)| (a.clone(), w.values().cloned().collect()))
                .collect()
        })
        .unwrap_or_default()
}

/// Newest `observed_at` stored for `account`, if any.
pub fn claude_last_observed(account: &str) -> Option<i64> {
    claude_store()
        .lock()
        .ok()?
        .data
        .get(account)?
        .values()
        .map(|w| w.observed_at)
        .max()
}

/// Measures one Claude profile now: starts a tiny no-tools Haiku turn, reads the
/// `rate_limit_event` the CLI prints before any answer, then kills the process.
/// Costs one very small request on that subscription. Returns the windows read.
pub async fn probe_claude_profile(
    binary: &str,
    profile_dir: Option<&Path>,
    cwd: &Path,
) -> Vec<QuotaWindow> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let mut cmd = tokio::process::Command::from(nexus_protocol::os::command(binary));
    cmd.args([
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--model",
        "haiku",
        "--no-session-persistence",
        "--tools",
        "",
    ])
    .current_dir(cwd)
    .stdin(std::process::Stdio::piped())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::null())
    .kill_on_drop(true);
    // Only the profile's own subscription login may answer: no API keys, no
    // inherited OAuth token of another account, no Bedrock/Vertex/proxy billing.
    for key in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_BASE_URL",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "CLAUDE_CODE_USE_BEDROCK",
        "CLAUDE_CODE_USE_VERTEX",
        "CLAUDE_CODE_USE_FOUNDRY",
        "ANTHROPIC_BEDROCK_BASE_URL",
        "ANTHROPIC_VERTEX_BASE_URL",
    ] {
        cmd.env_remove(key);
    }
    // Own process group, so hooks the CLI starts die with it.
    #[cfg(unix)]
    cmd.process_group(0);
    match profile_dir {
        Some(d) => {
            cmd.env("CLAUDE_CONFIG_DIR", d);
        }
        None => {
            cmd.env_remove("CLAUDE_CONFIG_DIR");
        }
    }
    let Ok(mut child) = cmd.spawn() else {
        return Vec::new();
    };
    let mut tree = nexus_protocol::os::ProcessTree::adopt(child.id());
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(b"reply only: ok").await;
        drop(stdin);
    }
    let Some(stdout) = child.stdout.take() else {
        let _ = child.start_kill();
        return Vec::new();
    };
    let mut lines = BufReader::new(stdout).lines();
    let found = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        while let Ok(Some(line)) = lines.next_line().await {
            if !line.contains("rate_limit_event") {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                let w = parse_claude_rate_limit_windows(&v, now);
                if !w.is_empty() {
                    return w;
                }
            }
        }
        Vec::new()
    })
    .await
    .unwrap_or_default();
    #[cfg(unix)]
    nexus_protocol::os::kill_group(child.id());
    tree.kill();
    let _ = child.start_kill();
    let _ = child.wait().await;
    found
}

// ── Antigravity (`agy usage --json`) ───────────────────────────────────────

/// `Gemini Models` -> `Gemini`; `Claude and GPT models` -> `Claude & GPT`.
fn agy_group_label(name: &str) -> String {
    let base = name
        .trim()
        .trim_end_matches(" models")
        .trim_end_matches(" Models")
        .trim();
    base.replace(" and ", " e ")
}

/// Parses `agy usage --json` into one entry per model group (models of a group
/// share a weekly and a 5-hour limit). Disabled buckets (the 5-hour limit while
/// the weekly one is exhausted) carry no reading and are left out.
pub fn parse_agy_usage(v: &Value, now: i64) -> Vec<(String, Vec<QuotaWindow>)> {
    let Some(groups) = v.pointer("/command/data/groups").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for g in groups {
        let Some(name) = g.get("name").and_then(Value::as_str) else {
            continue;
        };
        let mut windows = Vec::new();
        for b in g
            .get("buckets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if b.get("disabled").and_then(Value::as_bool).unwrap_or(false) {
                continue;
            }
            let Some(remaining) = b
                .get("remaining_fraction")
                .and_then(num)
                .filter(|r| (0.0..=1.0).contains(r))
            else {
                continue;
            };
            let window = match b.get("window").and_then(Value::as_str) {
                Some("weekly") => "semana".to_owned(),
                Some(w) if !w.is_empty() => w.to_owned(),
                _ => continue,
            };
            windows.push(QuotaWindow {
                window,
                // Rounded to 0.01 so 0.8 remaining reads 20%, not 19.999..%.
                used_percent: ((1.0 - remaining) * 10_000.0).round() / 100.0,
                resets_at: b
                    .get("reset_time")
                    .and_then(Value::as_str)
                    .and_then(parse_rfc3339_utc),
                source: "agy-usage".to_owned(),
                observed_at: now,
            });
        }
        if !windows.is_empty() {
            out.push((agy_group_label(name), windows));
        }
    }
    out
}

static AGY_STORE: Mutex<Vec<(String, Vec<QuotaWindow>)>> = Mutex::new(Vec::new());

/// Last `agy usage` reading per model group (empty until a probe succeeded).
pub fn agy_groups() -> Vec<(String, Vec<QuotaWindow>)> {
    AGY_STORE.lock().map(|g| g.clone()).unwrap_or_default()
}

/// Newest `observed_at` of the stored `agy usage` reading.
pub fn agy_last_observed() -> Option<i64> {
    AGY_STORE
        .lock()
        .ok()?
        .iter()
        .flat_map(|(_, w)| w.iter().map(|w| w.observed_at))
        .max()
}

/// Runs `agy usage --json` (no model call, no quota spent; ~25 s) and stores
/// the reading. Returns whether the CLI answered with usage, which also proves
/// the Antigravity login is valid.
pub async fn probe_agy_usage(binary: &str, cwd: &Path) -> bool {
    let mut cmd = tokio::process::Command::from(nexus_protocol::os::command(binary));
    cmd.args(["usage", "--json"])
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let out = match tokio::time::timeout(std::time::Duration::from_secs(90), cmd.output()).await {
        Ok(Ok(o)) if o.status.success() => o.stdout,
        _ => return false,
    };
    let Ok(v) = serde_json::from_slice::<Value>(&out) else {
        return false;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let groups = parse_agy_usage(&v, now);
    if groups.is_empty() {
        return false;
    }
    if let Ok(mut g) = AGY_STORE.lock() {
        *g = groups;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn agy_usage_groups_weekly_and_five_hour_skip_disabled() {
        let v = json!({"status":"SUCCESS","command":{"name":"usage","data":{"groups":[
            {"name":"Gemini Models","buckets":[
                {"id":"gemini-weekly","window":"weekly","remaining_fraction":0.75,"reset_time":"2026-12-20T08:50:35Z"},
                {"id":"gemini-5h","window":"5h","remaining_fraction":0.8,"reset_time":"2026-12-13T20:04:58Z"}]},
            {"name":"Claude and GPT models","buckets":[
                {"id":"3p-weekly","window":"weekly","remaining_fraction":0,"reset_time":"2026-12-19T11:24:24Z"},
                {"id":"3p-5h","window":"5h","disabled":true,"remaining_fraction":1}]}
        ]}}});
        let g = parse_agy_usage(&v, 42);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].0, "Gemini");
        assert_eq!(g[0].1.len(), 2);
        assert_eq!(g[0].1[0].window, "semana");
        assert!((g[0].1[0].used_percent - 25.0).abs() < 1e-9);
        assert_eq!(
            g[0].1[0].resets_at,
            parse_rfc3339_utc("2026-12-20T08:50:35Z")
        );
        assert_eq!(g[0].1[1].window, "5h");
        assert_eq!(g[0].1[1].observed_at, 42);
        assert_eq!(
            g[0].1[1].used_percent.floor(),
            20.0,
            "0.8 remaining must read 20%"
        );
        assert_eq!(g[1].0, "Claude e GPT");
        assert_eq!(g[1].1.len(), 1, "disabled 5h bucket is dropped");
        assert!((g[1].1[0].used_percent - 100.0).abs() < 1e-9);
        assert_eq!(g[1].1[0].source, "agy-usage");
    }

    #[test]
    fn agy_usage_rejects_garbage() {
        assert!(parse_agy_usage(&json!({"status":"ERROR"}), 1).is_empty());
        let v = json!({"command":{"data":{"groups":[{"name":"X","buckets":[
            {"window":"weekly","remaining_fraction":1.7},
            {"window":"","remaining_fraction":0.5},
            {"window":"5h"}]}]}}});
        assert!(parse_agy_usage(&v, 1).is_empty());
    }

    fn token_count_line(ts: &str, nested: bool) -> String {
        let rl = json!({
            "limit_id": "codex", "limit_name": null, "plan_type": "plus",
            "rate_limit_reached_type": null, "credits": null,
            "primary": {"used_percent": 42.0, "window_minutes": 300, "resets_at": 1_796_995_462_i64},
            "secondary": {"used_percent": 25.0, "window_minutes": 10080, "resets_at": 1_797_500_527_i64}
        });
        let payload = if nested {
            json!({"type": "token_count", "info": {"rate_limits": rl}})
        } else {
            json!({"type": "token_count", "info": null, "rate_limits": rl})
        };
        json!({"timestamp": ts, "type": "event_msg", "payload": payload}).to_string()
    }

    #[test]
    fn codex_line_top_level_and_nested() {
        for nested in [false, true] {
            let w = parse_codex_line(&token_count_line("2026-12-11T13:00:00.500Z", nested), 7)
                .expect("windows");
            assert_eq!(w.len(), 2);
            assert_eq!(w[0].window, "5h");
            assert_eq!(w[0].used_percent, 42.0);
            assert_eq!(w[0].resets_at, Some(1_796_995_462));
            assert_eq!(w[1].window, "semana");
            assert_eq!(w[1].used_percent, 25.0);
            assert_eq!(w[0].observed_at, 1_796_994_000);
            assert_eq!(w[0].source, "codex-rollout");
        }
    }

    #[test]
    fn codex_ignores_other_lines_and_missing_numbers() {
        assert!(parse_codex_line("not json rate_limits", 0).is_none());
        let other = json!({"payload": {"type": "agent_message", "rate_limits": {}}}).to_string();
        assert!(parse_codex_line(&other, 0).is_none());
        let empty = json!({"payload": {"type": "token_count", "rate_limits": {"primary": null}}})
            .to_string();
        assert!(parse_codex_line(&empty, 0).is_none());
        // additional per-model limit is not the general subscription
        let extra = token_count_line("2026-12-11T13:00:00Z", false)
            .replace("\"limit_id\":\"codex\"", "\"limit_id\":\"codex_other\"");
        assert!(parse_codex_line(&extra, 0).is_none());
        // bad timestamp -> fallback
        let w = parse_codex_line(&token_count_line("garbage", false), 99).unwrap();
        assert_eq!(w[0].observed_at, 99);
    }

    #[test]
    fn rfc3339_known_value() {
        assert_eq!(parse_rfc3339_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_rfc3339_utc("2026-12-11T13:00:00Z"),
            Some(1_796_994_000)
        );
        assert_eq!(parse_rfc3339_utc("2026-12-11T13:00:00+01:00"), None);
    }

    #[test]
    fn codex_latest_picks_newest_file_and_last_line() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("2026/12/10");
        let new = dir.path().join("2026/12/11");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(
            old.join("rollout-a.jsonl"),
            token_count_line("2026-12-10T10:00:00Z", false),
        )
        .unwrap();
        let mut body = token_count_line("2026-12-11T12:00:00Z", false).replace("42.0", "10.0");
        body.push('\n');
        body.push_str("{\"payload\":{\"type\":\"agent_message\"}}\n");
        body.push_str(&token_count_line("2026-12-11T13:00:00Z", true));
        body.push('\n');
        body.push_str("{\"payload\":{\"type\":\"agent_message\"}}\n");
        fs::write(new.join("rollout-b.jsonl"), body).unwrap();
        let w = latest_codex_quota(dir.path()).unwrap();
        assert_eq!(w[0].used_percent, 42.0);
        assert_eq!(w[0].observed_at, 1_796_994_000);
        assert!(latest_codex_quota(&dir.path().join("missing")).is_none());
    }

    #[test]
    fn claude_event_needs_utilization() {
        let ev = json!({"type": "rate_limit_event", "rate_limit_info": {
            "status": "allowed_warning", "rate_limit_type": "five_hour",
            "utilization": 0.87, "resets_at": 1_796_995_462_i64}});
        let w = parse_claude_rate_limit_windows(&ev, 5);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].window, "5h");
        assert!((w[0].used_percent - 87.0).abs() < 1e-9);
        assert_eq!(w[0].observed_at, 5);

        let no_util = json!({"type": "rate_limit_event", "rate_limit_info": {
            "status": "allowed", "rate_limit_type": "seven_day"}});
        assert!(parse_claude_rate_limit_windows(&no_util, 5).is_empty());
        assert!(parse_claude_rate_limit_windows(&json!({"type": "result"}), 5).is_empty());
    }

    #[test]
    fn claude_unified_windows_give_five_hour_and_week() {
        // Shape printed by Claude Code 2.1.335 (`claude -p --output-format stream-json`).
        let ev = json!({"type":"rate_limit_event","rate_limit_info":{"status":"allowed",
            "resetsAt":1_797_001_800_i64,"rateLimitType":"five_hour","overageStatus":"rejected",
            "unifiedWindows":{
                "five_hour":{"utilization":0.33,"resetsAt":1_797_001_800_i64,"status":"allowed"},
                "seven_day":{"utilization":0.35,"resetsAt":1_797_282_000_i64,"status":"allowed"}}}});
        let w = parse_claude_rate_limit_windows(&ev, 9);
        assert_eq!(w.len(), 2);
        let five = w.iter().find(|x| x.window == "5h").unwrap();
        let week = w.iter().find(|x| x.window == "semana").unwrap();
        assert!((five.used_percent - 33.0).abs() < 1e-9);
        assert!((week.used_percent - 35.0).abs() < 1e-9);
        assert_eq!(week.resets_at, Some(1_797_282_000));
    }

    #[test]
    fn claude_store_keeps_latest_per_account_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("quota").join("claude.json");
        init_claude_store(path.clone());
        let mk = |p: f64, at: i64| QuotaWindow {
            window: "test-window".into(),
            used_percent: p,
            resets_at: None,
            source: "claude-stream".into(),
            observed_at: at,
        };
        record_claude_windows("a@test", vec![mk(10.0, 1)]);
        record_claude_windows("a@test", vec![mk(20.0, 2)]);
        record_claude_windows("a@test", vec![mk(5.0, 1)]); // older: ignored
        record_claude_windows("b@test", vec![mk(70.0, 3)]);
        let accts = claude_accounts();
        let a = accts.iter().find(|(k, _)| k == "a@test").unwrap();
        let aw: Vec<_> = a.1.iter().filter(|w| w.window == "test-window").collect();
        assert_eq!(aw.len(), 1);
        assert_eq!(aw[0].used_percent, 20.0);
        assert_eq!(claude_last_observed("b@test"), Some(3));
        let saved: BTreeMap<String, BTreeMap<String, QuotaWindow>> =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["b@test"]["test-window"].used_percent, 70.0);
    }

    #[test]
    fn claude_account_key_reads_email_or_dir_name() {
        let dir = tempfile::tempdir().unwrap();
        let prof = dir.path().join(".claude-work");
        fs::create_dir_all(&prof).unwrap();
        assert_eq!(claude_account_key(Some(&prof)), prof.to_string_lossy());
        fs::write(
            prof.join(".claude.json"),
            r#"{"oauthAccount":{"emailAddress":"work@example.com"}}"#,
        )
        .unwrap();
        assert_eq!(claude_account_key(Some(&prof)), "work@example.com");
    }

    #[test]
    fn claude_event_camel_case_and_range() {
        let ev = json!({"type": "rate_limit_event", "rate_limit_info": {
            "status": "allowed", "rateLimitType": "seven_day",
            "utilization": 0.4, "resetsAt": 1_800_000_000_i64}});
        let w = parse_claude_rate_limit_windows(&ev, 7);
        assert!((w[0].used_percent - 40.0).abs() < 1e-9);
        assert_eq!(w[0].resets_at, Some(1_800_000_000));
        let huge = json!({"type": "rate_limit_event", "rate_limit_info": {
            "status": "allowed", "rateLimitType": "five_hour", "utilization": 1e308}});
        assert!(parse_claude_rate_limit_windows(&huge, 7).is_empty());
    }

    #[test]
    fn codex_null_outer_falls_back_to_nested() {
        let line = json!({"timestamp": "2026-12-11T00:00:00Z", "payload": {
            "type": "token_count", "rate_limits": null,
            "info": {"rate_limits": {"primary": {"used_percent": 9.0, "window_minutes": 300}}}}})
        .to_string();
        let w = parse_codex_line(&line, 0).unwrap();
        assert!((w[0].used_percent - 9.0).abs() < 1e-9);
    }

    #[cfg(unix)]
    #[test]
    fn codex_scan_skips_symlinks_and_non_rollouts() {
        let root = std::env::temp_dir().join(format!("qp-link-{}", std::process::id()));
        let day = root.join("2026").join("12").join("11");
        fs::create_dir_all(&day).unwrap();
        let outside = root.join("secret.jsonl");
        fs::write(&outside, token_count_line("2026-12-11T10:00:00Z", false)).unwrap();
        std::os::unix::fs::symlink(&outside, day.join("rollout-z.jsonl")).unwrap();
        fs::write(
            day.join("notes.jsonl"),
            token_count_line("2026-12-11T10:00:00Z", false),
        )
        .unwrap();
        assert!(latest_codex_quota(&root).is_none());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_folder_is_trusted_only_after_the_user_accepted_it() {
        let dir = tempfile::tempdir().unwrap();
        let prof = Some(dir.path());
        let (yes, no) = (Path::new("/code/mine/src"), Path::new("/code/cloned"));
        assert!(!claude_trusts_folder(prof, yes));
        fs::write(
            dir.path().join(".claude.json"),
            r#"{"projects":{"/code/mine":{"hasTrustDialogAccepted":true},"/code/cloned":{"hasTrustDialogAccepted":false},"/code/other":{}}}"#,
        )
        .unwrap();
        assert!(claude_trusts_folder(prof, yes));
        assert!(!claude_trusts_folder(prof, no));
        assert!(!claude_trusts_folder(prof, Path::new("/code/other")));
        // A yes given in the home folder, or above it, does not reach what is inside.
        assert!(!trusted_below(Some(Path::new("/code/mine")), prof, yes));
        assert!(!trusted_below(
            Some(Path::new("/code/mine/home")),
            prof,
            Path::new("/code/mine/home/new")
        ));
        assert!(!trusted_below(None, prof, yes));
    }
}
