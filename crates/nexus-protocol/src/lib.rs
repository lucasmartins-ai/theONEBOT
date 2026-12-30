//! Shared protocol types for nexus-os.

use std::fmt;
use std::str::FromStr;

/// Returned by `FromStr` when a string is not a known variant literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownVariant(pub String);

impl fmt::Display for UnknownVariant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown variant: {}", self.0)
    }
}

impl std::error::Error for UnknownVariant {}

/// Declares an enum whose serde form, `as_str`, `FromStr` and `ALL` all come
/// from one literal per variant, so the SQL literals live in exactly one place.
macro_rules! literal_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $lit:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        pub enum $name {
            $(#[serde(rename = $lit)] $variant),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub const fn as_str(self) -> &'static str {
                match self { $($name::$variant => $lit),+ }
            }
        }

        impl FromStr for $name {
            type Err = UnknownVariant;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s {
                    $($lit => Ok($name::$variant),)+
                    _ => Err(UnknownVariant(s.to_owned())),
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

mod config;
pub mod lang;
pub mod os;
pub mod paths;

pub use config::{
    Accounts, Config, ConfigError, DlpConfig, GlobalRouting, InvalidKeyRef, KeyRef, McpConfig,
    McpServerSpec, MemoryConfig, NetworkConfig, PoliciesConfig, ProjectSpec, ProjectsConfig,
    Provider, RoleSpec, Routing, SlotSpec, Strategy, TiersConfig, find_config_file, validate,
};
pub use paths::{HomeError, NexusHome};

/// A time-ordered unique id: `<prefix>_<uuid v7 as 32 hex chars>`, e.g. `new_id("tsk")`.
pub fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", uuid::Uuid::now_v7().simple())
}

literal_enum! {
    /// `tasks.status`.
    TaskStatus {
        Queued => "QUEUED",
        Running => "RUNNING",
        WaitingChildren => "WAITING_CHILDREN",
        WaitingApproval => "WAITING_APPROVAL",
        SuspendedQuota => "SUSPENDED_QUOTA",
        Done => "DONE",
        Failed => "FAILED",
        Cancelled => "CANCELLED",
    }
}

literal_enum! {
    /// `slot_health.circuit_state`.
    CircuitState {
        Closed => "CLOSED",
        Cooldown => "COOLDOWN",
        HalfOpen => "HALF_OPEN",
        Open => "OPEN",
    }
}

literal_enum! {
    /// `slot_health.provider_kind` and the `kind` field in `accounts.toml`.
    ProviderKind {
        CliSub => "cli_sub",
        HttpApi => "http_api",
        Local => "local",
    }
}

literal_enum! {
    /// `events.event_type`. `MODEL_CALL` (one per completed model call: slot,
    /// model, token usage) is an addition to the ARCHITECTURE §2.3 list.
    EventType {
        TaskCreated => "TASK_CREATED",
        Recruit => "RECRUIT",
        SlotSwitch => "SLOT_SWITCH",
        ThoughtSummary => "THOUGHT_SUMMARY",
        ToolCall => "TOOL_CALL",
        ToolResult => "TOOL_RESULT",
        PtyChunk => "PTY_CHUNK",
        DiffSnapshot => "DIFF_SNAPSHOT",
        VerifyResult => "VERIFY_RESULT",
        ReviewResult => "REVIEW_RESULT",
        ApprovalReq => "APPROVAL_REQ",
        Error => "ERROR",
        ModelCall => "MODEL_CALL",
        MemoryCompacted => "MEMORY_COMPACTED",
        GoalTick => "GOAL_TICK",
        TriggerFired => "TRIGGER_FIRED",
        ApprovalExecuted => "APPROVAL_EXECUTED",
        AgentHandoff => "AGENT_HANDOFF",
        CompanionPulse => "COMPANION_PULSE",
        IdeaUpdated => "IDEA_UPDATED",
        FeedPublished => "FEED_PUBLISHED",
        LibraryUpdated => "LIBRARY_UPDATED",
        LearningUpdated => "LEARNING_UPDATED",
        SwarmPlanned => "SWARM_PLANNED",
        SwarmStage => "SWARM_STAGE",
        SwarmMessage => "SWARM_MESSAGE",
        SwarmSteer => "SWARM_STEER",
        SwarmMemberAdded => "SWARM_MEMBER_ADDED",
    }
}

literal_enum! {
    /// `swarms.status`.
    SwarmStatus {
        Planning => "PLANNING",
        AwaitingPlan => "AWAITING_PLAN",
        Running => "RUNNING",
        Paused => "PAUSED",
        Done => "DONE",
        Failed => "FAILED",
        Cancelled => "CANCELLED",
    }
}

literal_enum! {
    /// `swarms.autonomy_mode`.
    SwarmAutonomyMode {
        Assisted => "assisted",
        Auto => "auto",
    }
}

literal_enum! {
    /// `swarm_nodes.stage`.
    SwarmNodeStage {
        Queued => "queued",
        Coding => "coding",
        Verifying => "verifying",
        Reviewing => "reviewing",
        AwaitingMerge => "awaiting_merge",
        Done => "done",
        Failed => "failed",
        Blocked => "blocked",
    }
}

literal_enum! {
    /// `swarm_messages.kind`.
    SwarmMessageKind {
        Plan => "plan",
        Handoff => "handoff",
        Steer => "steer",
        Blocker => "blocker",
        Review => "review",
        Summary => "summary",
    }
}

literal_enum! {
    /// `swarm_nodes.workspace_mode`.
    SwarmWorkspaceMode {
        Inherit => "inherit",
        Worktree => "worktree",
    }
}

literal_enum! {
    /// `swarm_nodes.member_kind`.
    SwarmMemberKind {
        Coordinator => "coordinator",
        Worker => "worker",
        Verifier => "verifier",
        Monitor => "monitor",
    }
}

literal_enum! {
    /// `swarm_nodes.member_state`.
    SwarmMemberState {
        Working => "working",
        Waiting => "waiting",
        PausedQuota => "paused_quota",
        Done => "done",
        Killed => "killed",
    }
}

literal_enum! {
    /// `companion_ideas.status`.
    IdeaStatus {
        Open => "OPEN",
        Preparing => "PREPARING",
        Ready => "READY",
        Accepted => "ACCEPTED",
        Snoozed => "SNOOZED",
        Dismissed => "DISMISSED",
        Expired => "EXPIRED",
    }
}

literal_enum! {
    /// `feed_items.kind`.
    FeedKind {
        RecapMorning => "recap_morning",
        RecapEvening => "recap_evening",
        Insight => "insight",
        Alert => "alert",
        Milestone => "milestone",
        Learning => "learning",
    }
}

literal_enum! {
    /// `library_items.kind`.
    LibraryKind {
        Draft => "draft",
        Script => "script",
        DecisionSheet => "decision_sheet",
        Briefing => "briefing",
        Plan => "plan",
        Audit => "audit",
        Note => "note",
    }
}

literal_enum! {
    /// `library_items.status`.
    LibraryStatus {
        Draft => "DRAFT",
        Ready => "READY",
        Approved => "APPROVED",
        Archived => "ARCHIVED",
    }
}

literal_enum! {
    /// `companion_learnings.kind`.
    LearningKind {
        Preference => "preference",
        VoiceRule => "voice_rule",
        Priority => "priority",
        AntiPattern => "anti_pattern",
        Rhythm => "rhythm",
    }
}

literal_enum! {
    /// `threads.thread_kind`.
    ThreadKind {
        Main => "main",
        Side => "side",
    }
}

literal_enum! {
    /// `goals.status`.
    GoalStatus {
        Active => "ACTIVE",
        Paused => "PAUSED",
        Done => "DONE",
        Failed => "FAILED",
    }
}

literal_enum! {
    /// `triggers.kind`.
    TriggerKind {
        Webhook => "webhook",
        CommandWatch => "command_watch",
    }
}

literal_enum! {
    /// `threads.autonomy_mode`.
    AutonomyMode {
        Balanced => "balanced",
        Auto => "auto",
    }
}

literal_enum! {
    /// `thread_messages.role`.
    ThreadRole {
        User => "user",
        Assistant => "assistant",
        System => "system",
    }
}

literal_enum! {
    /// `approvals.decision`.
    ApprovalDecision {
        Pending => "PENDING",
        Approved => "APPROVED",
        Rejected => "REJECTED",
        Expired => "EXPIRED",
    }
}

literal_enum! {
    /// `cron_jobs.kind`.
    CronKind {
        Script => "script",
        Agent => "agent",
    }
}

literal_enum! {
    /// `tasks.sensitivity`.
    Sensitivity {
        Standard => "standard",
        LocalOnly => "local_only",
    }
}

literal_enum! {
    /// Tool risk tier. Not stored in SQL; literals match the keys in `policies.toml`.
    PolicyTier {
        Tier0Auto => "tier0_auto",
        Tier1Sandbox => "tier1_sandbox",
        Tier2RequireApproval => "tier2_require_approval",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check<T>(all: &[T])
    where
        T: Copy
            + PartialEq
            + fmt::Debug
            + FromStr
            + serde::Serialize
            + serde::de::DeserializeOwned
            + fmt::Display,
        <T as FromStr>::Err: fmt::Debug,
    {
        for &v in all {
            let s = v.to_string();
            assert_eq!(serde_json::to_string(&v).unwrap(), format!("\"{s}\""));
            assert_eq!(serde_json::from_str::<T>(&format!("\"{s}\"")).unwrap(), v);
            assert_eq!(s.parse::<T>().unwrap(), v);
        }
        assert!("nope".parse::<T>().is_err());
    }

    #[test]
    fn new_id_has_prefix_and_is_unique() {
        let a = new_id("tsk");
        let b = new_id("tsk");
        assert_ne!(a, b);
        let hex = a.strip_prefix("tsk_").unwrap();
        assert_eq!(hex.len(), 32);
        assert!(hex.bytes().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn serde_matches_as_str() {
        check(TaskStatus::ALL);
        check(CircuitState::ALL);
        check(ProviderKind::ALL);
        check(EventType::ALL);
        check(PolicyTier::ALL);
        check(Sensitivity::ALL);
        check(AutonomyMode::ALL);
        check(ThreadRole::ALL);
        check(ApprovalDecision::ALL);
        check(CronKind::ALL);
        check(GoalStatus::ALL);
        check(TriggerKind::ALL);
        check(IdeaStatus::ALL);
        check(FeedKind::ALL);
        check(LibraryKind::ALL);
        check(LibraryStatus::ALL);
        check(LearningKind::ALL);
        check(ThreadKind::ALL);
        check(SwarmStatus::ALL);
        check(SwarmAutonomyMode::ALL);
        check(SwarmNodeStage::ALL);
        check(SwarmMessageKind::ALL);
        check(SwarmWorkspaceMode::ALL);
        check(SwarmMemberKind::ALL);
        check(SwarmMemberState::ALL);
    }
}
