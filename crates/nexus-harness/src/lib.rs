//! CLI subscription drivers (`claude`, `codex`, `gemini`), quota detection,
//! isolated Git Worktree manager, and `portable-pty` multiplexer.

pub mod cli_driver;
pub mod pty_mux;
pub mod quota;
pub mod quota_probe;
pub mod worker_watch;
pub mod worktree;

pub use cli_driver::{
    CliDriver, CliKind, WORKER_HUNG, WorkerRun, WorkerSession, end_orphan_worker,
    register_cli_drivers, run_cli_worker_in_worktree, run_cli_worker_in_worktree_streaming,
    supports_worker_session, worker_session_idle,
};
pub use pty_mux::{DEFAULT_RING_BYTES, PtyError, PtyRingBuffer, PtySession};
pub use quota::{KILLED_BY_SIGNAL, classify_cli_failure, parse_duration_hint};
pub use worker_watch::WorkerActivity;
pub use worktree::{WorktreeDiff, WorktreeError, WorktreeHandle, WorktreeManager};
