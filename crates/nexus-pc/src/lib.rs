//! Restricted shell, on-demand macOS screen capture, native OS driver
//! (AppleScript via argv), and dual-track browser controller (authenticated
//! Chrome extension bridge + lazy-spawn isolated Playwright sidecar).

pub mod browser;
pub mod os_driver;
pub mod screen;
pub mod shell;

pub use browser::{
    BrowserAction, BrowserCommandResult, BrowserRouter, BrowserTrack, ExtensionBridgeClient,
    PublicBrowserSidecar, validate_public_url,
};
pub use os_driver::{OsAction, OsDriver, OsDriverOutput};
pub use screen::{ScreenshotResult, SysInfo, capture_screenshot, collect_sysinfo};
pub use shell::{RestrictedShell, ShellOutput, ShellRequest};

#[derive(Debug, thiserror::Error)]
pub enum PcError {
    #[error("policy denied: {0}")]
    PolicyDenied(String),
    #[error("tier 2 approval required for `{tool}`: {reason}")]
    ApprovalRequired { tool: String, reason: String },
    #[error("dlp blocked output: {0}")]
    Dlp(#[from] nexus_security::DlpError),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("command timed out after {0}s")]
    Timeout(u64),
    #[error("command failed (exit {code:?}): {stderr}")]
    CommandFailed { code: Option<i32>, stderr: String },
    #[error("http error: {0}")]
    Http(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, PcError>;
