//! Unified 3-layer memory (curated `USER.md`/`MEMORY.md`, SQLite continuous
//! threads with compaction, and incremental FTS5 over the knowledge vault)
//! plus the deterministic Context Compiler.

pub mod compiler;
pub mod curated;
pub mod vault;

use std::path::PathBuf;

pub use compiler::{
    CACHE_AFFINITY_TTL_SECS, CompactionResult, MemoryEngine, OptimizationMethod,
    PromptOptimization, TurnOutcome, is_lcc_available, optimize_prompt_text, prune_output,
};
pub use curated::{CuratedStore, ImportReport};
pub use vault::{VaultSyncReport, content_hash, search_memory, sync_vault, write_vault_note};

pub type Result<T> = std::result::Result<T, MemoryError>;

#[derive(Debug, thiserror::Error)]
pub enum MemoryError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("ledger: {0}")]
    Ledger(#[from] nexus_ledger::Error),
    #[error("router: {0}")]
    Router(#[from] nexus_router::RouterError),
    #[error("thread `{0}` not found")]
    ThreadNotFound(String),
    #[error("vault directory not found: {}", .0.display())]
    VaultNotFound(PathBuf),
    #[error("invalid vault note path `{0}`")]
    InvalidVaultPath(String),
    #[error("curated MEMORY.md exceeded max size ({0} bytes)")]
    CuratedCapExceeded(usize),
    #[error("dlp: {0}")]
    Dlp(#[from] nexus_security::DlpError),
}
