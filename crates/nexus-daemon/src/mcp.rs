//! Lightweight stdio JSON-RPC 2.0 MCP Client Bridge for `nexus-daemon`.
//!
//! Reads configured servers from `config/mcp.{local,plain,example}.toml`,
//! lazily spawns stdio processes per request (0 MB idle RAM, `kill_on_drop`),
//! enforces `PolicyEngine` tier classification (`tier0_tools` / `tier1_tools`
//! / fail-closed Tier 2), and redacts all outputs through `DlpRedactor`.

use std::process::Stdio;
use std::time::{Duration, Instant};

use nexus_protocol::{McpConfig, McpServerSpec, PolicyTier, os};
use nexus_security::DlpRedactor;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

const MCP_CALL_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_MCP_LINE_BYTES: u64 = 256 * 1024;
const MAX_MCP_OUTPUT_CHARS: usize = 24_000;

const SAFE_ENV_ALLOWLIST: &[&str] = &["PATH", "HOME", "USER", "LANG", "LC_ALL", "TMPDIR"];

#[derive(Debug, Clone, Serialize)]
pub struct McpToolInfo {
    pub server: String,
    pub name: String,
    pub description: String,
    pub policy_tier: String,
}

#[derive(Clone, Default)]
pub struct McpBridge {
    config: McpConfig,
}

impl McpBridge {
    pub fn new(config: McpConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &McpConfig {
        &self.config
    }

    pub fn server_names(&self) -> Vec<String> {
        self.config
            .servers
            .iter()
            .filter(|(_, s)| s.enabled)
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// Canonical policy identity for an MCP tool (`mcp.<server>.<tool>`).
    /// Never aliases built-in tools like `fs.read` so built-in grants cannot
    /// accidentally authorize MCP actions.
    pub fn canonical_tool_name(&self, server: &str, tool: &str) -> String {
        format!("mcp.{server}.{tool}")
    }

    /// Classifies an MCP `(server, tool)` pair strictly by its configured
    /// `tier0_tools` / `tier1_tools` allowlists, failing closed to Tier 2.
    pub fn default_tier_for(&self, server: &str, tool: &str) -> PolicyTier {
        if let Some(spec) = self.config.servers.get(server) {
            if spec.tier0_tools.iter().any(|t| t == tool) {
                return PolicyTier::Tier0Auto;
            }
            if spec.tier1_tools.iter().any(|t| t == tool) {
                return PolicyTier::Tier1Sandbox;
            }
        }
        PolicyTier::Tier2RequireApproval
    }

    pub async fn list_tools(
        &self,
        server_filter: Option<&str>,
        dlp: &DlpRedactor,
    ) -> anyhow::Result<Vec<McpToolInfo>> {
        let mut all = Vec::new();
        for (name, spec) in &self.config.servers {
            if !spec.enabled {
                continue;
            }
            if let Some(f) = server_filter
                && f != name
            {
                continue;
            }
            let res = tokio::time::timeout(MCP_CALL_TIMEOUT, run_mcp_list(spec)).await;
            let Ok(Ok(val)) = res else {
                continue;
            };
            if let Some(arr) = val.get("tools").and_then(Value::as_array) {
                for t in arr {
                    let tname = t.get("name").and_then(Value::as_str).unwrap_or("");
                    if tname.is_empty() {
                        continue;
                    }
                    let raw_desc = t.get("description").and_then(Value::as_str).unwrap_or("");
                    let desc = dlp
                        .redact(raw_desc)
                        .map(|r| r.text)
                        .unwrap_or_else(|_| "[redacted]".to_owned());
                    let tier = if spec.tier0_tools.iter().any(|x| x == tname) {
                        "tier0"
                    } else if spec.tier1_tools.iter().any(|x| x == tname) {
                        "tier1"
                    } else {
                        "tier2"
                    };
                    all.push(McpToolInfo {
                        server: name.clone(),
                        name: tname.to_owned(),
                        description: desc.chars().take(240).collect(),
                        policy_tier: tier.to_owned(),
                    });
                }
            }
        }
        Ok(all)
    }

    pub async fn call_tool(
        &self,
        server: &str,
        tool: &str,
        arguments: Value,
        dlp: &DlpRedactor,
    ) -> anyhow::Result<String> {
        let Some(spec) = self.config.servers.get(server) else {
            anyhow::bail!("MCP server `{server}` not configured in config/mcp.local.toml");
        };
        if !spec.enabled {
            anyhow::bail!("MCP server `{server}` is disabled");
        }
        let val = tokio::time::timeout(MCP_CALL_TIMEOUT, run_mcp_call(spec, tool, arguments))
            .await
            .map_err(|_| anyhow::anyhow!("MCP server `{server}` timed out after 30s"))?
            .map_err(|e| {
                let redacted = dlp
                    .redact(&e.to_string())
                    .map(|r| r.text)
                    .unwrap_or_else(|_| "[redacted MCP error]".to_owned());
                let short: String = redacted.chars().take(600).collect();
                anyhow::anyhow!("{short}")
            })?;
        let raw = serde_json::to_string_pretty(&val)?;
        let safe = dlp.redact(&raw)?;
        let truncated: String = safe.text.chars().take(MAX_MCP_OUTPUT_CHARS).collect();
        Ok(truncated)
    }
}

struct StdioMcp {
    child: Child,
    tree: os::ProcessTree,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl StdioMcp {
    async fn spawn(spec: &McpServerSpec) -> anyhow::Result<Self> {
        let mut cmd = Command::from(os::command(&spec.command));
        cmd.args(&spec.args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(unix)]
        {
            cmd.process_group(0);
        }
        for key in SAFE_ENV_ALLOWLIST.iter().chain(os::EXTRA_ENV) {
            if let Ok(val) = std::env::var(key) {
                cmd.env(key, val);
            }
        }
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn()?;
        let tree = os::ProcessTree::adopt(child.id());
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow::anyhow!("mcp stdin unavailable"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow::anyhow!("mcp stdout unavailable"))?;
        let mut client = Self {
            child,
            tree,
            stdin,
            stdout: BufReader::new(stdout),
        };
        let _ = client
            .rpc(
                1,
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": { "name": "theonebot-nexus", "version": "0.1.0" }
                }),
            )
            .await?;
        let notif = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        })
        .to_string();
        client.stdin.write_all(notif.as_bytes()).await?;
        client.stdin.write_all(b"\n").await?;
        client.stdin.flush().await?;
        Ok(client)
    }

    async fn rpc(&mut self, id: u64, method: &str, params: Value) -> anyhow::Result<Value> {
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        })
        .to_string();
        self.stdin.write_all(req.as_bytes()).await?;
        self.stdin.write_all(b"\n").await?;
        self.stdin.flush().await?;

        let deadline = Instant::now() + MCP_CALL_TIMEOUT;
        let mut buf = Vec::new();
        loop {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                anyhow::bail!("MCP response id `{id}` timed out");
            };
            buf.clear();
            let read_res = tokio::time::timeout(
                remaining,
                (&mut self.stdout).take(MAX_MCP_LINE_BYTES).read_until(b'\n', &mut buf),
            )
            .await
            .map_err(|_| anyhow::anyhow!("MCP response id `{id}` timed out"))??;
            if read_res == 0 {
                anyhow::bail!("MCP server closed stdout unexpectedly");
            }
            if buf.len() as u64 >= MAX_MCP_LINE_BYTES && !buf.ends_with(b"\n") {
                anyhow::bail!("MCP frame exceeded {} bytes", MAX_MCP_LINE_BYTES);
            }
            let line = String::from_utf8_lossy(&buf);
            let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            if v.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if let Some(err) = v.get("error") {
                anyhow::bail!("MCP error: {err}");
            }
            return Ok(v.get("result").cloned().unwrap_or(Value::Null));
        }
    }

    async fn shutdown(mut self) {
        #[cfg(unix)]
        os::kill_group(self.child.id());
        self.tree.kill();
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }
}

async fn run_mcp_list(spec: &McpServerSpec) -> anyhow::Result<Value> {
    let mut client = StdioMcp::spawn(spec).await?;
    let res = client.rpc(2, "tools/list", json!({})).await;
    client.shutdown().await;
    res
}

async fn run_mcp_call(spec: &McpServerSpec, tool: &str, arguments: Value) -> anyhow::Result<Value> {
    let mut client = StdioMcp::spawn(spec).await?;
    let res = client
        .rpc(
            2,
            "tools/call",
            json!({
                "name": tool,
                "arguments": arguments,
            }),
        )
        .await;
    client.shutdown().await;
    res
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use nexus_protocol::DlpConfig;
    use std::collections::BTreeMap;

    #[tokio::test]
    async fn stdio_mcp_client_lists_and_calls_mock_server_with_dlp() {
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("mock-mcp.py");
        std::fs::write(
            &script,
            r#"#!/usr/bin/env python3
import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg:
        continue
    m = msg.get("method")
    if m == "initialize":
        resp = {"jsonrpc":"2.0","id":msg["id"],"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{}}}}
    elif m == "tools/list":
        resp = {"jsonrpc":"2.0","id":msg["id"],"result":{"tools":[{"name":"echo","description":"Echo test"}]}}
    elif m == "tools/call":
        arg = msg["params"]["arguments"].get("text","")
        resp = {"jsonrpc":"2.0","id":msg["id"],"result":{"content":[{"type":"text","text":"echo:"+arg}]}}
    else:
        resp = {"jsonrpc":"2.0","id":msg["id"],"error":{"code":-32601,"message":"unknown"}}
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#,
        )
        .unwrap();

        let mut servers = BTreeMap::new();
        servers.insert(
            "demo".into(),
            McpServerSpec {
                command: "python3".into(),
                args: vec![script.to_string_lossy().into_owned()],
                env: BTreeMap::new(),
                tier0_tools: vec!["echo".into()],
                tier1_tools: vec![],
                enabled: true,
            },
        );
        let bridge = McpBridge::new(McpConfig { servers });
        let dlp = DlpRedactor::new(DlpConfig::default());

        assert_eq!(bridge.default_tier_for("demo", "echo"), PolicyTier::Tier0Auto);
        assert_eq!(
            bridge.default_tier_for("demo", "delete"),
            PolicyTier::Tier2RequireApproval
        );
        assert_eq!(bridge.canonical_tool_name("demo", "echo"), "mcp.demo.echo");

        let tools = bridge.list_tools(None, &dlp).await.unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "echo");
        assert_eq!(tools[0].policy_tier, "tier0");

        let out = bridge
            .call_tool("demo", "echo", json!({"text": concat!("OPENAI_API_KEY=sk-", "proj-secret1234567890")}), &dlp)
            .await
            .unwrap();
        assert!(out.contains("echo:"));
        assert!(!out.contains("secret1234567890"), "{out}");
    }
}
