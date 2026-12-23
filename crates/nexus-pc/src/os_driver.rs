//! Native macOS `OsDriver` backed by static `osascript` argv invocations.
//!
//! Security invariants:
//! - Never interpolates user/model text into AppleScript source strings (all
//!   dynamic values are passed via `on run argv` command-line arguments).
//! - Mutating actions (`OpenApp`, `Notify`, `Keystroke`, `Click`) are gated as
//!   Tier 2 (`pc.input_control`), requiring explicit `/approve` in `Balanced`
//!   mode or user-delegated `/auto` mode.

use std::process::Stdio;
use std::time::Duration;

use nexus_protocol::{AutonomyMode, PolicyTier};
use nexus_security::{DlpRedactor, PolicyDecision, PolicyEngine};
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::{PcError, Result};

const OSASCRIPT_TIMEOUT_SECS: u64 = 15;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum OsAction {
    /// Tier 0 read-only query of the frontmost macOS application name.
    FrontmostApp,
    /// Tier 2: open/activate a macOS app by name (`open -a <app>`).
    OpenApp { app_name: String },
    /// Tier 2: show a macOS notification banner (title + body passed via argv).
    Notify { title: String, body: String },
    /// Tier 2: send keystrokes via System Events (requires Accessibility perm).
    Keystroke { text: String },
    /// Tier 2: click at screen coordinates via System Events.
    Click { x: i32, y: i32 },
}

#[derive(Debug, Clone, Serialize)]
pub struct OsDriverOutput {
    pub stdout: String,
    pub tier: PolicyTier,
    pub auto_approved: bool,
}

#[derive(Clone)]
pub struct OsDriver {
    policy: PolicyEngine,
    dlp: DlpRedactor,
    osascript_bin: String,
    open_bin: String,
}

impl OsDriver {
    pub fn new(policy: PolicyEngine, dlp: DlpRedactor) -> Self {
        Self {
            policy,
            dlp,
            osascript_bin: "/usr/bin/osascript".to_owned(),
            open_bin: "/usr/bin/open".to_owned(),
        }
    }

    #[cfg(all(test, unix))]
    pub(crate) fn with_bins(
        policy: PolicyEngine,
        dlp: DlpRedactor,
        osascript_bin: impl Into<String>,
        open_bin: impl Into<String>,
    ) -> Self {
        Self {
            policy,
            dlp,
            osascript_bin: osascript_bin.into(),
            open_bin: open_bin.into(),
        }
    }

    pub async fn execute(
        &self,
        action: &OsAction,
        autonomy: AutonomyMode,
    ) -> Result<OsDriverOutput> {
        let (tool_name, summary) = match action {
            OsAction::FrontmostApp => ("pc.sysinfo", "frontmost_app".to_owned()),
            OsAction::OpenApp { app_name } => {
                validate_app_name(app_name)?;
                ("pc.input_control", format!("open_app:{app_name}"))
            }
            OsAction::Notify { title, body } => {
                if title.len() > 160 || body.len() > 500 {
                    return Err(PcError::InvalidInput("notification text too long".into()));
                }
                ("pc.input_control", format!("notify:{title}"))
            }
            OsAction::Keystroke { text } => {
                if text.is_empty() || text.len() > 2000 {
                    return Err(PcError::InvalidInput(
                        "keystroke text must be 1..=2000 bytes".into(),
                    ));
                }
                ("pc.input_control", "keystroke".to_owned())
            }
            OsAction::Click { x, y } => {
                if !(-16_384..=16_384).contains(x) || !(-16_384..=16_384).contains(y) {
                    return Err(PcError::InvalidInput(
                        "click coordinates out of bounds".into(),
                    ));
                }
                ("pc.input_control", format!("click:{x},{y}"))
            }
        };

        let (tier, auto_approved) = match self.policy.evaluate(tool_name, &summary, autonomy) {
            PolicyDecision::Allow {
                tier,
                auto_approved,
            } => (tier, auto_approved),
            PolicyDecision::RequireApproval { reason, .. } => {
                return Err(PcError::ApprovalRequired {
                    tool: tool_name.to_owned(),
                    reason,
                });
            }
            PolicyDecision::Deny { reason } => return Err(PcError::PolicyDenied(reason)),
        };

        if cfg!(windows) {
            return Err(PcError::InvalidInput(
                "opening apps, notifications, keystrokes and clicks are only supported on macOS".into(),
            ));
        }

        let raw_stdout = match action {
            OsAction::FrontmostApp => {
                self.run_osascript(
                    r#"tell application "System Events" to get name of first application process whose frontmost is true"#,
                    &[],
                )
                .await?
            }
            OsAction::OpenApp { app_name } => self.run_open_app(app_name).await?,
            OsAction::Notify { title, body } => {
                self.run_osascript(
                    r#"on run argv
display notification (item 2 of argv) with title (item 1 of argv)
end run"#,
                    &[title.as_str(), body.as_str()],
                )
                .await?
            }
            OsAction::Keystroke { text } => {
                self.run_osascript(
                    r#"on run argv
tell application "System Events" to keystroke (item 1 of argv)
end run"#,
                    &[text.as_str()],
                )
                .await?
            }
            OsAction::Click { x, y } => {
                let xs = x.to_string();
                let ys = y.to_string();
                self.run_osascript(
                    r#"on run argv
tell application "System Events" to click at {(item 1 of argv) as integer, (item 2 of argv) as integer}
end run"#,
                    &[xs.as_str(), ys.as_str()],
                )
                .await?
            }
        };

        let redacted = self.dlp.redact(&raw_stdout)?;
        Ok(OsDriverOutput {
            stdout: redacted.text.trim().to_owned(),
            tier,
            auto_approved,
        })
    }

    async fn run_open_app(&self, app_name: &str) -> Result<String> {
        let mut cmd = Command::new(&self.open_bin);
        cmd.arg("-a")
            .arg(app_name)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let out = tokio::time::timeout(Duration::from_secs(OSASCRIPT_TIMEOUT_SECS), cmd.output())
            .await
            .map_err(|_| PcError::Timeout(OSASCRIPT_TIMEOUT_SECS))??;
        if !out.status.success() {
            return Err(PcError::CommandFailed {
                code: out.status.code(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            });
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    async fn run_osascript(&self, script: &str, argv: &[&str]) -> Result<String> {
        let mut cmd = Command::new(&self.osascript_bin);
        cmd.arg("-e").arg(script);
        if !argv.is_empty() {
            cmd.arg("--");
            for a in argv {
                cmd.arg(a);
            }
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let out = tokio::time::timeout(Duration::from_secs(OSASCRIPT_TIMEOUT_SECS), cmd.output())
            .await
            .map_err(|_| PcError::Timeout(OSASCRIPT_TIMEOUT_SECS))??;
        if !out.status.success() {
            return Err(PcError::CommandFailed {
                code: out.status.code(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            });
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

fn validate_app_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 80
        || name.starts_with('-')
        || name.contains("..")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'-' | b'_' | b'.'))
    {
        return Err(PcError::InvalidInput(format!(
            "invalid macOS application name `{name}`"
        )));
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use nexus_protocol::PoliciesConfig;

    #[tokio::test]
    async fn gates_tier2_input_control_and_passes_args_without_interpolation() {
        let tmp = tempfile::tempdir().unwrap();
        let fake_osa = tmp.path().join("fake-osascript");
        std::fs::write(&fake_osa, "#!/bin/sh\nprintf '%s\\n' \"$@\"\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fake_osa, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let policies = PoliciesConfig::default();
        let driver = OsDriver::with_bins(
            PolicyEngine::new(policies.clone()),
            DlpRedactor::new(policies.dlp),
            fake_osa.to_string_lossy(),
            "/usr/bin/true",
        );

        // Tier 2 action blocked in Balanced mode.
        let err = driver
            .execute(
                &OsAction::Keystroke {
                    text: "hello".into(),
                },
                AutonomyMode::Balanced,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PcError::ApprovalRequired { .. }), "{err:?}");

        // Allowed in `/auto` and passes untrusted quotes safely as argv.
        let out = driver
            .execute(
                &OsAction::Notify {
                    title: "Alert".into(),
                    body: r#"" & do shell script "whoami" & ""#.into(),
                },
                AutonomyMode::Auto,
            )
            .await
            .unwrap();
        assert!(out.auto_approved);
        assert_eq!(out.tier, PolicyTier::Tier2RequireApproval);
        assert!(out.stdout.contains("on run argv"), "{}", out.stdout);

        // Invalid app name rejected even in `/auto`.
        let bad = driver
            .execute(
                &OsAction::OpenApp {
                    app_name: "-bad;rm".into(),
                },
                AutonomyMode::Auto,
            )
            .await
            .unwrap_err();
        assert!(matches!(bad, PcError::InvalidInput(_)), "{bad:?}");
    }
}
