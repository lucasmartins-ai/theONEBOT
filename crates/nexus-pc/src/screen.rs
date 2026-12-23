//! On-demand macOS screen capture (`Tier 0`: `pc.screenshot`) and host
//! telemetry (`Tier 0`: `pc.sysinfo`).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use nexus_protocol::{AutonomyMode, new_id};
use nexus_security::{PolicyDecision, PolicyEngine};
use serde::Serialize;
use tokio::process::Command;

use crate::{PcError, Result};

const SCREENSHOT_TIMEOUT_SECS: u64 = 15;

#[derive(Debug, Clone, Serialize)]
pub struct ScreenshotResult {
    pub path: String,
    pub bytes: u64,
    pub display: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SysInfo {
    pub os: String,
    pub arch: String,
    pub hostname: String,
    pub cpus: usize,
}

/// Collects non-sensitive local host metadata (`pc.sysinfo`, Tier 0).
pub fn collect_sysinfo(policy: &PolicyEngine, autonomy: AutonomyMode) -> Result<SysInfo> {
    match policy.evaluate("pc.sysinfo", "", autonomy) {
        PolicyDecision::Allow { .. } => {}
        PolicyDecision::RequireApproval { reason, .. } => {
            return Err(PcError::ApprovalRequired {
                tool: "pc.sysinfo".into(),
                reason,
            });
        }
        PolicyDecision::Deny { reason } => return Err(PcError::PolicyDenied(reason)),
    }

    let hostname = std::env::var("HOSTNAME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            nexus_protocol::os::command("hostname")
                .output()
                .ok()
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "unknown".into());

    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);

    Ok(SysInfo {
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        hostname,
        cpus,
    })
}

/// Captures a silent PNG screenshot into `artifacts_dir` via macOS
/// `screencapture -x -t png` (`pc.screenshot`, Tier 0).
pub async fn capture_screenshot(
    policy: &PolicyEngine,
    artifacts_dir: &Path,
    display: Option<u32>,
    autonomy: AutonomyMode,
) -> Result<ScreenshotResult> {
    match policy.evaluate("pc.screenshot", "capture", autonomy) {
        PolicyDecision::Allow { .. } => {}
        PolicyDecision::RequireApproval { reason, .. } => {
            return Err(PcError::ApprovalRequired {
                tool: "pc.screenshot".into(),
                reason,
            });
        }
        PolicyDecision::Deny { reason } => return Err(PcError::PolicyDenied(reason)),
    }

    if !cfg!(target_os = "macos") {
        return Err(PcError::InvalidInput(
            "native screencapture is only supported on macOS".into(),
        ));
    }

    std::fs::create_dir_all(artifacts_dir)?;
    let canon_dir = nexus_protocol::os::canonicalize(artifacts_dir)?;
    let file_name = format!("{}.png", new_id("shot"));
    let target: PathBuf = canon_dir.join(&file_name);

    let mut cmd = Command::new("/usr/sbin/screencapture");
    cmd.arg("-x").arg("-t").arg("png");
    if let Some(d) = display {
        if d == 0 || d > 16 {
            return Err(PcError::InvalidInput(format!(
                "display index `{d}` out of range (1..=16)"
            )));
        }
        cmd.arg("-D").arg(d.to_string());
    }
    cmd.arg(&target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let out = tokio::time::timeout(Duration::from_secs(SCREENSHOT_TIMEOUT_SECS), cmd.output())
        .await
        .map_err(|_| PcError::Timeout(SCREENSHOT_TIMEOUT_SECS))??;

    if !out.status.success() {
        return Err(PcError::CommandFailed {
            code: out.status.code(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        });
    }

    let meta = std::fs::metadata(&target)?;
    Ok(ScreenshotResult {
        path: target.to_string_lossy().into_owned(),
        bytes: meta.len(),
        display,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_protocol::PoliciesConfig;

    #[test]
    fn sysinfo_succeeds_under_tier0() {
        let policy = PolicyEngine::new(PoliciesConfig::default());
        let info = collect_sysinfo(&policy, AutonomyMode::Balanced).unwrap();
        assert!(!info.os.is_empty());
        assert!(!info.arch.is_empty());
        assert!(info.cpus >= 1);
    }
}
