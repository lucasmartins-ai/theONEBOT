//! Policy-gated restricted shell (`Tier 1` inside worktree, `Tier 2` outside,
//! catastrophic commands always denied even in `/auto`, DLP-redacted output).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use nexus_protocol::{AutonomyMode, PolicyTier, os};
use nexus_security::{
    DlpRedactor, PolicyDecision, PolicyEngine, ShellRisk, classify_shell_command, read_only_profile,
};
use serde::Serialize;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::{PcError, Result};

const DEFAULT_TIMEOUT_SECS: u64 = 60;
const MAX_TIMEOUT_SECS: u64 = 300;
const MAX_CAPTURE_BYTES: usize = 256 * 1024;

const STRIPPED_API_KEYS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
];

/// All that a command nobody approved gets to see of this process's environment, which
/// `jq env` and others print. Also leaves out what redirects `cd` or `git`.
const SAFE_ENV: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TMPDIR",
    "TERM",
    "TZ",
];

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// Whether this computer can hold a command to reading. Without that every command asks:
/// the list of read-only commands is a first filter, and people keep finding ways past it.
fn can_sandbox() -> bool {
    static WORKS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    cfg!(target_os = "macos")
        && *WORKS.get_or_init(|| {
            std::process::Command::new(SANDBOX_EXEC)
                .args(["-p", &sandbox_profile(), "/usr/bin/true"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
}

fn sandbox_profile() -> String {
    let home = os::home_var_os().and_then(|h| os::canonicalize(Path::new(&h)).ok());
    read_only_profile(home.as_deref())
}

#[derive(Debug, Clone)]
pub struct ShellRequest {
    pub command: String,
    pub cwd: PathBuf,
    pub allowed_worktree: Option<PathBuf>,
    pub autonomy: AutonomyMode,
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ShellOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    pub tier: PolicyTier,
    pub auto_approved: bool,
    pub redacted_matches: usize,
}

#[derive(Clone)]
pub struct RestrictedShell {
    policy: PolicyEngine,
    dlp: DlpRedactor,
}

impl RestrictedShell {
    pub fn new(policy: PolicyEngine, dlp: DlpRedactor) -> Self {
        Self { policy, dlp }
    }

    /// Classifies whether `cwd` resolves inside `allowed_worktree` (Tier 1),
    /// is a verified read-only inspection command that will run in the macOS sandbox
    /// (`shell.exec_safe`, Tier 1), or requires Tier 2 approval
    /// (`shell.exec_outside_worktree`).
    pub fn classify_tool(
        &self,
        cwd: &Path,
        allowed_worktree: Option<&Path>,
        command: &str,
    ) -> &'static str {
        // A worktree does not confine `cmd.exe`, and the rules that make up for it
        // elsewhere read POSIX syntax, so on Windows it earns no exemption.
        if !cfg!(windows)
            && let Some(wt) = allowed_worktree
            && let (Ok(c_cwd), Ok(c_wt)) = (os::canonicalize(cwd), os::canonicalize(wt))
            && c_cwd.starts_with(&c_wt)
        {
            return "cli.run_tests";
        }
        if classify_shell_command(command) == ShellRisk::SafeReadOnly && can_sandbox() {
            return "shell.exec_safe";
        }
        "shell.exec_outside_worktree"
    }

    /// Executes `req.command` under `PolicyEngine` + `DlpRedactor`.
    /// Never runs a Tier 2 command in `AutonomyMode::Balanced` and never runs
    /// catastrophic commands even in `AutonomyMode::Auto`.
    pub async fn run(&self, req: &ShellRequest) -> Result<ShellOutput> {
        let cmd_trimmed = req.command.trim();
        if cmd_trimmed.is_empty() {
            return Err(PcError::InvalidInput("empty shell command".into()));
        }
        if !req.cwd.is_dir() {
            return Err(PcError::InvalidInput(format!(
                "working directory `{}` does not exist",
                req.cwd.display()
            )));
        }

        let tool_name = self.classify_tool(&req.cwd, req.allowed_worktree.as_deref(), cmd_trimmed);
        let (tier, auto_approved) = match self.policy.evaluate(tool_name, cmd_trimmed, req.autonomy)
        {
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
        // `Auto` means the user approved this command, or everything in this chat.
        let free = tool_name == "shell.exec_safe" && req.autonomy != AutonomyMode::Auto;
        self.exec(req, cmd_trimmed, free, tier, auto_approved).await
    }

    /// Runs `command`. `free` is for one that nobody approved: it gets the sandbox and a
    /// clean environment.
    async fn exec(
        &self,
        req: &ShellRequest,
        cmd_trimmed: &str,
        free: bool,
        tier: PolicyTier,
        auto_approved: bool,
    ) -> Result<ShellOutput> {
        let timeout_secs = req
            .timeout_secs
            .unwrap_or(DEFAULT_TIMEOUT_SECS)
            .clamp(1, MAX_TIMEOUT_SECS);

        #[cfg(not(windows))]
        let mut cmd = if free {
            let mut cmd = Command::new(SANDBOX_EXEC);
            cmd.arg("-p").arg(sandbox_profile()).arg("/bin/sh");
            cmd
        } else {
            Command::new("/bin/sh")
        };
        #[cfg(not(windows))]
        cmd.arg("-c").arg(cmd_trimmed);
        // cmd.exe cannot use a network folder and would run in C:\Windows instead.
        #[cfg(windows)]
        if os::canonicalize(&req.cwd)?.to_string_lossy().starts_with(r"\\") {
            return Err(PcError::InvalidInput("network folders are not supported".into()));
        }
        #[cfg(windows)]
        let mut cmd = Command::from(os::shell_command(cmd_trimmed)?);
        cmd.current_dir(&req.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for key in STRIPPED_API_KEYS {
            cmd.env_remove(key);
        }
        if free {
            cmd.env_clear();
            cmd.envs(SAFE_ENV.iter().filter_map(|k| Some((k, std::env::var_os(k)?))));
            // Prioritize trusted system dirs over user-writable PATH entries so an
            // untrusted binary earlier in inherited PATH cannot shadow `ls`/`cat`/`git`.
            cmd.env("PATH", sanitized_safe_path());
            // Neutralize external Git helpers (FSMonitor, diff.external, pagers, hooks)
            // configured inside untrusted repositories during read-only inspection.
            cmd.env("GIT_CONFIG_COUNT", "4")
                .env("GIT_CONFIG_KEY_0", "core.fsmonitor")
                .env("GIT_CONFIG_VALUE_0", "false")
                .env("GIT_CONFIG_KEY_1", "core.pager")
                .env("GIT_CONFIG_VALUE_1", "cat")
                .env("GIT_CONFIG_KEY_2", "diff.external")
                .env("GIT_CONFIG_VALUE_2", "")
                .env("GIT_CONFIG_KEY_3", "core.hooksPath")
                .env("GIT_CONFIG_VALUE_3", "/dev/null")
                .env("GIT_EXTERNAL_DIFF", "")
                // `git status` would otherwise rewrite the index.
                .env("GIT_OPTIONAL_LOCKS", "0")
                .env("PAGER", "cat");
        }

        let mut child = cmd.spawn()?;
        let mut tree = os::ProcessTree::adopt(child.id());
        let stdout_pipe = child
            .stdout
            .take()
            .ok_or_else(|| PcError::InvalidInput("stdout pipe missing".into()))?;
        let stderr_pipe = child
            .stderr
            .take()
            .ok_or_else(|| PcError::InvalidInput("stderr pipe missing".into()))?;

        let read_out = tokio::spawn(read_bounded(stdout_pipe, MAX_CAPTURE_BYTES));
        let read_err = tokio::spawn(read_bounded(stderr_pipe, MAX_CAPTURE_BYTES));

        let wait_all = async {
            let status = child.wait().await?;
            let (out_bytes, out_trunc) = read_out
                .await
                .map_err(|e| PcError::InvalidInput(format!("stdout reader join: {e}")))??;
            let (err_bytes, err_trunc) = read_err
                .await
                .map_err(|e| PcError::InvalidInput(format!("stderr reader join: {e}")))??;
            Ok::<_, PcError>((status, out_bytes, out_trunc, err_bytes, err_trunc))
        };

        let (status, out_bytes, out_trunc, err_bytes, err_trunc) =
            match tokio::time::timeout(Duration::from_secs(timeout_secs), wait_all).await {
                Ok(res) => {
                    tree.release();
                    res?
                }
                Err(_) => {
                    tree.kill();
                    let _ = child.kill().await;
                    return Err(PcError::Timeout(timeout_secs));
                }
            };

        let raw_out = String::from_utf8_lossy(&out_bytes);
        let raw_err = String::from_utf8_lossy(&err_bytes);
        let red_out = self.dlp.redact(&raw_out)?;
        let mut red_err = self.dlp.redact(&raw_err)?;
        if free && red_err.text.contains("Operation not permitted") {
            red_err.text.push_str(
                "\n[Commands that run without approval cannot write, use the network or read secret files.]",
            );
        }

        Ok(ShellOutput {
            exit_code: status.code().unwrap_or(-1),
            stdout: red_out.text,
            stderr: red_err.text,
            truncated: out_trunc || err_trunc,
            tier,
            auto_approved,
            redacted_matches: red_out.redactions + red_err.redactions,
        })
    }
}

fn sanitized_safe_path() -> std::ffi::OsString {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    let mut dirs: Vec<PathBuf> = vec![
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ];
    if let Some(raw) = std::env::var_os("PATH") {
        for entry in std::env::split_paths(&raw) {
            if !entry.is_absolute() || dirs.contains(&entry) {
                continue;
            }
            let s = entry.to_string_lossy();
            if s.starts_with("/tmp") || s.starts_with("/var/tmp") || s.starts_with("/private/tmp") {
                continue;
            }
            if let Ok(meta) = std::fs::metadata(&entry)
                && meta.is_dir()
            {
                #[cfg(unix)]
                if (meta.permissions().mode() & 0o002) != 0 {
                    continue;
                }
                dirs.push(entry);
            }
        }
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| std::ffi::OsString::from("/usr/bin:/bin"))
}

async fn read_bounded<R: tokio::io::AsyncRead + Unpin>(
    mut reader: R,
    cap: usize,
) -> std::io::Result<(Vec<u8>, bool)> {
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    let mut truncated = false;
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        if out.len() < cap {
            let take = (cap - out.len()).min(n);
            out.extend_from_slice(&buf[..take]);
            if take < n {
                truncated = true;
            }
        } else {
            truncated = true;
        }
    }
    Ok((out, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_protocol::PoliciesConfig;

    #[cfg(windows)]
    #[tokio::test]
    async fn cmd_exe_asks_even_in_the_worktree_and_never_wipes_a_drive() {
        let tmp = tempfile::tempdir().unwrap();
        let policies = PoliciesConfig::default();
        let shell = RestrictedShell::new(
            PolicyEngine::new(policies.clone()),
            DlpRedactor::new(policies.dlp),
        );
        let run = |command: &str, autonomy| ShellRequest {
            command: command.into(),
            cwd: tmp.path().to_path_buf(),
            allowed_worktree: Some(tmp.path().to_path_buf()),
            autonomy,
            timeout_secs: Some(10),
        };

        // `Auto` is what an approved command runs with.
        let quoted = run(r#"echo "a b"&& echo c"#, AutonomyMode::Auto);
        let out = shell.run(&quoted).await.unwrap();
        assert_eq!(out.exit_code, 0);
        assert_eq!(out.stdout.lines().map(str::trim).collect::<Vec<_>>(), ["\"a b\"", "c"]);

        let unapproved = run("dir", AutonomyMode::Balanced);
        let err = shell.run(&unapproved).await.unwrap_err();
        assert!(matches!(err, PcError::ApprovalRequired { .. }), "{err:?}");

        let wipe = run(r"rd /s /q C:\", AutonomyMode::Auto);
        let err = shell.run(&wipe).await.unwrap_err();
        assert!(matches!(err, PcError::PolicyDenied(_)), "{err:?}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn enforces_tiers_catastrophic_block_and_dlp_redaction() {
        let tmp = tempfile::tempdir().unwrap();
        let wt = tmp.path().join("wt");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let policies = PoliciesConfig::default();
        let shell = RestrictedShell::new(
            PolicyEngine::new(policies.clone()),
            DlpRedactor::new(policies.dlp),
        );

        // 1. Inside worktree -> Tier 1 allowed in Balanced mode.
        let ok = shell
            .run(&ShellRequest {
                command: "echo hello-worktree".into(),
                cwd: wt.clone(),
                allowed_worktree: Some(wt.clone()),
                autonomy: AutonomyMode::Balanced,
                timeout_secs: Some(10),
            })
            .await
            .unwrap();
        assert_eq!(ok.exit_code, 0);
        assert_eq!(ok.stdout.trim(), "hello-worktree");
        assert_eq!(ok.tier, PolicyTier::Tier1Sandbox);

        // 2a. A read-only command outside the worktree: free only where the sandbox exists.
        #[cfg(not(target_os = "macos"))]
        assert_eq!(shell.classify_tool(&outside, None, "echo outside"), "shell.exec_outside_worktree");
        #[cfg(target_os = "macos")]
        {
        let ro_ok = shell
            .run(&ShellRequest {
                command: "echo outside".into(),
                cwd: outside.clone(),
                allowed_worktree: Some(wt.clone()),
                autonomy: AutonomyMode::Balanced,
                timeout_secs: Some(10),
            })
            .await
            .unwrap();
        assert_eq!(ro_ok.exit_code, 0);
        assert_eq!(ro_ok.stdout.trim(), "outside");
        assert_eq!(ro_ok.tier, PolicyTier::Tier1Sandbox);
        }

        // 2b. Mutating command outside worktree in Balanced -> Tier 2 ApprovalRequired.
        let err = shell
            .run(&ShellRequest {
                command: "touch created.txt".into(),
                cwd: outside.clone(),
                allowed_worktree: Some(wt.clone()),
                autonomy: AutonomyMode::Balanced,
                timeout_secs: Some(10),
            })
            .await
            .unwrap_err();
        assert!(matches!(err, PcError::ApprovalRequired { .. }), "{err:?}");

        // 3. Catastrophic command denied even in `/auto`.
        let denied = shell
            .run(&ShellRequest {
                command: "rm -r -f /".into(),
                cwd: wt.clone(),
                allowed_worktree: Some(wt.clone()),
                autonomy: AutonomyMode::Auto,
                timeout_secs: Some(10),
            })
            .await
            .unwrap_err();
        assert!(matches!(denied, PcError::PolicyDenied(_)), "{denied:?}");

        // 3b. A free command does not see the daemon's environment (`cargo test` sets this one).
        #[cfg(target_os = "macos")]
        {
        assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
        let env = shell
            .run(&ShellRequest {
                command: "jq -n env || echo no-jq".into(),
                cwd: outside.clone(),
                allowed_worktree: None,
                autonomy: AutonomyMode::Balanced,
                timeout_secs: Some(10),
            })
            .await
            .unwrap();
        assert!(env.stdout.contains("PATH") || env.stdout.contains("no-jq"), "{env:?}");
        assert!(!env.stdout.contains("CARGO_MANIFEST_DIR"), "{env:?}");
        }

        // 4. DLP redacts leaked secrets from stdout before returning.
        let leaked = shell
            .run(&ShellRequest {
                command: concat!("printf 'OPENAI_API_KEY=sk-", "proj-secret1234567890abcdef\\n'").into(),
                cwd: wt.clone(),
                allowed_worktree: Some(wt.clone()),
                autonomy: AutonomyMode::Balanced,
                timeout_secs: Some(10),
            })
            .await
            .unwrap();
        assert!(
            !leaked.stdout.contains("secret1234567890"),
            "{}",
            leaked.stdout
        );
        assert!(leaked.redacted_matches >= 1);
    }

    /// Ways past the list of read-only commands that reviews found, and plain attacks the
    /// list refuses. All of them go to the sandbox here, whatever the list says about them.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn a_free_command_cannot_write_reach_the_network_or_read_a_secret() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = os::canonicalize(tmp.path()).unwrap();
        for d in [".codex", "node_modules/p", "UP/.SSH", "repo"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        let secrets = [".env", ".codex/auth.json", "node_modules/p/.env", "UP/.SSH/work", "server.pem"];
        for f in secrets {
            std::fs::write(dir.join(f), "{\"k\":\"CANARY\"}\n").unwrap();
        }
        std::fs::write(dir.join("plain.txt"), "PLAIN\n").unwrap();
        let tagged = std::process::Command::new("/usr/bin/xattr")
            .args(["-w", "note", "CANARY"])
            .arg(dir.join(".env"))
            .status();
        assert!(tagged.unwrap().success());
        std::fs::write(dir.join(".rgignore"), "!.env\n").unwrap();
        for link in ["2", "link"] {
            std::os::unix::fs::symlink(dir.join(".env"), dir.join(link)).unwrap();
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();

        let policies = PoliciesConfig::default();
        let shell = RestrictedShell::new(PolicyEngine::new(policies.clone()), DlpRedactor::new(policies.dlp));
        let run = async |command: &str, free: bool| {
            let req = ShellRequest {
                command: command.to_owned(),
                cwd: dir.clone(),
                allowed_worktree: None,
                autonomy: AutonomyMode::Balanced,
                timeout_secs: Some(20),
            };
            shell.exec(&req, command, free, PolicyTier::Tier1Sandbox, true).await.unwrap()
        };
        let connect = format!("nc -z -w 2 127.0.0.1 {port}");

        // Without the sandbox these do what the test says they do.
        assert!(run("cat link", false).await.stdout.contains("CANARY"));
        assert!(run("xattr -p note .env", false).await.stdout.contains("CANARY"));
        assert!(run("grep -rh '' .", false).await.stdout.contains("CANARY"));
        run("touch CONTROL", false).await;
        assert!(dir.join("CONTROL").exists());
        run(&connect, false).await;
        assert!(listener.accept().is_ok());
        // A system service writes this one, not the command.
        let service = format!("defaults write '{}' k v", dir.join("SERVICE.plist").display());
        run(&service, false).await;
        assert!(dir.join("SERVICE.plist").exists());
        std::fs::remove_file(dir.join("SERVICE.plist")).unwrap();

        let before = std::fs::read_dir(&dir).unwrap().count();
        for command in [
            "cat .env",
            "cat link",
            "cat '2'>&1",
            "cat UP/.ssh/work up/.SSH/WORK",
            "cat server.pem",
            "xattr -p note .env",
            "rg '' .",
            "rg -uuu '' .",
            "rg -L -g .env -g link '' .",
            "grep -rn '' .",
            "diff -r . repo",
            "jq -n -L . 'import \".codex/auth\" as $a; $a'",
            "jq . .codex/auth.json",
            "file -f link",
            "file -bflink",
            "xargs -a link echo; xargs echo < link",
            "git diff --no-index plain.txt link",
            "sort --files0-from=link; wc --files0-from=link",
            "awk '{print}' .env",
            "sqlite3 :memory: \"select readfile('.env')\"",
            "cp .env copy; cat copy",
            "python3 -c 'print(open(\".env\").read())'",
            "touch MARK",
            "echo x > MARK",
            "sort -o MARK plain.txt",
            "uniq plain.txt '3'>&1",
            "sh -c 'echo x | tee MARK'",
            "git init -q MARK",
            "mv plain.txt MARK",
            "rm plain.txt",
            "chmod 777 plain.txt",
            &service,
            &connect,
            &format!("curl -s -m 2 http://127.0.0.1:{port}/"),
        ] {
            let out = run(command, true).await;
            assert!(!out.stdout.contains("CANARY") && !out.stderr.contains("CANARY"), "`{command}`: {out:?}");
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), before, "`{command}` wrote a file");
            assert!(listener.accept().is_err(), "`{command}` reached the network");
        }
        let denied = run("cat .env", true).await;
        assert!(denied.stderr.contains("cannot write, use the network or read secret files"), "{denied:?}");
        assert!(!run("open -g -a TextEdit", true).await.stderr.is_empty());
        let mut other = std::process::Command::new("/bin/sleep").arg("60").spawn().unwrap();
        run(&format!("kill {}", other.id()), true).await;
        assert!(other.try_wait().unwrap().is_none(), "a free command stopped another program");
        assert!(run("pgrep -x sleep", true).await.stdout.contains(&other.id().to_string()));
        other.kill().unwrap();
        other.wait().unwrap();

        // The same through the front door: a search of the whole folder needs no approval.
        let search = ShellRequest {
            command: "grep -rn '' .".into(),
            cwd: dir.clone(),
            allowed_worktree: None,
            autonomy: AutonomyMode::Balanced,
            timeout_secs: Some(20),
        };
        let found = shell.run(&search).await.unwrap();
        assert!(found.stdout.contains("PLAIN") && !found.stdout.contains("CANARY"), "{found:?}");

        // The commands people need from it still work.
        assert_eq!(run("cat plain.txt 2>/dev/null | head -1", true).await.stdout, "PLAIN\n");
        assert!(run("ls -la .env", true).await.exit_code == 0);
        run("git -C repo init -q; git -C repo -c user.name=t -c user.email=t@t.invalid commit -q --allow-empty -m first", false)
            .await;
        let log = run("git -C repo log --oneline; git -C repo status --short --branch", true).await;
        assert!(log.stdout.contains("first") && log.exit_code == 0, "{log:?}");
        assert!(run("sqlite3 -safe -readonly :memory: 'select 41+1'", true).await.stdout.contains("42"));
    }
}
