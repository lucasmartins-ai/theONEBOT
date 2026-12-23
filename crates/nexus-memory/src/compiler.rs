//! Context Compiler, deterministic output pruning, and model-agnostic thread
//! execution + compaction across subscription switches.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nexus_ledger::{Ledger, NewMemoryDoc, NewTask, NewThreadMessage, Thread, ThreadMessage};
use nexus_protocol::{
    DlpConfig, EventType, MemoryConfig, Sensitivity, TaskStatus, ThreadRole, new_id,
};
use nexus_router::{
    ChatRequest, Message, Part, Role, RouteQuery, RoutedResponse, Router, StreamEvent,
};
use nexus_security::DlpRedactor;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::curated::CuratedStore;
use crate::vault::{VaultSyncReport, content_hash, search_memory, sync_vault};
use crate::{MemoryError, Result};

/// Minimum number of recent messages kept verbatim during compaction.
const KEEP_RECENT_MESSAGES: usize = 4;

/// Warm KV-cache window for sticky thread-to-slot affinity (5 minutes).
pub const CACHE_AFFINITY_TTL_SECS: i64 = 300;

/// Threshold (chars) above which large dynamic prompts try deterministic `lcc optimize`.
const LCC_MIN_CHARS: usize = 6_000;

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Static, cache-friendly summary of the user's local Harness (`~/.agents/HARNESS.md`),
/// installed skills (`~/.agents/skills`), and token-saving local tools (`lcc`, `rtk`).
/// Computed once per process so it never busts KV prompt caches across turns.
fn cached_harness_prefix() -> &'static str {
    static HEADER: OnceLock<String> = OnceLock::new();
    HEADER.get_or_init(|| {
        let Ok(home) = nexus_protocol::os::home_var() else {
            return String::new();
        };
        let home_path = PathBuf::from(&home);
        let harness_path = home_path.join(".agents/HARNESS.md");
        let skills_dir = home_path.join(".agents/skills");
        if !harness_path.is_file() && !skills_dir.is_dir() {
            return String::new();
        }
        let mut skills_count = 0usize;
        if let Ok(rd) = std::fs::read_dir(&skills_dir) {
            for e in rd.flatten() {
                if e.path().is_dir() && e.path().join("SKILL.md").is_file() {
                    skills_count += 1;
                }
            }
        }
        let tools: Vec<&str> = ["lcc", "rtk"]
            .into_iter()
            .filter(|name| find_binary(name).is_some())
            .collect();
        format!(
            "## Local Harness & Capabilities (Static Cacheable Prefix)\n\
             - Contract: ~/.agents/HARNESS.md.\n\
             - Installed Skills: {skills_count} skills in ~/.agents/skills.\n\
             - Local Toolchain: {}.",
            if tools.is_empty() {
                "standard CLI".to_owned()
            } else {
                tools.join(", ")
            }
        )
    })
}

fn find_lcc_binary() -> Option<PathBuf> {
    find_binary("lcc")
}

#[cfg(windows)]
use nexus_protocol::os::find_program as find_binary;

/// Finds an executable on `PATH`, then in the usual user and Homebrew bin folders.
#[cfg(not(windows))]
fn find_binary(name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/bin"));
    }
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// Method chosen by [`optimize_prompt_text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptimizationMethod {
    Unchanged,
    Lcc,
    Prune,
}

impl OptimizationMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unchanged => "unchanged",
            Self::Lcc => "lcc",
            Self::Prune => "prune",
        }
    }
}

/// Deterministic prompt optimization result (0 LLM tokens).
#[derive(Debug, Clone)]
pub struct PromptOptimization {
    pub optimized_text: String,
    pub original_chars: usize,
    pub optimized_chars: usize,
    pub method: OptimizationMethod,
}

/// Returns true if a local `lcc` binary is discoverable on PATH or standard install locations.
pub fn is_lcc_available() -> bool {
    find_lcc_binary().is_some()
}

/// Deterministically compresses text using DLP redaction first, then local
/// `lcc optimize -` (0 LLM tokens, 3s timeout, bounded stdout), falling back
/// safely to [`prune_output`].
///
/// Unlike [`compact_dynamic_block`], when `force_lcc` is `true` (explicit user
/// request in the composer), `lcc optimize -` is attempted whenever the text is
/// non-trivial (>= 400 chars) even if it already fits inside `max_chars`.
pub async fn optimize_prompt_text(
    text: &str,
    max_chars: usize,
    force_lcc: bool,
    dlp: &DlpRedactor,
) -> Result<PromptOptimization> {
    let original_chars = text.chars().count();
    let max_chars = max_chars.max(256);

    // Always redact sensitive material BEFORE feeding stdin to any external subprocess
    // or returning optimized output to callers.
    let safe_input = dlp.redact(text)?.text;
    let safe_chars = safe_input.chars().count();

    if !force_lcc && safe_chars <= max_chars {
        return Ok(PromptOptimization {
            optimized_text: safe_input,
            original_chars,
            optimized_chars: safe_chars,
            method: OptimizationMethod::Unchanged,
        });
    }

    let min_for_lcc = if force_lcc { 400 } else { LCC_MIN_CHARS };
    if safe_chars >= min_for_lcc
        && let Some(lcc_bin) = find_lcc_binary()
    {
        let mut cmd = tokio::process::Command::from(nexus_protocol::os::command(lcc_bin));
        cmd.args(["optimize", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        if let Ok(mut child) = cmd.spawn() {
            let _tree = nexus_protocol::os::ProcessTree::adopt(child.id());
            if let Some(mut stdin) = child.stdin.take() {
                let payload = safe_input.as_bytes().to_vec();
                tokio::spawn(async move {
                    let _ = stdin.write_all(&payload).await;
                    let _ = stdin.shutdown().await;
                });
            }
            if let Some(stdout) = child.stdout.take() {
                let max_bytes = (max_chars.saturating_mul(4)).max(65_536) as u64;
                let read_fut = async {
                    let mut buf = Vec::new();
                    // Read one sentinel byte past `max_bytes` so we detect truncation cleanly.
                    let mut limited = stdout.take(max_bytes.saturating_add(1));
                    let _ = limited.read_to_end(&mut buf).await;
                    let overflowed = (buf.len() as u64) > max_bytes;
                    let status = child.wait().await?;
                    Ok::<_, std::io::Error>((status, buf, overflowed))
                };
                match tokio::time::timeout(Duration::from_secs(3), read_fut).await {
                    Ok(Ok((status, buf, false))) if status.success() => {
                        let compacted = String::from_utf8_lossy(&buf).trim().to_owned();
                        if !compacted.is_empty() && compacted.len() < safe_input.len() {
                            let final_text = prune_output(&compacted, max_chars);
                            let optimized_chars = final_text.chars().count();
                            return Ok(PromptOptimization {
                                optimized_text: final_text,
                                original_chars,
                                optimized_chars,
                                method: OptimizationMethod::Lcc,
                            });
                        }
                    }
                    _ => {
                        let _ = child.kill().await;
                    }
                }
            } else {
                let _ = child.kill().await;
            }
        }
    }

    if safe_chars <= max_chars {
        return Ok(PromptOptimization {
            optimized_text: safe_input,
            original_chars,
            optimized_chars: safe_chars,
            method: OptimizationMethod::Unchanged,
        });
    }

    let pruned = prune_output(&safe_input, max_chars);
    let optimized_chars = pruned.chars().count();
    Ok(PromptOptimization {
        optimized_text: pruned,
        original_chars,
        optimized_chars,
        method: OptimizationMethod::Prune,
    })
}

/// Deterministically compresses oversized dynamic blocks using local `lcc optimize -`
/// (0 LLM tokens, 3s timeout, DLP-redacted before spawning, bounded stdout read,
/// fail-safe fallback to [`prune_output`]). Preserves text verbatim when it
/// already fits within `max_chars`.
async fn compact_dynamic_block(text: &str, max_chars: usize, dlp: &DlpRedactor) -> Result<String> {
    let safe_text = dlp.redact(text)?.text;
    if safe_text.chars().count() <= max_chars {
        return Ok(safe_text);
    }
    Ok(optimize_prompt_text(&safe_text, max_chars, false, dlp)
        .await?
        .optimized_text)
}

/// Outcome of one conversational turn executed through [`MemoryEngine::run_turn`].
#[derive(Debug, Clone)]
pub struct TurnOutcome {
    pub task_id: String,
    pub user_msg_id: i64,
    pub assistant_msg_id: i64,
    pub routed: RoutedResponse,
    pub compacted: bool,
}

#[derive(Debug, Clone)]
pub struct CompactionResult {
    pub through_seq: i64,
    pub facts_saved: usize,
    pub used_fallback: bool,
}

/// High-level facade coordinating all 3 memory layers (Curated, Episodic
/// Threads, Knowledge Vault FTS5) and provider-agnostic context compilation.
#[derive(Debug, Clone)]
pub struct MemoryEngine {
    ledger: Ledger,
    curated: CuratedStore,
    config: MemoryConfig,
    dlp: DlpRedactor,
}

impl MemoryEngine {
    pub fn new(ledger: Ledger, memory_dir: PathBuf, config: MemoryConfig) -> Self {
        Self {
            ledger,
            curated: CuratedStore::new(memory_dir),
            config,
            dlp: DlpRedactor::new(DlpConfig::default()),
        }
    }

    pub fn with_dlp(mut self, dlp: DlpRedactor) -> Self {
        self.dlp = dlp;
        self
    }

    pub fn curated(&self) -> &CuratedStore {
        &self.curated
    }

    pub fn config(&self) -> &MemoryConfig {
        &self.config
    }

    pub fn vault_path(&self) -> Option<PathBuf> {
        self.config.vault_path.as_deref().map(expand_tilde_path)
    }

    pub fn hermes_memories_dir(&self) -> Option<PathBuf> {
        self.config
            .hermes_memories_dir
            .as_deref()
            .map(expand_tilde_path)
    }

    /// Incrementally syncs Layer 1 (curated files) and Layer 3 (vault) to FTS5.
    pub async fn sync_all(&self) -> Result<Option<VaultSyncReport>> {
        let _ = self.curated.sync_to_fts(&self.ledger).await?;
        match self.vault_path() {
            Some(p) if p.is_dir() => Ok(Some(sync_vault(&self.ledger, &p).await?)),
            _ => Ok(None),
        }
    }

    /// Compiles a provider-agnostic [`ChatRequest`] for `thread` and a pending
    /// `user_message`. Because the full working context lives in SQLite +
    /// curated files + FTS5, switching subscriptions mid-thread is seamless.
    pub async fn compile_request(
        &self,
        thread: &Thread,
        history: &[ThreadMessage],
        user_message: &str,
    ) -> Result<ChatRequest> {
        self.compile_request_with_context(thread, history, user_message, None)
            .await
    }

    /// Same as [`Self::compile_request`], plus an optional dynamic turn-local
    /// context block (`extra_user_context`, such as `<companion_state>`) placed
    /// strictly inside the user turn so the system prompt prefix stays byte-identical
    /// across turns for KV-cache hits.
    pub async fn compile_request_with_context(
        &self,
        thread: &Thread,
        history: &[ThreadMessage],
        user_message: &str,
        extra_user_context: Option<&str>,
    ) -> Result<ChatRequest> {
        let budget = self.config.max_context_chars.max(4000);
        let curated_budget = budget / 4;
        let recall_budget = budget / 4;
        let summary_budget = budget / 6;
        let history_budget = budget.saturating_sub(curated_budget + recall_budget + summary_budget);

        // --- STATIC / SLOW-CHANGING SYSTEM PREFIX (KV-cache optimized) ---
        // Order strictly from most static to least static so consecutive turns
        // preserve byte-identical prompt prefixes across Claude, Gemini and Codex.
        let mut system_sections = vec![
            "You are theONEBOT (`nexus-os`), the user's proactive local-first companion and strategic partner with persistent cross-model memory.\n\
             Posture:\n\
             - Act as an attentive co-pilot: connect dots across the user's active Goals, Ideas, Library deliverables, and recent operational signals, and propose a concrete next step when helpful.\n\
             - Prefer draft-first preparation: assemble scripts, decision sheets, or reply drafts in `library.save` ready for approval; never execute external sends without Tier 2 approval.\n\
             - Verify real state with tools before claiming facts; never invent metrics or statuses.\n\
             - Answer in the language the user writes in: direct and natural."
                .to_owned(),
        ];

        let persona_chars = system_sections[0].chars().count();
        let harness_prefix = cached_harness_prefix();
        let harness_chars = harness_prefix.chars().count();
        if !harness_prefix.is_empty() {
            system_sections.push(harness_prefix.to_owned());
        }
        // Everything above is byte-identical across turns; the curated memory
        // and summary below change. The boundary lets Claude cache the static
        // part on its own (callers may insert more static text before it).
        system_sections.push(nexus_router::SYSTEM_DYNAMIC_BOUNDARY.to_owned());

        let user_md = self.curated.read_user()?;
        let memory_md = self.curated.read_memory()?;
        let mut curated_block = String::new();
        if !user_md.trim().is_empty() {
            curated_block.push_str("## User Profile\n");
            curated_block.push_str(user_md.trim());
            curated_block.push('\n');
        }
        if !memory_md.trim().is_empty() {
            curated_block.push_str("## Durable Memory\n");
            curated_block.push_str(memory_md.trim());
            curated_block.push('\n');
        }
        let mut memory_chars = 0usize;
        if !curated_block.is_empty() {
            let pruned = prune_output(&curated_block, curated_budget);
            memory_chars = pruned.chars().count();
            system_sections.push(pruned);
        }

        let mut summary_chars = 0usize;
        if !thread.summary.trim().is_empty() {
            let section = format!(
                "## Earlier Conversation Summary\n{}",
                prune_output(thread.summary.trim(), summary_budget)
            );
            summary_chars = section.chars().count();
            system_sections.push(section);
        }

        // --- DYNAMIC PER-TURN RECALL (kept OUT of system prompt to preserve KV cache!) ---
        let mut dynamic_recall = String::new();
        let hits = search_memory(&self.ledger, user_message, None, self.config.recall_limit)
            .await
            .unwrap_or_default();
        if !hits.is_empty() {
            let mut recall_body = String::new();
            for h in hits {
                if h.doc_id == format!("thread:{}", thread.thread_id) {
                    continue;
                }
                recall_body.push_str(&format!(
                    "- [{} | {}]: {}\n",
                    h.scope,
                    h.title,
                    h.snippet.replace('\n', " ")
                ));
            }
            if !recall_body.trim().is_empty() {
                let compact_body =
                    compact_dynamic_block(recall_body.trim(), recall_budget, &self.dlp).await?;
                dynamic_recall = format!("<recalled_memory>\n{compact_body}\n</recalled_memory>");
            }
        }

        let mut messages = Vec::new();
        let mut used_chars = 0usize;
        // Take the most recent uncompacted messages that fit the history budget,
        // pruning any single message that exceeds the budget on its own.
        let mut selected: Vec<(Role, String)> = Vec::new();
        for m in history.iter().rev() {
            let role = match m.role {
                ThreadRole::User => Role::User,
                ThreadRole::Assistant => Role::Assistant,
                ThreadRole::System => continue,
            };
            let content = if m.content.chars().count() > history_budget {
                prune_output(&m.content, history_budget)
            } else {
                m.content.clone()
            };
            let len = content.chars().count();
            if used_chars + len > history_budget && !selected.is_empty() {
                break;
            }
            used_chars += len;
            selected.push((role, content));
        }
        selected.reverse();

        for (role, content) in selected {
            messages.push(Message {
                role,
                parts: vec![nexus_router::Part::Text(content)],
            });
        }
        let compact_user = compact_dynamic_block(user_message, history_budget, &self.dlp).await?;
        let mut user_parts = Vec::new();
        let mut extra_chars = 0usize;
        if let Some(extra) = extra_user_context.map(str::trim).filter(|s| !s.is_empty()) {
            let compact_extra = compact_dynamic_block(extra, 2_000, &self.dlp).await?;
            if !compact_extra.is_empty() {
                extra_chars = compact_extra.chars().count();
                user_parts.push(compact_extra);
            }
        }
        // P0 telemetry: per-section sizes (chars) of the compiled prompt, so
        // before/after context experiments can attribute input growth.
        tracing::info!(
            target: "nexus_memory::context_sections",
            thread_id = %thread.thread_id,
            persona = persona_chars,
            harness = harness_chars,
            memory = memory_chars,
            summary = summary_chars,
            recall = dynamic_recall.chars().count(),
            history = used_chars,
            history_messages = messages.len(),
            extra = extra_chars,
            user = compact_user.chars().count(),
            "compiled context sections"
        );
        if !dynamic_recall.is_empty() {
            user_parts.push(dynamic_recall);
        }
        user_parts.push(compact_user);
        messages.push(Message::user(user_parts.join("\n\n")));

        Ok(ChatRequest {
            system: Some(system_sections.join("\n\n")),
            messages,
            ..ChatRequest::default()
        })
    }

    /// Executes one full conversational turn on `thread_id`, recording the
    /// underlying `task`, routing with failover/rotation, persisting messages,
    /// indexing episodic memory, and compacting when due.
    pub async fn run_turn(
        &self,
        router: &Router,
        thread_id: &str,
        role: &str,
        explicit_slots: &[String],
        user_message: &str,
        on_event: &mut (dyn FnMut(&StreamEvent) + Send),
    ) -> Result<TurnOutcome> {
        let thread = self
            .ledger
            .get_thread(thread_id)
            .await?
            .ok_or_else(|| MemoryError::ThreadNotFound(thread_id.to_owned()))?;
        let history = self
            .ledger
            .thread_messages_since(thread_id, thread.summary_through_seq)
            .await?;

        let request = self
            .compile_request(&thread, &history, user_message)
            .await?;
        let request = self.redact_request(request)?;

        let task_id = new_id("tsk");
        self.ledger
            .insert_task(&NewTask {
                task_id: &task_id,
                root_task_id: &task_id,
                parent_task_id: None,
                role,
                objective: user_message,
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await?;

        let pinned_vec: Vec<String> = thread.pinned_slot.clone().into_iter().collect();
        let live_override: Option<&[String]> = if !explicit_slots.is_empty() {
            Some(explicit_slots)
        } else if !pinned_vec.is_empty() {
            Some(pinned_vec.as_slice())
        } else {
            None
        };

        let created_payload = json!({
            "role": role,
            "thread_id": thread_id,
            "live_override": live_override.unwrap_or(&[]),
        });
        self.ledger
            .append_event(
                &task_id,
                EventType::TaskCreated,
                &created_payload.to_string(),
            )
            .await?;

        // Warm KV-cache thread affinity: if the previous assistant turn on this
        // thread ran within CACHE_AFFINITY_TTL_SECS, prefer staying on the same
        // slot to maximize prompt prefix cache hits.
        let now = now_secs();
        let warm_slot = history
            .iter()
            .rev()
            .find(|m| m.role == ThreadRole::Assistant && m.slot_id.is_some())
            .and_then(|m| {
                if now.saturating_sub(m.created_at) <= CACHE_AFFINITY_TTL_SECS {
                    m.slot_id.as_deref()
                } else {
                    None
                }
            });

        let query = RouteQuery {
            live_override,
            cache_affinity_slot: warm_slot,
            ..RouteQuery::role(role)
        };
        let routed = match router.call(&task_id, &query, &request, on_event).await {
            Ok(r) => r,
            Err(e) => {
                let _ = self
                    .ledger
                    .update_task_status(&task_id, TaskStatus::Failed)
                    .await;
                return Err(MemoryError::Router(e));
            }
        };

        let reply_text = routed.response.text();
        let usage = routed.response.usage.unwrap_or_default();
        let (user_msg_id, assistant_msg_id) = match self
            .ledger
            .complete_thread_turn(
                &task_id,
                &NewThreadMessage {
                    thread_id,
                    role: ThreadRole::User,
                    content: user_message,
                    slot_id: None,
                    task_id: Some(&task_id),
                    tokens_in: 0,
                    tokens_out: 0,
                },
                &NewThreadMessage {
                    thread_id,
                    role: ThreadRole::Assistant,
                    content: &reply_text,
                    slot_id: Some(&routed.slot_id),
                    task_id: Some(&task_id),
                    tokens_in: usage.input_tokens,
                    tokens_out: usage.output_tokens,
                },
            )
            .await
        {
            Ok(ids) => ids,
            Err(e) => {
                let _ = self
                    .ledger
                    .update_task_status(&task_id, TaskStatus::Failed)
                    .await;
                return Err(e.into());
            }
        };

        self.index_thread_episodic(thread_id).await?;

        let uncompacted_count = history.len() + 2;
        let compacted = if uncompacted_count >= self.config.compaction_trigger_messages {
            self.compact_thread(router, thread_id).await?.is_some()
        } else {
            false
        };

        Ok(TurnOutcome {
            task_id,
            user_msg_id,
            assistant_msg_id,
            routed,
            compacted,
        })
    }

    /// Folds older uncompacted messages into `thread.summary` using the
    /// configured `compaction_role` (`triage` → subscription, $0 API) and
    /// promotes any `[FACT]` lines into `MEMORY.md`. Falls back to a
    /// deterministic summary if all compaction slots are unavailable.
    pub async fn compact_thread(
        &self,
        router: &Router,
        thread_id: &str,
    ) -> Result<Option<CompactionResult>> {
        let thread = self
            .ledger
            .get_thread(thread_id)
            .await?
            .ok_or_else(|| MemoryError::ThreadNotFound(thread_id.to_owned()))?;
        let messages = self
            .ledger
            .thread_messages_since(thread_id, thread.summary_through_seq)
            .await?;
        if messages.len() <= KEEP_RECENT_MESSAGES {
            return Ok(None);
        }

        let fold_count = messages.len() - KEEP_RECENT_MESSAGES;
        let to_fold = &messages[..fold_count];
        let through_seq = to_fold
            .last()
            .map_or(thread.summary_through_seq, |m| m.msg_id);

        let mut transcript = String::new();
        if !thread.summary.trim().is_empty() {
            transcript.push_str("Previous summary:\n");
            transcript.push_str(thread.summary.trim());
            transcript.push_str("\n\nNew turns to fold in:\n");
        }
        for m in to_fold {
            transcript.push_str(&format!("{}: {}\n", m.role, m.content));
        }

        let prompt = format!(
            "Summarize this conversation concisely for cross-model handoff (max 12 bullet points). \
             Preserve decisions, constraints, file paths, and open tasks. \
             If there are durable user preferences or permanent facts, list each on its own line starting with `[FACT] `.\n\n{}",
            prune_output(&transcript, 12_000)
        );

        let task_id = new_id("tsk");
        self.ledger
            .insert_task(&NewTask {
                task_id: &task_id,
                root_task_id: &task_id,
                parent_task_id: None,
                role: &self.config.compaction_role,
                objective: "compact thread memory",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await?;

        let req = ChatRequest {
            system: Some("You are a concise memory compactor.".to_owned()),
            messages: vec![Message::user(prompt)],
            ..ChatRequest::default()
        };
        let (raw_summary, used_fallback) = match router
            .call(
                &task_id,
                &RouteQuery::role(&self.config.compaction_role),
                &req,
                &mut |_| {},
            )
            .await
        {
            Ok(resp) => {
                let _ = self
                    .ledger
                    .update_task_status(&task_id, TaskStatus::Done)
                    .await;
                (resp.response.text(), false)
            }
            Err(e) => {
                tracing::warn!(error = %e, "compaction model call failed; using deterministic fallback");
                let _ = self
                    .ledger
                    .update_task_status(&task_id, TaskStatus::Failed)
                    .await;
                (
                    deterministic_fallback_summary(&thread.summary, to_fold),
                    true,
                )
            }
        };

        let mut summary_lines = Vec::new();
        let mut facts_saved = 0usize;
        for line in raw_summary.lines() {
            let trimmed = line.trim();
            if let Some(fact) = trimmed.strip_prefix("[FACT]") {
                if self.curated.append_fact(fact).unwrap_or(false) {
                    facts_saved += 1;
                }
            } else {
                summary_lines.push(line);
            }
        }
        let clean_summary = summary_lines.join("\n").trim().to_owned();
        let final_summary = if clean_summary.is_empty() {
            deterministic_fallback_summary(&thread.summary, to_fold)
        } else {
            clean_summary
        };

        self.ledger
            .update_thread_summary(thread_id, &final_summary, through_seq)
            .await?;
        if facts_saved > 0 {
            let _ = self.curated.sync_to_fts(&self.ledger).await;
        }
        self.index_thread_episodic(thread_id).await?;

        let ev_payload = json!({
            "thread_id": thread_id,
            "through_seq": through_seq,
            "folded_messages": fold_count,
            "facts_saved": facts_saved,
            "used_fallback": used_fallback,
        });
        self.ledger
            .append_event(
                &task_id,
                EventType::MemoryCompacted,
                &ev_payload.to_string(),
            )
            .await?;

        Ok(Some(CompactionResult {
            through_seq,
            facts_saved,
            used_fallback,
        }))
    }

    pub async fn index_thread_episodic(&self, thread_id: &str) -> Result<()> {
        let Some(thread) = self.ledger.get_thread(thread_id).await? else {
            return Ok(());
        };
        let msgs = self.ledger.thread_messages_since(thread_id, 0).await?;
        let mut body = String::new();
        if !thread.summary.trim().is_empty() {
            body.push_str(thread.summary.trim());
            body.push('\n');
        }
        for m in msgs.iter().rev().take(20).rev() {
            body.push_str(&format!("{}: {}\n", m.role, m.content));
        }
        let hash = content_hash(body.as_bytes());
        let title = thread.title.as_deref().unwrap_or(thread_id);
        let doc_id = format!("thread:{thread_id}");
        self.ledger
            .upsert_memory_doc(&NewMemoryDoc {
                doc_id: &doc_id,
                scope: "episodic",
                source_path: None,
                title,
                content: &body,
                mtime_secs: thread.updated_at,
                content_hash: &hash,
            })
            .await?;
        Ok(())
    }

    fn redact_request(&self, mut req: ChatRequest) -> Result<ChatRequest> {
        if let Some(sys) = req.system.take() {
            req.system = Some(self.dlp.redact(&sys)?.text);
        }
        for msg in &mut req.messages {
            for part in &mut msg.parts {
                if let Part::Text(t) = part {
                    *t = self.dlp.redact(t)?.text;
                }
            }
        }
        Ok(req)
    }
}

/// Deterministic log/output pruner (RNF-05):
/// 1. Collapses consecutive duplicate lines.
/// 2. If over `max_chars`, preserves head, diagnostic/error lines, and tail
///    without ever splitting a UTF-8 codepoint.
pub fn prune_output(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let deduped = collapse_duplicate_lines(text);
    if deduped.chars().count() <= max_chars {
        return deduped;
    }

    let lines: Vec<&str> = deduped.lines().collect();
    if lines.len() <= 6 {
        return truncate_chars(&deduped, max_chars);
    }

    let head_budget = max_chars / 3;
    let tail_budget = max_chars / 3;
    let diag_budget = max_chars.saturating_sub(head_budget + tail_budget + 40);

    let mut head: Vec<String> = Vec::new();
    let mut head_len = 0;
    let mut head_end = 0;
    for (idx, line) in lines.iter().enumerate() {
        let l = line.chars().count() + 1;
        if head_len + l > head_budget {
            if head.is_empty() && head_budget > 0 {
                head.push(truncate_chars(line, head_budget.saturating_sub(1)));
                head_end = idx + 1;
            }
            break;
        }
        head.push((*line).to_owned());
        head_len += l;
        head_end = idx + 1;
    }

    let mut tail: Vec<String> = Vec::new();
    let mut tail_len = 0;
    let mut tail_start = lines.len();
    for (idx, line) in lines.iter().enumerate().rev() {
        if idx < head_end {
            break;
        }
        let l = line.chars().count() + 1;
        if tail_len + l > tail_budget {
            if tail.is_empty() && tail_budget > 0 {
                tail.push(truncate_chars(line, tail_budget.saturating_sub(1)));
                tail_start = idx;
            }
            break;
        }
        tail.push((*line).to_owned());
        tail_len += l;
        tail_start = idx;
    }
    tail.reverse();

    let mut diag = Vec::new();
    let mut diag_len = 0;
    for line in &lines[head_end..tail_start] {
        let lower = line.to_ascii_lowercase();
        let is_diag = lower.contains("error")
            || lower.contains("panic")
            || lower.contains("failed")
            || lower.contains("exception")
            || lower.contains("traceback")
            || line.trim_start().starts_with("--> ");
        if is_diag {
            let l = line.chars().count() + 1;
            if diag_len + l <= diag_budget {
                diag.push(*line);
                diag_len += l;
            }
        }
    }

    let mut out = String::new();
    out.push_str(&head.join("\n"));
    let omitted = tail_start
        .saturating_sub(head_end)
        .saturating_sub(diag.len());
    out.push_str(&format!("\n... [{omitted} lines pruned] ...\n"));
    if !diag.is_empty() {
        out.push_str(&diag.join("\n"));
        out.push('\n');
    }
    out.push_str(&tail.join("\n"));
    truncate_chars(&out, max_chars)
}

fn collapse_duplicate_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev: Option<&str> = None;
    let mut repeat = 0usize;
    for line in text.lines() {
        if prev == Some(line) {
            repeat += 1;
            continue;
        }
        if repeat > 0 {
            out.push_str(&format!("  [previous line repeated {repeat} more times]\n"));
            repeat = 0;
        }
        out.push_str(line);
        out.push('\n');
        prev = Some(line);
    }
    if repeat > 0 {
        out.push_str(&format!("  [previous line repeated {repeat} more times]\n"));
    }
    if !text.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    out
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    match s.char_indices().nth(max_chars) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_owned(),
    }
}

fn deterministic_fallback_summary(existing: &str, folded: &[ThreadMessage]) -> String {
    let mut out = String::new();
    if !existing.trim().is_empty() {
        out.push_str(existing.trim());
        out.push('\n');
    }
    for m in folded {
        let one_line: String = m
            .content
            .chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .take(140)
            .collect();
        out.push_str(&format!("- {}: {}\n", m.role, one_line.trim()));
    }
    prune_output(out.trim(), 2400)
}

fn expand_tilde_path(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/")
        && let Ok(home) = nexus_protocol::os::home_var()
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(p)
}

// The fake CLIs below are `#!/bin/sh` scripts.
#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::sync::Arc;

    use super::*;
    use nexus_harness::register_cli_drivers;
    use nexus_ledger::NewThread;
    use nexus_protocol::{AutonomyMode, Config};
    use nexus_security::MemoryStore;

    fn write_script(dir: &Path, name: &str, body: &str) -> String {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn prune_output_dedups_and_keeps_error_lines() {
        let mut big = String::new();
        for _ in 0..20 {
            big.push_str("compiling crate foo...\n");
        }
        big.push_str("error[E0308]: mismatched types\n");
        big.push_str("--> src/main.rs:42:5\n");
        for i in 0..80 {
            big.push_str(&format!("verbose log line number {i} with padding text\n"));
        }
        big.push_str("final status: build failed\n");

        let pruned = prune_output(&big, 500);
        assert!(pruned.chars().count() <= 501);
        assert!(pruned.contains("repeated 19 more times"));
        assert!(pruned.contains("error[E0308]"));
        assert!(pruned.contains("final status: build failed"));
    }

    #[tokio::test]
    async fn thread_handoff_and_compaction_across_subscriptions() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::write(vault.join("project.md"), "# theONEBOT\nUses Rust SQLite.\n").unwrap();

        let gemini_bin = write_script(
            tmp.path(),
            "fake-gemini",
            r#"BODY=$(cat)
if echo "$BODY" | grep -q "Summarize this conversation"; then
  printf '{"type":"message","role":"assistant","content":"- User asked about theONEBOT\\n[FACT] The user prefers zero paid APIs"}\n'
else
  printf '{"type":"message","role":"assistant","content":"gemini-reply"}\n'
fi
printf '{"type":"result","status":"success","stats":{"input_tokens":10,"output_tokens":5}}\n'"#,
        );
        let claude_bin = write_script(
            tmp.path(),
            "fake-claude",
            r#"BODY=$(cat)
if echo "$BODY" | grep -q "gemini-reply"; then
  TXT="claude-saw-gemini-history"
else
  TXT="claude-missed-history"
fi
printf '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"%s"}}}\n' "$TXT"
printf '{"type":"result","subtype":"success","is_error":false,"usage":{"input_tokens":15,"output_tokens":8}}\n'"#,
        );

        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                r#"
[slots.gemini-sub]
kind = "cli_sub"
driver = "gemini-cli"
model_family = "gemini"
model = "default"
binary = "{gemini_bin}"

[slots.claude-sub]
kind = "cli_sub"
driver = "claude-code"
model_family = "claude"
model = "default"
binary = "{claude_bin}"
"#
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 3
default_task_budget_usd = 0.0

[roles.triage]
strategy = "subscription_first"
chain = ["gemini-sub", "claude-sub"]

[roles.chat]
strategy = "subscription_first"
chain = ["gemini-sub", "claude-sub"]
"#,
        )
        .unwrap();

        let config = Config::load(&cfg_dir).unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let mut router = Router::new(config, ledger.clone(), Arc::new(MemoryStore::default()))
            .await
            .unwrap();
        register_cli_drivers(&mut router);

        let mem_cfg = MemoryConfig {
            vault_path: Some(vault.to_string_lossy().into_owned()),
            hermes_memories_dir: None,
            max_context_chars: 12_000,
            compaction_trigger_messages: 6,
            compaction_role: "triage".into(),
            recall_limit: 3,
        };
        let engine = MemoryEngine::new(ledger.clone(), tmp.path().join("mem"), mem_cfg);
        assert_eq!(engine.sync_all().await.unwrap().unwrap().indexed, 1);

        ledger
            .create_thread(&NewThread {
                thread_id: "thr_handoff",
                channel: "cli",
                title: Some("Handoff test"),
                pinned_slot: None,
                autonomy_mode: AutonomyMode::Balanced,
            })
            .await
            .unwrap();

        // Turn 1 served by gemini-sub.
        let t1 = engine
            .run_turn(
                &router,
                "thr_handoff",
                "chat",
                &[],
                "Tell me about theONEBOT",
                &mut |_| {},
            )
            .await
            .unwrap();
        assert_eq!(t1.routed.slot_id, "gemini-sub");
        assert_eq!(t1.routed.response.text(), "gemini-reply");

        // Turn 2 switches to claude-sub via explicit override and must see Turn 1 history!
        let t2 = engine
            .run_turn(
                &router,
                "thr_handoff",
                "chat",
                &["claude-sub".into()],
                "Continue from before",
                &mut |_| {},
            )
            .await
            .unwrap();
        assert_eq!(t2.routed.slot_id, "claude-sub");
        assert_eq!(t2.routed.response.text(), "claude-saw-gemini-history");

        // Turn 3 crosses compaction_trigger_messages (6) and promotes [FACT] into MEMORY.md.
        let t3 = engine
            .run_turn(&router, "thr_handoff", "chat", &[], "Wrap up", &mut |_| {})
            .await
            .unwrap();
        assert!(t3.compacted);
        let thr = ledger.get_thread("thr_handoff").await.unwrap().unwrap();
        assert!(thr.summary.contains("theONEBOT"));
        assert!(
            engine
                .curated()
                .read_memory()
                .unwrap()
                .contains("The user prefers zero paid APIs")
        );
    }

    #[tokio::test]
    async fn companion_dynamic_context_preserves_static_system_prefix() {
        let tmp = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let engine = MemoryEngine::new(
            ledger.clone(),
            tmp.path().join("mem"),
            MemoryConfig::default(),
        );
        let thread = ledger.get_or_create_main_thread().await.unwrap();

        let req_a = engine
            .compile_request_with_context(
                &thread,
                &[],
                "Como estamos hoje?",
                Some("<companion_state>Goals: 2 ativos\nIdeas: 1 aberta</companion_state>"),
            )
            .await
            .unwrap();
        let req_b = engine
            .compile_request_with_context(
                &thread,
                &[],
                "E as ideias?",
                Some("<companion_state>Goals: 3 ativos\nIdeas: 4 abertas</companion_state>"),
            )
            .await
            .unwrap();

        assert_eq!(req_a.system, req_b.system);
        assert!(
            req_a.messages[0].parts.iter().any(|p| matches!(
                p,
                nexus_router::Part::Text(t) if t.contains("<companion_state>")
            )),
            "dynamic companion state must live in user turn"
        );
    }

    #[tokio::test]
    async fn compile_request_with_context_redacts_extra_context_secrets() {
        let tmp = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let engine = MemoryEngine::new(
            ledger.clone(),
            tmp.path().join("mem"),
            MemoryConfig::default(),
        );
        let thread = ledger.get_or_create_main_thread().await.unwrap();

        // Fixture built at runtime so repo secret scanners don't flag the source.
        let fake_aws_key = format!("{}{}", "AKIA", "IOSFODNN7EXAMPLE");
        let state = format!("<companion_state>Chave {fake_aws_key} vazada</companion_state>");
        let req = engine
            .compile_request_with_context(&thread, &[], "Resumo", Some(state.as_str()))
            .await
            .unwrap();
        let user_text: String = req.messages[0]
            .parts
            .iter()
            .filter_map(|p| match p {
                nexus_router::Part::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!user_text.contains(&fake_aws_key));
        assert!(user_text.contains("[REDACTED_SECRET_1]"));
    }
}
