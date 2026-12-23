//! Proactive Companion Brain: 0-token signal harvesting, Library mirroring,
//! anti-noise Idea synthesis, scheduled daily Pulses, 1-tap autonomous draft
//! preparation, immediate behavioral learning, and natural-language Goal planning.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use chrono::{Local, Timelike};
use nexus_ledger::{
    LIBRARY_SOURCE_MIRROR, NewCompanionIdea, NewCompanionLearning, NewFeedItem, NewGoal, NewLibraryItem, NewTask,
    NewThread, NewThreadMessage,
};
use nexus_memory::{content_hash, prune_output};
use nexus_protocol::{lang::pick, os, tr};
use nexus_protocol::{
    AutonomyMode, EventType, FeedKind, IdeaStatus, LearningKind, LibraryKind, LibraryStatus,
    Sensitivity, TaskStatus, ThreadKind, ThreadRole, new_id,
};
use nexus_router::{ChatRequest, Message, RouteQuery};
use nexus_security::DlpRedactor;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::agent::{AgentRunRequest, run_autonomous_task_boxed};
use crate::state::{DaemonState, now_secs, redact_for_whatsapp};

pub const MAX_ACTIVE_IDEAS: usize = 8;
pub const IDEA_TTL_SECS: i64 = 72 * 3600;
const HARVESTER_TIMEOUT_SECS: u64 = 15;
const HARVESTER_MAX_BYTES: u64 = 256 * 1024;
const MAX_COMPANION_STATE_CHARS: usize = 1_800;
const MAX_EDIT_DIFF_CHARS: usize = 1_200;
const SAFE_SUBPROC_ENV: &[&str] = &["PATH", "HOME", "USER", "LANG", "LC_ALL", "TMPDIR"];

const GENERIC_FILLER_PHRASES: &[&str] = &[
    "otimizar produtividade",
    "melhorar seus processos",
    "revisar suas metas gerais",
    "organizar sua rotina",
    "aumentar suas vendas em geral",
    "optimize productivity",
    "improve your processes",
    "review your general goals",
    "organize your routine",
    "increase your sales in general",
];

fn pulse_lock() -> &'static Mutex<bool> {
    static RUNNING: OnceLock<Mutex<bool>> = OnceLock::new();
    RUNNING.get_or_init(|| Mutex::new(false))
}

struct PulseRunLease;

impl PulseRunLease {
    fn try_acquire() -> Option<Self> {
        let mut guard = pulse_lock().lock().unwrap_or_else(|e| e.into_inner());
        if *guard {
            None
        } else {
            *guard = true;
            Some(Self)
        }
    }
}

impl Drop for PulseRunLease {
    fn drop(&mut self) {
        let mut guard = pulse_lock().lock().unwrap_or_else(|e| e.into_inner());
        *guard = false;
    }
}

/// Emits a companion SSE event while guaranteeing `events.task_id` FK integrity.
pub async fn emit_companion_event(
    state: &DaemonState,
    task_id: Option<&str>,
    event_type: EventType,
    payload: Value,
) {
    let tid = match task_id {
        Some(t) => t.to_owned(),
        None => match state.ledger.ensure_companion_system_task().await {
            Ok(sys) => sys.to_owned(),
            Err(e) => {
                tracing::warn!(error = %e, "failed to ensure companion system task");
                return;
            }
        },
    };
    let _ = state
        .ledger
        .append_event(&tid, event_type, &payload.to_string())
        .await;
}

/// Builds a bounded, KV-cache-friendly dynamic `<companion_state>` block for
/// injection into the user turn of threaded chats.
pub async fn format_companion_state_block(state: &DaemonState) -> String {
    let mut parts: Vec<String> = Vec::new();

    if let Ok(goals) = state.ledger.list_goals(12).await {
        let active: Vec<String> = goals
            .into_iter()
            .filter(|g| g.status == nexus_protocol::GoalStatus::Active)
            .take(5)
            .map(|g| {
                let summary = g
                    .last_summary
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| prune_output(s.trim(), 90))
                    .unwrap_or_else(|| "no check-in yet".to_owned());
                format!("- [{}] {}: {}", g.category, g.title, summary)
            })
            .collect();
        if !active.is_empty() {
            parts.push(format!("Active goals:\n{}", active.join("\n")));
        }
    }

    if let Ok(ideas) = state.ledger.list_companion_ideas(None, None, 5).await
        && !ideas.is_empty()
    {
        let lines: Vec<String> = ideas
            .into_iter()
            .map(|i| format!("- [{} | {}] {}", i.category, i.status, i.title))
            .collect();
        parts.push(format!("Open ideas:\n{}", lines.join("\n")));
    }

    if let Ok(libs) = state
        .ledger
        .list_library_items(None, None, None, None, 3)
        .await
        && !libs.is_empty()
    {
        let lines: Vec<String> = libs
            .into_iter()
            .map(|l| format!("- [{} | {}] {}", l.kind, l.source, l.title))
            .collect();
        parts.push(format!("Recent Library items:\n{}", lines.join("\n")));
    }

    if let Ok(learnings) = state.ledger.list_learnings(true, 6).await
        && !learnings.is_empty()
    {
        let lines: Vec<String> = learnings
            .into_iter()
            .map(|l| format!("- ({}) {}", l.kind, l.statement))
            .collect();
        parts.push(format!("Active learnings:\n{}", lines.join("\n")));
    }

    if parts.is_empty() {
        return String::new();
    }

    let raw = parts
        .join("\n")
        .replace("</companion_state>", "</companion_state_escaped>")
        .replace("<companion_state", "<companion_state_escaped")
        .replace("</nexus_tool>", "</nexus_tool_escaped>")
        .replace("<nexus_tool", "<nexus_tool_escaped");
    let clipped = prune_output(raw.trim(), MAX_COMPANION_STATE_CHARS);
    format!("<companion_state>\n{clipped}\n</companion_state>")
}

#[derive(Debug, Clone, Serialize)]
pub struct PendingSignalSnapshot {
    pub source_key: String,
    pub fingerprint: String,
    pub payload_json: String,
    pub item_count: i64,
    pub status: String,
    pub collected_at: i64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct HarvestSummary {
    pub harvested_sources: usize,
    /// Sources dropped because the DLP refused their content.
    pub blocked_sources: usize,
    pub changed_sources: Vec<String>,
    pub urgent_signals: Vec<String>,
    pub library_mirrored: usize,
    #[serde(skip)]
    pub pending_snapshots: Vec<PendingSignalSnapshot>,
}

/// Recursively DLP-redacts every string inside an arbitrary JSON value without
/// breaking JSON structure; fails closed if DLP blocks any string.
#[allow(clippy::result_unit_err)]
pub fn redact_json_value(dlp: &DlpRedactor, value: &Value) -> Result<Value, ()> {
    match value {
        Value::String(s) => dlp.redact(s).map(|r| Value::String(r.text)).map_err(|_| ()),
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(redact_json_value(dlp, item)?);
            }
            Ok(Value::Array(out))
        }
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                let clean_k = dlp.redact(k).map_err(|_| ())?.text;
                out.insert(clean_k, redact_json_value(dlp, v)?);
            }
            Ok(Value::Object(out))
        }
        other => Ok(other.clone()),
    }
}

async fn commit_pending_snapshots(state: &DaemonState, snaps: &[PendingSignalSnapshot]) {
    for snap in snaps {
        let _ = state
            .ledger
            .upsert_signal_snapshot(
                &snap.source_key,
                &snap.fingerprint,
                &snap.payload_json,
                snap.item_count,
                &snap.status,
                snap.collected_at,
            )
            .await;
    }
}

#[derive(Debug, Deserialize)]
struct HarvesterOutput {
    #[serde(default)]
    collected_at: i64,
    #[serde(default)]
    sources: HashMap<String, HarvesterSource>,
    #[serde(default)]
    library_mirrors: Vec<HarvesterMirror>,
}

#[derive(Debug, Deserialize)]
struct HarvesterSource {
    #[serde(default)]
    status: String,
    #[serde(default)]
    fingerprint: String,
    #[serde(default)]
    item_count: i64,
    #[serde(default)]
    summary: Value,
    /// Short lines worth an immediate alert, already written for the owner.
    #[serde(default)]
    urgent: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct HarvesterMirror {
    source_path: String,
    title: String,
    kind: String,
    category: String,
    #[serde(default)]
    summary: String,
    content_md: String,
    source_hash: String,
}

/// Script that collects the owner's signals (`docs/SIGNALS.md`). It runs only when
/// `NEXUS_HARVESTER_SCRIPT` names it; there is no default location.
fn harvester_script() -> Option<PathBuf> {
    std::env::var_os("NEXUS_HARVESTER_SCRIPT")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

/// Without a signals script the pulse has nothing to read, so briefings and Ideas stay off.
pub fn signals_configured() -> bool {
    harvester_script().is_some()
}

async fn run_harvester_raw(state: &DaemonState, script: &Path) -> anyhow::Result<HarvesterOutput> {
    // python.org and the Store install `python.exe`; `python3` is Unix naming.
    let python = if cfg!(windows) { "python" } else { "python3" };
    let mut cmd = Command::from(os::command(python));
    cmd.arg(script)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    for key in SAFE_SUBPROC_ENV.iter().chain(os::EXTRA_ENV) {
        if let Ok(val) = std::env::var(key) {
            cmd.env(key, val);
        }
    }
    if let Some(root) = state.artifacts_dir.parent() {
        let ledger_db = root.join("ledger.db");
        if ledger_db.is_file() {
            cmd.arg("--ledger-db").arg(ledger_db);
        }
        let hb = root.join("health/heartbeat.json");
        if hb.is_file() {
            cmd.arg("--heartbeat").arg(hb);
        }
    }

    let mut child = cmd.spawn()?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("harvester stdout missing"))?;
    let mut buf = Vec::new();
    let run_res = tokio::time::timeout(Duration::from_secs(HARVESTER_TIMEOUT_SECS), async {
        stdout.take(HARVESTER_MAX_BYTES).read_to_end(&mut buf).await?;
        let status = child.wait().await?;
        Ok::<std::process::ExitStatus, std::io::Error>(status)
    })
    .await;
    let status = match run_res {
        Ok(Ok(st)) => st,
        Ok(Err(e)) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(e.into());
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            anyhow::bail!("signals script timed out after {HARVESTER_TIMEOUT_SECS}s");
        }
    };
    if !status.success() {
        anyhow::bail!("signals script exited with status {status}");
    }
    let parsed: HarvesterOutput = serde_json::from_slice(&buf)?;
    Ok(parsed)
}

fn parse_library_kind(raw: &str) -> LibraryKind {
    raw.trim()
        .to_ascii_lowercase()
        .parse::<LibraryKind>()
        .unwrap_or(LibraryKind::Note)
}

fn sanitize_category(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "sales" => "sales",
        "content" => "content",
        "product" => "product",
        "personal" => "personal",
        "learning" => "learning",
        _ => "ops",
    }
}

fn default_icon_for_category(cat: &str) -> &'static str {
    match cat {
        "sales" => "briefcase",
        "content" => "film",
        "product" => "sparkles",
        "personal" => "heart",
        "learning" => "brain",
        _ => "activity",
    }
}

pub(crate) async fn run_harvester_and_mirror(state: &DaemonState, script: &Path) -> anyhow::Result<HarvestSummary> {
    let raw = run_harvester_raw(state, script).await?;
    let now = if raw.collected_at > 0 {
        raw.collected_at
    } else {
        now_secs()
    };
    let prev_snapshots: HashMap<String, String> = state
        .ledger
        .list_signal_snapshots()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|s| (s.source_key, s.fingerprint))
        .collect();

    let mut summary = HarvestSummary::default();

    for (key, src) in &raw.sources {
        let Ok(redacted_val) = redact_json_value(&state.dlp, &src.summary) else {
            tracing::warn!(source_key = %key, "dropped harvested source blocked by DLP");
            summary.blocked_sources += 1;
            continue;
        };
        let payload_str = redacted_val.to_string();
        if prev_snapshots.get(key).map(String::as_str) != Some(src.fingerprint.as_str())
            && !src.fingerprint.is_empty()
            && src.status == "ok"
        {
            summary.changed_sources.push(key.clone());
        }
        // Redacted line by line: the prompt quotes them, and escaped quotes hide a secret.
        summary.urgent_signals.extend(
            src.urgent
                .iter()
                .filter(|line| !line.trim().is_empty())
                .filter_map(|line| state.dlp.redact(line).ok())
                .map(|line| line.text),
        );

        summary.pending_snapshots.push(PendingSignalSnapshot {
            source_key: key.clone(),
            fingerprint: src.fingerprint.clone(),
            payload_json: payload_str,
            item_count: src.item_count,
            status: src.status.clone(),
            collected_at: now,
        });
        summary.harvested_sources += 1;
    }

    for mirror in raw.library_mirrors {
        let Ok(red_content) = state.dlp.redact(&mirror.content_md) else {
            continue;
        };
        let Ok(red_summary) = state.dlp.redact(&mirror.summary) else {
            continue;
        };
        let Ok(red_title) = state.dlp.redact(&mirror.title) else {
            continue;
        };
        let Ok(red_path) = state.dlp.redact(&mirror.source_path) else {
            continue;
        };
        let safe_source_path = if red_path.redactions > 0 {
            let hash = content_hash(mirror.source_path.as_bytes());
            let suffix = &hash[..hash.len().min(8)];
            format!("{}#{suffix}", red_path.text)
        } else {
            red_path.text
        };
        let lid = new_id("lib");
        let item = NewLibraryItem {
            item_id: &lid,
            title: red_title.text.trim(),
            kind: parse_library_kind(&mirror.kind),
            category: sanitize_category(&mirror.category),
            content_md: &red_content.text,
            summary: &red_summary.text,
            source: LIBRARY_SOURCE_MIRROR,
            source_path: Some(&safe_source_path),
            source_hash: Some(&mirror.source_hash),
            status: LibraryStatus::Ready,
            goal_id: None,
            idea_id: None,
            thread_id: None,
            space_id: None,
        };
        if let Ok(true) = state.ledger.upsert_library_mirror(&item).await {
            summary.library_mirrored += 1;
        }
    }

    if summary.library_mirrored > 0 {
        emit_companion_event(
            state,
            None,
            EventType::LibraryUpdated,
            json!({ "mirrored": summary.library_mirrored }),
        )
        .await;
    }

    Ok(summary)
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProposedIdea {
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub icon_key: String,
    pub action_prompt: String,
    #[serde(default)]
    pub source_refs: Vec<String>,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
}

fn default_confidence() -> f64 {
    0.75
}

#[derive(Debug, Clone, Deserialize)]
struct ProposedGoalUpdate {
    goal_id: String,
    #[serde(default)]
    last_summary: Option<String>,
    #[serde(default)]
    next_action: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct ProposedRecap {
    title: String,
    body_md: String,
    #[serde(default = "default_priority")]
    priority: String,
}

fn default_priority() -> String {
    "normal".to_owned()
}

#[derive(Debug, Clone, Deserialize, Default)]
struct PulseSynthesis {
    #[serde(default)]
    recap: Option<ProposedRecap>,
    #[serde(default)]
    goal_updates: Vec<ProposedGoalUpdate>,
    #[serde(default)]
    ideas: Vec<ProposedIdea>,
}

/// Pure anti-noise quality gate for LLM-proposed Ideas.
pub fn validate_proposed_idea(idea: &ProposedIdea, current_active: usize) -> Result<(), &'static str> {
    if current_active >= MAX_ACTIVE_IDEAS {
        return Err("active idea cap reached");
    }
    let title = idea.title.trim();
    let summary = idea.summary.trim();
    let prompt = idea.action_prompt.trim();
    if title.chars().count() < 12 || summary.chars().count() < 24 || prompt.chars().count() < 15 {
        return Err("idea title/summary/action_prompt too short");
    }
    let non_empty_refs = idea
        .source_refs
        .iter()
        .filter(|r| !r.trim().is_empty())
        .count();
    if non_empty_refs == 0 {
        return Err("idea missing source_refs");
    }
    let combined = format!("{} {}", title.to_lowercase(), summary.to_lowercase());
    if GENERIC_FILLER_PHRASES.iter().any(|p| combined.contains(p)) {
        return Err("idea matches generic filler blocklist");
    }
    Ok(())
}

pub fn idea_fingerprint(category: &str, title: &str, source_refs: &[String]) -> String {
    let mut refs: Vec<String> = source_refs
        .iter()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    refs.sort();
    let canonical = format!(
        "{}|{}|{}",
        sanitize_category(category),
        title.trim().to_lowercase(),
        refs.join(",")
    );
    content_hash(canonical.as_bytes())
}

fn strip_json_fences(raw: &str) -> &str {
    let s = raw.trim();
    if let Some(rest) = s.strip_prefix("```") {
        let body = rest.find('\n').map(|i| &rest[i + 1..]).unwrap_or(rest);
        if let Some(trimmed) = body.strip_suffix("```") {
            return trimmed.trim();
        }
    }
    if let (Some(start), Some(end)) = (s.find('{'), s.rfind('}'))
        && end > start
    {
        return &s[start..=end];
    }
    s
}

fn parse_pulse_synthesis(raw: &str) -> Result<PulseSynthesis, String> {
    let cleaned = strip_json_fences(raw);
    serde_json::from_str::<PulseSynthesis>(cleaned).map_err(|e| format!("invalid pulse JSON: {e}"))
}

#[derive(Debug, Clone, Serialize)]
pub struct PulseReport {
    pub status: String,
    pub kind: String,
    pub harvested_sources: usize,
    pub library_mirrored: usize,
    pub ideas_created: usize,
    pub feed_published: bool,
    pub goals_updated: usize,
}

pub async fn run_companion_pulse(
    state: &DaemonState,
    kind: &str,
    force: bool,
) -> anyhow::Result<PulseReport> {
    run_companion_pulse_with_window_key(state, harvester_script().as_deref(), kind, force, None).await
}

pub(crate) async fn run_companion_pulse_with_window_key(
    state: &DaemonState,
    script: Option<&Path>,
    kind: &str,
    force: bool,
    window_state_key: Option<&str>,
) -> anyhow::Result<PulseReport> {
    let Some(_lease) = PulseRunLease::try_acquire() else {
        return Ok(PulseReport {
            status: "already_running".into(),
            kind: kind.to_owned(),
            harvested_sources: 0,
            library_mirrored: 0,
            ideas_created: 0,
            feed_published: false,
            goals_updated: 0,
        });
    };

    if let Some(key) = window_state_key
        && let Ok(Some(_)) = state.ledger.get_signal_snapshot(key).await
    {
        return Ok(PulseReport {
            status: "skipped_already_ran".into(),
            kind: kind.to_owned(),
            harvested_sources: 0,
            library_mirrored: 0,
            ideas_created: 0,
            feed_published: false,
            goals_updated: 0,
        });
    }

    let now = now_secs();
    let _ = state.ledger.expire_stale_ideas(now).await;

    let no_signals = |status: &str| PulseReport {
        status: status.to_owned(),
        kind: kind.to_owned(),
        harvested_sources: 0,
        library_mirrored: 0,
        ideas_created: 0,
        feed_published: false,
        goals_updated: 0,
    };
    let Some(script) = script else {
        return Ok(no_signals("not_configured"));
    };
    let harvest = match run_harvester_and_mirror(state, script).await {
        // Nothing to cite: a model call here would only invent a briefing.
        Ok(h) if h.harvested_sources == 0 && h.blocked_sources > 0 => {
            return Ok(PulseReport {
                library_mirrored: h.library_mirrored,
                ..no_signals("dlp_blocked")
            });
        }
        Ok(h) if h.harvested_sources == 0 => {
            // Settle the window, or the script would run again on every tick of it.
            if let Some(key) = window_state_key {
                let _ = state
                    .ledger
                    .upsert_signal_snapshot(key, kind, "{}", 1, "ok", now)
                    .await;
            }
            return Ok(PulseReport {
                library_mirrored: h.library_mirrored,
                ..no_signals("no_signals")
            });
        }
        Ok(h) => h,
        Err(e) => {
            tracing::warn!(error = %e, "signals script failed");
            return Ok(no_signals("harvester_error"));
        }
    };

    if kind == "midday"
        && !force
        && harvest.changed_sources.is_empty()
        && harvest.urgent_signals.is_empty()
    {
        commit_pending_snapshots(state, &harvest.pending_snapshots).await;
        if let Some(key) = window_state_key {
            let _ = state
                .ledger
                .upsert_signal_snapshot(key, kind, "{}", 1, "ok", now)
                .await;
        }
        return Ok(PulseReport {
            status: "skipped_no_delta".into(),
            kind: kind.to_owned(),
            harvested_sources: harvest.harvested_sources,
            library_mirrored: harvest.library_mirrored,
            ideas_created: 0,
            feed_published: false,
            goals_updated: 0,
        });
    }

    let snapshots = state.ledger.list_signal_snapshots().await.unwrap_or_default();
    let active_goals = state.ledger.list_goals(12).await.unwrap_or_default();
    let active_ideas = state
        .ledger
        .list_companion_ideas(None, None, 12)
        .await
        .unwrap_or_default();
    let learnings = state.ledger.list_learnings(true, 10).await.unwrap_or_default();

    let mut signal_map: BTreeMap<String, (String, i64, String)> = BTreeMap::new();
    for s in snapshots {
        if s.source_key.starts_with("pulse_state:")
            || s.source_key.starts_with("wa_recap_sent:")
            || s.source_key == "companion_goals_seeded"
        {
            continue;
        }
        signal_map.insert(s.source_key, (s.status, s.item_count, s.payload_json));
    }
    for snap in &harvest.pending_snapshots {
        signal_map.insert(
            snap.source_key.clone(),
            (snap.status.clone(), snap.item_count, snap.payload_json.clone()),
        );
    }
    let mut signal_lines = Vec::new();
    for (source_key, (status, item_count, payload_json)) in signal_map {
        signal_lines.push(format!(
            "### {source_key} (status={status}, items={item_count})\n{}",
            prune_output(&payload_json, 1_400)
        ));
    }
    let goals_ctx: Vec<String> = active_goals
        .iter()
        .map(|g| {
            format!(
                "- {} [{} | {}]: {} (summary: {})",
                g.goal_id,
                g.category,
                g.status,
                g.title,
                g.last_summary.as_deref().unwrap_or("-")
            )
        })
        .collect();
    let existing_ideas_ctx: Vec<String> = active_ideas
        .iter()
        .map(|i| format!("- [{}] {}", i.category, i.title))
        .collect();
    let learnings_ctx: Vec<String> = learnings
        .iter()
        .map(|l| format!("- ({}) {}", l.kind, l.statement))
        .collect();

    let sys = "You are theONEBOT's Proactive Companion Brain for its owner.\n\
               Produce ONLY valid JSON matching this schema (no markdown commentary outside JSON):\n\
               {\n\
                 \"recap\": { \"title\": string, \"body_md\": string, \"priority\": \"normal\"|\"high\" } | null,\n\
                 \"goal_updates\": [{ \"goal_id\": string, \"last_summary\": string, \"next_action\": string }],\n\
                 \"ideas\": [{ \"title\": string, \"summary\": string, \"category\": \"sales\"|\"content\"|\"product\"|\"ops\"|\"personal\"|\"learning\", \"icon_key\": string, \"action_prompt\": string, \"source_refs\": [string], \"confidence\": number }]\n\
               }\n\
               Rules:\n\
               - Write all titles, body_md, summaries, and next_action in the language the owner uses in the goals, learnings and signals below (English when unclear), natural and direct.\n\
               - Every Idea MUST cite real entities/files/people/dates from the signals in `source_refs` and frame a draft-first offer in the first person, such as 'I can...' (never auto-send externally).\n\
               - Avoid repeating already open ideas listed below. Propose at most 4 high-signal ideas.\n\
               - Keep `body_md` concise and scannable with bullet points and bold labels.";

    let user_prompt = format!(
        "Pulse kind: {kind}\nUrgent signals: {:?}\n\n## Active Goals\n{}\n\n## Already Open Ideas (do not duplicate)\n{}\n\n## Behavioral Learnings\n{}\n\n## Live Harvested Signals\n{}",
        harvest.urgent_signals,
        if goals_ctx.is_empty() { "(none)".into() } else { goals_ctx.join("\n") },
        if existing_ideas_ctx.is_empty() { "(none)".into() } else { existing_ideas_ctx.join("\n") },
        if learnings_ctx.is_empty() { "(none)".into() } else { learnings_ctx.join("\n") },
        prune_output(&signal_lines.join("\n\n"), 9_000),
    );

    let safe_user = match state.dlp.redact(&user_prompt) {
        Ok(r) => r.text,
        Err(e) => {
            tracing::warn!(error = %e, "companion pulse prompt blocked by DLP");
            return Ok(PulseReport {
                status: "dlp_blocked".into(),
                kind: kind.to_owned(),
                harvested_sources: harvest.harvested_sources,
                library_mirrored: harvest.library_mirrored,
                ideas_created: 0,
                feed_published: false,
                goals_updated: 0,
            });
        }
    };
    let task_id = new_id("tsk");
    let _ = state
        .ledger
        .insert_task(&NewTask {
            task_id: &task_id,
            root_task_id: &task_id,
            parent_task_id: None,
            role: "triage",
            objective: &format!("Companion pulse ({kind})"),
            status: TaskStatus::Running,
            sensitivity: Sensitivity::Standard,
        })
        .await;

    let req = ChatRequest {
        system: Some(sys.to_owned()),
        messages: vec![Message::user(safe_user)],
        ..ChatRequest::default()
    };

    let mut routed = state
        .router
        .call(&task_id, &RouteQuery::role("triage"), &req, &mut |_| {})
        .await;
    if routed.is_err() {
        routed = state
            .router
            .call(&task_id, &RouteQuery::role("chat"), &req, &mut |_| {})
            .await;
    }

    let synthesis = match routed {
        Ok(resp) => {
            let text = resp.response.text();
            match parse_pulse_synthesis(&text) {
                Ok(parsed) => parsed,
                Err(err) => {
                    tracing::warn!(error = %err, "malformed companion pulse JSON");
                    let _ = state
                        .ledger
                        .update_task_status(&task_id, TaskStatus::Failed)
                        .await;
                    return Ok(PulseReport {
                        status: "synthesis_parse_error".into(),
                        kind: kind.to_owned(),
                        harvested_sources: harvest.harvested_sources,
                        library_mirrored: harvest.library_mirrored,
                        ideas_created: 0,
                        feed_published: false,
                        goals_updated: 0,
                    });
                }
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, "companion pulse router unavailable; 0-token harvest kept");
            let _ = state
                .ledger
                .update_task_status(&task_id, TaskStatus::Failed)
                .await;
            return Ok(PulseReport {
                status: "slots_unavailable".into(),
                kind: kind.to_owned(),
                harvested_sources: harvest.harvested_sources,
                library_mirrored: harvest.library_mirrored,
                ideas_created: 0,
                feed_published: false,
                goals_updated: 0,
            });
        }
    };

    let mut feed_published = false;
    let mut recap_write_failed = false;
    let date_key = Local::now().format("%Y-%m-%d").to_string();
    let mut recap_wa_text: Option<(String, String, &'static str)> = None;
    if let Some(recap) = synthesis.recap
        && !recap.title.trim().is_empty()
        && !recap.body_md.trim().is_empty()
    {
        let (feed_kind, dedup_key, icon_key) = match kind {
            "morning" => (
                FeedKind::RecapMorning,
                Some(format!("recap_morning:{date_key}")),
                "sun",
            ),
            "evening" => (
                FeedKind::RecapEvening,
                Some(format!("recap_evening:{date_key}")),
                "moon",
            ),
            _ => (FeedKind::Insight, None, "sparkles"),
        };
        let prio = if recap.priority == "high" {
            "high"
        } else {
            "normal"
        };
        let safe_title = redact_for_whatsapp(&state.dlp, recap.title.trim());
        let safe_body = state
            .dlp
            .redact(recap.body_md.trim())
            .map(|r| r.text)
            .unwrap_or_default();
        if !safe_body.is_empty() {
            let fid = new_id("fed");
            match state
                .ledger
                .insert_feed_item(&NewFeedItem {
                    item_id: &fid,
                    dedup_key: dedup_key.as_deref(),
                    kind: feed_kind,
                    title: &safe_title,
                    body_md: &safe_body,
                    category: "ops",
                    icon_key,
                    priority: prio,
                    linked_goal_id: None,
                    linked_idea_id: None,
                    linked_library_id: None,
                    linked_approval_id: None,
                    space_id: None,
                })
                .await
            {
                Ok(_) => {
                    feed_published = true;
                    recap_wa_text = Some((safe_title, safe_body, prio));
                }
                Err(e) => {
                    tracing::warn!(error = %e, "failed to publish pulse recap to feed");
                    recap_write_failed = true;
                }
            }
        }
    }

    let valid_goal_ids: HashSet<String> =
        active_goals.iter().map(|g| g.goal_id.clone()).collect();
    let mut goals_updated = 0usize;
    for gu in synthesis.goal_updates {
        if !valid_goal_ids.contains(&gu.goal_id) {
            continue;
        }
        let clean_sum = gu
            .last_summary
            .as_deref()
            .map(|s| redact_for_whatsapp(&state.dlp, s.trim()));
        let clean_next = gu
            .next_action
            .as_deref()
            .map(|s| redact_for_whatsapp(&state.dlp, s.trim()));
        if let Some(ref s) = clean_sum
            && !s.is_empty()
        {
            let _ = state
                .ledger
                .update_goal_progress(&gu.goal_id, None, None, None, Some(s), None)
                .await;
            goals_updated += 1;
        }
        if let Some(ref na) = clean_next
            && !na.is_empty()
        {
            let _ = state
                .ledger
                .update_goal_metadata(&gu.goal_id, None, None, Some(na), None, None, None)
                .await;
        }
    }

    let mut active_count = state.ledger.count_active_ideas().await.unwrap_or(0) as usize;
    let mut ideas_created = 0usize;
    for prop in synthesis.ideas.into_iter().take(4) {
        let Ok(safe_refs) = prop
            .source_refs
            .iter()
            .map(|r| state.dlp.redact(r).map(|res| res.text))
            .collect::<Result<Vec<String>, _>>()
        else {
            continue;
        };
        let mut redacted_prop = prop;
        redacted_prop.source_refs = safe_refs.clone();
        if validate_proposed_idea(&redacted_prop, active_count).is_err() {
            continue;
        }
        let cat = sanitize_category(&redacted_prop.category);
        let fp = idea_fingerprint(cat, &redacted_prop.title, &safe_refs);
        let refs_json = serde_json::to_string(&safe_refs).unwrap_or_else(|_| "[]".into());
        let icon = if redacted_prop.icon_key.trim().is_empty() {
            default_icon_for_category(cat)
        } else {
            redacted_prop.icon_key.trim()
        };
        let safe_title = redact_for_whatsapp(&state.dlp, redacted_prop.title.trim());
        let safe_summary = redact_for_whatsapp(&state.dlp, redacted_prop.summary.trim());
        let safe_prompt = state
            .dlp
            .redact(redacted_prop.action_prompt.trim())
            .map(|r| r.text)
            .unwrap_or_default();
        if safe_prompt.is_empty() {
            continue;
        }
        let iid = new_id("ida");
        if let Ok(true) = state
            .ledger
            .upsert_companion_idea(&NewCompanionIdea {
                idea_id: &iid,
                fingerprint: &fp,
                title: &safe_title,
                summary: &safe_summary,
                category: cat,
                icon_key: icon,
                action_prompt: &safe_prompt,
                source_refs_json: &refs_json,
                confidence: redacted_prop.confidence,
                goal_id: None,
                space_id: None,
                expires_at: now + IDEA_TTL_SECS,
            })
            .await
        {
            active_count += 1;
            ideas_created += 1;
        }
    }

    if !recap_write_failed {
        commit_pending_snapshots(state, &harvest.pending_snapshots).await;
        if let Some(key) = window_state_key {
            let _ = state
                .ledger
                .upsert_signal_snapshot(key, kind, "{}", 1, "ok", now)
                .await;
        }
    }

    let _ = state
        .ledger
        .update_task_status(
            &task_id,
            if recap_write_failed {
                TaskStatus::Failed
            } else {
                TaskStatus::Done
            },
        )
        .await;

    emit_companion_event(
        state,
        Some(&task_id),
        EventType::CompanionPulse,
        json!({
            "kind": kind,
            "ideas_created": ideas_created,
            "feed_published": feed_published,
            "goals_updated": goals_updated,
            "library_mirrored": harvest.library_mirrored,
        }),
    )
    .await;

    // App-first delivery: WhatsApp only receives morning/evening recaps or urgent alerts.
    if let Some((title, body, prio)) = recap_wa_text {
        let should_send_wa = kind == "morning"
            || kind == "evening"
            || (kind == "midday" && prio == "high" && !harvest.urgent_signals.is_empty());
        if should_send_wa {
            let wa_key = format!("wa_recap_sent:{date_key}:{kind}");
            let already_sent = matches!(
                state.ledger.get_signal_snapshot(&wa_key).await,
                Ok(Some(_))
            );
            if !already_sent {
                let msg = format!("*{title}*\n{}", prune_output(&body, 700));
                let safe_msg = redact_for_whatsapp(&state.dlp, &msg);
                let payload = json!({
                    "jsonrpc": "2.0",
                    "method": "whatsapp.send_message",
                    "params": { "text": safe_msg },
                })
                .to_string();
                if state.outbound_tx.send(payload).is_ok() {
                    state.record_whatsapp_outbound_bg("companion_pulse", safe_msg);
                    let _ = state
                        .ledger
                        .upsert_signal_snapshot(&wa_key, kind, "{}", 1, "ok", now)
                        .await;
                }
            }
        }
    }

    Ok(PulseReport {
        status: if recap_write_failed {
            "feed_write_error".into()
        } else {
            "ok".into()
        },
        kind: kind.to_owned(),
        harvested_sources: harvest.harvested_sources,
        library_mirrored: harvest.library_mirrored,
        ideas_created,
        feed_published,
        goals_updated,
    })
}

/// Evaluates local clock windows (Morning 08:15, Midday 13:30, Evening 19:30)
/// and spawns at most one pulse per window per day without blocking the cron tick.
pub async fn dispatch_scheduled_pulse(state: &DaemonState) {
    let Some(script) = harvester_script() else {
        return;
    };
    let now_dt = Local::now();
    let date_key = now_dt.format("%Y-%m-%d").to_string();
    let mins = now_dt.hour() * 60 + now_dt.minute();

    let due_kind = if (8 * 60 + 15..=8 * 60 + 35).contains(&mins) {
        Some("morning")
    } else if (13 * 60 + 30..=13 * 60 + 50).contains(&mins) {
        Some("midday")
    } else if (19 * 60 + 30..=19 * 60 + 50).contains(&mins) {
        Some("evening")
    } else {
        None
    };

    let Some(kind) = due_kind else {
        return;
    };
    let state_key = format!("pulse_state:{date_key}:{kind}");
    if let Ok(Some(_)) = state.ledger.get_signal_snapshot(&state_key).await {
        return;
    }
    {
        let guard = pulse_lock().lock().unwrap_or_else(|e| e.into_inner());
        if *guard {
            return;
        }
    }

    let st = state.clone();
    tokio::spawn(async move {
        match run_companion_pulse_with_window_key(&st, Some(&script), kind, false, Some(&state_key))
            .await
        {
            Ok(rep)
                if matches!(
                    rep.status.as_str(),
                    "ok" | "no_signals" | "skipped_no_delta" | "skipped_already_ran"
                ) => {}
            Ok(rep) => {
                tracing::warn!(
                    kind,
                    status = %rep.status,
                    "scheduled companion pulse did not complete cleanly; will retry within window"
                );
            }
            Err(e) => {
                tracing::warn!(kind, error = %e, "scheduled companion pulse failed");
            }
        }
    });
}

#[derive(Debug, Clone, Serialize)]
pub struct IdeaActionOutcome {
    pub idea_id: String,
    pub status: IdeaStatus,
    pub library_item_id: Option<String>,
    pub thread_id: Option<String>,
    pub learning_created: bool,
}

pub async fn act_on_idea(
    state: &DaemonState,
    idea_id: &str,
    action: &str,
    note: Option<&str>,
    snooze_hours: Option<i64>,
) -> anyhow::Result<Option<IdeaActionOutcome>> {
    let Some(idea) = state.ledger.get_companion_idea(idea_id).await? else {
        return Ok(None);
    };
    let now = now_secs();

    match action {
        "prepare" => {
            if !state.ledger.claim_idea_for_preparing(idea_id).await? {
                let current = state
                    .ledger
                    .get_companion_idea(idea_id)
                    .await?
                    .unwrap_or(idea);
                return Ok(Some(IdeaActionOutcome {
                    idea_id: current.idea_id,
                    status: current.status,
                    library_item_id: current.library_item_id,
                    thread_id: current.thread_id,
                    learning_created: false,
                }));
            }
            emit_companion_event(
                state,
                None,
                EventType::IdeaUpdated,
                json!({ "idea_id": idea_id, "status": "PREPARING" }),
            )
            .await;

            let st = state.clone();
            let idea_c = idea.clone();
            tokio::spawn(async move {
                prepare_idea_in_background(&st, idea_c).await;
            });

            Ok(Some(IdeaActionOutcome {
                idea_id: idea.idea_id,
                status: IdeaStatus::Preparing,
                library_item_id: idea.library_item_id,
                thread_id: idea.thread_id,
                learning_created: false,
            }))
        }
        "accept" => {
            state
                .ledger
                .update_companion_idea_status(
                    idea_id,
                    IdeaStatus::Accepted,
                    None,
                    None,
                    None,
                    note,
                    None,
                )
                .await?;
            let _ = state
                .ledger
                .bump_category_learning_weight(&idea.category, 0.15)
                .await;
            emit_companion_event(
                state,
                None,
                EventType::IdeaUpdated,
                json!({ "idea_id": idea_id, "status": "ACCEPTED" }),
            )
            .await;
            Ok(Some(IdeaActionOutcome {
                idea_id: idea.idea_id,
                status: IdeaStatus::Accepted,
                library_item_id: idea.library_item_id,
                thread_id: idea.thread_id,
                learning_created: false,
            }))
        }
        "open_chat" => {
            let tid = if let Some(existing_tid) = idea.thread_id.clone() {
                existing_tid
            } else {
                let new_tid = new_id("thr");
                let title = prune_output(&idea.title, 70);
                state
                    .ledger
                    .create_thread_with_kind(
                        &NewThread {
                            thread_id: &new_tid,
                            channel: "companion",
                            title: Some(&title),
                            pinned_slot: None,
                            autonomy_mode: AutonomyMode::Balanced,
                        },
                        ThreadKind::Side,
                        idea.space_id.as_deref(),
                    )
                    .await?;
                let seed_msg = tr!(
                    "**{}**\n\n{}\n\nIf you want, I can prepare the full material now and save it in the Library, or adjust the approach first. How do you want to go on?",
                    "**{}**\n\n{}\n\nSe quiser, já posso preparar o material completo e salvar na Library, ou ajustar a abordagem antes. Como prefere seguir?",
                    idea.title, idea.summary
                );
                let _ = state
                    .ledger
                    .append_thread_message(&NewThreadMessage {
                        thread_id: &new_tid,
                        role: ThreadRole::Assistant,
                        content: &seed_msg,
                        slot_id: None,
                        task_id: None,
                        tokens_in: 0,
                        tokens_out: 0,
                    })
                    .await;
                state
                    .ledger
                    .update_companion_idea_status(
                        idea_id,
                        idea.status,
                        None,
                        Some(&new_tid),
                        None,
                        None,
                        None,
                    )
                    .await?;
                emit_companion_event(
                    state,
                    None,
                    EventType::IdeaUpdated,
                    json!({ "idea_id": idea_id, "thread_id": new_tid }),
                )
                .await;
                new_tid
            };
            Ok(Some(IdeaActionOutcome {
                idea_id: idea.idea_id,
                status: idea.status,
                library_item_id: idea.library_item_id,
                thread_id: Some(tid),
                learning_created: false,
            }))
        }
        "snooze" => {
            let hours = snooze_hours.unwrap_or(24).clamp(1, 168);
            let until = now + hours * 3600;
            state
                .ledger
                .update_companion_idea_status(
                    idea_id,
                    IdeaStatus::Snoozed,
                    None,
                    None,
                    None,
                    note,
                    Some(until),
                )
                .await?;
            emit_companion_event(
                state,
                None,
                EventType::IdeaUpdated,
                json!({ "idea_id": idea_id, "status": "SNOOZED" }),
            )
            .await;
            Ok(Some(IdeaActionOutcome {
                idea_id: idea.idea_id,
                status: IdeaStatus::Snoozed,
                library_item_id: idea.library_item_id,
                thread_id: idea.thread_id,
                learning_created: false,
            }))
        }
        "dismiss" => {
            let clean_note = note
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| redact_for_whatsapp(&state.dlp, s));
            state
                .ledger
                .update_companion_idea_status(
                    idea_id,
                    IdeaStatus::Dismissed,
                    None,
                    None,
                    None,
                    clean_note.as_deref(),
                    None,
                )
                .await?;
            let _ = state
                .ledger
                .bump_category_learning_weight(&idea.category, -0.25)
                .await;

            let dismissals = state
                .ledger
                .count_recent_dismissals_by_category(&idea.category, now - 14 * 86_400)
                .await
                .unwrap_or(0);
            let mut learning_created = false;
            if dismissals >= 3 {
                let stmt = if let Some(ref reason) = clean_note {
                    tr!(
                        "Avoid suggesting `{}` ideas in this format (recent reason: {})",
                        "Evitar sugerir ideias de `{}` nesse formato (motivo recente: {})",
                        idea.category,
                        prune_output(reason, 90)
                    )
                } else {
                    tr!(
                        "Send fewer automatic ideas in the `{}` category (3 recent dismissals)",
                        "Reduzir frequência de ideias automáticas na categoria `{}` (3 descartes recentes)",
                        idea.category
                    )
                };
                let lid = new_id("lrn");
                if state
                    .ledger
                    .create_learning(&NewCompanionLearning {
                        learning_id: &lid,
                        kind: LearningKind::AntiPattern,
                        statement: &stmt,
                        evidence: &format!("idea:{idea_id}"),
                        category: &idea.category,
                        confidence: 0.78,
                        weight: 1.3,
                    })
                    .await
                    .is_ok()
                {
                    learning_created = true;
                    emit_companion_event(
                        state,
                        None,
                        EventType::LearningUpdated,
                        json!({ "learning_id": lid, "category": idea.category }),
                    )
                    .await;
                }
            }

            emit_companion_event(
                state,
                None,
                EventType::IdeaUpdated,
                json!({ "idea_id": idea_id, "status": "DISMISSED" }),
            )
            .await;

            Ok(Some(IdeaActionOutcome {
                idea_id: idea.idea_id,
                status: IdeaStatus::Dismissed,
                library_item_id: idea.library_item_id,
                thread_id: idea.thread_id,
                learning_created,
            }))
        }
        other => anyhow::bail!("unsupported idea action `{other}`"),
    }
}

async fn prepare_idea_in_background(state: &DaemonState, idea: nexus_ledger::CompanionIdea) {
    let objective = format!(
        "Prepare a complete draft-first deliverable for Idea `{}`:\n\
         Title: {}\n\
         Context: {}\n\
         Sources: {}\n\
         Task: {}\n\n\
         Instructions:\n\
         1. Inspect the real data with read tools (`fs.read`, `fs.search`, `whatsapp.read_chats`, `cron.list`, `memory.search`).\n\
         2. Write material ready to review, copy and approve on a phone, in the language of the title and context above.\n\
         3. NEVER send external messages or posts without approval; put the complete draft or decision sheet in your final answer.",
        idea.idea_id, idea.title, idea.summary, idea.source_refs_json, idea.action_prompt
    );

    let req = AgentRunRequest {
        existing_task_id: None,
        root_task_id: None,
        depth: 0,
        thread_id: None,
        role: "chat".to_owned(),
        explicit_slots: Vec::new(),
        objective,
        autonomy: AutonomyMode::Balanced,
        max_steps: 10,
        goal_id: idea.goal_id.clone(),
        notify_whatsapp: false,
        persist_to_thread: false,
    };

    match run_autonomous_task_boxed(state.clone(), req).await {
        Ok(out) => {
            match state.ledger.get_companion_idea(&idea.idea_id).await {
                Ok(Some(cur)) if cur.status == IdeaStatus::Preparing => {}
                Ok(_) => return,
                Err(err) => {
                    tracing::warn!(idea_id = %idea.idea_id, error = %err, "failed to re-check preparing idea status");
                }
            }
            if out.is_paused() {
                let pause_note = if let Some(ref aid) = out.waiting_approval_id {
                    tr!("Preparation paused, waiting for approval (`{aid}`).", "Preparação pausada aguardando aprovação (`{aid}`).")
                } else {
                    pick("Preparation paused before the draft was finished.", "Preparação pausada antes de concluir o rascunho.").to_owned()
                };
                let _ = state
                    .ledger
                    .update_companion_idea_status(
                        &idea.idea_id,
                        IdeaStatus::Open,
                        None,
                        None,
                        Some(&out.task_id),
                        Some(&pause_note),
                        None,
                    )
                    .await;
                if let Some(ref aid) = out.waiting_approval_id {
                    let fid = new_id("fed");
                    let _ = state
                        .ledger
                        .insert_feed_item(&NewFeedItem {
                            item_id: &fid,
                            dedup_key: None,
                            kind: FeedKind::Alert,
                            title: &tr!(
                                "Approval needed: {}",
                                "Aprovação necessária: {}",
                                prune_output(&idea.title, 70)
                            ),
                            body_md: &pause_note,
                            category: &idea.category,
                            icon_key: &idea.icon_key,
                            priority: "high",
                            linked_goal_id: idea.goal_id.as_deref(),
                            linked_idea_id: Some(&idea.idea_id),
                            linked_library_id: None,
                            linked_approval_id: Some(aid),
                            space_id: idea.space_id.as_deref(),
                        })
                        .await;
                    emit_companion_event(
                        state,
                        Some(&out.task_id),
                        EventType::FeedPublished,
                        json!({ "item_id": fid }),
                    )
                    .await;
                }
                emit_companion_event(
                    state,
                    Some(&out.task_id),
                    EventType::IdeaUpdated,
                    json!({ "idea_id": idea.idea_id, "status": "OPEN" }),
                )
                .await;
                return;
            }

            let safe_body = state
                .dlp
                .redact(&out.reply)
                .map(|r| r.text)
                .unwrap_or_else(|_| pick("[content blocked by DLP]", "[conteúdo bloqueado por DLP]").to_owned());
            let lib_id = new_id("lib");
            let summary = prune_output(safe_body.trim(), 180);
            let kind = match idea.category.as_str() {
                "content" => LibraryKind::Script,
                "sales" => LibraryKind::DecisionSheet,
                _ => LibraryKind::Draft,
            };
            let feed_note = tr!("{summary}\n\nTap to review or copy the draft.", "{summary}\n\nToque para revisar ou copiar o rascunho.");
            if let Err(e) = state
                .ledger
                .create_library_item(&NewLibraryItem {
                    item_id: &lib_id,
                    title: &idea.title,
                    kind,
                    category: &idea.category,
                    content_md: &safe_body,
                    summary: &summary,
                    source: "companion",
                    source_path: None,
                    source_hash: None,
                    status: LibraryStatus::Ready,
                    goal_id: idea.goal_id.as_deref(),
                    idea_id: Some(&idea.idea_id),
                    thread_id: idea.thread_id.as_deref(),
                    space_id: idea.space_id.as_deref(),
                })
                .await
            {
                tracing::warn!(idea_id = %idea.idea_id, error = %e, "failed to save prepared library item");
                let _ = state
                    .ledger
                    .update_companion_idea_status(
                        &idea.idea_id,
                        IdeaStatus::Open,
                        None,
                        None,
                        Some(&out.task_id),
                        Some(pick("Could not save the draft in the Library", "Falha ao salvar rascunho na Library")),
                        None,
                    )
                    .await;
                emit_companion_event(
                    state,
                    Some(&out.task_id),
                    EventType::IdeaUpdated,
                    json!({ "idea_id": idea.idea_id, "status": "OPEN" }),
                )
                .await;
                return;
            }

            match state
                .ledger
                .finish_prepared_idea(&idea.idea_id, &lib_id, &out.task_id)
                .await
            {
                Ok(true) => {}
                Ok(false) => {
                    let _ = state.ledger.delete_library_item(&lib_id).await;
                    return;
                }
                Err(e) => {
                    tracing::warn!(idea_id = %idea.idea_id, error = %e, "failed to mark prepared idea ready");
                    let _ = state.ledger.delete_library_item(&lib_id).await;
                    return;
                }
            }
            let fid = new_id("fed");
            let _ = state
                .ledger
                .insert_feed_item(&NewFeedItem {
                    item_id: &fid,
                    dedup_key: None,
                    kind: FeedKind::Insight,
                    title: &tr!("Ready in the Library: {}", "Pronto na Library: {}", prune_output(&idea.title, 70)),
                    body_md: &feed_note,
                    category: &idea.category,
                    icon_key: &idea.icon_key,
                    priority: "normal",
                    linked_goal_id: idea.goal_id.as_deref(),
                    linked_idea_id: Some(&idea.idea_id),
                    linked_library_id: Some(&lib_id),
                    linked_approval_id: None,
                    space_id: idea.space_id.as_deref(),
                })
                .await;
            emit_companion_event(
                state,
                Some(&out.task_id),
                EventType::LibraryUpdated,
                json!({ "item_id": lib_id, "idea_id": idea.idea_id }),
            )
            .await;
            emit_companion_event(
                state,
                Some(&out.task_id),
                EventType::IdeaUpdated,
                json!({ "idea_id": idea.idea_id, "status": "READY", "library_item_id": lib_id }),
            )
            .await;
            emit_companion_event(
                state,
                Some(&out.task_id),
                EventType::FeedPublished,
                json!({ "item_id": fid }),
            )
            .await;
        }
        Err(e) => {
            if let Ok(opt) = state.ledger.get_companion_idea(&idea.idea_id).await
                && opt.as_ref().is_none_or(|cur| cur.status != IdeaStatus::Preparing)
            {
                return;
            }
            tracing::warn!(idea_id = %idea.idea_id, error = %e, "background idea preparation failed");
            let err_note = tr!("Could not prepare it: {}", "Falha ao preparar: {}", prune_output(&e.to_string(), 140));
            let _ = state
                .ledger
                .update_companion_idea_status(
                    &idea.idea_id,
                    IdeaStatus::Open,
                    None,
                    None,
                    None,
                    Some(&err_note),
                    None,
                )
                .await;
            emit_companion_event(
                state,
                None,
                EventType::IdeaUpdated,
                json!({ "idea_id": idea.idea_id, "status": "OPEN" }),
            )
            .await;
        }
    }
}

/// Computes a bounded compact diff summary between two Library versions
/// so future learning passes can capture the owner's style adjustments.
pub fn compute_short_edit_diff(old: &str, new: &str) -> String {
    if old == new {
        return String::new();
    }
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let old_set: HashSet<&str> = old_lines.iter().copied().collect();
    let new_set: HashSet<&str> = new_lines.iter().copied().collect();

    let mut out = Vec::new();
    for ln in &old_lines {
        if !ln.trim().is_empty() && !new_set.contains(ln) {
            out.push(format!("- {}", ln.trim()));
        }
    }
    for ln in &new_lines {
        if !ln.trim().is_empty() && !old_set.contains(ln) {
            out.push(format!("+ {}", ln.trim()));
        }
    }
    prune_output(&out.join("\n"), MAX_EDIT_DIFF_CHARS)
}

#[derive(Debug, Deserialize)]
struct PlannedGoalPayload {
    title: String,
    description: String,
    #[serde(default)]
    next_action: String,
    #[serde(default = "default_goal_interval")]
    check_interval_secs: i64,
    #[serde(default)]
    milestones: Vec<String>,
}

fn default_goal_interval() -> i64 {
    21_600
}

pub async fn plan_goal_from_prompt(
    state: &DaemonState,
    category: &str,
    prompt: &str,
) -> anyhow::Result<String> {
    let cat = sanitize_category(category);
    let icon = default_icon_for_category(cat);
    let clean_prompt = redact_for_whatsapp(&state.dlp, prompt.trim());
    if clean_prompt.is_empty() {
        anyhow::bail!("prompt is required");
    }

    let task_id = new_id("tsk");
    let _ = state
        .ledger
        .insert_task(&NewTask {
            task_id: &task_id,
            root_task_id: &task_id,
            parent_task_id: None,
            role: "triage",
            objective: &format!("Plan goal ({cat})"),
            status: TaskStatus::Running,
            sensitivity: Sensitivity::Standard,
        })
        .await;

    let sys = "Convert the owner's goal description into strict JSON only:\n\
               { \"title\": string (max 80 chars), \"description\": string, \"next_action\": string, \"check_interval_secs\": integer (1800..86400), \"milestones\": [string] }\n\
               Write every text in the language of the owner's request.";
    let req = ChatRequest {
        system: Some(sys.to_owned()),
        messages: vec![Message::user(format!(
            "Category: {cat}\nRequest: {clean_prompt}"
        ))],
        ..ChatRequest::default()
    };

    let planned = match state
        .router
        .call(&task_id, &RouteQuery::role("triage"), &req, &mut |_| {})
        .await
    {
        Ok(resp) => serde_json::from_str::<PlannedGoalPayload>(strip_json_fences(&resp.response.text())).ok(),
        Err(_) => None,
    };
    let _ = state
        .ledger
        .update_task_status(&task_id, TaskStatus::Done)
        .await;

    let (title, description, next_action, interval, milestones_json) = match planned {
        Some(p) if !p.title.trim().is_empty() => (
            prune_output(p.title.trim(), 120),
            p.description.trim().to_owned(),
            if p.next_action.trim().is_empty() {
                pick("First automatic check-in coming soon", "Primeiro check-in automático em breve").to_owned()
            } else {
                prune_output(p.next_action.trim(), 160)
            },
            p.check_interval_secs.clamp(1_800, 86_400),
            serde_json::to_string(&p.milestones).unwrap_or_else(|_| "[]".into()),
        ),
        _ => (
            prune_output(&clean_prompt, 80),
            clean_prompt.clone(),
            pick("Active follow-up started", "Acompanhamento ativo iniciado").to_owned(),
            21_600,
            "[]".to_owned(),
        ),
    };

    let goal_id = new_id("gol");
    let now = now_secs();
    state
        .ledger
        .create_goal(&NewGoal {
            goal_id: &goal_id,
            title: &title,
            description: &description,
            project_id: None,
            thread_id: None,
            role_profile: "triage",
            check_interval_secs: interval,
            next_check_at: now + 60,
            milestones_json: &milestones_json,
            notify_whatsapp: false,
        })
        .await?;
    let _ = state
        .ledger
        .update_goal_metadata(
            &goal_id,
            Some(cat),
            Some(icon),
            Some(&next_action),
            None,
            None,
            Some(false),
        )
        .await;
    let _ = state
        .ledger
        .update_goal_progress(
            &goal_id,
            None,
            None,
            None,
            Some(pick("Goal created and being tracked.", "Objetivo criado e em acompanhamento.")),
            None,
        )
        .await;
    emit_companion_event(
        state,
        Some(&task_id),
        EventType::CompanionPulse,
        json!({ "goal_created": goal_id }),
    )
    .await;

    Ok(goal_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anti_noise_idea_validator_blocks_ungrounded_and_filler() {
        let missing_refs = ProposedIdea {
            title: "Posso organizar as respostas do projeto X".into(),
            summary: "Há 2 mensagens aguardando retorno desde ontem.".into(),
            category: "sales".into(),
            icon_key: "briefcase".into(),
            action_prompt: "Monte rascunhos de resposta".into(),
            source_refs: vec![],
            confidence: 0.8,
        };
        assert!(validate_proposed_idea(&missing_refs, 0).is_err());

        let filler = ProposedIdea {
            title: "Posso otimizar produtividade da sua semana".into(),
            summary: "Posso sugerir maneiras gerais de melhorar seus processos.".into(),
            category: "ops".into(),
            icon_key: "activity".into(),
            action_prompt: "Faça uma lista geral".into(),
            source_refs: vec!["ops_daemon:crons".into()],
            confidence: 0.8,
        };
        assert!(validate_proposed_idea(&filler, 0).is_err());

        let valid = ProposedIdea {
            title: "Posso preparar o resumo dos 2 relatórios pendentes".into(),
            summary: "Os arquivos report_06 e report_12 estão na pasta de entrada aguardando revisão.".into(),
            category: "ops".into(),
            icon_key: "activity".into(),
            action_prompt: "Leia os dois relatórios e crie uma decision sheet na Library.".into(),
            source_refs: vec!["inbox:pending_reports".into()],
            confidence: 0.9,
        };
        assert!(validate_proposed_idea(&valid, 0).is_ok());
        assert!(validate_proposed_idea(&valid, MAX_ACTIVE_IDEAS).is_err());
    }

    #[test]
    fn parses_pulse_synthesis_with_or_without_code_fence() {
        let fenced = "```json\n{\"recap\":{\"title\":\"Manhã\",\"body_md\":\"- item\",\"priority\":\"normal\"},\"goal_updates\":[],\"ideas\":[]}\n```";
        let parsed = parse_pulse_synthesis(fenced).unwrap();
        assert_eq!(parsed.recap.unwrap().title, "Manhã");
    }

    #[test]
    fn short_edit_diff_captures_added_and_removed_lines() {
        let diff = compute_short_edit_diff("Oi tudo bem!\nLinha 2", "Oi, tudo bem.\nLinha 2\nCTA?");
        assert!(diff.contains("- Oi tudo bem!"));
        assert!(diff.contains("+ Oi, tudo bem."));
        assert!(diff.contains("+ CTA?"));
    }

    #[test]
    fn redact_json_value_redacts_strings_without_breaking_json() {
        let dlp = DlpRedactor::new(nexus_protocol::DlpConfig::default());
        // Fixtures built at runtime so repo secret scanners don't flag the source.
        let fake_aws_key = format!("{}{}", "AKIA", "IOSFODNN7EXAMPLE");
        let fake_openai_key = format!("{}{}", "sk-", "proj-abcdefghijklmnopqrstuvwxyz123456");
        let input = json!({
            "summary": format!("token {fake_aws_key} aqui"),
            "nested": ["normal", format!("OPENAI_API_KEY={fake_openai_key}")],
            "count": 2
        });
        let red = redact_json_value(&dlp, &input).unwrap();
        let serialized = red.to_string();
        assert!(serde_json::from_str::<Value>(&serialized).is_ok());
        assert!(!serialized.contains(&fake_aws_key));
        assert!(!serialized.contains("abcdefghijklmnopqrstuvwxyz"));
        assert_eq!(red["count"], 2);
    }
}
