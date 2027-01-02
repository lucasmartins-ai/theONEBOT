//! SQLite WAL event ledger: connection pool, migrations and typed access.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nexus_protocol::{
    ApprovalDecision, AutonomyMode, CircuitState, CronKind, EventType, FeedKind, GoalStatus,
    IdeaStatus, LearningKind, LibraryKind, LibraryStatus, ProviderKind, Sensitivity, TaskStatus,
    ThreadKind, ThreadRole, TriggerKind,
};
use sqlx::Row;
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteRow,
    SqliteSynchronous,
};

pub mod swarm;

pub use sqlx::Error;
pub use swarm::{
    NewSwarm, NewSwarmMessage, NewSwarmNode, SwarmMessageRecord, SwarmNodeRecord, SwarmRecord,
};
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone)]
pub struct Ledger {
    pool: SqlitePool,
    events_tx: Arc<tokio::sync::watch::Sender<u64>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewTask<'a> {
    pub task_id: &'a str,
    pub root_task_id: &'a str,
    pub parent_task_id: Option<&'a str>,
    pub role: &'a str,
    pub objective: &'a str,
    pub status: TaskStatus,
    pub sensitivity: Sensitivity,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    pub task_id: String,
    pub root_task_id: String,
    pub parent_task_id: Option<String>,
    pub project_id: Option<String>,
    pub role: String,
    pub objective: String,
    pub assigned_slot: Option<String>,
    pub author_family: Option<String>,
    pub status: TaskStatus,
    pub sensitivity: Sensitivity,
    pub depth: i64,
    pub worktree_path: Option<String>,
    pub branch_name: Option<String>,
    pub review_round: i64,
    pub budget_usd: Option<f64>,
    pub spent_usd: f64,
    pub checkpoint_json: Option<String>,
    pub resume_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub seq_id: i64,
    pub task_id: String,
    pub event_type: EventType,
    pub payload_json: String,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub created_at: i64,
}

/// One `slot_health` row.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotHealth {
    pub slot_id: String,
    pub provider_kind: ProviderKind,
    pub model_family: String,
    pub circuit_state: CircuitState,
    pub cooldown_until: Option<i64>,
    pub failure_streak: i64,
    pub spent_today_usd: f64,
    pub daily_cap_usd: Option<f64>,
    pub last_error: Option<String>,
    pub last_used_at: Option<i64>,
    pub updated_at: i64,
}

/// Rolling 5h and 24h usage counters for one slot (for quota dilution & telemetry).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SlotUsageWindow {
    pub slot_id: String,
    pub quota_pool: String,
    pub calls_5h: u64,
    pub tokens_5h: u64,
    pub calls_24h: u64,
    pub tokens_24h: u64,
    pub cost_24h_usd: f64,
}

/// Rolling 5h and 24h usage counters aggregated across an upstream `quota_pool`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PoolUsageWindow {
    pub quota_pool: String,
    pub calls_5h: u64,
    pub tokens_5h: u64,
    pub calls_24h: u64,
    pub tokens_24h: u64,
    pub cost_24h_usd: f64,
}

/// Aggregated token & cache usage totals over a rolling window.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TokenWindowTotals {
    pub calls: u64,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub cache_read_tokens: u64,
    /// Prompt-cache write tokens (`cache_creation_input_tokens`), recorded since
    /// migration 0008; older rows contribute 0.
    pub cache_write_tokens: u64,
    pub cost_usd: f64,
}

/// Breakdown of 0-token script crons versus LLM-backed agent crons.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CronEconomySummary {
    pub script_total: u64,
    pub script_enabled: u64,
    pub agent_total: u64,
    pub agent_enabled: u64,
    pub zero_token_runs_24h: u64,
}

/// Snapshot powering `GET /api/v1/telemetry/tokens`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TokenTelemetrySummary {
    pub window_24h: TokenWindowTotals,
    pub window_7d: TokenWindowTotals,
    pub crons: CronEconomySummary,
}

/// One conversation thread (channel- and provider-agnostic).
#[derive(Debug, Clone, PartialEq)]
pub struct Thread {
    pub thread_id: String,
    pub channel: String,
    pub title: Option<String>,
    pub pinned_slot: Option<String>,
    pub summary: String,
    pub summary_through_seq: i64,
    pub autonomy_mode: AutonomyMode,
    pub thread_kind: ThreadKind,
    pub space_id: Option<String>,
    pub pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewThread<'a> {
    pub thread_id: &'a str,
    pub channel: &'a str,
    pub title: Option<&'a str>,
    pub pinned_slot: Option<&'a str>,
    pub autonomy_mode: AutonomyMode,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThreadMessage {
    pub msg_id: i64,
    pub thread_id: String,
    pub role: ThreadRole,
    pub content: String,
    pub slot_id: Option<String>,
    pub task_id: Option<String>,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewThreadMessage<'a> {
    pub thread_id: &'a str,
    pub role: ThreadRole,
    pub content: &'a str,
    pub slot_id: Option<&'a str>,
    pub task_id: Option<&'a str>,
    pub tokens_in: u64,
    pub tokens_out: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MemoryDoc {
    pub doc_id: String,
    pub scope: String,
    pub source_path: Option<String>,
    pub title: String,
    pub mtime_secs: i64,
    pub content_hash: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewMemoryDoc<'a> {
    pub doc_id: &'a str,
    pub scope: &'a str,
    pub source_path: Option<&'a str>,
    pub title: &'a str,
    pub content: &'a str,
    pub mtime_secs: i64,
    pub content_hash: &'a str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MemoryHit {
    pub doc_id: String,
    pub scope: String,
    pub title: String,
    pub snippet: String,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Approval {
    pub approval_id: String,
    pub task_id: String,
    pub tool_name: String,
    pub action_summary: String,
    pub args_redacted: String,
    pub risk_reason: String,
    pub decision: ApprovalDecision,
    pub decided_via: Option<String>,
    pub created_at: i64,
    pub decided_at: Option<i64>,
    pub payload_json: Option<String>,
    pub execution_status: String,
    pub execution_result: Option<String>,
    pub executed_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AutonomyGrant {
    pub grant_id: String,
    pub thread_id: String,
    pub scope_pattern: String,
    pub expires_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Goal {
    pub goal_id: String,
    pub title: String,
    pub description: String,
    pub status: GoalStatus,
    pub project_id: Option<String>,
    pub thread_id: Option<String>,
    pub role_profile: String,
    pub check_interval_secs: i64,
    pub next_check_at: i64,
    pub last_check_at: Option<i64>,
    pub milestones_json: String,
    pub state_json: String,
    pub last_summary: Option<String>,
    pub notify_whatsapp: bool,
    pub category: String,
    pub icon_key: String,
    pub next_action: Option<String>,
    pub library_item_id: Option<String>,
    pub space_id: Option<String>,
    pub pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewGoal<'a> {
    pub goal_id: &'a str,
    pub title: &'a str,
    pub description: &'a str,
    pub project_id: Option<&'a str>,
    pub thread_id: Option<&'a str>,
    pub role_profile: &'a str,
    pub check_interval_secs: i64,
    pub next_check_at: i64,
    pub milestones_json: &'a str,
    pub notify_whatsapp: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    pub trigger_id: String,
    pub name: String,
    pub kind: TriggerKind,
    pub config_json: String,
    pub action_prompt: String,
    pub role_profile: String,
    pub goal_id: Option<String>,
    pub cooldown_secs: i64,
    pub last_fired_at: Option<i64>,
    pub last_fingerprint: Option<String>,
    pub enabled: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewTrigger<'a> {
    pub trigger_id: &'a str,
    pub name: &'a str,
    pub kind: TriggerKind,
    pub config_json: &'a str,
    pub action_prompt: &'a str,
    pub role_profile: &'a str,
    pub goal_id: Option<&'a str>,
    pub cooldown_secs: i64,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SignalSnapshot {
    pub source_key: String,
    pub fingerprint: String,
    pub payload_json: String,
    pub item_count: i64,
    pub status: String,
    pub collected_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Space {
    pub space_id: String,
    pub name: String,
    pub icon_key: String,
    pub description: String,
    pub instructions: String,
    pub sort_order: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompanionIdea {
    pub idea_id: String,
    pub fingerprint: String,
    pub title: String,
    pub summary: String,
    pub category: String,
    pub icon_key: String,
    pub action_prompt: String,
    pub source_refs_json: String,
    pub confidence: f64,
    pub status: IdeaStatus,
    pub library_item_id: Option<String>,
    pub thread_id: Option<String>,
    pub goal_id: Option<String>,
    pub space_id: Option<String>,
    pub task_id: Option<String>,
    pub feedback_note: Option<String>,
    pub snoozed_until: Option<i64>,
    pub expires_at: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewCompanionIdea<'a> {
    pub idea_id: &'a str,
    pub fingerprint: &'a str,
    pub title: &'a str,
    pub summary: &'a str,
    pub category: &'a str,
    pub icon_key: &'a str,
    pub action_prompt: &'a str,
    pub source_refs_json: &'a str,
    pub confidence: f64,
    pub goal_id: Option<&'a str>,
    pub space_id: Option<&'a str>,
    pub expires_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FeedItem {
    pub item_id: String,
    pub dedup_key: Option<String>,
    pub kind: FeedKind,
    pub title: String,
    pub body_md: String,
    pub category: String,
    pub icon_key: String,
    pub priority: String,
    pub linked_goal_id: Option<String>,
    pub linked_idea_id: Option<String>,
    pub linked_library_id: Option<String>,
    pub linked_approval_id: Option<String>,
    pub space_id: Option<String>,
    pub read_at: Option<i64>,
    pub pinned: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewFeedItem<'a> {
    pub item_id: &'a str,
    pub dedup_key: Option<&'a str>,
    pub kind: FeedKind,
    pub title: &'a str,
    pub body_md: &'a str,
    pub category: &'a str,
    pub icon_key: &'a str,
    pub priority: &'a str,
    pub linked_goal_id: Option<&'a str>,
    pub linked_idea_id: Option<&'a str>,
    pub linked_library_id: Option<&'a str>,
    pub linked_approval_id: Option<&'a str>,
    pub space_id: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LibraryItem {
    pub item_id: String,
    pub title: String,
    pub kind: LibraryKind,
    pub category: String,
    pub content_md: String,
    pub summary: String,
    pub source: String,
    pub source_path: Option<String>,
    pub source_hash: Option<String>,
    pub status: LibraryStatus,
    pub goal_id: Option<String>,
    pub idea_id: Option<String>,
    pub thread_id: Option<String>,
    pub space_id: Option<String>,
    pub pinned: bool,
    pub last_edited_diff: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// `source` of Library items copied in by the signals script, as listed in the CHECK of
/// migration 0007.
pub const LIBRARY_SOURCE_MIRROR: &str = "external";

#[derive(Debug, Clone, PartialEq)]
pub struct NewLibraryItem<'a> {
    pub item_id: &'a str,
    pub title: &'a str,
    pub kind: LibraryKind,
    pub category: &'a str,
    pub content_md: &'a str,
    pub summary: &'a str,
    pub source: &'a str,
    pub source_path: Option<&'a str>,
    pub source_hash: Option<&'a str>,
    pub status: LibraryStatus,
    pub goal_id: Option<&'a str>,
    pub idea_id: Option<&'a str>,
    pub thread_id: Option<&'a str>,
    pub space_id: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompanionLearning {
    pub learning_id: String,
    pub kind: LearningKind,
    pub statement: String,
    pub evidence: String,
    pub category: String,
    pub confidence: f64,
    pub weight: f64,
    pub active: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewCompanionLearning<'a> {
    pub learning_id: &'a str,
    pub kind: LearningKind,
    pub statement: &'a str,
    pub evidence: &'a str,
    pub category: &'a str,
    pub confidence: f64,
    pub weight: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentMessage {
    pub msg_id: i64,
    pub root_task_id: String,
    pub from_task_id: String,
    pub to_task_id: Option<String>,
    pub topic: String,
    pub content: String,
    pub artifacts_json: String,
    pub read_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewAgentMessage<'a> {
    pub root_task_id: &'a str,
    pub from_task_id: &'a str,
    pub to_task_id: Option<&'a str>,
    pub topic: &'a str,
    pub content: &'a str,
    pub artifacts_json: &'a str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewApproval<'a> {
    pub approval_id: &'a str,
    pub task_id: &'a str,
    pub tool_name: &'a str,
    pub action_summary: &'a str,
    pub args_redacted: &'a str,
    pub risk_reason: &'a str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CronJob {
    pub cron_id: String,
    pub name: String,
    pub kind: CronKind,
    pub schedule_expr: String,
    pub timezone: String,
    pub project_id: Option<String>,
    pub role_profile: String,
    pub prompt_template: String,
    pub script_path: Option<String>,
    pub working_dir: Option<String>,
    pub sensitivity: Sensitivity,
    pub missed_policy: String,
    pub last_run_key: Option<String>,
    pub last_status: Option<String>,
    pub last_output_preview: Option<String>,
    pub last_run_at: Option<i64>,
    pub next_run_at: i64,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UpsertCronJob<'a> {
    pub cron_id: &'a str,
    pub name: &'a str,
    pub kind: CronKind,
    pub schedule_expr: &'a str,
    pub timezone: &'a str,
    pub project_id: Option<&'a str>,
    pub role_profile: &'a str,
    pub prompt_template: &'a str,
    pub script_path: Option<&'a str>,
    pub working_dir: Option<&'a str>,
    pub sensitivity: Sensitivity,
    pub missed_policy: &'a str,
    pub next_run_at: i64,
    pub enabled: bool,
}

/// Static slot attributes mirrored into `slot_health` by [`Ledger::sync_slot`].
#[derive(Debug, Clone, PartialEq)]
pub struct SlotRow<'a> {
    pub slot_id: &'a str,
    pub provider_kind: ProviderKind,
    pub model_family: &'a str,
    pub daily_cap_usd: Option<f64>,
}

/// One deduplicated proactive notification pushed to the owner's WhatsApp self-chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhatsAppOutboundEntry {
    pub id: i64,
    pub source: String,
    pub text: String,
    pub repeat_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Inputs of [`Ledger::record_cooldown`]; all durations in seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct CooldownPolicy {
    /// Provider-sent `Retry-After`; wins over backoff when present.
    pub retry_after: Option<u64>,
    pub retry_after_cap: u64,
    /// Backoff is `base << (new_streak - 1)`, capped at `backoff_cap`.
    pub base: u64,
    pub backoff_cap: u64,
}

macro_rules! task_columns {
    () => {
        "task_id, root_task_id, parent_task_id, project_id, role, objective, \
         assigned_slot, author_family, status, sensitivity, depth, worktree_path, \
         branch_name, review_round, budget_usd, spent_usd, checkpoint_json, \
         resume_at, created_at, updated_at"
    };
}

fn task_from_row(r: &SqliteRow) -> Result<Task> {
    Ok(Task {
        task_id: r.try_get("task_id")?,
        root_task_id: r.try_get("root_task_id")?,
        parent_task_id: r.try_get("parent_task_id")?,
        project_id: r.try_get("project_id")?,
        role: r.try_get("role")?,
        objective: r.try_get("objective")?,
        assigned_slot: r.try_get("assigned_slot")?,
        author_family: r.try_get("author_family")?,
        status: decode(r, "status")?,
        sensitivity: decode(r, "sensitivity")?,
        depth: r.try_get("depth")?,
        worktree_path: r.try_get("worktree_path")?,
        branch_name: r.try_get("branch_name")?,
        review_round: r.try_get("review_round")?,
        budget_usd: r.try_get("budget_usd")?,
        spent_usd: r.try_get("spent_usd")?,
        checkpoint_json: r.try_get("checkpoint_json")?,
        resume_at: r.try_get("resume_at")?,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
    })
}

macro_rules! slot_columns {
    () => {
        "slot_id, provider_kind, model_family, circuit_state, cooldown_until, \
         failure_streak, spent_today_usd, daily_cap_usd, last_error, last_used_at, updated_at"
    };
}

fn slot_from_row(r: &SqliteRow) -> Result<SlotHealth> {
    Ok(SlotHealth {
        slot_id: r.try_get("slot_id")?,
        provider_kind: decode(r, "provider_kind")?,
        model_family: r.try_get("model_family")?,
        circuit_state: decode(r, "circuit_state")?,
        cooldown_until: r.try_get("cooldown_until")?,
        failure_streak: r.try_get("failure_streak")?,
        spent_today_usd: r.try_get("spent_today_usd")?,
        daily_cap_usd: r.try_get("daily_cap_usd")?,
        last_error: r.try_get("last_error")?,
        last_used_at: r.try_get("last_used_at")?,
        updated_at: r.try_get("updated_at")?,
    })
}

fn thread_from_row(r: &SqliteRow) -> Result<Thread> {
    let pinned_i: i64 = r.try_get("pinned")?;
    Ok(Thread {
        thread_id: r.try_get("thread_id")?,
        channel: r.try_get("channel")?,
        title: r.try_get("title")?,
        pinned_slot: r.try_get("pinned_slot")?,
        summary: r.try_get("summary")?,
        summary_through_seq: r.try_get("summary_through_seq")?,
        autonomy_mode: decode(r, "autonomy_mode")?,
        thread_kind: decode(r, "thread_kind")?,
        space_id: r.try_get("space_id")?,
        pinned: pinned_i != 0,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
    })
}

fn thread_message_from_row(r: &SqliteRow) -> Result<ThreadMessage> {
    Ok(ThreadMessage {
        msg_id: r.try_get("msg_id")?,
        thread_id: r.try_get("thread_id")?,
        role: decode(r, "role")?,
        content: r.try_get("content")?,
        slot_id: r.try_get("slot_id")?,
        task_id: r.try_get("task_id")?,
        tokens_in: r.try_get("tokens_in")?,
        tokens_out: r.try_get("tokens_out")?,
        created_at: r.try_get("created_at")?,
    })
}

fn memory_doc_from_row(r: &SqliteRow) -> Result<MemoryDoc> {
    Ok(MemoryDoc {
        doc_id: r.try_get("doc_id")?,
        scope: r.try_get("scope")?,
        source_path: r.try_get("source_path")?,
        title: r.try_get("title")?,
        mtime_secs: r.try_get("mtime_secs")?,
        content_hash: r.try_get("content_hash")?,
        updated_at: r.try_get("updated_at")?,
    })
}

macro_rules! approval_columns {
    () => {
        "approval_id, task_id, tool_name, action_summary, args_redacted, risk_reason, \
         decision, decided_via, created_at, decided_at, payload_json, execution_status, \
         execution_result, executed_at"
    };
}

fn approval_from_row(r: &SqliteRow) -> Result<Approval> {
    Ok(Approval {
        approval_id: r.try_get("approval_id")?,
        task_id: r.try_get("task_id")?,
        tool_name: r.try_get("tool_name")?,
        action_summary: r.try_get("action_summary")?,
        args_redacted: r.try_get("args_redacted")?,
        risk_reason: r.try_get("risk_reason")?,
        decision: decode(r, "decision")?,
        decided_via: r.try_get("decided_via")?,
        created_at: r.try_get("created_at")?,
        decided_at: r.try_get("decided_at")?,
        payload_json: r.try_get("payload_json")?,
        execution_status: r.try_get("execution_status")?,
        execution_result: r.try_get("execution_result")?,
        executed_at: r.try_get("executed_at")?,
    })
}

fn goal_from_row(r: &SqliteRow) -> Result<Goal> {
    let notify_i: i64 = r.try_get("notify_whatsapp")?;
    let pinned_i: i64 = r.try_get("pinned")?;
    Ok(Goal {
        goal_id: r.try_get("goal_id")?,
        title: r.try_get("title")?,
        description: r.try_get("description")?,
        status: decode(r, "status")?,
        project_id: r.try_get("project_id")?,
        thread_id: r.try_get("thread_id")?,
        role_profile: r.try_get("role_profile")?,
        check_interval_secs: r.try_get("check_interval_secs")?,
        next_check_at: r.try_get("next_check_at")?,
        last_check_at: r.try_get("last_check_at")?,
        milestones_json: r.try_get("milestones_json")?,
        state_json: r.try_get("state_json")?,
        last_summary: r.try_get("last_summary")?,
        notify_whatsapp: notify_i != 0,
        category: r.try_get("category")?,
        icon_key: r.try_get("icon_key")?,
        next_action: r.try_get("next_action")?,
        library_item_id: r.try_get("library_item_id")?,
        space_id: r.try_get("space_id")?,
        pinned: pinned_i != 0,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
    })
}

fn companion_idea_from_row(r: &SqliteRow) -> Result<CompanionIdea> {
    Ok(CompanionIdea {
        idea_id: r.try_get("idea_id")?,
        fingerprint: r.try_get("fingerprint")?,
        title: r.try_get("title")?,
        summary: r.try_get("summary")?,
        category: r.try_get("category")?,
        icon_key: r.try_get("icon_key")?,
        action_prompt: r.try_get("action_prompt")?,
        source_refs_json: r.try_get("source_refs_json")?,
        confidence: r.try_get("confidence")?,
        status: decode(r, "status")?,
        library_item_id: r.try_get("library_item_id")?,
        thread_id: r.try_get("thread_id")?,
        goal_id: r.try_get("goal_id")?,
        space_id: r.try_get("space_id")?,
        task_id: r.try_get("task_id")?,
        feedback_note: r.try_get("feedback_note")?,
        snoozed_until: r.try_get("snoozed_until")?,
        expires_at: r.try_get("expires_at")?,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
    })
}

fn feed_item_from_row(r: &SqliteRow) -> Result<FeedItem> {
    let pinned_i: i64 = r.try_get("pinned")?;
    Ok(FeedItem {
        item_id: r.try_get("item_id")?,
        dedup_key: r.try_get("dedup_key")?,
        kind: decode(r, "kind")?,
        title: r.try_get("title")?,
        body_md: r.try_get("body_md")?,
        category: r.try_get("category")?,
        icon_key: r.try_get("icon_key")?,
        priority: r.try_get("priority")?,
        linked_goal_id: r.try_get("linked_goal_id")?,
        linked_idea_id: r.try_get("linked_idea_id")?,
        linked_library_id: r.try_get("linked_library_id")?,
        linked_approval_id: r.try_get("linked_approval_id")?,
        space_id: r.try_get("space_id")?,
        read_at: r.try_get("read_at")?,
        pinned: pinned_i != 0,
        created_at: r.try_get("created_at")?,
    })
}

fn library_item_from_row(r: &SqliteRow) -> Result<LibraryItem> {
    let pinned_i: i64 = r.try_get("pinned")?;
    Ok(LibraryItem {
        item_id: r.try_get("item_id")?,
        title: r.try_get("title")?,
        kind: decode(r, "kind")?,
        category: r.try_get("category")?,
        content_md: r.try_get("content_md")?,
        summary: r.try_get("summary")?,
        source: r.try_get("source")?,
        source_path: r.try_get("source_path")?,
        source_hash: r.try_get("source_hash")?,
        status: decode(r, "status")?,
        goal_id: r.try_get("goal_id")?,
        idea_id: r.try_get("idea_id")?,
        thread_id: r.try_get("thread_id")?,
        space_id: r.try_get("space_id")?,
        pinned: pinned_i != 0,
        last_edited_diff: r.try_get("last_edited_diff")?,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
    })
}

fn learning_from_row(r: &SqliteRow) -> Result<CompanionLearning> {
    let active_i: i64 = r.try_get("active")?;
    Ok(CompanionLearning {
        learning_id: r.try_get("learning_id")?,
        kind: decode(r, "kind")?,
        statement: r.try_get("statement")?,
        evidence: r.try_get("evidence")?,
        category: r.try_get("category")?,
        confidence: r.try_get("confidence")?,
        weight: r.try_get("weight")?,
        active: active_i != 0,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
    })
}

fn trigger_from_row(r: &SqliteRow) -> Result<Trigger> {
    let enabled_i: i64 = r.try_get("enabled")?;
    Ok(Trigger {
        trigger_id: r.try_get("trigger_id")?,
        name: r.try_get("name")?,
        kind: decode(r, "kind")?,
        config_json: r.try_get("config_json")?,
        action_prompt: r.try_get("action_prompt")?,
        role_profile: r.try_get("role_profile")?,
        goal_id: r.try_get("goal_id")?,
        cooldown_secs: r.try_get("cooldown_secs")?,
        last_fired_at: r.try_get("last_fired_at")?,
        last_fingerprint: r.try_get("last_fingerprint")?,
        enabled: enabled_i != 0,
        created_at: r.try_get("created_at")?,
    })
}

fn agent_message_from_row(r: &SqliteRow) -> Result<AgentMessage> {
    Ok(AgentMessage {
        msg_id: r.try_get("msg_id")?,
        root_task_id: r.try_get("root_task_id")?,
        from_task_id: r.try_get("from_task_id")?,
        to_task_id: r.try_get("to_task_id")?,
        topic: r.try_get("topic")?,
        content: r.try_get("content")?,
        artifacts_json: r.try_get("artifacts_json")?,
        read_at: r.try_get("read_at")?,
        created_at: r.try_get("created_at")?,
    })
}

fn cron_from_row(r: &SqliteRow) -> Result<CronJob> {
    let enabled_i: i64 = r.try_get("enabled")?;
    Ok(CronJob {
        cron_id: r.try_get("cron_id")?,
        name: r.try_get("name")?,
        kind: decode(r, "kind")?,
        schedule_expr: r.try_get("schedule_expr")?,
        timezone: r.try_get("timezone")?,
        project_id: r.try_get("project_id")?,
        role_profile: r.try_get("role_profile")?,
        prompt_template: r.try_get("prompt_template")?,
        script_path: r.try_get("script_path")?,
        working_dir: r.try_get("working_dir")?,
        sensitivity: decode(r, "sensitivity")?,
        missed_policy: r.try_get("missed_policy")?,
        last_run_key: r.try_get("last_run_key")?,
        last_status: r.try_get("last_status")?,
        last_output_preview: r.try_get("last_output_preview")?,
        last_run_at: r.try_get("last_run_at")?,
        next_run_at: r.try_get("next_run_at")?,
        enabled: enabled_i != 0,
    })
}

fn clamp_i64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn decode<T: std::str::FromStr>(row: &SqliteRow, col: &str) -> Result<T>
where
    T::Err: std::error::Error + Send + Sync + 'static,
{
    row.try_get::<String, _>(col)?
        .parse()
        .map_err(|e| Error::Decode(Box::new(e)))
}

impl Ledger {
    /// Opens (or creates) the database at `path` and applies pending migrations.
    /// The PRAGMAs from ARCHITECTURE §2.3 are set on every pooled connection.
    pub async fn open(path: impl AsRef<Path>) -> Result<Self> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_millis(5000))
            .pragma("temp_store", "MEMORY");
        let pool = SqlitePoolOptions::new().connect_with(options).await?;
        let mut migrator = sqlx::migrate!();
        // Databases from older builds applied migrations that no longer ship.
        migrator.set_ignore_missing(true);
        migrator.run(&pool).await?;
        let (events_tx, _) = tokio::sync::watch::channel(0u64);
        Ok(Self {
            pool,
            events_tx: Arc::new(events_tx),
        })
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Subscribes to immediate wakeups whenever a new row is written to `events`.
    pub fn subscribe_events(&self) -> tokio::sync::watch::Receiver<u64> {
        self.events_tx.subscribe()
    }

    fn notify_events(&self) {
        self.events_tx.send_modify(|v| *v = v.wrapping_add(1));
    }

    pub async fn insert_task(&self, task: &NewTask<'_>) -> Result<()> {
        let ts = now();
        sqlx::query(
            "INSERT INTO tasks (task_id, root_task_id, parent_task_id, role, objective, status, sensitivity, depth, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, COALESCE((SELECT depth + 1 FROM tasks WHERE task_id = ?), 0), ?, ?)",
        )
        .bind(task.task_id)
        .bind(task.root_task_id)
        .bind(task.parent_task_id)
        .bind(task.role)
        .bind(task.objective)
        .bind(task.status.as_str())
        .bind(task.sensitivity.as_str())
        .bind(task.parent_task_id)
        .bind(ts)
        .bind(ts)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_task(&self, task_id: &str) -> Result<Option<Task>> {
        let row = sqlx::query(concat!(
            "SELECT ",
            task_columns!(),
            " FROM tasks WHERE task_id = ?"
        ))
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(task_from_row).transpose()
    }

    /// Returns whether the task exists.
    pub async fn update_task_status(&self, task_id: &str, status: TaskStatus) -> Result<bool> {
        let done = sqlx::query("UPDATE tasks SET status = ?, updated_at = ? WHERE task_id = ?")
            .bind(status.as_str())
            .bind(now())
            .bind(task_id)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Updates `tasks.status` unless the task has already been `CANCELLED`.
    pub async fn update_task_status_unless_cancelled(
        &self,
        task_id: &str,
        status: TaskStatus,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE tasks SET status = ?, updated_at = ? WHERE task_id = ? AND status != 'CANCELLED'",
        )
        .bind(status.as_str())
        .bind(now())
        .bind(task_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn set_task_project_and_budget(
        &self,
        task_id: &str,
        project_id: Option<&str>,
        budget_usd: Option<f64>,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE tasks SET project_id = ?, budget_usd = ?, updated_at = ? WHERE task_id = ?",
        )
        .bind(project_id)
        .bind(budget_usd)
        .bind(now())
        .bind(task_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn update_task_execution(
        &self,
        task_id: &str,
        assigned_slot: Option<&str>,
        author_family: Option<&str>,
        worktree_path: Option<&str>,
        branch_name: Option<&str>,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE tasks
             SET assigned_slot = COALESCE(?, assigned_slot),
                 author_family = COALESCE(?, author_family),
                 worktree_path = COALESCE(?, worktree_path),
                 branch_name = COALESCE(?, branch_name),
                 updated_at = ?
             WHERE task_id = ?",
        )
        .bind(assigned_slot)
        .bind(author_family)
        .bind(worktree_path)
        .bind(branch_name)
        .bind(now())
        .bind(task_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn save_task_checkpoint(
        &self,
        task_id: &str,
        status: TaskStatus,
        review_round: i64,
        checkpoint_json: &str,
        resume_at: Option<i64>,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE tasks
             SET status = ?, review_round = ?, checkpoint_json = ?, resume_at = ?, updated_at = ?
             WHERE task_id = ? AND status != 'CANCELLED'",
        )
        .bind(status.as_str())
        .bind(review_round)
        .bind(checkpoint_json)
        .bind(resume_at)
        .bind(now())
        .bind(task_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Updates `checkpoint_json` on a task only while it is still `RUNNING`,
    /// without altering `status` or `resume_at`. Safe for async callbacks
    /// (`session_bound`) that can race with task finalization.
    pub async fn set_running_task_checkpoint(
        &self,
        task_id: &str,
        checkpoint_json: &str,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE tasks
             SET checkpoint_json = ?, updated_at = ?
             WHERE task_id = ? AND status = 'RUNNING'",
        )
        .bind(checkpoint_json)
        .bind(now())
        .bind(task_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Transitions a task from `RUNNING` to `status` with a resume checkpoint.
    /// Refuses rows that already finalized (`DONE`, `FAILED`, `CANCELLED`) so
    /// graceful shutdown never resurrects a finished turn.
    pub async fn park_running_task_checkpoint(
        &self,
        task_id: &str,
        status: TaskStatus,
        review_round: i64,
        checkpoint_json: &str,
        resume_at: Option<i64>,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE tasks
             SET status = ?, review_round = ?, checkpoint_json = ?, resume_at = ?, updated_at = ?
             WHERE task_id = ? AND status = 'RUNNING'",
        )
        .bind(status.as_str())
        .bind(review_round)
        .bind(checkpoint_json)
        .bind(resume_at)
        .bind(now())
        .bind(task_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn list_child_tasks(&self, parent_task_id: &str) -> Result<Vec<Task>> {
        sqlx::query(concat!(
            "SELECT ",
            task_columns!(),
            " FROM tasks WHERE parent_task_id = ? ORDER BY created_at ASC"
        ))
        .bind(parent_task_id)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(task_from_row)
        .collect()
    }

    pub async fn list_tasks_by_root(&self, root_task_id: &str) -> Result<Vec<Task>> {
        sqlx::query(concat!(
            "SELECT ",
            task_columns!(),
            " FROM tasks WHERE root_task_id = ? ORDER BY depth ASC, created_at ASC"
        ))
        .bind(root_task_id)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(task_from_row)
        .collect()
    }

    /// Tasks that were mid-flight across a crash/reboot (`RUNNING`) or whose
    /// quota suspension window (`SUSPENDED_QUOTA`) has now elapsed.
    ///
    /// Checkpoint-less `SUSPENDED_QUOTA` swarm workers are excluded: the swarm
    /// runner owns them (switch model / retry), and the generic sweep would
    /// otherwise fail them as "unrecoverable" seconds after the quota pause.
    pub async fn list_recoverable_tasks(&self, now: i64) -> Result<Vec<Task>> {
        sqlx::query(concat!(
            "SELECT ",
            task_columns!(),
            " FROM tasks
              WHERE status = 'RUNNING'
                 OR (status = 'SUSPENDED_QUOTA' AND COALESCE(resume_at, 0) <= ?
                     AND NOT (checkpoint_json IS NULL
                              AND task_id IN (SELECT task_id FROM swarm_nodes)))
              ORDER BY created_at ASC"
        ))
        .bind(now)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(task_from_row)
        .collect()
    }

    /// Atomically claims a due `SUSPENDED_QUOTA` task so concurrent wakeup
    /// sweeps can never spawn two workers on the same worktree.
    pub async fn claim_suspended_task(&self, task_id: &str, now: i64) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE tasks
             SET status = 'RUNNING', resume_at = NULL, updated_at = ?
             WHERE task_id = ?
               AND status = 'SUSPENDED_QUOTA'
               AND COALESCE(resume_at, 0) <= ?",
        )
        .bind(now)
        .bind(task_id)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Atomically claims a due `SUSPENDED_QUOTA` task only if its stored
    /// `checkpoint_json` matches `expected_checkpoint`, preventing ABA replays.
    pub async fn claim_suspended_task_matching(
        &self,
        task_id: &str,
        expected_checkpoint: &str,
        now: i64,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE tasks
             SET status = 'RUNNING', resume_at = NULL, updated_at = ?
             WHERE task_id = ?
               AND status = 'SUSPENDED_QUOTA'
               AND checkpoint_json = ?
               AND COALESCE(resume_at, 0) <= ?",
        )
        .bind(now)
        .bind(task_id)
        .bind(expected_checkpoint)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Atomically fails a due unrecoverable `SUSPENDED_QUOTA` task without an
    /// intermediate `RUNNING` state that could be orphaned on crash.
    pub async fn fail_suspended_task(&self, task_id: &str, now: i64) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE tasks
             SET status = 'FAILED', resume_at = NULL, updated_at = ?
             WHERE task_id = ?
               AND status = 'SUSPENDED_QUOTA'
               AND COALESCE(resume_at, 0) <= ?",
        )
        .bind(now)
        .bind(task_id)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Transitions a `QUEUED` task to `RUNNING` (or confirms an already `RUNNING`
    /// task) without resurrecting `CANCELLED` or terminal tasks.
    pub async fn ensure_task_running(&self, task_id: &str) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE tasks
             SET status = 'RUNNING', updated_at = ?
             WHERE task_id = ? AND status IN ('QUEUED', 'RUNNING')",
        )
        .bind(now())
        .bind(task_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Tasks currently paused in `WAITING_CHILDREN` waiting for delegated sub-agents.
    pub async fn list_waiting_children_tasks(&self) -> Result<Vec<Task>> {
        sqlx::query(concat!(
            "SELECT ",
            task_columns!(),
            " FROM tasks WHERE status = 'WAITING_CHILDREN' ORDER BY created_at ASC"
        ))
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(task_from_row)
        .collect()
    }

    /// Atomically claims a `WAITING_CHILDREN` parent task to resume it once all
    /// pending children reach a terminal status, binding the CAS to `expected_checkpoint`
    /// so concurrent triggers cannot replay an obsolete checkpoint (ABA-safe).
    pub async fn claim_waiting_children_task(
        &self,
        task_id: &str,
        expected_checkpoint: &str,
        now: i64,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE tasks
             SET status = 'RUNNING', updated_at = ?
             WHERE task_id = ?
               AND status = 'WAITING_CHILDREN'
               AND checkpoint_json = ?",
        )
        .bind(now)
        .bind(task_id)
        .bind(expected_checkpoint)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Atomically writes the `WAITING_APPROVAL` checkpoint, creates the Tier 2
    /// `approvals` row (with optional resumable `payload_json`), and records
    /// `APPROVAL_REQ` in one SQLite transaction.
    /// Returns `Ok(false)` without committing if the task was already `CANCELLED`.
    pub async fn save_checkpoint_with_approval(
        &self,
        task_id: &str,
        review_round: i64,
        checkpoint_json: &str,
        approval: &NewApproval<'_>,
        event_payload_json: &str,
    ) -> Result<bool> {
        self.save_checkpoint_with_approval_payload(
            task_id,
            review_round,
            checkpoint_json,
            approval,
            None,
            event_payload_json,
        )
        .await
    }

    pub async fn save_checkpoint_with_approval_payload(
        &self,
        task_id: &str,
        review_round: i64,
        checkpoint_json: &str,
        approval: &NewApproval<'_>,
        payload_json: Option<&str>,
        event_payload_json: &str,
    ) -> Result<bool> {
        let ts = now();
        let mut tx = self.pool.begin().await?;
        let updated = sqlx::query(
            "UPDATE tasks
             SET status = 'WAITING_APPROVAL', review_round = ?, checkpoint_json = ?, resume_at = NULL, updated_at = ?
             WHERE task_id = ? AND status = 'RUNNING'",
        )
        .bind(review_round)
        .bind(checkpoint_json)
        .bind(ts)
        .bind(task_id)
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() != 1 {
            tx.rollback().await?;
            return Ok(false);
        }
        // Expire any older PENDING approval for the same `(task_id, tool_name)` atomically so
        // requeues/steers never leave duplicate pending merge approvals that trigger 409 conflicts.
        sqlx::query(
            "UPDATE approvals
             SET decision = 'EXPIRED', decided_via = 'superseded', decided_at = ?
             WHERE task_id = ? AND tool_name = ? AND decision = 'PENDING'",
        )
        .bind(ts)
        .bind(approval.task_id)
        .bind(approval.tool_name)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO approvals (approval_id, task_id, tool_name, action_summary, args_redacted, risk_reason, decision, created_at, payload_json)
             VALUES (?, ?, ?, ?, ?, ?, 'PENDING', ?, ?)",
        )
        .bind(approval.approval_id)
        .bind(approval.task_id)
        .bind(approval.tool_name)
        .bind(approval.action_summary)
        .bind(approval.args_redacted)
        .bind(approval.risk_reason)
        .bind(ts)
        .bind(payload_json)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO events (task_id, event_type, payload_json, tokens_in, tokens_out, created_at)
             VALUES (?, ?, ?, 0, 0, ?)",
        )
        .bind(task_id)
        .bind(EventType::ApprovalReq.as_str())
        .bind(event_payload_json)
        .bind(ts)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.notify_events();
        Ok(true)
    }

    /// Atomically expires a pending `git.merge_main` approval (requiring `expected_approval_id`
    /// to still be `PENDING` when provided so a concurrent user decision is never clobbered) and
    /// transitions the task checkpoint back to `RUNNING` for a live-steer coding pass.
    pub async fn expire_approval_and_save_checkpoint(
        &self,
        task_id: &str,
        expected_approval_id: Option<&str>,
        decided_via: &str,
        review_round: i64,
        checkpoint_json: &str,
    ) -> Result<bool> {
        let ts = now();
        let mut tx = self.pool.begin().await?;
        if let Some(apr_id) = expected_approval_id {
            let expired = sqlx::query(
                "UPDATE approvals
                 SET decision = 'EXPIRED', decided_via = ?, decided_at = ?
                 WHERE approval_id = ? AND task_id = ? AND decision = 'PENDING'",
            )
            .bind(decided_via)
            .bind(ts)
            .bind(apr_id)
            .bind(task_id)
            .execute(&mut *tx)
            .await?;
            if expired.rows_affected() != 1 {
                tx.rollback().await?;
                return Ok(false);
            }
        }
        sqlx::query(
            "UPDATE approvals
             SET decision = 'EXPIRED', decided_via = ?, decided_at = ?
             WHERE task_id = ? AND tool_name = 'git.merge_main' AND decision = 'PENDING'",
        )
        .bind(decided_via)
        .bind(ts)
        .bind(task_id)
        .execute(&mut *tx)
        .await?;
        let saved = sqlx::query(
            "UPDATE tasks
             SET status = 'RUNNING', review_round = ?, checkpoint_json = ?, resume_at = NULL, updated_at = ?
             WHERE task_id = ? AND status != 'CANCELLED'",
        )
        .bind(review_round)
        .bind(checkpoint_json)
        .bind(ts)
        .bind(task_id)
        .execute(&mut *tx)
        .await?;
        if saved.rows_affected() != 1 {
            tx.rollback().await?;
            return Ok(false);
        }
        tx.commit().await?;
        self.notify_events();
        Ok(true)
    }

    /// Cancels `task_id` and all non-terminal descendants in its DAG subtree,
    /// also rejecting any still-PENDING approvals on those tasks so stale
    /// approvals can never resurrect a cancelled task.
    pub async fn cancel_task_tree(&self, task_id: &str) -> Result<u64> {
        let ts = now();
        let mut tx = self.pool.begin().await?;
        let done = sqlx::query(
            "WITH RECURSIVE subtree(id) AS (
               SELECT task_id FROM tasks WHERE task_id = ?1
               UNION ALL
               SELECT t.task_id FROM tasks t JOIN subtree s ON t.parent_task_id = s.id
             )
             UPDATE tasks
             SET status = 'CANCELLED', updated_at = ?2
             WHERE task_id IN (SELECT id FROM subtree)
               AND status NOT IN ('DONE', 'FAILED', 'CANCELLED')",
        )
        .bind(task_id)
        .bind(ts)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "WITH RECURSIVE subtree(id) AS (
               SELECT task_id FROM tasks WHERE task_id = ?1
               UNION ALL
               SELECT t.task_id FROM tasks t JOIN subtree s ON t.parent_task_id = s.id
             )
             UPDATE approvals
             SET decision = 'REJECTED', decided_via = 'task_cancelled', decided_at = ?2
             WHERE task_id IN (SELECT id FROM subtree)
               AND decision = 'PENDING'",
        )
        .bind(task_id)
        .bind(ts)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(done.rows_affected())
    }

    /// Appends one event in its own autocommit statement and returns its `seq_id`.
    pub async fn append_event(
        &self,
        task_id: &str,
        event_type: EventType,
        payload_json: &str,
    ) -> Result<i64> {
        self.append_event_with_tokens(task_id, event_type, payload_json, 0, 0)
            .await
    }

    /// [`Self::append_event`] with token counts. `cost_usd` stays 0 (no pricing yet).
    pub async fn append_event_with_tokens(
        &self,
        task_id: &str,
        event_type: EventType,
        payload_json: &str,
        tokens_in: u64,
        tokens_out: u64,
    ) -> Result<i64> {
        let seq_id = sqlx::query_scalar(
            "INSERT INTO events (task_id, event_type, payload_json, tokens_in, tokens_out, created_at)
             VALUES (?, ?, ?, ?, ?, ?) RETURNING seq_id",
        )
        .bind(task_id)
        .bind(event_type.as_str())
        .bind(payload_json)
        .bind(clamp_i64(tokens_in))
        .bind(clamp_i64(tokens_out))
        .bind(now())
        .fetch_one(&self.pool)
        .await?;
        self.notify_events();
        Ok(seq_id)
    }

    /// Returns the highest `seq_id` currently in `events` (or `0` when empty).
    pub async fn latest_event_seq_id(&self) -> Result<i64> {
        let max_id: Option<i64> = sqlx::query_scalar("SELECT MAX(seq_id) FROM events")
            .fetch_one(&self.pool)
            .await?;
        Ok(max_id.unwrap_or(0))
    }

    /// Returns global ledger events with `seq_id > after_seq_id` ordered
    /// chronologically for SSE streaming (`Last-Event-ID` reconnection).
    pub async fn events_after(&self, after_seq_id: i64, limit: i64) -> Result<Vec<Event>> {
        let rows = sqlx::query(
            "SELECT seq_id, task_id, event_type, payload_json, tokens_in, tokens_out, created_at
             FROM events WHERE seq_id > ? AND event_type NOT LIKE 'COMPANY\\_%' ESCAPE '\\'
             ORDER BY seq_id ASC LIMIT ?",
        )
        .bind(after_seq_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(Event {
                    seq_id: r.try_get("seq_id")?,
                    task_id: r.try_get("task_id")?,
                    event_type: decode(r, "event_type")?,
                    payload_json: r.try_get("payload_json")?,
                    tokens_in: r.try_get("tokens_in")?,
                    tokens_out: r.try_get("tokens_out")?,
                    created_at: r.try_get("created_at")?,
                })
            })
            .collect()
    }

    // --- slot_health: every write is one atomic statement (several processes share the DB).

    /// Inserts the slot as `CLOSED`, or refreshes its static columns keeping the circuit state.
    pub async fn sync_slot(&self, slot: &SlotRow<'_>, now: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO slot_health (slot_id, provider_kind, model_family, daily_cap_usd, updated_at)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT (slot_id) DO UPDATE SET
               provider_kind = excluded.provider_kind,
               model_family = excluded.model_family,
               daily_cap_usd = excluded.daily_cap_usd",
        )
        .bind(slot.slot_id)
        .bind(slot.provider_kind.as_str())
        .bind(slot.model_family)
        .bind(slot.daily_cap_usd)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn slot_health(&self, slot_id: &str) -> Result<Option<SlotHealth>> {
        sqlx::query(concat!(
            "SELECT ",
            slot_columns!(),
            " FROM slot_health WHERE slot_id = ?"
        ))
        .bind(slot_id)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| slot_from_row(&r))
        .transpose()
    }

    pub async fn all_slot_health(&self) -> Result<Vec<SlotHealth>> {
        sqlx::query(concat!(
            "SELECT ",
            slot_columns!(),
            " FROM slot_health ORDER BY slot_id"
        ))
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(slot_from_row)
        .collect()
    }

    /// Claims the half-open probe of a `COOLDOWN`/`HALF_OPEN` slot whose
    /// `cooldown_until <= now`, leasing it until `lease_until`. Exactly one
    /// concurrent caller gets `true`.
    pub async fn try_claim_probe(&self, slot_id: &str, now: i64, lease_until: i64) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE slot_health
             SET circuit_state = 'HALF_OPEN', cooldown_until = ?, updated_at = ?
             WHERE slot_id = ?
               AND circuit_state IN ('COOLDOWN', 'HALF_OPEN')
               AND COALESCE(cooldown_until, 0) <= ?",
        )
        .bind(lease_until)
        .bind(now)
        .bind(slot_id)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Like [`Self::try_claim_probe`], but also lets an `OPEN` slot whose last
    /// change is at or before `open_before` take one probe, so auth failures
    /// recover on their own instead of waiting for a manual reset.
    pub async fn try_claim_probe_with_open(
        &self,
        slot_id: &str,
        now: i64,
        lease_until: i64,
        open_before: i64,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE slot_health
             SET circuit_state = 'HALF_OPEN', cooldown_until = ?, updated_at = ?
             WHERE slot_id = ?
               AND (
                 (circuit_state IN ('COOLDOWN', 'HALF_OPEN') AND COALESCE(cooldown_until, 0) <= ?)
                 OR (circuit_state = 'OPEN' AND updated_at <= ?)
               )",
        )
        .bind(lease_until)
        .bind(now)
        .bind(slot_id)
        .bind(now)
        .bind(open_before)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Gives back a claimed probe without a verdict: `HALF_OPEN` returns to
    /// `COOLDOWN` already expired, so the next caller may probe at once.
    pub async fn release_probe(&self, slot_id: &str, now: i64) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE slot_health
             SET circuit_state = 'COOLDOWN', cooldown_until = ?, updated_at = ?
             WHERE slot_id = ? AND circuit_state = 'HALF_OPEN'",
        )
        .bind(now)
        .bind(now)
        .bind(slot_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Manual reset: `CLOSED`, streak 0, no cooldown, no error, from any
    /// state. Returns whether the slot exists.
    pub async fn reset_slot(&self, slot_id: &str, now: i64) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE slot_health
             SET circuit_state = 'CLOSED', failure_streak = 0, cooldown_until = NULL,
                 last_error = NULL, updated_at = ?
             WHERE slot_id = ?",
        )
        .bind(now)
        .bind(slot_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// `OPEN` back to `CLOSED`, nothing else: a cooldown and a probe already
    /// under way keep their state. Returns whether a row changed.
    pub async fn reopen_slot(&self, slot_id: &str, now: i64) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE slot_health
             SET circuit_state = 'CLOSED', failure_streak = 0, cooldown_until = NULL,
                 last_error = NULL, updated_at = ?
             WHERE slot_id = ? AND circuit_state = 'OPEN'",
        )
        .bind(now)
        .bind(slot_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Closes a slot only if it is still the `OPEN` row the caller read
    /// (`circuit_state = 'OPEN'` and the same `updated_at`), so a concurrent
    /// probe, cooldown or failure written meanwhile is never overwritten.
    /// Returns whether the row changed.
    pub async fn close_if_still_open(
        &self,
        slot_id: &str,
        seen_updated_at: i64,
        now: i64,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE slot_health
             SET circuit_state = 'CLOSED', failure_streak = 0, cooldown_until = NULL,
                 last_error = NULL, updated_at = ?
             WHERE slot_id = ? AND circuit_state = 'OPEN' AND updated_at = ?",
        )
        .bind(now)
        .bind(slot_id)
        .bind(seen_updated_at)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// A successful call: `CLOSED`, streak 0, no cooldown, no error. A probe
    /// (`probe` = the caller held the half-open lease) closes only a
    /// `HALF_OPEN` slot; any other success only touches a `CLOSED` row. A late
    /// result never rewrites `OPEN` or a `COOLDOWN`. Returns whether a row changed.
    pub async fn record_success(&self, slot_id: &str, probe: bool, now: i64) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE slot_health
             SET circuit_state = 'CLOSED', failure_streak = 0, cooldown_until = NULL,
                 last_error = NULL,
                 last_used_at = MAX(?1, COALESCE((SELECT MAX(last_used_at) FROM slot_health), 0) + 1),
                 updated_at = ?1
             WHERE slot_id = ?2 AND circuit_state = CASE WHEN ?3 THEN 'HALF_OPEN' ELSE 'CLOSED' END",
        )
        .bind(now)
        .bind(slot_id)
        .bind(probe)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// `COOLDOWN` with `failure_streak + 1`; returns the new `cooldown_until`
    /// (`None` if the slot does not exist or is `OPEN`: an `OPEN` circuit
    /// waits for a manual reset whatever arrives late). Streak and backoff are computed in
    /// the same statement, so concurrent failures never lose an increment.
    pub async fn record_cooldown(
        &self,
        slot_id: &str,
        now: i64,
        policy: &CooldownPolicy,
        last_error: &str,
    ) -> Result<Option<i64>> {
        // SET expressions read the old row: 2^(new_streak - 1) = 1 << old_streak.
        sqlx::query_scalar(
            "UPDATE slot_health
             SET circuit_state = 'COOLDOWN',
                 failure_streak = failure_streak + 1,
                 cooldown_until = ?1 + CASE
                   WHEN ?2 IS NOT NULL THEN min(?2, ?3)
                   ELSE min(?4 * (1 << min(failure_streak, 20)), ?5)
                 END,
                 last_error = ?6,
                 updated_at = ?1
             WHERE slot_id = ?7 AND circuit_state != 'OPEN'
             RETURNING cooldown_until",
        )
        .bind(now)
        .bind(policy.retry_after.map(clamp_i64))
        .bind(clamp_i64(policy.retry_after_cap))
        .bind(clamp_i64(policy.base.min(u32::MAX as u64)))
        .bind(clamp_i64(policy.backoff_cap))
        .bind(last_error)
        .bind(slot_id)
        .fetch_optional(&self.pool)
        .await
    }

    /// `OPEN` until a manual reset. Returns whether the slot exists.
    pub async fn record_open(&self, slot_id: &str, now: i64, last_error: &str) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE slot_health
             SET circuit_state = 'OPEN', failure_streak = failure_streak + 1,
                 cooldown_until = NULL, last_error = ?, updated_at = ?
             WHERE slot_id = ?",
        )
        .bind(last_error)
        .bind(now)
        .bind(slot_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn events_for_task(&self, task_id: &str) -> Result<Vec<Event>> {
        let rows = sqlx::query(
            "SELECT seq_id, task_id, event_type, payload_json, tokens_in, tokens_out, created_at
             FROM events WHERE task_id = ? AND event_type NOT LIKE 'COMPANY\\_%' ESCAPE '\\'
             ORDER BY seq_id",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(Event {
                    seq_id: r.try_get("seq_id")?,
                    task_id: r.try_get("task_id")?,
                    event_type: decode(r, "event_type")?,
                    payload_json: r.try_get("payload_json")?,
                    tokens_in: r.try_get("tokens_in")?,
                    tokens_out: r.try_get("tokens_out")?,
                    created_at: r.try_get("created_at")?,
                })
            })
            .collect()
    }

    // --- threads & thread_messages (model-agnostic continuous conversations)

    pub async fn create_thread(&self, thread: &NewThread<'_>) -> Result<()> {
        self.create_thread_with_kind(thread, ThreadKind::Side, None)
            .await
    }

    pub async fn create_thread_with_kind(
        &self,
        thread: &NewThread<'_>,
        kind: ThreadKind,
        space_id: Option<&str>,
    ) -> Result<()> {
        let ts = now();
        sqlx::query(
            "INSERT INTO threads (thread_id, channel, title, pinned_slot, autonomy_mode, thread_kind, space_id, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(thread.thread_id)
        .bind(thread.channel)
        .bind(thread.title)
        .bind(thread.pinned_slot)
        .bind(thread.autonomy_mode.as_str())
        .bind(kind.as_str())
        .bind(space_id)
        .bind(ts)
        .bind(ts)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Lazily ensures and returns the single canonical `Main chat` thread.
    pub async fn get_or_create_main_thread(&self) -> Result<Thread> {
        let ts = now();
        sqlx::query(
            "INSERT OR IGNORE INTO threads (
               thread_id, channel, title, pinned_slot, autonomy_mode, thread_kind, created_at, updated_at
             ) VALUES ('thr_companion_main', 'companion', 'Main chat', NULL, 'balanced', 'main', ?, ?)",
        )
        .bind(ts)
        .bind(ts)
        .execute(&self.pool)
        .await?;

        sqlx::query(
            "SELECT thread_id, channel, title, pinned_slot, summary, summary_through_seq,
                    autonomy_mode, thread_kind, space_id, pinned, created_at, updated_at
             FROM threads WHERE thread_kind = 'main' LIMIT 1",
        )
        .fetch_one(&self.pool)
        .await
        .and_then(|r| thread_from_row(&r))
    }

    pub async fn get_thread(&self, thread_id: &str) -> Result<Option<Thread>> {
        sqlx::query(
            "SELECT thread_id, channel, title, pinned_slot, summary, summary_through_seq,
                    autonomy_mode, thread_kind, space_id, pinned, created_at, updated_at
             FROM threads WHERE thread_id = ?",
        )
        .bind(thread_id)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| thread_from_row(&r))
        .transpose()
    }

    pub async fn list_threads(&self, limit: i64) -> Result<Vec<Thread>> {
        sqlx::query(
            "SELECT thread_id, channel, title, pinned_slot, summary, summary_through_seq,
                    autonomy_mode, thread_kind, space_id, pinned, created_at, updated_at
             FROM threads ORDER BY CASE WHEN thread_kind = 'main' THEN 0 ELSE 1 END, pinned DESC, updated_at DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(thread_from_row)
        .collect()
    }

    pub async fn latest_thread_by_channel(&self, channel: &str) -> Result<Option<Thread>> {
        sqlx::query(
            "SELECT thread_id, channel, title, pinned_slot, summary, summary_through_seq,
                    autonomy_mode, thread_kind, space_id, pinned, created_at, updated_at
             FROM threads WHERE channel = ? ORDER BY updated_at DESC LIMIT 1",
        )
        .bind(channel)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| thread_from_row(&r))
        .transpose()
    }

    pub async fn set_thread_pin(&self, thread_id: &str, slot_id: Option<&str>) -> Result<bool> {
        let done =
            sqlx::query("UPDATE threads SET pinned_slot = ?, updated_at = ? WHERE thread_id = ?")
                .bind(slot_id)
                .bind(now())
                .bind(thread_id)
                .execute(&self.pool)
                .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn set_thread_autonomy(&self, thread_id: &str, mode: AutonomyMode) -> Result<bool> {
        let done =
            sqlx::query("UPDATE threads SET autonomy_mode = ?, updated_at = ? WHERE thread_id = ?")
                .bind(mode.as_str())
                .bind(now())
                .bind(thread_id)
                .execute(&self.pool)
                .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn update_thread_summary(
        &self,
        thread_id: &str,
        summary: &str,
        summary_through_seq: i64,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE threads
             SET summary = ?, summary_through_seq = ?, updated_at = ?
             WHERE thread_id = ?",
        )
        .bind(summary)
        .bind(summary_through_seq)
        .bind(now())
        .bind(thread_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn append_thread_message(&self, msg: &NewThreadMessage<'_>) -> Result<i64> {
        let ts = now();
        let mut tx = self.pool.begin().await?;
        let msg_id: i64 = sqlx::query_scalar(
            "INSERT INTO thread_messages (thread_id, role, content, slot_id, task_id, tokens_in, tokens_out, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING msg_id",
        )
        .bind(msg.thread_id)
        .bind(msg.role.as_str())
        .bind(msg.content)
        .bind(msg.slot_id)
        .bind(msg.task_id)
        .bind(clamp_i64(msg.tokens_in))
        .bind(clamp_i64(msg.tokens_out))
        .bind(ts)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("UPDATE threads SET updated_at = ? WHERE thread_id = ?")
            .bind(ts)
            .bind(msg.thread_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(msg_id)
    }

    /// The last message of the thread, when it is this same user text and its task
    /// failed: sending it again is a retry, not a new message.
    pub async fn failed_copy_of_message(
        &self,
        thread_id: &str,
        content: &str,
    ) -> Result<Option<i64>> {
        sqlx::query_scalar(
            "SELECT m.msg_id FROM thread_messages m
             JOIN tasks t ON t.task_id = m.task_id
             WHERE m.msg_id = (SELECT MAX(msg_id) FROM thread_messages WHERE thread_id = ?)
               AND m.role = 'user' AND m.content = ? AND t.status = 'FAILED'",
        )
        .bind(thread_id)
        .bind(content)
        .fetch_optional(&self.pool)
        .await
    }

    /// Links messages saved before their task existed (sent while another turn ran).
    pub async fn assign_thread_messages_to_task(
        &self,
        msg_ids: &[i64],
        task_id: &str,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        for id in msg_ids {
            sqlx::query("UPDATE thread_messages SET task_id = ? WHERE msg_id = ?")
                .bind(task_id)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Atomically persists the user message, assistant message, and marks the
    /// backing `task_id` as `DONE` in one SQLite transaction.
    pub async fn complete_thread_turn(
        &self,
        task_id: &str,
        user_msg: &NewThreadMessage<'_>,
        assistant_msg: &NewThreadMessage<'_>,
    ) -> Result<(i64, i64)> {
        let ts = now();
        let mut tx = self.pool.begin().await?;
        let user_msg_id: i64 = sqlx::query_scalar(
            "INSERT INTO thread_messages (thread_id, role, content, slot_id, task_id, tokens_in, tokens_out, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING msg_id",
        )
        .bind(user_msg.thread_id)
        .bind(user_msg.role.as_str())
        .bind(user_msg.content)
        .bind(user_msg.slot_id)
        .bind(user_msg.task_id)
        .bind(clamp_i64(user_msg.tokens_in))
        .bind(clamp_i64(user_msg.tokens_out))
        .bind(ts)
        .fetch_one(&mut *tx)
        .await?;
        let assistant_msg_id: i64 = sqlx::query_scalar(
            "INSERT INTO thread_messages (thread_id, role, content, slot_id, task_id, tokens_in, tokens_out, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING msg_id",
        )
        .bind(assistant_msg.thread_id)
        .bind(assistant_msg.role.as_str())
        .bind(assistant_msg.content)
        .bind(assistant_msg.slot_id)
        .bind(assistant_msg.task_id)
        .bind(clamp_i64(assistant_msg.tokens_in))
        .bind(clamp_i64(assistant_msg.tokens_out))
        .bind(ts)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("UPDATE threads SET updated_at = ? WHERE thread_id = ?")
            .bind(ts)
            .bind(user_msg.thread_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE tasks SET status = ?, updated_at = ? WHERE task_id = ? AND status != 'CANCELLED'",
        )
        .bind(TaskStatus::Done.as_str())
        .bind(ts)
        .bind(task_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok((user_msg_id, assistant_msg_id))
    }

    /// Atomically persists the assistant reply and marks the backing `task_id`
    /// as `DONE` in one SQLite transaction when the user message was already
    /// persisted at turn start.
    pub async fn complete_thread_assistant_turn(
        &self,
        task_id: &str,
        assistant_msg: &NewThreadMessage<'_>,
    ) -> Result<i64> {
        let ts = now();
        let mut tx = self.pool.begin().await?;
        let assistant_msg_id: i64 = sqlx::query_scalar(
            "INSERT INTO thread_messages (thread_id, role, content, slot_id, task_id, tokens_in, tokens_out, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING msg_id",
        )
        .bind(assistant_msg.thread_id)
        .bind(assistant_msg.role.as_str())
        .bind(assistant_msg.content)
        .bind(assistant_msg.slot_id)
        .bind(assistant_msg.task_id)
        .bind(clamp_i64(assistant_msg.tokens_in))
        .bind(clamp_i64(assistant_msg.tokens_out))
        .bind(ts)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("UPDATE threads SET updated_at = ? WHERE thread_id = ?")
            .bind(ts)
            .bind(assistant_msg.thread_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE tasks SET status = ?, updated_at = ? WHERE task_id = ? AND status != 'CANCELLED'",
        )
        .bind(TaskStatus::Done.as_str())
        .bind(ts)
        .bind(task_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(assistant_msg_id)
    }

    /// Returns a bounded page of thread messages ordered chronologically, plus
    /// `has_more` indicating whether older messages exist before this page.
    pub async fn thread_messages_page(
        &self,
        thread_id: &str,
        before_msg_id: Option<i64>,
        limit: i64,
    ) -> Result<(Vec<ThreadMessage>, bool)> {
        let fetch_limit = limit.clamp(1, 500) + 1;
        let rows = match before_msg_id {
            Some(before) => {
                sqlx::query(
                    "SELECT msg_id, thread_id, role, content, slot_id, task_id, tokens_in, tokens_out, created_at
                     FROM thread_messages
                     WHERE thread_id = ? AND msg_id < ?
                     ORDER BY msg_id DESC LIMIT ?",
                )
                .bind(thread_id)
                .bind(before)
                .bind(fetch_limit)
                .fetch_all(&self.pool)
                .await?
            }
            None => {
                sqlx::query(
                    "SELECT msg_id, thread_id, role, content, slot_id, task_id, tokens_in, tokens_out, created_at
                     FROM thread_messages
                     WHERE thread_id = ?
                     ORDER BY msg_id DESC LIMIT ?",
                )
                .bind(thread_id)
                .bind(fetch_limit)
                .fetch_all(&self.pool)
                .await?
            }
        };
        let mut msgs: Vec<ThreadMessage> = rows
            .iter()
            .map(thread_message_from_row)
            .collect::<Result<Vec<_>>>()?;
        let has_more = msgs.len() as i64 >= fetch_limit;
        if has_more {
            msgs.pop();
        }
        msgs.reverse();
        Ok((msgs, has_more))
    }

    /// Returns thread messages with `msg_id > after_msg_id` in chronological order.
    pub async fn thread_messages_since(
        &self,
        thread_id: &str,
        after_msg_id: i64,
    ) -> Result<Vec<ThreadMessage>> {
        sqlx::query(
            "SELECT msg_id, thread_id, role, content, slot_id, task_id, tokens_in, tokens_out, created_at
             FROM thread_messages
             WHERE thread_id = ? AND msg_id > ?
             ORDER BY msg_id ASC",
        )
        .bind(thread_id)
        .bind(after_msg_id)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(thread_message_from_row)
        .collect()
    }

    // --- memory_docs + memory_fts (unified incremental full-text index)

    pub async fn list_memory_docs_by_scope(&self, scope: &str) -> Result<Vec<MemoryDoc>> {
        sqlx::query(
            "SELECT doc_id, scope, source_path, title, mtime_secs, content_hash, updated_at
             FROM memory_docs WHERE scope = ?",
        )
        .bind(scope)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(memory_doc_from_row)
        .collect()
    }

    /// Transactionally updates both `memory_docs` and `memory_fts` for `doc.doc_id`.
    pub async fn upsert_memory_doc(&self, doc: &NewMemoryDoc<'_>) -> Result<()> {
        let ts = now();
        let mut tx = self.pool.begin().await?;
        // Check primary key in O(1) before touching FTS so first-time bulk sync
        // skips full-table `DELETE FROM memory_fts WHERE doc_id = ?` scans.
        let existed: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM memory_docs WHERE doc_id = ?)")
                .bind(doc.doc_id)
                .fetch_one(&mut *tx)
                .await?;
        sqlx::query(
            "INSERT INTO memory_docs (doc_id, scope, source_path, title, mtime_secs, content_hash, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (doc_id) DO UPDATE SET
               scope = excluded.scope,
               source_path = excluded.source_path,
               title = excluded.title,
               mtime_secs = excluded.mtime_secs,
               content_hash = excluded.content_hash,
               updated_at = excluded.updated_at",
        )
        .bind(doc.doc_id)
        .bind(doc.scope)
        .bind(doc.source_path)
        .bind(doc.title)
        .bind(doc.mtime_secs)
        .bind(doc.content_hash)
        .bind(ts)
        .execute(&mut *tx)
        .await?;
        if existed {
            sqlx::query("DELETE FROM memory_fts WHERE doc_id = ?")
                .bind(doc.doc_id)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("INSERT INTO memory_fts (doc_id, scope, title, content) VALUES (?, ?, ?, ?)")
            .bind(doc.doc_id)
            .bind(doc.scope)
            .bind(doc.title)
            .bind(doc.content)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn delete_memory_doc(&self, doc_id: &str) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM memory_docs WHERE doc_id = ?")
            .bind(doc_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM memory_fts WHERE doc_id = ?")
            .bind(doc_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Searches `memory_fts` with BM25 ranking. `fts_query` must already be
    /// valid FTS5 syntax (see `nexus-memory` query builder).
    pub async fn search_memory_fts(
        &self,
        fts_query: &str,
        scope: Option<&str>,
        limit: i64,
    ) -> Result<Vec<MemoryHit>> {
        let rows = match scope {
            Some(sc) => {
                sqlx::query(
                    "SELECT doc_id, scope, title,
                            snippet(memory_fts, 3, '', '', '…', 32) AS snippet,
                            bm25(memory_fts) AS score
                     FROM memory_fts
                     WHERE memory_fts MATCH ? AND scope = ?
                     ORDER BY score ASC
                     LIMIT ?",
                )
                .bind(fts_query)
                .bind(sc)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
            None => {
                sqlx::query(
                    "SELECT doc_id, scope, title,
                            snippet(memory_fts, 3, '', '', '…', 32) AS snippet,
                            bm25(memory_fts) AS score
                     FROM memory_fts
                     WHERE memory_fts MATCH ?
                     ORDER BY score ASC
                     LIMIT ?",
                )
                .bind(fts_query)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
        };
        rows.iter()
            .map(|r| {
                Ok(MemoryHit {
                    doc_id: r.try_get("doc_id")?,
                    scope: r.try_get("scope")?,
                    title: r.try_get("title")?,
                    snippet: r.try_get("snippet")?,
                    score: r.try_get("score")?,
                })
            })
            .collect()
    }

    pub async fn recent_tasks(&self, limit: i64) -> Result<Vec<Task>> {
        sqlx::query(concat!(
            "SELECT ",
            task_columns!(),
            " FROM tasks ORDER BY created_at DESC LIMIT ?"
        ))
        .bind(limit)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(task_from_row)
        .collect()
    }

    // --- approvals (Tier 2 gate: first responder wins)

    pub async fn create_approval(&self, a: &NewApproval<'_>) -> Result<()> {
        self.create_approval_with_payload(a, None).await
    }

    pub async fn create_approval_with_payload(
        &self,
        a: &NewApproval<'_>,
        payload_json: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO approvals (approval_id, task_id, tool_name, action_summary, args_redacted, risk_reason, decision, created_at, payload_json)
             VALUES (?, ?, ?, ?, ?, ?, 'PENDING', ?, ?)",
        )
        .bind(a.approval_id)
        .bind(a.task_id)
        .bind(a.tool_name)
        .bind(a.action_summary)
        .bind(a.args_redacted)
        .bind(a.risk_reason)
        .bind(now())
        .bind(payload_json)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_approval(&self, approval_id: &str) -> Result<Option<Approval>> {
        sqlx::query(concat!(
            "SELECT ",
            approval_columns!(),
            " FROM approvals WHERE approval_id = ?"
        ))
        .bind(approval_id)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| approval_from_row(&r))
        .transpose()
    }

    pub async fn list_pending_approvals(&self) -> Result<Vec<Approval>> {
        sqlx::query(concat!(
            "SELECT ",
            approval_columns!(),
            " FROM approvals WHERE decision = 'PENDING' ORDER BY created_at ASC"
        ))
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(approval_from_row)
        .collect()
    }

    /// Atomically resolves a `PENDING` approval; returns `true` only to the
    /// first responder (Dashboard vs WhatsApp vs CLI).
    pub async fn decide_approval(
        &self,
        approval_id: &str,
        decision: ApprovalDecision,
        decided_via: &str,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE approvals
             SET decision = ?, decided_via = ?, decided_at = ?
             WHERE approval_id = ? AND decision = 'PENDING'",
        )
        .bind(decision.as_str())
        .bind(decided_via)
        .bind(now())
        .bind(approval_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Returns `true` when `task_id` has an explicitly `APPROVED` row for `tool_name`.
    pub async fn has_approved_tool(&self, task_id: &str, tool_name: &str) -> Result<bool> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM approvals
             WHERE task_id = ? AND tool_name = ? AND decision = 'APPROVED'",
        )
        .bind(task_id)
        .bind(tool_name)
        .fetch_one(&self.pool)
        .await?;
        Ok(count > 0)
    }

    /// Returns `true` only when the latest `git.merge_main` approval for `task_id`
    /// is `APPROVED` and matches `expected_head_sha` (when recorded in `payload_json`),
    /// preventing an earlier round's approval from authorizing a newer unreviewed commit.
    pub async fn has_approved_merge_head(
        &self,
        task_id: &str,
        expected_head_sha: Option<&str>,
    ) -> Result<bool> {
        let latest = sqlx::query(
            "SELECT decision, payload_json FROM approvals
             WHERE task_id = ? AND tool_name = 'git.merge_main'
             ORDER BY created_at DESC, rowid DESC
             LIMIT 1",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = latest else {
            return Ok(false);
        };
        let decision: String = row.try_get("decision")?;
        if decision != "APPROVED" {
            return Ok(false);
        }
        let Some(expected) = expected_head_sha.filter(|s| !s.is_empty()) else {
            return Ok(true);
        };
        let payload: Option<String> = row.try_get("payload_json")?;
        let recorded_sha = payload
            .as_deref()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
            .and_then(|v| {
                v.get("head_sha")
                    .and_then(|h| h.as_str())
                    .map(str::to_owned)
            });
        Ok(match recorded_sha {
            Some(sha) => sha == expected,
            None => true,
        })
    }

    /// Atomically claims post-approval execution so an approved Tier 2 action
    /// runs at most once even under concurrent calls or daemon restarts.
    pub async fn claim_approval_execution(&self, approval_id: &str, ts: i64) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE approvals
             SET execution_status = 'RUNNING', executed_at = ?
             WHERE approval_id = ? AND decision = 'APPROVED' AND execution_status = 'NONE'",
        )
        .bind(ts)
        .bind(approval_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn finish_approval_execution(
        &self,
        approval_id: &str,
        succeeded: bool,
        result_text: &str,
        ts: i64,
    ) -> Result<bool> {
        let status = if succeeded { "DONE" } else { "FAILED" };
        let done = sqlx::query(
            "UPDATE approvals
             SET execution_status = ?, execution_result = ?, executed_at = ?
             WHERE approval_id = ? AND execution_status = 'RUNNING'",
        )
        .bind(status)
        .bind(result_text)
        .bind(ts)
        .bind(approval_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Marks any previously approved execution record for `(task_id, tool_name)`
    /// as `DONE` after a successful manual/retry execution (e.g., Swarm merge retry).
    pub async fn mark_task_tool_approval_done(
        &self,
        task_id: &str,
        tool_name: &str,
        result_text: &str,
        ts: i64,
    ) -> Result<u64> {
        let done = sqlx::query(
            "UPDATE approvals
             SET execution_status = 'DONE', execution_result = ?, executed_at = ?
             WHERE task_id = ? AND tool_name = ? AND decision = 'APPROVED'
               AND execution_status IN ('NONE', 'FAILED', 'RUNNING')",
        )
        .bind(result_text)
        .bind(ts)
        .bind(task_id)
        .bind(tool_name)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected())
    }

    // --- cron_jobs (script + agent durable schedules)

    pub async fn upsert_cron_job(&self, job: &UpsertCronJob<'_>) -> Result<()> {
        sqlx::query(
            "INSERT INTO cron_jobs (
               cron_id, name, kind, schedule_expr, timezone, project_id, role_profile,
               prompt_template, script_path, working_dir, sensitivity, missed_policy,
               next_run_at, enabled
             )
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (cron_id) DO UPDATE SET
               name = excluded.name,
               kind = excluded.kind,
               schedule_expr = excluded.schedule_expr,
               timezone = excluded.timezone,
               project_id = excluded.project_id,
               role_profile = excluded.role_profile,
               prompt_template = excluded.prompt_template,
               script_path = excluded.script_path,
               working_dir = excluded.working_dir,
               sensitivity = excluded.sensitivity,
               missed_policy = excluded.missed_policy,
               next_run_at = excluded.next_run_at,
               enabled = excluded.enabled",
        )
        .bind(job.cron_id)
        .bind(job.name)
        .bind(job.kind.as_str())
        .bind(job.schedule_expr)
        .bind(job.timezone)
        .bind(job.project_id)
        .bind(job.role_profile)
        .bind(job.prompt_template)
        .bind(job.script_path)
        .bind(job.working_dir)
        .bind(job.sensitivity.as_str())
        .bind(job.missed_policy)
        .bind(job.next_run_at)
        .bind(if job.enabled { 1i64 } else { 0i64 })
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_cron_job(&self, cron_id: &str) -> Result<Option<CronJob>> {
        sqlx::query(
            "SELECT cron_id, name, kind, schedule_expr, timezone, project_id, role_profile,
                    prompt_template, script_path, working_dir, sensitivity, missed_policy,
                    last_run_key, last_status, last_output_preview, last_run_at, next_run_at, enabled
             FROM cron_jobs WHERE cron_id = ?",
        )
        .bind(cron_id)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| cron_from_row(&r))
        .transpose()
    }

    pub async fn set_cron_enabled(&self, cron_id: &str, enabled: bool) -> Result<bool> {
        let res = sqlx::query("UPDATE cron_jobs SET enabled = ? WHERE cron_id = ?")
            .bind(if enabled { 1i64 } else { 0i64 })
            .bind(cron_id)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn list_cron_jobs(&self) -> Result<Vec<CronJob>> {
        sqlx::query(
            "SELECT cron_id, name, kind, schedule_expr, timezone, project_id, role_profile,
                    prompt_template, script_path, working_dir, sensitivity, missed_policy,
                    last_run_key, last_status, last_output_preview, last_run_at, next_run_at, enabled
             FROM cron_jobs ORDER BY enabled DESC, name ASC",
        )
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(cron_from_row)
        .collect()
    }

    pub async fn due_cron_jobs(&self, now: i64) -> Result<Vec<CronJob>> {
        sqlx::query(
            "SELECT cron_id, name, kind, schedule_expr, timezone, project_id, role_profile,
                    prompt_template, script_path, working_dir, sensitivity, missed_policy,
                    last_run_key, last_status, last_output_preview, last_run_at, next_run_at, enabled
             FROM cron_jobs WHERE enabled = 1 AND next_run_at <= ?
             ORDER BY next_run_at ASC",
        )
        .bind(now)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(cron_from_row)
        .collect()
    }

    /// Atomically claims a cron run key and advances `next_run_at` before
    /// execution so overlapping ticks or crashes never fire the same slot twice.
    pub async fn claim_cron_run(
        &self,
        cron_id: &str,
        run_key: &str,
        next_run_at: i64,
        run_at: i64,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE cron_jobs
             SET last_run_key = ?, next_run_at = ?, last_run_at = ?, last_status = 'RUNNING'
             WHERE cron_id = ? AND COALESCE(last_run_key, '') != ?",
        )
        .bind(run_key)
        .bind(next_run_at)
        .bind(run_at)
        .bind(cron_id)
        .bind(run_key)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn finish_cron_run(
        &self,
        cron_id: &str,
        run_key: &str,
        status: &str,
        output_preview: &str,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE cron_jobs
             SET last_status = ?, last_output_preview = ?
             WHERE cron_id = ? AND last_run_key = ?",
        )
        .bind(status)
        .bind(output_preview)
        .bind(cron_id)
        .bind(run_key)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Recovers cron jobs and cron tasks left in `RUNNING` after a daemon crash
    /// or restart so they never remain orphaned in the dashboard or ledger.
    pub async fn recover_stale_running_crons(&self, now: i64) -> Result<u64> {
        let crons = sqlx::query(
            "UPDATE cron_jobs
             SET last_status = 'INTERRUPTED',
                 last_output_preview = 'interrupted by daemon restart'
             WHERE last_status = 'RUNNING'",
        )
        .execute(&self.pool)
        .await?
        .rows_affected();

        let _ = sqlx::query(
            "UPDATE tasks
             SET status = 'FAILED', updated_at = ?
             WHERE status = 'RUNNING'
               AND EXISTS (
                   SELECT 1 FROM events e
                   WHERE e.task_id = tasks.task_id
                     AND e.event_type = 'TASK_CREATED'
                     AND json_extract(e.payload_json, '$.cron_id') IS NOT NULL
               )",
        )
        .bind(now)
        .execute(&self.pool)
        .await?;

        Ok(crons)
    }

    /// Boot-only: `RUNNING` tasks created at or before `before` that carry no
    /// checkpoint, i.e. that no resume path (external resume, code pipeline,
    /// agent checkpoint) owns. The caller still skips tasks with a loop
    /// progress file, which `resume_interrupted_loops_at_boot` handles.
    pub async fn list_stale_running_tasks(&self, before: i64) -> Result<Vec<String>> {
        let rows = sqlx::query(
            "SELECT task_id FROM tasks
             WHERE status = 'RUNNING' AND checkpoint_json IS NULL AND created_at <= ?
             ORDER BY created_at ASC",
        )
        .bind(before)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|r| r.try_get("task_id")).collect()
    }

    /// Marks one task from [`Self::list_stale_running_tasks`] `FAILED`, only if
    /// it is still `RUNNING` with no checkpoint. Returns whether it changed.
    pub async fn fail_stale_running_task(&self, task_id: &str, now: i64) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE tasks SET status = 'FAILED', updated_at = ?
             WHERE task_id = ? AND status = 'RUNNING' AND checkpoint_json IS NULL",
        )
        .bind(now)
        .bind(task_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Boot-only: root tasks left `QUEUED` before `before` with no checkpoint
    /// and not belonging to any Swarm (`swarms` / `swarm_nodes`). Their in-memory
    /// admission worker vanished on restart so leaving them `QUEUED` would wedge
    /// the UI queue indefinitely.
    pub async fn list_stale_queued_root_tasks(&self, before: i64) -> Result<Vec<String>> {
        let rows = sqlx::query(
            "SELECT task_id FROM tasks
             WHERE status = 'QUEUED'
               AND parent_task_id IS NULL
               AND checkpoint_json IS NULL
               AND created_at <= ?
               AND task_id NOT IN (SELECT root_task_id FROM swarms)
               AND task_id NOT IN (SELECT task_id FROM swarm_nodes)
             ORDER BY created_at ASC",
        )
        .bind(before)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|r| r.try_get("task_id")).collect()
    }

    /// Marks one orphaned root `QUEUED` task `FAILED` if still `QUEUED` without
    /// a checkpoint. Returns whether it changed.
    pub async fn fail_stale_queued_task(&self, task_id: &str, now: i64) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE tasks SET status = 'FAILED', updated_at = ?
             WHERE task_id = ? AND status = 'QUEUED' AND checkpoint_json IS NULL",
        )
        .bind(now)
        .bind(task_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Runtime self-heal counterpart to [`recover_stale_running_crons`]: recovers
    /// cron rows left in `RUNNING` longer than `min_age_secs` that are NOT in
    /// the watchdog's active `in_flight` set. Returns `(cron_id, name)` pairs.
    pub async fn recover_orphaned_running_crons(
        &self,
        now: i64,
        in_flight: &HashSet<String>,
        min_age_secs: i64,
    ) -> Result<Vec<(String, String)>> {
        let cutoff = now.saturating_sub(min_age_secs.max(0));
        let rows = sqlx::query(
            "SELECT cron_id, name
             FROM cron_jobs
             WHERE last_status = 'RUNNING'
               AND COALESCE(last_run_at, 0) <= ?",
        )
        .bind(cutoff)
        .fetch_all(&self.pool)
        .await?;

        let mut recovered = Vec::new();
        for row in rows {
            let cron_id: String = row.try_get("cron_id")?;
            if in_flight.contains(&cron_id) {
                continue;
            }
            let name: String = row.try_get("name")?;
            let updated = sqlx::query(
                "UPDATE cron_jobs
                 SET last_status = 'INTERRUPTED',
                     last_output_preview = ?
                 WHERE cron_id = ? AND last_status = 'RUNNING' AND COALESCE(last_run_at, 0) <= ?",
            )
            .bind(nexus_protocol::lang::pick(
                "recovered automatically: routine stuck in RUNNING",
                "recuperado automaticamente: rotina travada em RUNNING",
            ))
            .bind(&cron_id)
            .bind(cutoff)
            .execute(&self.pool)
            .await?
            .rows_affected();
            if updated > 0 {
                let _ = sqlx::query(
                    "UPDATE tasks
                     SET status = 'FAILED', updated_at = ?
                     WHERE status = 'RUNNING'
                       AND updated_at <= ?
                       AND EXISTS (
                           SELECT 1 FROM events e
                           WHERE e.task_id = tasks.task_id
                             AND e.event_type = 'TASK_CREATED'
                             AND json_extract(e.payload_json, '$.cron_id') = ?
                       )",
                )
                .bind(now)
                .bind(cutoff)
                .bind(&cron_id)
                .execute(&self.pool)
                .await;
                recovered.push((cron_id, name));
            }
        }
        Ok(recovered)
    }

    /// Resets slots stuck in `COOLDOWN` whose `cooldown_until <= now` back to `CLOSED`
    /// so dashboards and health probes reflect recovered readiness without waiting for
    /// a probe request. Never resets `OPEN` (auth-broken) circuits automatically.
    pub async fn clear_expired_slot_cooldowns(&self, now: i64) -> Result<Vec<String>> {
        let rows = sqlx::query(
            "SELECT slot_id
             FROM slot_health
             WHERE circuit_state = 'COOLDOWN'
               AND cooldown_until IS NOT NULL
               AND cooldown_until <= ?",
        )
        .bind(now)
        .fetch_all(&self.pool)
        .await?;

        let mut cleared = Vec::new();
        for row in rows {
            let slot_id: String = row.try_get("slot_id")?;
            let changed = sqlx::query(
                "UPDATE slot_health
                 SET circuit_state = 'CLOSED',
                     cooldown_until = NULL,
                     failure_streak = 0,
                     updated_at = ?
                 WHERE slot_id = ?
                   AND circuit_state = 'COOLDOWN'
                   AND cooldown_until IS NOT NULL
                   AND cooldown_until <= ?",
            )
            .bind(now)
            .bind(&slot_id)
            .bind(now)
            .execute(&self.pool)
            .await?
            .rows_affected();
            if changed > 0 {
                cleared.push(slot_id);
            }
        }
        Ok(cleared)
    }

    // --- slot_usage_events (quota dilution + rolling 5h/24h windows + daily USD spend)

    /// Records one completed model call (including `cache_read_tokens`) into
    /// `slot_usage_events` and refreshes `slot_health.spent_today_usd`.
    #[allow(clippy::too_many_arguments)]
    pub async fn record_slot_usage_with_cache(
        &self,
        slot_id: &str,
        quota_pool: &str,
        tokens_in: u64,
        tokens_out: u64,
        cache_read_tokens: u64,
        cost_usd: f64,
        ts: i64,
    ) -> Result<()> {
        self.record_slot_usage_with_cache_tokens(
            slot_id,
            quota_pool,
            tokens_in,
            tokens_out,
            cache_read_tokens,
            0,
            cost_usd,
            ts,
        )
        .await
    }

    /// Records one completed model call including both prompt-cache reads and
    /// prompt-cache writes (`cache_creation_input_tokens`) into `slot_usage_events`
    /// and refreshes `slot_health.spent_today_usd`.
    #[allow(clippy::too_many_arguments)]
    pub async fn record_slot_usage_with_cache_tokens(
        &self,
        slot_id: &str,
        quota_pool: &str,
        tokens_in: u64,
        tokens_out: u64,
        cache_read_tokens: u64,
        cache_write_tokens: u64,
        cost_usd: f64,
        ts: i64,
    ) -> Result<()> {
        let utc_day_start = ts - ts.rem_euclid(86_400);
        let mut tx = self.pool.begin().await?;
        let seq_id: i64 = sqlx::query_scalar(
            "INSERT INTO slot_usage_events (slot_id, quota_pool, tokens_in, tokens_out, cache_read_tokens, cache_write_tokens, cost_usd, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING seq_id",
        )
        .bind(slot_id)
        .bind(quota_pool)
        .bind(clamp_i64(tokens_in))
        .bind(clamp_i64(tokens_out))
        .bind(clamp_i64(cache_read_tokens))
        .bind(clamp_i64(cache_write_tokens))
        .bind(cost_usd.max(0.0))
        .bind(ts)
        .fetch_one(&mut *tx)
        .await?;

        let spent_today: f64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(cost_usd), 0.0)
             FROM slot_usage_events
             WHERE slot_id = ? AND created_at >= ?",
        )
        .bind(slot_id)
        .bind(utc_day_start)
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query("UPDATE slot_health SET spent_today_usd = ?, updated_at = ? WHERE slot_id = ?")
            .bind(spent_today)
            .bind(ts)
            .bind(slot_id)
            .execute(&mut *tx)
            .await?;

        if seq_id % 100 == 0 {
            let cutoff = ts.saturating_sub(7 * 86_400);
            let _ = sqlx::query("DELETE FROM slot_usage_events WHERE created_at < ?")
                .bind(cutoff)
                .execute(&mut *tx)
                .await;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn slot_spent_today_usd(&self, slot_id: &str, ts: i64) -> Result<f64> {
        let utc_day_start = ts - ts.rem_euclid(86_400);
        let spent: f64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(cost_usd), 0.0)
             FROM slot_usage_events
             WHERE slot_id = ? AND created_at >= ?",
        )
        .bind(slot_id)
        .bind(utc_day_start)
        .fetch_one(&self.pool)
        .await?;
        Ok(spent)
    }

    pub async fn slot_usage_windows(&self, ts: i64) -> Result<Vec<SlotUsageWindow>> {
        let since_5h = ts.saturating_sub(5 * 3600);
        let since_24h = ts.saturating_sub(86_400);
        let rows = sqlx::query(
            "SELECT slot_id,
                    MAX(quota_pool) AS quota_pool,
                    SUM(CASE WHEN created_at >= ?1 THEN 1 ELSE 0 END) AS calls_5h,
                    SUM(CASE WHEN created_at >= ?1 THEN MAX(tokens_in, cache_read_tokens + cache_write_tokens) + tokens_out ELSE 0 END) AS tokens_5h,
                    COUNT(*) AS calls_24h,
                    SUM(MAX(tokens_in, cache_read_tokens + cache_write_tokens) + tokens_out) AS tokens_24h,
                    COALESCE(SUM(cost_usd), 0.0) AS cost_24h_usd
             FROM slot_usage_events
             WHERE created_at >= ?2
             GROUP BY slot_id",
        )
        .bind(since_5h)
        .bind(since_24h)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(SlotUsageWindow {
                    slot_id: r.try_get("slot_id")?,
                    quota_pool: r.try_get("quota_pool")?,
                    calls_5h: r.try_get::<i64, _>("calls_5h")?.max(0) as u64,
                    tokens_5h: r.try_get::<i64, _>("tokens_5h")?.max(0) as u64,
                    calls_24h: r.try_get::<i64, _>("calls_24h")?.max(0) as u64,
                    tokens_24h: r.try_get::<i64, _>("tokens_24h")?.max(0) as u64,
                    cost_24h_usd: r.try_get("cost_24h_usd")?,
                })
            })
            .collect()
    }

    pub async fn pool_usage_windows(&self, ts: i64) -> Result<Vec<PoolUsageWindow>> {
        let since_5h = ts.saturating_sub(5 * 3600);
        let since_24h = ts.saturating_sub(86_400);
        let rows = sqlx::query(
            "SELECT quota_pool,
                    SUM(CASE WHEN created_at >= ?1 THEN 1 ELSE 0 END) AS calls_5h,
                    SUM(CASE WHEN created_at >= ?1 THEN MAX(tokens_in, cache_read_tokens + cache_write_tokens) + tokens_out ELSE 0 END) AS tokens_5h,
                    COUNT(*) AS calls_24h,
                    SUM(MAX(tokens_in, cache_read_tokens + cache_write_tokens) + tokens_out) AS tokens_24h,
                    COALESCE(SUM(cost_usd), 0.0) AS cost_24h_usd
             FROM slot_usage_events
             WHERE created_at >= ?2
             GROUP BY quota_pool",
        )
        .bind(since_5h)
        .bind(since_24h)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(PoolUsageWindow {
                    quota_pool: r.try_get("quota_pool")?,
                    calls_5h: r.try_get::<i64, _>("calls_5h")?.max(0) as u64,
                    tokens_5h: r.try_get::<i64, _>("tokens_5h")?.max(0) as u64,
                    calls_24h: r.try_get::<i64, _>("calls_24h")?.max(0) as u64,
                    tokens_24h: r.try_get::<i64, _>("tokens_24h")?.max(0) as u64,
                    cost_24h_usd: r.try_get("cost_24h_usd")?,
                })
            })
            .collect()
    }

    // --- autonomy_grants (scoped /auto with TTL)

    pub async fn add_autonomy_grant(
        &self,
        grant_id: &str,
        thread_id: &str,
        scope_pattern: &str,
        expires_at: Option<i64>,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO autonomy_grants (grant_id, thread_id, scope_pattern, expires_at, created_at)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(grant_id)
        .bind(thread_id)
        .bind(scope_pattern)
        .bind(expires_at)
        .bind(now())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn list_active_grants(&self, thread_id: &str, ts: i64) -> Result<Vec<AutonomyGrant>> {
        let rows = sqlx::query(
            "SELECT grant_id, thread_id, scope_pattern, expires_at, created_at
             FROM autonomy_grants
             WHERE thread_id = ? AND (expires_at IS NULL OR expires_at > ?)
             ORDER BY created_at DESC",
        )
        .bind(thread_id)
        .bind(ts)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(AutonomyGrant {
                    grant_id: r.try_get("grant_id")?,
                    thread_id: r.try_get("thread_id")?,
                    scope_pattern: r.try_get("scope_pattern")?,
                    expires_at: r.try_get("expires_at")?,
                    created_at: r.try_get("created_at")?,
                })
            })
            .collect()
    }

    pub async fn clear_autonomy_grants(&self, thread_id: &str) -> Result<u64> {
        let done = sqlx::query("DELETE FROM autonomy_grants WHERE thread_id = ?")
            .bind(thread_id)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected())
    }

    // --- goals (persistent proactive objectives)

    pub async fn create_goal(&self, g: &NewGoal<'_>) -> Result<()> {
        let ts = now();
        sqlx::query(
            "INSERT INTO goals (
               goal_id, title, description, status, project_id, thread_id, role_profile,
               check_interval_secs, next_check_at, milestones_json, notify_whatsapp,
               created_at, updated_at
             )
             VALUES (?, ?, ?, 'ACTIVE', ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(g.goal_id)
        .bind(g.title)
        .bind(g.description)
        .bind(g.project_id)
        .bind(g.thread_id)
        .bind(g.role_profile)
        .bind(g.check_interval_secs.max(60))
        .bind(g.next_check_at)
        .bind(g.milestones_json)
        .bind(if g.notify_whatsapp { 1i64 } else { 0i64 })
        .bind(ts)
        .bind(ts)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_goal(&self, goal_id: &str) -> Result<Option<Goal>> {
        sqlx::query(
            "SELECT goal_id, title, description, status, project_id, thread_id, role_profile,
                    check_interval_secs, next_check_at, last_check_at, milestones_json,
                    state_json, last_summary, notify_whatsapp, category, icon_key,
                    next_action, library_item_id, space_id, pinned, created_at, updated_at
             FROM goals WHERE goal_id = ?",
        )
        .bind(goal_id)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| goal_from_row(&r))
        .transpose()
    }

    pub async fn list_goals(&self, limit: i64) -> Result<Vec<Goal>> {
        sqlx::query(
            "SELECT goal_id, title, description, status, project_id, thread_id, role_profile,
                    check_interval_secs, next_check_at, last_check_at, milestones_json,
                    state_json, last_summary, notify_whatsapp, category, icon_key,
                    next_action, library_item_id, space_id, pinned, created_at, updated_at
             FROM goals ORDER BY pinned DESC, CASE status WHEN 'ACTIVE' THEN 0 WHEN 'PAUSED' THEN 1 ELSE 2 END, updated_at DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(goal_from_row)
        .collect()
    }

    pub async fn due_goals(&self, ts: i64) -> Result<Vec<Goal>> {
        sqlx::query(
            "SELECT goal_id, title, description, status, project_id, thread_id, role_profile,
                    check_interval_secs, next_check_at, last_check_at, milestones_json,
                    state_json, last_summary, notify_whatsapp, category, icon_key,
                    next_action, library_item_id, space_id, pinned, created_at, updated_at
             FROM goals WHERE status = 'ACTIVE' AND next_check_at <= ?
             ORDER BY next_check_at ASC LIMIT 8",
        )
        .bind(ts)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(goal_from_row)
        .collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_goal_metadata(
        &self,
        goal_id: &str,
        category: Option<&str>,
        icon_key: Option<&str>,
        next_action: Option<&str>,
        library_item_id: Option<&str>,
        space_id: Option<&str>,
        pinned: Option<bool>,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE goals
             SET category = COALESCE(?, category),
                 icon_key = COALESCE(?, icon_key),
                 next_action = COALESCE(?, next_action),
                 library_item_id = COALESCE(?, library_item_id),
                 space_id = COALESCE(?, space_id),
                 pinned = COALESCE(?, pinned),
                 updated_at = ?
             WHERE goal_id = ?",
        )
        .bind(category)
        .bind(icon_key)
        .bind(next_action)
        .bind(library_item_id)
        .bind(space_id)
        .bind(pinned.map(|b| if b { 1i64 } else { 0i64 }))
        .bind(now())
        .bind(goal_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn claim_goal_check(
        &self,
        goal_id: &str,
        next_check_at: i64,
        ts: i64,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE goals
             SET last_check_at = ?, next_check_at = ?, updated_at = ?
             WHERE goal_id = ? AND status = 'ACTIVE' AND next_check_at <= ?",
        )
        .bind(ts)
        .bind(next_check_at)
        .bind(ts)
        .bind(goal_id)
        .bind(ts)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn update_goal_progress(
        &self,
        goal_id: &str,
        status: Option<GoalStatus>,
        milestones_json: Option<&str>,
        state_json: Option<&str>,
        last_summary: Option<&str>,
        next_check_at: Option<i64>,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE goals
             SET status = COALESCE(?, status),
                 milestones_json = COALESCE(?, milestones_json),
                 state_json = COALESCE(?, state_json),
                 last_summary = COALESCE(?, last_summary),
                 next_check_at = COALESCE(?, next_check_at),
                 updated_at = ?
             WHERE goal_id = ?",
        )
        .bind(status.map(|s| s.as_str()))
        .bind(milestones_json)
        .bind(state_json)
        .bind(last_summary)
        .bind(next_check_at)
        .bind(now())
        .bind(goal_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    // --- triggers (event-driven webhooks & command watchers)

    pub async fn create_trigger(&self, t: &NewTrigger<'_>) -> Result<()> {
        sqlx::query(
            "INSERT INTO triggers (
               trigger_id, name, kind, config_json, action_prompt, role_profile,
               goal_id, cooldown_secs, enabled, created_at
             )
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(t.trigger_id)
        .bind(t.name)
        .bind(t.kind.as_str())
        .bind(t.config_json)
        .bind(t.action_prompt)
        .bind(t.role_profile)
        .bind(t.goal_id)
        .bind(t.cooldown_secs.max(10))
        .bind(if t.enabled { 1i64 } else { 0i64 })
        .bind(now())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_trigger(&self, trigger_id: &str) -> Result<Option<Trigger>> {
        sqlx::query(
            "SELECT trigger_id, name, kind, config_json, action_prompt, role_profile,
                    goal_id, cooldown_secs, last_fired_at, last_fingerprint, enabled, created_at
             FROM triggers WHERE trigger_id = ?",
        )
        .bind(trigger_id)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| trigger_from_row(&r))
        .transpose()
    }

    pub async fn list_triggers(&self) -> Result<Vec<Trigger>> {
        sqlx::query(
            "SELECT trigger_id, name, kind, config_json, action_prompt, role_profile,
                    goal_id, cooldown_secs, last_fired_at, last_fingerprint, enabled, created_at
             FROM triggers ORDER BY enabled DESC, created_at DESC",
        )
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(trigger_from_row)
        .collect()
    }

    pub async fn list_enabled_command_triggers(&self) -> Result<Vec<Trigger>> {
        sqlx::query(
            "SELECT trigger_id, name, kind, config_json, action_prompt, role_profile,
                    goal_id, cooldown_secs, last_fired_at, last_fingerprint, enabled, created_at
             FROM triggers WHERE enabled = 1 AND kind = 'command_watch'
             ORDER BY created_at ASC",
        )
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(trigger_from_row)
        .collect()
    }

    pub async fn mark_trigger_fired(
        &self,
        trigger_id: &str,
        fingerprint: Option<&str>,
        ts: i64,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE triggers
             SET last_fired_at = ?, last_fingerprint = COALESCE(?, last_fingerprint)
             WHERE trigger_id = ?",
        )
        .bind(ts)
        .bind(fingerprint)
        .bind(trigger_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn set_trigger_enabled(&self, trigger_id: &str, enabled: bool) -> Result<bool> {
        let done = sqlx::query("UPDATE triggers SET enabled = ? WHERE trigger_id = ?")
            .bind(if enabled { 1i64 } else { 0i64 })
            .bind(trigger_id)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() == 1)
    }

    // --- agent_messages (inter-agent handoff mailbox)

    pub async fn post_agent_message(&self, m: &NewAgentMessage<'_>) -> Result<i64> {
        sqlx::query_scalar(
            "INSERT INTO agent_messages (root_task_id, from_task_id, to_task_id, topic, content, artifacts_json, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING msg_id",
        )
        .bind(m.root_task_id)
        .bind(m.from_task_id)
        .bind(m.to_task_id)
        .bind(m.topic)
        .bind(m.content)
        .bind(m.artifacts_json)
        .bind(now())
        .fetch_one(&self.pool)
        .await
    }

    /// Returns the latest handoff message from `from_task_id` to `to_task_id` on `topic`.
    pub async fn latest_agent_message_from(
        &self,
        from_task_id: &str,
        to_task_id: &str,
        topic: &str,
    ) -> Result<Option<AgentMessage>> {
        sqlx::query(
            "SELECT msg_id, root_task_id, from_task_id, to_task_id, topic, content, artifacts_json, read_at, created_at
             FROM agent_messages
             WHERE from_task_id = ? AND to_task_id = ? AND topic = ?
             ORDER BY msg_id DESC LIMIT 1",
        )
        .bind(from_task_id)
        .bind(to_task_id)
        .bind(topic)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| agent_message_from_row(&r))
        .transpose()
    }

    pub async fn list_agent_messages(
        &self,
        root_task_id: &str,
        to_task_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<AgentMessage>> {
        let rows = match to_task_id {
            Some(target) => {
                sqlx::query(
                    "SELECT msg_id, root_task_id, from_task_id, to_task_id, topic, content, artifacts_json, read_at, created_at
                     FROM agent_messages
                     WHERE root_task_id = ? AND (to_task_id IS NULL OR to_task_id = ?)
                     ORDER BY msg_id DESC LIMIT ?",
                )
                .bind(root_task_id)
                .bind(target)
                .bind(limit.clamp(1, 200))
                .fetch_all(&self.pool)
                .await?
            }
            None => {
                sqlx::query(
                    "SELECT msg_id, root_task_id, from_task_id, to_task_id, topic, content, artifacts_json, read_at, created_at
                     FROM agent_messages
                     WHERE root_task_id = ?
                     ORDER BY msg_id DESC LIMIT ?",
                )
                .bind(root_task_id)
                .bind(limit.clamp(1, 200))
                .fetch_all(&self.pool)
                .await?
            }
        };
        let mut msgs: Vec<AgentMessage> = rows
            .iter()
            .map(agent_message_from_row)
            .collect::<Result<Vec<_>>>()?;
        msgs.reverse();
        Ok(msgs)
    }

    // --- ui_preferences (theONEBOT themes, motions, custom presets)

    pub async fn get_ui_preferences(&self, profile_key: &str) -> Result<Option<(String, i64)>> {
        let row = sqlx::query(
            "SELECT payload_json, updated_at FROM ui_preferences WHERE profile_key = ?",
        )
        .bind(profile_key)
        .fetch_optional(&self.pool)
        .await?;
        match row {
            Some(r) => Ok(Some((r.try_get("payload_json")?, r.try_get("updated_at")?))),
            None => Ok(None),
        }
    }

    pub async fn upsert_ui_preferences(
        &self,
        profile_key: &str,
        payload_json: &str,
        ts: i64,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO ui_preferences (profile_key, payload_json, updated_at)
             VALUES (?, ?, ?)
             ON CONFLICT(profile_key) DO UPDATE SET
               payload_json = excluded.payload_json,
               updated_at = excluded.updated_at",
        )
        .bind(profile_key)
        .bind(payload_json)
        .bind(ts)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    // --- whatsapp_outbound_log (proactive self-chat pushes visible to WhatsApp turns)

    /// Records a proactive message pushed to the owner's WhatsApp self-chat,
    /// collapsing repeated alerts with the same normalized first-line fingerprint
    /// within a 6-hour window so spam never crowds out distinct notifications.
    pub async fn record_whatsapp_outbound(&self, source: &str, text: &str, now: i64) -> Result<()> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        // Bound stored text so a huge payload never bloats the ledger.
        let stored_text: String = trimmed.chars().take(4_000).collect();
        let fp = whatsapp_outbound_fingerprint(&stored_text);
        let dedup_since = now.saturating_sub(6 * 3600);

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let existing: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM whatsapp_outbound_log
             WHERE fingerprint = ? AND updated_at >= ?
             ORDER BY updated_at DESC, id DESC
             LIMIT 1",
        )
        .bind(&fp)
        .bind(dedup_since)
        .fetch_optional(&mut *tx)
        .await?;

        if let Some(id) = existing {
            sqlx::query(
                "UPDATE whatsapp_outbound_log
                 SET source = ?, text = ?, repeat_count = repeat_count + 1, updated_at = ?
                 WHERE id = ?",
            )
            .bind(source)
            .bind(&stored_text)
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query(
                "INSERT INTO whatsapp_outbound_log
                   (source, fingerprint, text, repeat_count, created_at, updated_at)
                 VALUES (?, ?, ?, 1, ?, ?)",
            )
            .bind(source)
            .bind(&fp)
            .bind(&stored_text)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }

        // Keep the latest 120 entries bounded.
        sqlx::query(
            "DELETE FROM whatsapp_outbound_log
             WHERE id NOT IN (
               SELECT id FROM whatsapp_outbound_log
               ORDER BY updated_at DESC, id DESC
               LIMIT 120
             )",
        )
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(())
    }

    /// Returns up to `limit` recent proactive self-chat notifications updated at
    /// or after `since_ts`, ordered chronologically (oldest -> newest).
    pub async fn recent_whatsapp_outbound(
        &self,
        since_ts: i64,
        limit: i64,
    ) -> Result<Vec<WhatsAppOutboundEntry>> {
        let rows = sqlx::query(
            "SELECT id, source, text, repeat_count, created_at, updated_at
             FROM whatsapp_outbound_log
             WHERE updated_at >= ?
             ORDER BY updated_at DESC, id DESC
             LIMIT ?",
        )
        .bind(since_ts)
        .bind(limit.clamp(1, 100))
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            out.push(WhatsAppOutboundEntry {
                id: r.try_get("id")?,
                source: r.try_get("source")?,
                text: r.try_get("text")?,
                repeat_count: r.try_get("repeat_count")?,
                created_at: r.try_get("created_at")?,
                updated_at: r.try_get("updated_at")?,
            });
        }
        out.reverse();
        Ok(out)
    }

    /// Aggregates 24h & 7d token/KV-cache telemetry across routed `slot_usage_events`,
    /// external-session `MODEL_CALL` events, and 0-token script crons.
    pub async fn token_telemetry_summary(&self, ts: i64) -> Result<TokenTelemetrySummary> {
        let since_24h = ts.saturating_sub(86_400);
        let since_7d = ts.saturating_sub(7 * 86_400);

        let slot_row = sqlx::query(
            "SELECT
                SUM(CASE WHEN created_at >= ?1 THEN 1 ELSE 0 END) AS calls_24h,
                COALESCE(SUM(CASE WHEN created_at >= ?1 THEN MAX(tokens_in, cache_read_tokens + cache_write_tokens) ELSE 0 END), 0) AS in_24h,
                COALESCE(SUM(CASE WHEN created_at >= ?1 THEN tokens_out ELSE 0 END), 0) AS out_24h,
                COALESCE(SUM(CASE WHEN created_at >= ?1 THEN cache_read_tokens ELSE 0 END), 0) AS cache_24h,
                COALESCE(SUM(CASE WHEN created_at >= ?1 THEN cache_write_tokens ELSE 0 END), 0) AS cache_write_24h,
                COALESCE(SUM(CASE WHEN created_at >= ?1 THEN cost_usd ELSE 0.0 END), 0.0) AS cost_24h,
                COUNT(*) AS calls_7d,
                COALESCE(SUM(MAX(tokens_in, cache_read_tokens + cache_write_tokens)), 0) AS in_7d,
                COALESCE(SUM(tokens_out), 0) AS out_7d,
                COALESCE(SUM(cache_read_tokens), 0) AS cache_7d,
                COALESCE(SUM(cache_write_tokens), 0) AS cache_write_7d,
                COALESCE(SUM(cost_usd), 0.0) AS cost_7d
             FROM slot_usage_events
             WHERE created_at >= ?2",
        )
        .bind(since_24h)
        .bind(since_7d)
        .fetch_one(&self.pool)
        .await?;

        // External sessions (Claude Code / Antigravity / Codex / Grok Build resume) log
        // `MODEL_CALL` directly to `events` with `"source"` set, without duplicating into
        // `slot_usage_events`. Claude Code and Grok Build report uncached `input_tokens`
        // separately from `cache_read_tokens`, so normalize their total input to match
        // `nexus-router`'s inclusive `tokens_in` contract.
        let ext_row = sqlx::query(
            "SELECT
                SUM(CASE WHEN created_at >= ?1 THEN 1 ELSE 0 END) AS calls_24h,
                COALESCE(SUM(CASE WHEN created_at >= ?1 THEN
                    tokens_in + CASE WHEN json_extract(payload_json, '$.source') IN ('claude-code', 'grok-build')
                        THEN COALESCE(CAST(json_extract(payload_json, '$.cache_read_tokens') AS INTEGER), 0)
                           + COALESCE(CAST(json_extract(payload_json, '$.cache_write_tokens') AS INTEGER), 0)
                        ELSE 0 END
                ELSE 0 END), 0) AS in_24h,
                COALESCE(SUM(CASE WHEN created_at >= ?1 THEN tokens_out ELSE 0 END), 0) AS out_24h,
                COALESCE(SUM(CASE WHEN created_at >= ?1 THEN COALESCE(CAST(json_extract(payload_json, '$.cache_read_tokens') AS INTEGER), 0) ELSE 0 END), 0) AS cache_24h,
                COALESCE(SUM(CASE WHEN created_at >= ?1 THEN COALESCE(CAST(json_extract(payload_json, '$.cache_write_tokens') AS INTEGER), 0) ELSE 0 END), 0) AS cache_write_24h,
                COUNT(*) AS calls_7d,
                COALESCE(SUM(
                    tokens_in + CASE WHEN json_extract(payload_json, '$.source') IN ('claude-code', 'grok-build')
                        THEN COALESCE(CAST(json_extract(payload_json, '$.cache_read_tokens') AS INTEGER), 0)
                           + COALESCE(CAST(json_extract(payload_json, '$.cache_write_tokens') AS INTEGER), 0)
                        ELSE 0 END
                ), 0) AS in_7d,
                COALESCE(SUM(tokens_out), 0) AS out_7d,
                COALESCE(SUM(COALESCE(CAST(json_extract(payload_json, '$.cache_read_tokens') AS INTEGER), 0)), 0) AS cache_7d,
                COALESCE(SUM(COALESCE(CAST(json_extract(payload_json, '$.cache_write_tokens') AS INTEGER), 0)), 0) AS cache_write_7d
             FROM events
             WHERE event_type = 'MODEL_CALL'
               AND created_at >= ?2
               AND json_valid(payload_json)
               AND json_extract(payload_json, '$.source') IS NOT NULL",
        )
        .bind(since_24h)
        .bind(since_7d)
        .fetch_one(&self.pool)
        .await?;

        let u64_col = |row: &sqlx::sqlite::SqliteRow, col: &str| -> Result<u64> {
            Ok(row.try_get::<Option<i64>, _>(col)?.unwrap_or(0).max(0) as u64)
        };

        let window_24h = TokenWindowTotals {
            calls: u64_col(&slot_row, "calls_24h")?.saturating_add(u64_col(&ext_row, "calls_24h")?),
            tokens_in: u64_col(&slot_row, "in_24h")?.saturating_add(u64_col(&ext_row, "in_24h")?),
            tokens_out: u64_col(&slot_row, "out_24h")?
                .saturating_add(u64_col(&ext_row, "out_24h")?),
            cache_read_tokens: u64_col(&slot_row, "cache_24h")?
                .saturating_add(u64_col(&ext_row, "cache_24h")?),
            cache_write_tokens: u64_col(&slot_row, "cache_write_24h")?
                .saturating_add(u64_col(&ext_row, "cache_write_24h")?),
            cost_usd: slot_row.try_get::<f64, _>("cost_24h")?.max(0.0),
        };

        let window_7d = TokenWindowTotals {
            calls: u64_col(&slot_row, "calls_7d")?.saturating_add(u64_col(&ext_row, "calls_7d")?),
            tokens_in: u64_col(&slot_row, "in_7d")?.saturating_add(u64_col(&ext_row, "in_7d")?),
            tokens_out: u64_col(&slot_row, "out_7d")?.saturating_add(u64_col(&ext_row, "out_7d")?),
            cache_read_tokens: u64_col(&slot_row, "cache_7d")?
                .saturating_add(u64_col(&ext_row, "cache_7d")?),
            cache_write_tokens: u64_col(&slot_row, "cache_write_7d")?
                .saturating_add(u64_col(&ext_row, "cache_write_7d")?),
            cost_usd: slot_row.try_get::<f64, _>("cost_7d")?.max(0.0),
        };

        let cron_row = sqlx::query(
            "SELECT
                SUM(CASE WHEN kind = 'script' THEN 1 ELSE 0 END) AS script_total,
                SUM(CASE WHEN kind = 'script' AND enabled != 0 THEN 1 ELSE 0 END) AS script_enabled,
                SUM(CASE WHEN kind = 'agent' THEN 1 ELSE 0 END) AS agent_total,
                SUM(CASE WHEN kind = 'agent' AND enabled != 0 THEN 1 ELSE 0 END) AS agent_enabled
             FROM cron_jobs",
        )
        .fetch_one(&self.pool)
        .await?;

        // Count actual script cron executions recorded by CronWatchdog's TASK_CREATED event.
        let zero_token_runs_24h: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM events
             WHERE event_type = 'TASK_CREATED'
               AND created_at >= ?
               AND json_valid(payload_json)
               AND json_extract(payload_json, '$.cron_id') IS NOT NULL
               AND json_extract(payload_json, '$.kind') = 'script'",
        )
        .bind(since_24h)
        .fetch_one(&self.pool)
        .await?;

        Ok(TokenTelemetrySummary {
            window_24h,
            window_7d,
            crons: CronEconomySummary {
                script_total: u64_col(&cron_row, "script_total")?,
                script_enabled: u64_col(&cron_row, "script_enabled")?,
                agent_total: u64_col(&cron_row, "agent_total")?,
                agent_enabled: u64_col(&cron_row, "agent_enabled")?,
                zero_token_runs_24h: zero_token_runs_24h.max(0) as u64,
            },
        })
    }

    // --- Proactive Companion (signals, ideas, feed, library, learnings, spaces)

    /// Ensures the singleton `tsk_companion_system` row exists so direct UI/API
    /// companion mutations can emit SSE `events` without violating `events.task_id` FK.
    pub async fn ensure_companion_system_task(&self) -> Result<&'static str> {
        let ts = now();
        sqlx::query(
            "INSERT OR IGNORE INTO tasks (
               task_id, root_task_id, parent_task_id, depth, role, objective, status, sensitivity, created_at, updated_at
             ) VALUES ('tsk_companion_system', 'tsk_companion_system', NULL, 0, 'companion', 'Companion system event stream', 'DONE', 'standard', ?, ?)",
        )
        .bind(ts)
        .bind(ts)
        .execute(&self.pool)
        .await?;
        Ok("tsk_companion_system")
    }

    pub async fn upsert_signal_snapshot(
        &self,
        source_key: &str,
        fingerprint: &str,
        payload_json: &str,
        item_count: i64,
        status: &str,
        collected_at: i64,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO signal_snapshots (source_key, fingerprint, payload_json, item_count, status, collected_at)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(source_key) DO UPDATE SET
               fingerprint = excluded.fingerprint,
               payload_json = excluded.payload_json,
               item_count = excluded.item_count,
               status = excluded.status,
               collected_at = excluded.collected_at",
        )
        .bind(source_key)
        .bind(fingerprint)
        .bind(payload_json)
        .bind(item_count)
        .bind(status)
        .bind(collected_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_signal_snapshot(&self, source_key: &str) -> Result<Option<SignalSnapshot>> {
        sqlx::query(
            "SELECT source_key, fingerprint, payload_json, item_count, status, collected_at
             FROM signal_snapshots WHERE source_key = ?",
        )
        .bind(source_key)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| {
            Ok(SignalSnapshot {
                source_key: r.try_get("source_key")?,
                fingerprint: r.try_get("fingerprint")?,
                payload_json: r.try_get("payload_json")?,
                item_count: r.try_get("item_count")?,
                status: r.try_get("status")?,
                collected_at: r.try_get("collected_at")?,
            })
        })
        .transpose()
    }

    pub async fn list_signal_snapshots(&self) -> Result<Vec<SignalSnapshot>> {
        sqlx::query(
            "SELECT source_key, fingerprint, payload_json, item_count, status, collected_at
             FROM signal_snapshots ORDER BY collected_at DESC",
        )
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(|r| {
            Ok(SignalSnapshot {
                source_key: r.try_get("source_key")?,
                fingerprint: r.try_get("fingerprint")?,
                payload_json: r.try_get("payload_json")?,
                item_count: r.try_get("item_count")?,
                status: r.try_get("status")?,
                collected_at: r.try_get("collected_at")?,
            })
        })
        .collect()
    }

    pub async fn list_spaces(&self) -> Result<Vec<Space>> {
        sqlx::query(
            "SELECT space_id, name, icon_key, description, instructions, sort_order, created_at, updated_at
             FROM spaces ORDER BY sort_order ASC, created_at ASC",
        )
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(|r| {
            Ok(Space {
                space_id: r.try_get("space_id")?,
                name: r.try_get("name")?,
                icon_key: r.try_get("icon_key")?,
                description: r.try_get("description")?,
                instructions: r.try_get("instructions")?,
                sort_order: r.try_get("sort_order")?,
                created_at: r.try_get("created_at")?,
                updated_at: r.try_get("updated_at")?,
            })
        })
        .collect()
    }

    /// Inserts or refreshes an idea unless an identical fingerprint was dismissed
    /// within the last 7 days (anti-nag suppression). Returns `Ok(true)` if inserted/updated.
    pub async fn upsert_companion_idea(&self, idea: &NewCompanionIdea<'_>) -> Result<bool> {
        let ts = now();
        let cooldown_cutoff = ts - 7 * 86_400;
        let existing: Option<(String, String, i64)> = sqlx::query_as(
            "SELECT idea_id, status, updated_at FROM companion_ideas WHERE fingerprint = ?",
        )
        .bind(idea.fingerprint)
        .fetch_optional(&self.pool)
        .await?;

        if let Some((existing_id, status, updated_at)) = existing {
            if status == IdeaStatus::Dismissed.as_str() && updated_at >= cooldown_cutoff {
                return Ok(false);
            }
            if status == IdeaStatus::Preparing.as_str()
                || status == IdeaStatus::Ready.as_str()
                || status == IdeaStatus::Snoozed.as_str()
            {
                return Ok(false);
            }
            sqlx::query(
                "UPDATE companion_ideas
                 SET title = ?, summary = ?, category = ?, icon_key = ?, action_prompt = ?,
                     source_refs_json = ?, confidence = ?, status = 'OPEN',
                     expires_at = ?, updated_at = ?
                 WHERE idea_id = ?",
            )
            .bind(idea.title)
            .bind(idea.summary)
            .bind(idea.category)
            .bind(idea.icon_key)
            .bind(idea.action_prompt)
            .bind(idea.source_refs_json)
            .bind(idea.confidence.clamp(0.0, 1.0))
            .bind(idea.expires_at)
            .bind(ts)
            .bind(&existing_id)
            .execute(&self.pool)
            .await?;
            return Ok(true);
        }

        sqlx::query(
            "INSERT INTO companion_ideas (
               idea_id, fingerprint, title, summary, category, icon_key, action_prompt,
               source_refs_json, confidence, status, goal_id, space_id, expires_at,
               created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'OPEN', ?, ?, ?, ?, ?)",
        )
        .bind(idea.idea_id)
        .bind(idea.fingerprint)
        .bind(idea.title)
        .bind(idea.summary)
        .bind(idea.category)
        .bind(idea.icon_key)
        .bind(idea.action_prompt)
        .bind(idea.source_refs_json)
        .bind(idea.confidence.clamp(0.0, 1.0))
        .bind(idea.goal_id)
        .bind(idea.space_id)
        .bind(idea.expires_at)
        .bind(ts)
        .bind(ts)
        .execute(&self.pool)
        .await?;
        Ok(true)
    }

    pub async fn get_companion_idea(&self, idea_id: &str) -> Result<Option<CompanionIdea>> {
        sqlx::query(
            "SELECT idea_id, fingerprint, title, summary, category, icon_key, action_prompt,
                    source_refs_json, confidence, status, library_item_id, thread_id,
                    goal_id, space_id, task_id, feedback_note, snoozed_until, expires_at,
                    created_at, updated_at
             FROM companion_ideas WHERE idea_id = ?",
        )
        .bind(idea_id)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| companion_idea_from_row(&r))
        .transpose()
    }

    pub async fn list_companion_ideas(
        &self,
        status: Option<IdeaStatus>,
        category: Option<&str>,
        limit: i64,
    ) -> Result<Vec<CompanionIdea>> {
        let status_str = status.map(|s| s.as_str());
        sqlx::query(
            "SELECT idea_id, fingerprint, title, summary, category, icon_key, action_prompt,
                    source_refs_json, confidence, status, library_item_id, thread_id,
                    goal_id, space_id, task_id, feedback_note, snoozed_until, expires_at,
                    created_at, updated_at
             FROM companion_ideas
             WHERE ((? IS NULL AND status IN ('OPEN', 'PREPARING', 'READY')) OR (? IS NOT NULL AND status = ?))
               AND (? IS NULL OR category = ?)
             ORDER BY CASE status WHEN 'READY' THEN 0 WHEN 'PREPARING' THEN 1 WHEN 'OPEN' THEN 2 ELSE 3 END,
                      updated_at DESC
             LIMIT ?",
        )
        .bind(status_str)
        .bind(status_str)
        .bind(status_str)
        .bind(category)
        .bind(category)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(companion_idea_from_row)
        .collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_companion_idea_status(
        &self,
        idea_id: &str,
        status: IdeaStatus,
        library_item_id: Option<&str>,
        thread_id: Option<&str>,
        task_id: Option<&str>,
        feedback_note: Option<&str>,
        snoozed_until: Option<i64>,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE companion_ideas
             SET status = ?,
                 library_item_id = COALESCE(?, library_item_id),
                 thread_id = COALESCE(?, thread_id),
                 task_id = COALESCE(?, task_id),
                 feedback_note = COALESCE(?, feedback_note),
                 snoozed_until = ?,
                 updated_at = ?
             WHERE idea_id = ?",
        )
        .bind(status.as_str())
        .bind(library_item_id)
        .bind(thread_id)
        .bind(task_id)
        .bind(feedback_note)
        .bind(snoozed_until)
        .bind(now())
        .bind(idea_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn claim_idea_for_preparing(&self, idea_id: &str) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE companion_ideas
             SET status = 'PREPARING', updated_at = ?
             WHERE idea_id = ? AND status IN ('OPEN', 'READY')",
        )
        .bind(now())
        .bind(idea_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn finish_prepared_idea(
        &self,
        idea_id: &str,
        library_item_id: &str,
        task_id: &str,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE companion_ideas
             SET status = 'READY',
                 library_item_id = ?,
                 task_id = ?,
                 updated_at = ?
             WHERE idea_id = ? AND status = 'PREPARING'",
        )
        .bind(library_item_id)
        .bind(task_id)
        .bind(now())
        .bind(idea_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn expire_stale_ideas(&self, ts: i64) -> Result<u64> {
        let expired = sqlx::query(
            "UPDATE companion_ideas
             SET status = 'EXPIRED', updated_at = ?
             WHERE status = 'OPEN' AND expires_at <= ?",
        )
        .bind(ts)
        .bind(ts)
        .execute(&self.pool)
        .await?;
        // Wake up snoozed ideas whose snooze window elapsed.
        sqlx::query(
            "UPDATE companion_ideas
             SET status = 'OPEN', snoozed_until = NULL, updated_at = ?
             WHERE status = 'SNOOZED' AND snoozed_until IS NOT NULL AND snoozed_until <= ?",
        )
        .bind(ts)
        .bind(ts)
        .execute(&self.pool)
        .await?;
        Ok(expired.rows_affected())
    }

    pub async fn count_active_ideas(&self) -> Result<i64> {
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM companion_ideas WHERE status IN ('OPEN', 'PREPARING', 'READY')",
        )
        .fetch_one(&self.pool)
        .await
    }

    pub async fn count_recent_dismissals_by_category(
        &self,
        category: &str,
        since_ts: i64,
    ) -> Result<i64> {
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM companion_ideas
             WHERE category = ? AND status = 'DISMISSED' AND updated_at >= ?",
        )
        .bind(category)
        .bind(since_ts)
        .fetch_one(&self.pool)
        .await
    }

    pub async fn delete_companion_idea(&self, idea_id: &str) -> Result<bool> {
        let done = sqlx::query("DELETE FROM companion_ideas WHERE idea_id = ?")
            .bind(idea_id)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn insert_feed_item(&self, item: &NewFeedItem<'_>) -> Result<String> {
        let ts = now();
        if let Some(dk) = item.dedup_key {
            let existing: Option<String> =
                sqlx::query_scalar("SELECT item_id FROM feed_items WHERE dedup_key = ?")
                    .bind(dk)
                    .fetch_optional(&self.pool)
                    .await?;
            if let Some(eid) = existing {
                sqlx::query(
                    "UPDATE feed_items
                     SET title = ?, body_md = ?, category = ?, icon_key = ?, priority = ?,
                         linked_goal_id = COALESCE(?, linked_goal_id),
                         linked_idea_id = COALESCE(?, linked_idea_id),
                         linked_library_id = COALESCE(?, linked_library_id),
                         linked_approval_id = COALESCE(?, linked_approval_id),
                         read_at = NULL, created_at = ?
                     WHERE item_id = ?",
                )
                .bind(item.title)
                .bind(item.body_md)
                .bind(item.category)
                .bind(item.icon_key)
                .bind(item.priority)
                .bind(item.linked_goal_id)
                .bind(item.linked_idea_id)
                .bind(item.linked_library_id)
                .bind(item.linked_approval_id)
                .bind(ts)
                .bind(&eid)
                .execute(&self.pool)
                .await?;
                return Ok(eid);
            }
        }
        sqlx::query(
            "INSERT INTO feed_items (
               item_id, dedup_key, kind, title, body_md, category, icon_key, priority,
               linked_goal_id, linked_idea_id, linked_library_id, linked_approval_id,
               space_id, created_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(item.item_id)
        .bind(item.dedup_key)
        .bind(item.kind.as_str())
        .bind(item.title)
        .bind(item.body_md)
        .bind(item.category)
        .bind(item.icon_key)
        .bind(item.priority)
        .bind(item.linked_goal_id)
        .bind(item.linked_idea_id)
        .bind(item.linked_library_id)
        .bind(item.linked_approval_id)
        .bind(item.space_id)
        .bind(ts)
        .execute(&self.pool)
        .await?;
        Ok(item.item_id.to_owned())
    }

    pub async fn list_feed_items(
        &self,
        kind: Option<FeedKind>,
        unread_only: bool,
        limit: i64,
    ) -> Result<Vec<FeedItem>> {
        let kind_str = kind.map(|k| k.as_str());
        let unread_flag: i64 = if unread_only { 1 } else { 0 };
        sqlx::query(
            "SELECT item_id, dedup_key, kind, title, body_md, category, icon_key, priority,
                    linked_goal_id, linked_idea_id, linked_library_id, linked_approval_id,
                    space_id, read_at, pinned, created_at
             FROM feed_items
             WHERE (? IS NULL OR kind = ?)
               AND (? = 0 OR read_at IS NULL)
             ORDER BY pinned DESC, created_at DESC
             LIMIT ?",
        )
        .bind(kind_str)
        .bind(kind_str)
        .bind(unread_flag)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(feed_item_from_row)
        .collect()
    }

    pub async fn mark_feed_read(&self, item_id: &str, ts: i64) -> Result<bool> {
        let done =
            sqlx::query("UPDATE feed_items SET read_at = COALESCE(read_at, ?) WHERE item_id = ?")
                .bind(ts)
                .bind(item_id)
                .execute(&self.pool)
                .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn set_feed_pinned(&self, item_id: &str, pinned: bool) -> Result<bool> {
        let done = sqlx::query("UPDATE feed_items SET pinned = ? WHERE item_id = ?")
            .bind(if pinned { 1i64 } else { 0i64 })
            .bind(item_id)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn count_unread_feed(&self) -> Result<i64> {
        sqlx::query_scalar("SELECT COUNT(*) FROM feed_items WHERE read_at IS NULL")
            .fetch_one(&self.pool)
            .await
    }

    pub async fn create_library_item(&self, item: &NewLibraryItem<'_>) -> Result<()> {
        let ts = now();
        sqlx::query(
            "INSERT INTO library_items (
               item_id, title, kind, category, content_md, summary, source,
               source_path, source_hash, status, goal_id, idea_id, thread_id, space_id,
               created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(item.item_id)
        .bind(item.title)
        .bind(item.kind.as_str())
        .bind(item.category)
        .bind(item.content_md)
        .bind(item.summary)
        .bind(item.source)
        .bind(item.source_path)
        .bind(item.source_hash)
        .bind(item.status.as_str())
        .bind(item.goal_id)
        .bind(item.idea_id)
        .bind(item.thread_id)
        .bind(item.space_id)
        .bind(ts)
        .bind(ts)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Idempotently mirrors an external orchestrator's markdown document
    /// keyed by `source_path`, skipping SQLite writes when `source_hash` matches.
    /// Returns `Ok(true)` if inserted or updated.
    pub async fn upsert_library_mirror(&self, item: &NewLibraryItem<'_>) -> Result<bool> {
        let Some(src_path) = item.source_path else {
            return Ok(false);
        };
        let existing: Option<(String, Option<String>)> =
            sqlx::query_as("SELECT item_id, source_hash FROM library_items WHERE source_path = ?")
                .bind(src_path)
                .fetch_optional(&self.pool)
                .await?;

        if let Some((eid, prev_hash)) = existing {
            if prev_hash.as_deref() == item.source_hash && item.source_hash.is_some() {
                return Ok(false);
            }
            let ts = now();
            sqlx::query(
                "UPDATE library_items
                 SET title = ?, kind = ?, category = ?, content_md = ?, summary = ?,
                     source_hash = ?, updated_at = ?
                 WHERE item_id = ?",
            )
            .bind(item.title)
            .bind(item.kind.as_str())
            .bind(item.category)
            .bind(item.content_md)
            .bind(item.summary)
            .bind(item.source_hash)
            .bind(ts)
            .bind(&eid)
            .execute(&self.pool)
            .await?;
            return Ok(true);
        }

        self.create_library_item(item).await?;
        Ok(true)
    }

    pub async fn get_library_item(&self, item_id: &str) -> Result<Option<LibraryItem>> {
        sqlx::query(
            "SELECT item_id, title, kind, category, content_md, summary, source,
                    source_path, source_hash, status, goal_id, idea_id, thread_id, space_id,
                    pinned, last_edited_diff, created_at, updated_at
             FROM library_items WHERE item_id = ?",
        )
        .bind(item_id)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| library_item_from_row(&r))
        .transpose()
    }

    pub async fn list_library_items(
        &self,
        kind: Option<LibraryKind>,
        category: Option<&str>,
        source: Option<&str>,
        query: Option<&str>,
        limit: i64,
    ) -> Result<Vec<LibraryItem>> {
        let kind_str = kind.map(|k| k.as_str());
        let pattern = query
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("%{}%", s.to_lowercase()));
        let pat_ref = pattern.as_deref();
        sqlx::query(
            "SELECT item_id, title, kind, category, content_md, summary, source,
                    source_path, source_hash, status, goal_id, idea_id, thread_id, space_id,
                    pinned, last_edited_diff, created_at, updated_at
             FROM library_items
             WHERE status != 'ARCHIVED'
               AND (? IS NULL OR kind = ?)
               AND (? IS NULL OR category = ?)
               AND (? IS NULL OR source = ?)
               AND (? IS NULL OR (lower(title) LIKE ? OR lower(summary) LIKE ? OR lower(content_md) LIKE ?))
             ORDER BY pinned DESC, updated_at DESC
             LIMIT ?",
        )
        .bind(kind_str)
        .bind(kind_str)
        .bind(category)
        .bind(category)
        .bind(source)
        .bind(source)
        .bind(pat_ref)
        .bind(pat_ref)
        .bind(pat_ref)
        .bind(pat_ref)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(library_item_from_row)
        .collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_library_item(
        &self,
        item_id: &str,
        title: Option<&str>,
        content_md: Option<&str>,
        summary: Option<&str>,
        status: Option<LibraryStatus>,
        category: Option<&str>,
        pinned: Option<bool>,
        last_edited_diff: Option<&str>,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE library_items
             SET title = COALESCE(?, title),
                 content_md = COALESCE(?, content_md),
                 summary = COALESCE(?, summary),
                 status = COALESCE(?, status),
                 category = COALESCE(?, category),
                 pinned = COALESCE(?, pinned),
                 last_edited_diff = COALESCE(?, last_edited_diff),
                 updated_at = ?
             WHERE item_id = ?",
        )
        .bind(title)
        .bind(content_md)
        .bind(summary)
        .bind(status.map(|s| s.as_str()))
        .bind(category)
        .bind(pinned.map(|b| if b { 1i64 } else { 0i64 }))
        .bind(last_edited_diff)
        .bind(now())
        .bind(item_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn delete_library_item(&self, item_id: &str) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE companion_ideas SET library_item_id = NULL WHERE library_item_id = ?")
            .bind(item_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE feed_items SET linked_library_id = NULL WHERE linked_library_id = ?")
            .bind(item_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE goals SET library_item_id = NULL WHERE library_item_id = ?")
            .bind(item_id)
            .execute(&mut *tx)
            .await?;
        let done = sqlx::query("DELETE FROM library_items WHERE item_id = ?")
            .bind(item_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn create_learning(&self, l: &NewCompanionLearning<'_>) -> Result<String> {
        let ts = now();
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT learning_id FROM companion_learnings
             WHERE kind = ? AND lower(trim(statement)) = lower(trim(?))",
        )
        .bind(l.kind.as_str())
        .bind(l.statement)
        .fetch_optional(&self.pool)
        .await?;

        if let Some(eid) = existing {
            sqlx::query(
                "UPDATE companion_learnings
                 SET evidence = CASE WHEN ? != '' THEN ? ELSE evidence END,
                     confidence = MAX(confidence, ?),
                     weight = weight + 0.1,
                     active = 1,
                     updated_at = ?
                 WHERE learning_id = ?",
            )
            .bind(l.evidence)
            .bind(l.evidence)
            .bind(l.confidence.clamp(0.0, 1.0))
            .bind(ts)
            .bind(&eid)
            .execute(&self.pool)
            .await?;
            return Ok(eid);
        }

        sqlx::query(
            "INSERT INTO companion_learnings (
               learning_id, kind, statement, evidence, category, confidence, weight, active, created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, 1, ?, ?)",
        )
        .bind(l.learning_id)
        .bind(l.kind.as_str())
        .bind(l.statement)
        .bind(l.evidence)
        .bind(l.category)
        .bind(l.confidence.clamp(0.0, 1.0))
        .bind(l.weight)
        .bind(ts)
        .bind(ts)
        .execute(&self.pool)
        .await?;
        Ok(l.learning_id.to_owned())
    }

    pub async fn list_learnings(
        &self,
        active_only: bool,
        limit: i64,
    ) -> Result<Vec<CompanionLearning>> {
        let sql = if active_only {
            "SELECT learning_id, kind, statement, evidence, category, confidence, weight, active, created_at, updated_at
             FROM companion_learnings WHERE active = 1 ORDER BY weight DESC, updated_at DESC LIMIT ?"
        } else {
            "SELECT learning_id, kind, statement, evidence, category, confidence, weight, active, created_at, updated_at
             FROM companion_learnings ORDER BY active DESC, weight DESC, updated_at DESC LIMIT ?"
        };
        sqlx::query(sql)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(learning_from_row)
            .collect()
    }

    pub async fn update_learning(
        &self,
        learning_id: &str,
        statement: Option<&str>,
        active: Option<bool>,
        category: Option<&str>,
        weight: Option<f64>,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE companion_learnings
             SET statement = COALESCE(?, statement),
                 active = COALESCE(?, active),
                 category = COALESCE(?, category),
                 weight = COALESCE(?, weight),
                 updated_at = ?
             WHERE learning_id = ?",
        )
        .bind(statement)
        .bind(active.map(|b| if b { 1i64 } else { 0i64 }))
        .bind(category)
        .bind(weight)
        .bind(now())
        .bind(learning_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn bump_category_learning_weight(&self, category: &str, delta: f64) -> Result<u64> {
        let done = sqlx::query(
            "UPDATE companion_learnings
             SET weight = MAX(0.1, MIN(5.0, weight + ?)), updated_at = ?
             WHERE category = ? AND active = 1",
        )
        .bind(delta)
        .bind(now())
        .bind(category)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected())
    }

    pub async fn delete_learning(&self, learning_id: &str) -> Result<bool> {
        let done = sqlx::query("DELETE FROM companion_learnings WHERE learning_id = ?")
            .bind(learning_id)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() == 1)
    }
}

fn whatsapp_outbound_fingerprint(text: &str) -> String {
    // Normalize across the full message body (up to 400 chars) so two distinct
    // alerts that share a header (e.g. two rounds of the same monitor
    // with different findings) never overwrite each other, while repeating
    // countdown alerts (`há 172 min` -> `há 175 min`) still collapse cleanly.
    let mut out = String::with_capacity(text.len().min(400));
    let mut prev_digit = false;
    let mut prev_space = false;
    for ch in text.trim().chars() {
        if out.chars().count() >= 400 {
            break;
        }
        if ch.is_ascii_digit() {
            if !prev_digit {
                out.push('#');
                prev_digit = true;
            }
            prev_space = false;
        } else if ch.is_whitespace() {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
            prev_digit = false;
        } else {
            for low in ch.to_lowercase() {
                out.push(low);
            }
            prev_digit = false;
            prev_space = false;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    async fn ledger() -> (TempDir, Ledger) {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(dir.path().join("ledger.db")).await.unwrap();
        (dir, ledger)
    }

    fn root(task_id: &str, status: TaskStatus) -> NewTask<'_> {
        NewTask {
            task_id,
            root_task_id: task_id,
            parent_task_id: None,
            role: "lead",
            objective: "test objective",
            status,
            sensitivity: Sensitivity::Standard,
        }
    }

    #[tokio::test]
    async fn event_readers_skip_removed_company_event_types() {
        let (_d, ledger) = ledger().await;
        ledger
            .insert_task(&root("t1", TaskStatus::Queued))
            .await
            .unwrap();
        // A ledger written by an older build can hold event types this build no longer knows.
        sqlx::query(
            "INSERT INTO events (task_id, event_type, payload_json, created_at)
             VALUES ('t1', 'COMPANY_MESSAGE', '{}', 1), ('t1', 'ERROR', '{}', 2)",
        )
        .execute(ledger.pool())
        .await
        .unwrap();
        let after = ledger.events_after(0, 100).await.unwrap();
        assert!(after.iter().any(|e| e.event_type == EventType::Error));
        let for_task = ledger.events_for_task("t1").await.unwrap();
        assert!(for_task.iter().any(|e| e.event_type == EventType::Error));
    }

    async fn pragma(conn: &mut sqlx::SqliteConnection, sql: &'static str) -> String {
        let row = sqlx::query(sql).fetch_one(&mut *conn).await.unwrap();
        // PRAGMAs return either TEXT or INTEGER; normalize to text.
        row.try_get::<String, _>(0)
            .or_else(|_| row.try_get::<i64, _>(0).map(|v| v.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn creates_db_and_applies_migrations_and_pragmas() {
        let (dir, ledger) = ledger().await;
        assert!(dir.path().join("ledger.db").exists());

        let names: Vec<String> =
            sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'table'")
                .fetch_all(ledger.pool())
                .await
                .unwrap();
        for t in [
            "slot_health",
            "tasks",
            "events",
            "approvals",
            "cron_jobs",
            "memory_fts",
        ] {
            assert!(names.iter().any(|n| n == t), "missing table {t}: {names:?}");
        }

        // Hold two connections at once so both are distinct pooled connections.
        let mut a = ledger.pool().acquire().await.unwrap();
        let mut b = ledger.pool().acquire().await.unwrap();
        for conn in [&mut *a, &mut *b] {
            assert_eq!(pragma(conn, "PRAGMA journal_mode").await, "wal");
            assert_eq!(pragma(conn, "PRAGMA foreign_keys").await, "1");
            assert_eq!(pragma(conn, "PRAGMA synchronous").await, "1"); // NORMAL
            assert_eq!(pragma(conn, "PRAGMA busy_timeout").await, "5000");
            assert_eq!(pragma(conn, "PRAGMA temp_store").await, "2"); // MEMORY
        }
    }

    #[tokio::test]
    async fn insert_and_read_task() {
        let (_dir, ledger) = ledger().await;
        ledger
            .insert_task(&root("t1", TaskStatus::Queued))
            .await
            .unwrap();
        ledger
            .insert_task(&NewTask {
                parent_task_id: Some("t1"),
                role: "coder",
                ..root("t2", TaskStatus::Running)
            })
            .await
            .unwrap();

        let t2 = ledger.get_task("t2").await.unwrap().unwrap();
        assert_eq!(t2.task_id, "t2");
        assert_eq!(t2.parent_task_id.as_deref(), Some("t1"));
        assert_eq!(t2.role, "coder");
        assert_eq!(t2.status, TaskStatus::Running);
        assert_eq!(t2.depth, 1);
        assert_eq!(t2.sensitivity, Sensitivity::Standard);
        ledger
            .insert_task(&NewTask {
                sensitivity: Sensitivity::LocalOnly,
                ..root("t5", TaskStatus::Queued)
            })
            .await
            .unwrap();
        assert_eq!(
            ledger.get_task("t5").await.unwrap().unwrap().sensitivity,
            Sensitivity::LocalOnly
        );
        assert_eq!(ledger.get_task("t1").await.unwrap().unwrap().depth, 0);
        ledger
            .insert_task(&NewTask {
                root_task_id: "t1",
                parent_task_id: Some("t2"),
                ..root("t4", TaskStatus::Queued)
            })
            .await
            .unwrap();
        assert_eq!(ledger.get_task("t4").await.unwrap().unwrap().depth, 2);
        assert!(ledger.get_task("missing").await.unwrap().is_none());

        // foreign_keys is enforced: an unknown parent is rejected.
        let orphan = NewTask {
            parent_task_id: Some("nope"),
            ..root("t3", TaskStatus::Queued)
        };
        assert!(ledger.insert_task(&orphan).await.is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_event_appends() {
        const WRITERS: usize = 8;
        const PER_WRITER: usize = 50;
        let (_dir, ledger) = ledger().await;
        ledger
            .insert_task(&root("t1", TaskStatus::Running))
            .await
            .unwrap();

        let handles: Vec<_> = (0..WRITERS)
            .map(|w| {
                let ledger = ledger.clone();
                tokio::spawn(async move {
                    let mut ids = Vec::with_capacity(PER_WRITER);
                    for i in 0..PER_WRITER {
                        let payload = format!(r#"{{"writer":{w},"i":{i}}}"#);
                        ids.push(
                            ledger
                                .append_event("t1", EventType::ToolCall, &payload)
                                .await
                                .unwrap(),
                        );
                    }
                    ids
                })
            })
            .collect();
        let mut written = Vec::new();
        for h in handles {
            let ids = h.await.unwrap();
            assert!(
                ids.windows(2).all(|p| p[0] < p[1]),
                "per-writer order broken"
            );
            written.extend(ids);
        }

        let events = ledger.events_for_task("t1").await.unwrap();
        assert_eq!(events.len(), WRITERS * PER_WRITER);
        let seqs: Vec<i64> = events.iter().map(|e| e.seq_id).collect();
        // Fresh DB, no rollbacks: seq_ids are exactly 1..=N, strictly increasing.
        assert_eq!(
            seqs,
            (1..=(WRITERS * PER_WRITER) as i64).collect::<Vec<_>>()
        );
        written.sort_unstable();
        assert_eq!(written, seqs);
        assert!(events.iter().all(|e| e.event_type == EventType::ToolCall));
    }

    #[tokio::test]
    async fn check_constraints_accept_every_variant_and_reject_invalid() {
        let (_dir, ledger) = ledger().await;

        for (i, &status) in TaskStatus::ALL.iter().enumerate() {
            let id = format!("task-{i}");
            ledger.insert_task(&root(&id, status)).await.unwrap();
            assert_eq!(ledger.get_task(&id).await.unwrap().unwrap().status, status);
        }
        let bad_task = sqlx::query(
            "INSERT INTO tasks (task_id, root_task_id, role, objective, status, created_at, updated_at)
             VALUES ('bad', 'bad', 'lead', 'x', ?, 0, 0)",
        )
        .bind("PAUSED")
        .execute(ledger.pool())
        .await;
        assert!(bad_task.unwrap_err().to_string().contains("CHECK"));

        let insert_slot = |slot: String, kind: &'static str, state: &'static str| {
            sqlx::query(
                "INSERT INTO slot_health (slot_id, provider_kind, model_family, circuit_state, updated_at)
                 VALUES (?, ?, 'local', ?, 0)",
            )
            .bind(slot)
            .bind(kind)
            .bind(state)
            .execute(ledger.pool())
        };
        for &kind in ProviderKind::ALL {
            for &state in CircuitState::ALL {
                insert_slot(format!("{kind}-{state}"), kind.as_str(), state.as_str())
                    .await
                    .unwrap();
            }
        }
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM slot_health")
            .fetch_one(ledger.pool())
            .await
            .unwrap();
        assert_eq!(
            n as usize,
            ProviderKind::ALL.len() * CircuitState::ALL.len()
        );

        for (kind, state) in [("cloud", "CLOSED"), ("local", "half_open")] {
            let err = insert_slot(format!("bad-{kind}-{state}"), kind, state)
                .await
                .unwrap_err();
            assert!(err.to_string().contains("CHECK"), "{err}");
        }
    }

    #[tokio::test]
    async fn fts5_porter_match() {
        let (_dir, ledger) = ledger().await;
        sqlx::query("INSERT INTO memory_fts (doc_id, scope, title, content) VALUES (?, ?, ?, ?)")
            .bind("doc-1")
            .bind("global")
            .bind("Routing notes")
            .bind("The router was switching slots after quota errors.")
            .execute(ledger.pool())
            .await
            .unwrap();
        // Porter stemming: "switch" matches "switching".
        let hits: Vec<String> =
            sqlx::query_scalar("SELECT doc_id FROM memory_fts WHERE memory_fts MATCH ?")
                .bind("switch")
                .fetch_all(ledger.pool())
                .await
                .unwrap();
        assert_eq!(hits, vec!["doc-1".to_string()]);
    }

    #[tokio::test]
    async fn slot_health_sync_keeps_circuit_and_tokens_persist() {
        let (_dir, ledger) = ledger().await;
        let row = SlotRow {
            slot_id: "s",
            provider_kind: ProviderKind::Local,
            model_family: "local",
            daily_cap_usd: None,
        };
        ledger.sync_slot(&row, 10).await.unwrap();
        let policy = CooldownPolicy {
            retry_after: None,
            retry_after_cap: 86_400,
            base: 60,
            backoff_cap: 3600,
        };
        assert_eq!(
            ledger
                .record_cooldown("s", 100, &policy, "e1")
                .await
                .unwrap(),
            Some(160)
        );
        assert_eq!(
            ledger
                .record_cooldown("s", 100, &policy, "e2")
                .await
                .unwrap(),
            Some(220)
        );
        ledger
            .sync_slot(
                &SlotRow {
                    model_family: "other",
                    ..row
                },
                200,
            )
            .await
            .unwrap();
        let h = ledger.slot_health("s").await.unwrap().unwrap();
        assert_eq!(h.circuit_state, CircuitState::Cooldown);
        assert_eq!(h.failure_streak, 2);
        assert_eq!(h.model_family, "other");
        assert_eq!(h.last_error.as_deref(), Some("e2"));
        assert_eq!(ledger.all_slot_health().await.unwrap(), vec![h]);
        assert_eq!(
            ledger
                .record_cooldown("ghost", 1, &policy, "x")
                .await
                .unwrap(),
            None
        );

        ledger
            .insert_task(&root("t1", TaskStatus::Running))
            .await
            .unwrap();
        ledger
            .append_event_with_tokens("t1", EventType::ModelCall, "{}", 12, 34)
            .await
            .unwrap();
        let e = &ledger.events_for_task("t1").await.unwrap()[0];
        assert_eq!((e.tokens_in, e.tokens_out), (12, 34));
        assert!(
            ledger
                .update_task_status("t1", TaskStatus::SuspendedQuota)
                .await
                .unwrap()
        );
        assert_eq!(
            ledger.get_task("t1").await.unwrap().unwrap().status,
            TaskStatus::SuspendedQuota
        );
        assert!(
            !ledger
                .update_task_status("nope", TaskStatus::Done)
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn threads_messages_and_memory_docs_round_trip() {
        let (_dir, ledger) = ledger().await;
        ledger
            .create_thread(&NewThread {
                thread_id: "thr_1",
                channel: "cli",
                title: Some("First chat"),
                pinned_slot: None,
                autonomy_mode: AutonomyMode::Balanced,
            })
            .await
            .unwrap();
        let m1 = ledger
            .append_thread_message(&NewThreadMessage {
                thread_id: "thr_1",
                role: ThreadRole::User,
                content: "hello nexus",
                slot_id: None,
                task_id: None,
                tokens_in: 0,
                tokens_out: 0,
            })
            .await
            .unwrap();
        let m2 = ledger
            .append_thread_message(&NewThreadMessage {
                thread_id: "thr_1",
                role: ThreadRole::Assistant,
                content: "hi there",
                slot_id: Some("gemini-sub-main"),
                task_id: None,
                tokens_in: 10,
                tokens_out: 5,
            })
            .await
            .unwrap();
        assert!(m2 > m1);
        assert_eq!(
            ledger
                .thread_messages_since("thr_1", 0)
                .await
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            ledger
                .thread_messages_since("thr_1", m1)
                .await
                .unwrap()
                .len(),
            1
        );

        assert!(
            ledger
                .set_thread_pin("thr_1", Some("claude-sub-main"))
                .await
                .unwrap()
        );
        assert!(
            ledger
                .set_thread_autonomy("thr_1", AutonomyMode::Auto)
                .await
                .unwrap()
        );
        assert!(
            ledger
                .update_thread_summary("thr_1", "Discussed greeting.", m1)
                .await
                .unwrap()
        );
        let thr = ledger.get_thread("thr_1").await.unwrap().unwrap();
        assert_eq!(thr.pinned_slot.as_deref(), Some("claude-sub-main"));
        assert_eq!(thr.autonomy_mode, AutonomyMode::Auto);
        assert_eq!(thr.summary, "Discussed greeting.");
        assert_eq!(thr.summary_through_seq, m1);
        assert_eq!(ledger.list_threads(10).await.unwrap().len(), 1);

        // Incremental memory_docs + FTS5 upsert and delete.
        ledger
            .upsert_memory_doc(&NewMemoryDoc {
                doc_id: "vault:notes/pricing.md",
                scope: "vault",
                source_path: Some("/tmp/pricing.md"),
                title: "Pricing Rules",
                content: "The basic plan costs ten dollars.",
                mtime_secs: 1000,
                content_hash: "h1",
            })
            .await
            .unwrap();
        let hits = ledger.search_memory_fts("pricing", None, 5).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].doc_id, "vault:notes/pricing.md");

        // Update replaces old FTS content without duplicating rows.
        ledger
            .upsert_memory_doc(&NewMemoryDoc {
                doc_id: "vault:notes/pricing.md",
                scope: "vault",
                source_path: Some("/tmp/pricing.md"),
                title: "Pricing Rules",
                content: "Updated subscription tier model.",
                mtime_secs: 1001,
                content_hash: "h2",
            })
            .await
            .unwrap();
        assert!(
            ledger
                .search_memory_fts("thousand", None, 5)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            ledger
                .search_memory_fts("subscription", Some("vault"), 5)
                .await
                .unwrap()
                .len(),
            1
        );

        ledger
            .delete_memory_doc("vault:notes/pricing.md")
            .await
            .unwrap();
        assert!(
            ledger
                .list_memory_docs_by_scope("vault")
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            ledger
                .search_memory_fts("subscription", None, 5)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn cache_write_tokens_are_persisted_and_aggregated() {
        let (_dir, ledger) = ledger().await;
        let now_ts = now();
        ledger
            .record_slot_usage_with_cache_tokens(
                "claude-sub-work",
                "claude-max",
                900,
                120,
                2_508,
                4_321,
                0.0,
                now_ts - 30,
            )
            .await
            .unwrap();
        // Legacy entry point keeps writing 0 cache-write tokens.
        ledger
            .record_slot_usage_with_cache(
                "claude-sub-work",
                "claude-max",
                10,
                5,
                7,
                0.0,
                now_ts - 20,
            )
            .await
            .unwrap();

        let stored: Vec<i64> = sqlx::query_scalar(
            "SELECT cache_write_tokens FROM slot_usage_events ORDER BY seq_id ASC",
        )
        .fetch_all(ledger.pool())
        .await
        .unwrap();
        assert_eq!(stored, vec![4_321, 0]);

        let summary = ledger.token_telemetry_summary(now_ts).await.unwrap();
        assert_eq!(summary.window_24h.cache_write_tokens, 4_321);
        assert_eq!(summary.window_7d.cache_write_tokens, 4_321);
        assert_eq!(summary.window_24h.cache_read_tokens, 2_515);
        // For old, inconsistent records use at least the known reads + writes.
        assert_eq!(summary.window_24h.tokens_in, 6_839);
        assert_eq!(summary.window_7d.tokens_in, 6_839);
        assert_eq!(ledger.slot_usage_windows(now_ts).await.unwrap()[0].tokens_24h, 6_964);
        assert_eq!(ledger.pool_usage_windows(now_ts).await.unwrap()[0].tokens_5h, 6_964);
    }

    #[tokio::test]
    async fn ui_preferences_and_token_telemetry_persist_and_aggregate() {
        let (_dir, ledger) = ledger().await;
        assert!(
            ledger
                .get_ui_preferences("default")
                .await
                .unwrap()
                .is_none()
        );

        ledger
            .upsert_ui_preferences("default", r#"{"version":1}"#, 1_700_000_100)
            .await
            .unwrap();
        let (raw, ts) = ledger.get_ui_preferences("default").await.unwrap().unwrap();
        assert_eq!(raw, r#"{"version":1}"#);
        assert_eq!(ts, 1_700_000_100);

        ledger
            .upsert_ui_preferences("default", r#"{"version":1,"updated":true}"#, 1_700_000_200)
            .await
            .unwrap();
        let (raw2, ts2) = ledger.get_ui_preferences("default").await.unwrap().unwrap();
        assert_eq!(raw2, r#"{"version":1,"updated":true}"#);
        assert_eq!(ts2, 1_700_000_200);

        let now_ts = now();
        ledger
            .record_slot_usage_with_cache(
                "gemini-sub-main",
                "gemini-ultra",
                1200,
                400,
                800,
                0.0,
                now_ts - 60,
            )
            .await
            .unwrap();
        ledger
            .record_slot_usage_with_cache(
                "gemini-sub-main",
                "gemini-ultra",
                500,
                200,
                300,
                0.0,
                now_ts - 2 * 86_400,
            )
            .await
            .unwrap();

        ledger
            .insert_task(&NewTask {
                task_id: "tsk_script_cron",
                root_task_id: "tsk_script_cron",
                parent_task_id: None,
                role: "script",
                objective: "cron:daily-ping:script",
                status: TaskStatus::Done,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        ledger
            .append_event(
                "tsk_script_cron",
                EventType::TaskCreated,
                r#"{"cron_id":"crn_1","name":"daily-ping","kind":"script","run_key":"k1","manual":false}"#,
            )
            .await
            .unwrap();
        // A non-cron task whose objective mimics the old prefix must NOT be counted.
        ledger
            .insert_task(&NewTask {
                task_id: "tsk_fake_cron",
                root_task_id: "tsk_fake_cron",
                parent_task_id: None,
                role: "chat",
                objective: "cron:spoofed:script",
                status: TaskStatus::Done,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();

        let summary = ledger.token_telemetry_summary(now_ts).await.unwrap();
        assert_eq!(summary.window_24h.calls, 1);
        assert_eq!(summary.window_24h.tokens_in, 1200);
        assert_eq!(summary.window_24h.tokens_out, 400);
        assert_eq!(summary.window_24h.cache_read_tokens, 800);
        assert_eq!(summary.window_7d.calls, 2);
        assert_eq!(summary.window_7d.cache_read_tokens, 1100);
        assert_eq!(summary.crons.zero_token_runs_24h, 1);
    }

    #[tokio::test]
    async fn complete_thread_assistant_turn_persists_reply_without_duplicating_user() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(&dir.path().join("ledger.db")).await.unwrap();
        ledger
            .create_thread(&NewThread {
                thread_id: "thr_early",
                channel: "whatsapp",
                title: Some("WhatsApp"),
                pinned_slot: None,
                autonomy_mode: AutonomyMode::Balanced,
            })
            .await
            .unwrap();
        ledger
            .insert_task(&NewTask {
                task_id: "tsk_early",
                root_task_id: "tsk_early",
                parent_task_id: None,
                role: "chat",
                objective: "oi",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();

        let uid = ledger
            .append_thread_message(&NewThreadMessage {
                thread_id: "thr_early",
                role: ThreadRole::User,
                content: "oi",
                slot_id: None,
                task_id: Some("tsk_early"),
                tokens_in: 0,
                tokens_out: 0,
            })
            .await
            .unwrap();
        let aid = ledger
            .complete_thread_assistant_turn(
                "tsk_early",
                &NewThreadMessage {
                    thread_id: "thr_early",
                    role: ThreadRole::Assistant,
                    content: "olá!",
                    slot_id: Some("gemini-sub"),
                    task_id: Some("tsk_early"),
                    tokens_in: 100,
                    tokens_out: 12,
                },
            )
            .await
            .unwrap();
        assert!(aid > uid);
        let msgs = ledger.thread_messages_since("thr_early", 0).await.unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].role, ThreadRole::User);
        assert_eq!(msgs[1].role, ThreadRole::Assistant);
        assert_eq!(msgs[1].content, "olá!");
        let task = ledger.get_task("tsk_early").await.unwrap().unwrap();
        assert_eq!(task.status, TaskStatus::Done);
    }

    #[tokio::test]
    async fn whatsapp_outbound_log_deduplicates_repeating_alerts_and_preserves_order() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(&dir.path().join("ledger.db")).await.unwrap();

        ledger
            .record_whatsapp_outbound(
                "compat_3000",
                "ACTION NEEDED: backup is late by 172 min.",
                1_700_000_100,
            )
            .await
            .unwrap();
        ledger
            .record_whatsapp_outbound(
                "compat_3000",
                "Price alert 19:07 (3 items).\n1. Keyboard https://example.com/items/1000000000000000009",
                1_700_000_200,
            )
            .await
            .unwrap();
        ledger
            .record_whatsapp_outbound(
                "compat_3000",
                "Price alert 20:07 (3 items).\n1. Monitor https://example.com/items/2127839999999999999",
                1_700_000_250,
            )
            .await
            .unwrap();
        ledger
            .record_whatsapp_outbound(
                "compat_3000",
                "ACTION NEEDED: backup is late by 175 min.",
                1_700_000_300,
            )
            .await
            .unwrap();

        let rows = ledger
            .recent_whatsapp_outbound(1_700_000_000, 10)
            .await
            .unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows[0].text.contains("Keyboard"));
        assert_eq!(rows[0].repeat_count, 1);
        assert!(rows[1].text.contains("Monitor"));
        assert_eq!(rows[1].repeat_count, 1);
        assert!(rows[2].text.contains("175 min"));
        assert_eq!(rows[2].repeat_count, 2);
    }

    #[tokio::test]
    async fn set_cron_enabled_toggles_existing_job() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(&dir.path().join("ledger.db")).await.unwrap();
        ledger
            .upsert_cron_job(&UpsertCronJob {
                cron_id: "crn_toggle",
                name: "demo-toggle",
                kind: CronKind::Script,
                schedule_expr: "*/5 * * * *",
                timezone: "UTC",
                project_id: None,
                role_profile: "automation",
                prompt_template: "",
                script_path: Some("/bin/true"),
                working_dir: None,
                sensitivity: Sensitivity::Standard,
                missed_policy: "skip_missed",
                next_run_at: 1_700_000_000,
                enabled: true,
            })
            .await
            .unwrap();
        assert!(ledger.set_cron_enabled("crn_toggle", false).await.unwrap());
        assert!(
            !ledger
                .get_cron_job("crn_toggle")
                .await
                .unwrap()
                .unwrap()
                .enabled
        );
        assert!(ledger.set_cron_enabled("crn_toggle", true).await.unwrap());
        assert!(
            ledger
                .get_cron_job("crn_toggle")
                .await
                .unwrap()
                .unwrap()
                .enabled
        );
        assert!(!ledger.set_cron_enabled("crn_missing", false).await.unwrap());
    }

    #[tokio::test]
    async fn stale_running_tasks_skip_checkpointed_finished_and_new_tasks() {
        let (_dir, ledger) = ledger().await;
        for (id, status) in [
            ("t_stuck", TaskStatus::Running),
            ("t_cp", TaskStatus::Running),
            ("t_done", TaskStatus::Done),
        ] {
            ledger.insert_task(&root(id, status)).await.unwrap();
        }
        ledger
            .save_task_checkpoint("t_cp", TaskStatus::Running, 0, "{}", None)
            .await
            .unwrap();

        // Tasks created after the boot instant belong to this process.
        assert!(ledger.list_stale_running_tasks(0).await.unwrap().is_empty());
        let stale = ledger.list_stale_running_tasks(i64::MAX).await.unwrap();
        assert_eq!(stale, vec!["t_stuck".to_owned()]);

        assert!(ledger.fail_stale_running_task("t_stuck", 9).await.unwrap());
        assert!(!ledger.fail_stale_running_task("t_stuck", 9).await.unwrap());
        assert!(!ledger.fail_stale_running_task("t_cp", 9).await.unwrap());
        let t = ledger.get_task("t_stuck").await.unwrap().unwrap();
        assert_eq!(t.status, TaskStatus::Failed);
        assert_eq!(
            ledger.get_task("t_cp").await.unwrap().unwrap().status,
            TaskStatus::Running
        );

        ledger
            .insert_task(&root("t_q_orphan", TaskStatus::Queued))
            .await
            .unwrap();
        ledger
            .insert_task(&NewTask {
                parent_task_id: Some("t_done"),
                ..root("t_q_child", TaskStatus::Queued)
            })
            .await
            .unwrap();
        assert_eq!(
            ledger.list_stale_queued_root_tasks(i64::MAX).await.unwrap(),
            vec!["t_q_orphan".to_owned()]
        );
        assert!(ledger.fail_stale_queued_task("t_q_orphan", 9).await.unwrap());
        assert!(!ledger.fail_stale_queued_task("t_q_orphan", 9).await.unwrap());
        assert_eq!(
            ledger.get_task("t_q_orphan").await.unwrap().unwrap().status,
            TaskStatus::Failed
        );
        assert_eq!(
            ledger.get_task("t_q_child").await.unwrap().unwrap().status,
            TaskStatus::Queued
        );
    }

    #[tokio::test]
    async fn recover_orphaned_running_crons_skips_in_flight_and_fresh_jobs() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(dir.path().join("ledger.db")).await.unwrap();
        let now = 1_700_000_500i64;

        for (id, name, run_at) in [
            ("c_orphan", "orphan-job", now - 300),
            ("c_live", "live-job", now - 300),
            ("c_fresh", "fresh-job", now - 20),
        ] {
            ledger
                .upsert_cron_job(&UpsertCronJob {
                    cron_id: id,
                    name,
                    kind: CronKind::Script,
                    schedule_expr: "every 5m",
                    timezone: "UTC",
                    project_id: None,
                    role_profile: "script",
                    prompt_template: "",
                    script_path: Some("/bin/true"),
                    working_dir: None,
                    sensitivity: Sensitivity::Standard,
                    missed_policy: "skip_missed",
                    next_run_at: now + 300,
                    enabled: true,
                })
                .await
                .unwrap();
            assert!(
                ledger
                    .claim_cron_run(id, &format!("{id}:k1"), now + 300, run_at)
                    .await
                    .unwrap()
            );
        }

        let mut in_flight = HashSet::new();
        in_flight.insert("c_live".to_owned());

        let recovered = ledger
            .recover_orphaned_running_crons(now, &in_flight, 90)
            .await
            .unwrap();
        assert_eq!(
            recovered,
            vec![("c_orphan".to_owned(), "orphan-job".to_owned())]
        );
        assert_eq!(
            ledger
                .get_cron_job("c_orphan")
                .await
                .unwrap()
                .unwrap()
                .last_status
                .as_deref(),
            Some("INTERRUPTED")
        );
        assert_eq!(
            ledger
                .get_cron_job("c_live")
                .await
                .unwrap()
                .unwrap()
                .last_status
                .as_deref(),
            Some("RUNNING")
        );
        assert_eq!(
            ledger
                .get_cron_job("c_fresh")
                .await
                .unwrap()
                .unwrap()
                .last_status
                .as_deref(),
            Some("RUNNING")
        );
    }

    #[tokio::test]
    async fn clear_expired_slot_cooldowns_only_resets_expired_cooldowns() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(dir.path().join("ledger.db")).await.unwrap();
        let now = 1_700_000_500i64;

        for (slot_id, family) in [
            ("s_expired", "claude"),
            ("s_active_cd", "gemini"),
            ("s_open", "openai"),
        ] {
            ledger
                .sync_slot(
                    &SlotRow {
                        slot_id,
                        provider_kind: ProviderKind::CliSub,
                        model_family: family,
                        daily_cap_usd: None,
                    },
                    now - 100,
                )
                .await
                .unwrap();
        }

        let policy_short = CooldownPolicy {
            retry_after: Some(30),
            retry_after_cap: 3600,
            base: 60,
            backoff_cap: 3600,
        };
        let policy_long = CooldownPolicy {
            retry_after: Some(600),
            retry_after_cap: 3600,
            base: 60,
            backoff_cap: 3600,
        };

        ledger
            .record_cooldown("s_expired", now - 60, &policy_short, "rate limit")
            .await
            .unwrap();
        ledger
            .record_cooldown("s_active_cd", now - 10, &policy_long, "rate limit")
            .await
            .unwrap();
        ledger
            .record_open("s_open", now - 10, "401 unauthorized")
            .await
            .unwrap();

        let cleared = ledger.clear_expired_slot_cooldowns(now).await.unwrap();
        assert_eq!(cleared, vec!["s_expired".to_owned()]);
        assert_eq!(
            ledger
                .slot_health("s_expired")
                .await
                .unwrap()
                .unwrap()
                .circuit_state,
            CircuitState::Closed
        );
        assert_eq!(
            ledger
                .slot_health("s_active_cd")
                .await
                .unwrap()
                .unwrap()
                .circuit_state,
            CircuitState::Cooldown
        );
        assert_eq!(
            ledger
                .slot_health("s_open")
                .await
                .unwrap()
                .unwrap()
                .circuit_state,
            CircuitState::Open
        );
    }

    #[tokio::test]
    async fn proactive_companion_schema_crud_and_constraints() {
        let (_dir, ledger) = ledger().await;

        // 1. Main thread singleton is idempotent across repeated calls.
        let m1 = ledger.get_or_create_main_thread().await.unwrap();
        let m2 = ledger.get_or_create_main_thread().await.unwrap();
        assert_eq!(m1.thread_id, "thr_companion_main");
        assert_eq!(m1.thread_kind, ThreadKind::Main);
        assert_eq!(m2.thread_id, m1.thread_id);

        // 2. FK-safe SSE emission via ensure_companion_system_task.
        let sys_tid = ledger.ensure_companion_system_task().await.unwrap();
        let seq = ledger
            .append_event(sys_tid, EventType::CompanionPulse, r#"{"kind":"manual"}"#)
            .await
            .unwrap();
        assert!(seq > 0);

        // 3. Ideas: insert, dismiss suppresses re-insert within 7-day cooldown.
        let future = now() + 72 * 3600;
        let inserted = ledger
            .upsert_companion_idea(&NewCompanionIdea {
                idea_id: "ida_1",
                fingerprint: "fp_sales_1",
                title: "Posso organizar as notas da semana",
                summary: "3 notas sem título",
                category: "sales",
                icon_key: "briefcase",
                action_prompt: "Organize as notas por assunto",
                source_refs_json: r#"["inbox:report_06"]"#,
                confidence: 0.88,
                goal_id: None,
                space_id: None,
                expires_at: future,
            })
            .await
            .unwrap();
        assert!(inserted);
        assert_eq!(ledger.count_active_ideas().await.unwrap(), 1);

        assert!(
            ledger
                .update_companion_idea_status(
                    "ida_1",
                    IdeaStatus::Dismissed,
                    None,
                    None,
                    None,
                    Some("já respondi"),
                    None,
                )
                .await
                .unwrap()
        );
        let reinserted = ledger
            .upsert_companion_idea(&NewCompanionIdea {
                idea_id: "ida_2",
                fingerprint: "fp_sales_1",
                title: "Posso organizar as notas da semana",
                summary: "mesmo fingerprint",
                category: "sales",
                icon_key: "briefcase",
                action_prompt: "x",
                source_refs_json: r#"["inbox:report_06"]"#,
                confidence: 0.9,
                goal_id: None,
                space_id: None,
                expires_at: future,
            })
            .await
            .unwrap();
        assert!(!reinserted);

        // 4. Library mirror hash idempotency.
        let m_ins = ledger
            .upsert_library_mirror(&NewLibraryItem {
                item_id: "lib_m1",
                title: "Weekly Review",
                kind: LibraryKind::Audit,
                category: "ops",
                content_md: "# Review\nOK",
                summary: "Resumo",
                source: LIBRARY_SOURCE_MIRROR,
                source_path: Some("feedback/weekly_reviews/2026-W48.md"),
                source_hash: Some("hash_a"),
                status: LibraryStatus::Ready,
                goal_id: None,
                idea_id: None,
                thread_id: None,
                space_id: None,
            })
            .await
            .unwrap();
        assert!(m_ins);
        let m_same = ledger
            .upsert_library_mirror(&NewLibraryItem {
                item_id: "lib_m2",
                title: "Weekly Review",
                kind: LibraryKind::Audit,
                category: "ops",
                content_md: "# Review\nOK",
                summary: "Resumo",
                source: LIBRARY_SOURCE_MIRROR,
                source_path: Some("feedback/weekly_reviews/2026-W48.md"),
                source_hash: Some("hash_a"),
                status: LibraryStatus::Ready,
                goal_id: None,
                idea_id: None,
                thread_id: None,
                space_id: None,
            })
            .await
            .unwrap();
        assert!(!m_same);

        // 5. Feed + Learnings.
        let fid = ledger
            .insert_feed_item(&NewFeedItem {
                item_id: "fed_1",
                dedup_key: Some("recap_morning:2026-12-06"),
                kind: FeedKind::RecapMorning,
                title: "Resumo da manhã",
                body_md: "Tudo pronto.",
                category: "ops",
                icon_key: "sun",
                priority: "normal",
                linked_goal_id: None,
                linked_idea_id: None,
                linked_library_id: Some("lib_m1"),
                linked_approval_id: None,
                space_id: None,
            })
            .await
            .unwrap();
        assert_eq!(fid, "fed_1");
        assert_eq!(ledger.count_unread_feed().await.unwrap(), 1);
        assert!(ledger.mark_feed_read("fed_1", now()).await.unwrap());
        assert_eq!(ledger.count_unread_feed().await.unwrap(), 0);

        let lid = ledger
            .create_learning(&NewCompanionLearning {
                learning_id: "lrn_1",
                kind: LearningKind::VoiceRule,
                statement: "Respostas curtas e diretas",
                evidence: "USER.md",
                category: "content",
                confidence: 0.9,
                weight: 1.5,
            })
            .await
            .unwrap();
        assert_eq!(lid, "lrn_1");
        assert_eq!(ledger.list_learnings(true, 10).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn claim_idea_for_preparing_is_atomic_and_delete_library_clears_links() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(dir.path().join("ledger.db")).await.unwrap();
        let future = now() + 86_400;

        ledger
            .create_goal(&NewGoal {
                goal_id: "gol_del",
                title: "Meta link",
                description: "desc",
                project_id: None,
                thread_id: None,
                role_profile: "triage",
                check_interval_secs: 3600,
                next_check_at: future,
                milestones_json: "[]",
                notify_whatsapp: false,
            })
            .await
            .unwrap();

        ledger
            .create_library_item(&NewLibraryItem {
                item_id: "lib_del",
                title: "Rascunho",
                kind: LibraryKind::Draft,
                category: "ops",
                content_md: "Corpo",
                summary: "Resumo",
                source: "companion",
                source_path: None,
                source_hash: None,
                status: LibraryStatus::Ready,
                goal_id: Some("gol_del"),
                idea_id: None,
                thread_id: None,
                space_id: None,
            })
            .await
            .unwrap();

        ledger
            .upsert_companion_idea(&NewCompanionIdea {
                idea_id: "ida_claim",
                fingerprint: "fp_claim",
                title: "Posso preparar",
                summary: "Resumo",
                category: "ops",
                icon_key: "sparkles",
                action_prompt: "Fazer",
                source_refs_json: r#"["ops_daemon:crons"]"#,
                confidence: 0.8,
                goal_id: Some("gol_del"),
                space_id: None,
                expires_at: future,
            })
            .await
            .unwrap();
        ledger
            .update_companion_idea_status(
                "ida_claim",
                IdeaStatus::Open,
                Some("lib_del"),
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        ledger
            .insert_feed_item(&NewFeedItem {
                item_id: "fed_del",
                dedup_key: None,
                kind: FeedKind::Insight,
                title: "Feed",
                body_md: "Corpo",
                category: "ops",
                icon_key: "sparkles",
                priority: "normal",
                linked_goal_id: Some("gol_del"),
                linked_idea_id: Some("ida_claim"),
                linked_library_id: Some("lib_del"),
                linked_approval_id: None,
                space_id: None,
            })
            .await
            .unwrap();
        ledger
            .update_goal_metadata("gol_del", None, None, None, Some("lib_del"), None, None)
            .await
            .unwrap();

        assert!(ledger.claim_idea_for_preparing("ida_claim").await.unwrap());
        assert!(!ledger.claim_idea_for_preparing("ida_claim").await.unwrap());

        assert!(ledger.delete_library_item("lib_del").await.unwrap());
        let idea = ledger
            .get_companion_idea("ida_claim")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(idea.library_item_id, None);
        let feed = ledger.list_feed_items(None, false, 10).await.unwrap();
        assert_eq!(feed[0].linked_library_id, None);
        let goal = ledger.get_goal("gol_del").await.unwrap().unwrap();
        assert_eq!(goal.library_item_id, None);
    }

    #[tokio::test]
    async fn close_if_still_open_needs_the_same_open_row() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(dir.path().join("ledger.db")).await.unwrap();
        let now = 1_700_000_500i64;
        ledger
            .sync_slot(
                &SlotRow {
                    slot_id: "s",
                    provider_kind: ProviderKind::CliSub,
                    model_family: "gemini",
                    daily_cap_usd: None,
                },
                now - 100,
            )
            .await
            .unwrap();
        ledger
            .record_open("s", now - 10, "auth failed")
            .await
            .unwrap();
        let seen = ledger.slot_health("s").await.unwrap().unwrap().updated_at;
        assert!(
            !ledger
                .close_if_still_open("s", seen - 1, now)
                .await
                .unwrap()
        );
        assert!(ledger.close_if_still_open("s", seen, now).await.unwrap());
        let h = ledger.slot_health("s").await.unwrap().unwrap();
        assert_eq!(h.circuit_state, CircuitState::Closed);
        assert_eq!(h.last_error, None);
        assert!(!ledger.close_if_still_open("s", now, now + 1).await.unwrap());
    }
}
