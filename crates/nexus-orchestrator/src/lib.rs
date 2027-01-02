//! Durable Cron Watchdog (0-token scripts + subscription-routed agents),
//! Hermes cron importer, and DAG Orchestrator with 2-stage Cross-Review,
//! checkpointing, `SUSPENDED_QUOTA` hibernation, and `boot_recovery()`.

pub mod cron_runner;
pub mod dag;
pub mod hermes_import;
pub mod schedule;
pub mod swarm;

pub use cron_runner::{AgentCronOutcome, AgentCronRunner, CronRunReport, CronWatchdog};
pub use dag::{
    CodeTaskOptions, CodeTaskOutcome, DagOrchestrator, PipelineStage, RecoveryItem, TaskCheckpoint,
    detect_verify_command,
};
pub use hermes_import::{HermesImportReport, import_hermes_crons};
pub use schedule::{Schedule, ScheduleError, utc_minute_key};
pub use swarm::{
    CreateSwarmRequest, MAX_SWARM_CONCURRENCY, MAX_SWARM_NODES, PathOverlapWarning,
    PlanValidationError, PlannedNode, PostBoardRequest, RecruitWorkersRequest, SwarmHealAction,
    SwarmLiveSink, SwarmPlan, SwarmRunner, SwarmSnapshot, SwitchModelRequest, ValidatedPlan,
    extract_mentions, fellow_for_source, infer_member_kind, infer_workspace_mode,
    overlaps_from_records, validate_plan,
};

pub type Result<T> = std::result::Result<T, OrchestratorError>;

#[derive(Debug, thiserror::Error)]
pub enum OrchestratorError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("ledger: {0}")]
    Ledger(#[from] nexus_ledger::Error),
    #[error("router: {0}")]
    Router(#[from] nexus_router::RouterError),
    #[error("worktree: {0}")]
    Worktree(#[from] nexus_harness::WorktreeError),
    #[error("dlp: {0}")]
    Dlp(#[from] nexus_security::DlpError),
    #[error(transparent)]
    Schedule(#[from] ScheduleError),
    #[error("cron job `{0}` not found")]
    CronNotFound(String),
    #[error("cron job `{0}` is already running")]
    CronAlreadyRunning(String),
    #[error("task `{0}` not found")]
    TaskNotFound(String),
    #[error("delegation depth {depth} exceeds max_delegation_depth ({max_depth})")]
    MaxDepthExceeded { depth: i64, max_depth: i64 },
}
